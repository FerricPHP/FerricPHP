// Derived from libxml2 2.15.3 parserInternals.c, parser.c, xmlIO.c, error.c and xpath.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_parser.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! exports_parser — C ABI exports for the XML parser family (§11.1-I).
//!
//! Implements the parser/parserInternals/xmlIO/encoding/tree export surface:
//! parser-context creation and lifecycle, the `xmlCtxtRead*` family, parser
//! input buffers and streams, encoding switches, the deprecated node-info
//! sequence, global I/O callback registration, external-entity loaders, the
//! `xmlFile*` I/O callbacks, low-level character scanning helpers and the
//! SAX/DTD parse front-ends.
//!
//! Where an internal engine entry point exists (e.g. `crate::libxml2::xml::parser::helpers`),
//! the export wraps it; otherwise the function is ported from upstream
//! `parser.c` / `parserInternals.c` / `xmlIO.c` / `error.c` / `encoding.c`
//! (see `archaeology/libxml2-git`).
//!
//! # Upstream contract
//!
//! Parity target is upstream `parser.c`, `parserInternals.c`, `xmlIO.c`,
//! `error.c` and `encoding.c` (libxml2 2.15.3) with the `parser.h`/
//! `parserInternals.h`/`xmlIO.h` signatures. Residuals R-000164 (parser/tree
//! structural parity), R-000165 (parser-context accessors and input
//! constructors) and R-000169 (input filename ownership) all land here.
//!
//! # Conceptual behavior
//!
//! This module implements the parser export surface: parser-context
//! creation/lifecycle, the `xmlCtxtRead*`/`xmlRead*` families, parser input
//! buffers and streams, encoding switches, the deprecated node-info sequence,
//! global I/O callback registration, external-entity loaders, the `xmlFile*`
//! I/O callbacks and the SAX/DTD parse front-ends. Internal engine entry
//! points are wrapped; the rest are ported from the upstream sources.
//!
//! # Ownership & safety invariants
//!
//! Parser contexts are caller-owned (freed with `xmlFreeParserCtxt`); docs
//! returned by `xmlRead*` are caller-owned (freed with `xmlFreeDoc`); inputs
//! created by `xmlNewInputFrom*` are owned by the context once pushed.
//! Filenames stored in `_xmlParserInput.filename` and `doc->URL` are owned
//! copies — R-000169 fixed xml_strndup on non-NUL-terminated Rust Strings
//! (heap-buffer-overflow) and borrowed filename pointers.
//!
//! # Historical quirks & epochs
//!
//! QUIRK-0001/LORE-0001: since 2.9.0 (commit `52d8ade7`, 2012-07-30) default
//! parser limits apply unless `XML_PARSE_HUGE` is set. E-002: parse-error
//! diagnostics changed across 2.9.10 (non-recursive parser refactor) and
//! 2.12.x (error-handling rework); E-005: exit codes reworked in 2.13.0.
//! R-000164 (11.1-N) aligned the parse-time DOM construction with upstream
//! (TREE-001 byte-identical).
//!
//! # Deliberate oddities
//!
//! The deprecated `xmlParse*` no-ops and the `xmlFileMatch`/
//! `xmlParserInputRead` trivial bodies are deliberate (R-000138 set:
//! upstreams own bodies are empty/trivial). `xmlReadMemory` accepts size-0
//! input (R-000163) and applies options/URL on both success and recovery
//! paths (R-000164).
//!
//! # Proving courts
//!
//! The PARSER court family, the ERROR-001 probe (error-family-probe.c, 48/48
//! byte-identical), the TREE-001 structural probe and the DSO-LOADER/
//! HEADER-COMPILE courts cover this module; the parser unit suite runs under
//! cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to store the input filename as a borrowed
//! pointer into a Rust String — R-000169 proved that produces dangling
//! `filename`/`doc->URL` pointers and heap-reuse garbage on the second parse;
//! every construction path must own its filename copy. Another shortcut,
//! skipping the `XML_PARSE_HUGE`/limits logic, would diverge from the 2.9.0+
//! oracle on large documents (PARSER-LIMIT courts).

#![allow(missing_docs)]
#![allow(non_snake_case)]
#![allow(non_camel_case_types)]
#![allow(non_upper_case_globals)]

// SAFETY-SCOPE: EXPORT-PARSER-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use core::ffi::CStr;
use core::ptr;
use std::os::raw::{c_char, c_int, c_uint, c_void};

use parking_lot::Mutex;

use crate::libxml2::abi::allocator::{
    xmlFreeImpl, xmlMallocZero,
};
use crate::libxml2::abi::callbacks::{
    xmlInputCloseCallback, xmlInputReadCallback, xmlStructuredErrorFunc,
};
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::parser::helpers;
use crate::libxml2::xml::parser::input::InputBuffer;
use crate::libxml2::xml::{encoding, errors, globals, io, string, tree};

// ═══════════════════════════════════════════════════════════════════════════════
// Local ABI types (upstream xmlIO.h / parser.h, not present in callbacks.rs)
// ═══════════════════════════════════════════════════════════════════════════════

/// `xmlInputMatchCallback` — decide whether a filename is handled by the
/// registered input callback pair.
type xmlInputMatchCallback = unsafe extern "C" fn(filename: *const c_char) -> c_int;

/// `xmlInputOpenCallback` — open a resource and return an I/O context.
type xmlInputOpenCallback = unsafe extern "C" fn(filename: *const c_char) -> *mut c_void;



/// `xmlExternalEntityLoader` — resolve an external entity to a parser input.
type xmlExternalEntityLoader = unsafe extern "C" fn(
    URL: *const c_char,
    ID: *const c_char,
    ctxt: *mut _xmlParserCtxt,
) -> *mut _xmlParserInput;

#[derive(Clone, Copy)]
struct InputCallbackEntry {
    matchcb: Option<xmlInputMatchCallback>,
    opencb: Option<xmlInputOpenCallback>,
    readcb: Option<xmlInputReadCallback>,
    closecb: Option<xmlInputCloseCallback>,
}


static INPUT_CALLBACKS: Mutex<Vec<InputCallbackEntry>> = Mutex::new(Vec::new());

static EXTERNAL_ENTITY_LOADER: Mutex<Option<xmlExternalEntityLoader>> =
    Mutex::new(Some(default_external_entity_loader));

// Deprecated legacy function codes not present in types.rs (upstream xmlerror.h).
const XML_ERR_USER_STOP: c_int = 111;


// xmlParserLoadSubset bits (upstream parser.h, 2.15.3):
//   XML_DETECT_IDS = 2, XML_COMPLETE_ATTRS = 4, XML_SKIP_IDS = 8.
// These are internal bits of `ctxt->loadsubset`, NOT parse-option flags — they
// must match the header values exactly or consumers that inspect `loadsubset`
// directly (lxml's SAX target bridge gates default-attribute delivery on
// `loadsubset & XML_COMPLETE_ATTRS`) drop DTD default attributes.
const XML_DETECT_IDS: c_int = 2;
const XML_COMPLETE_ATTRS: c_int = 4;
const XML_SKIP_IDS: c_int = 8;




// ═══════════════════════════════════════════════════════════════════════════════
// Internal helpers
// ═══════════════════════════════════════════════════════════════════════════════

/// Shared context initialisation: zeroes `ctxt`, installs the SAX handler and
/// sets the initial parser state (upstream `xmlInitSAXParserCtxt`).
///
/// # Safety
///
/// `ctxt` must be a valid, writable, freshly allocated parser context.
unsafe fn init_sax_parser_ctxt(
    ctxt: *mut _xmlParserCtxt,
    sax: *const _xmlSAXHandler,
    userData: *mut c_void,
) -> c_int {
    /// Upstream parserInternals.c `initialNodeTabSize` — the initial
    /// allocation for the `xml:space` stack (`spaceTab`).
    const INITIAL_SPACE_TAB_SIZE: usize = 10;
    unsafe {
        ptr::write_bytes(ctxt as *mut u8, 0, core::mem::size_of::<_xmlParserCtxt>());

        let c = &mut *ctxt;

        // SAX handler.
        if c.sax.is_null() {
            let new_sax =
                xmlMallocZero(core::mem::size_of::<_xmlSAXHandler>()) as *mut _xmlSAXHandler;
            if new_sax.is_null() {
                return -1;
            }
            c.sax = new_sax;
        }
        if sax.is_null() {
            crate::libxml2::xml::sax::xmlSAX2InitDefaultSAXHandler(c.sax);
            c.userData = ctxt as *mut c_void;
        } else if (*sax).initialized == XML_SAX2_MAGIC as c_uint {
            // Full SAX2 handler copy.
            ptr::copy_nonoverlapping(sax, c.sax, 1);
            c.userData = if userData.is_null() {
                ctxt as *mut c_void
            } else {
                userData
            };
        } else {
            // SAX1 handler: only the V1 prefix is meaningful.
            ptr::write_bytes(c.sax as *mut u8, 0, core::mem::size_of::<_xmlSAXHandler>());
            ptr::copy_nonoverlapping(
                sax as *const u8,
                c.sax as *mut u8,
                core::mem::size_of::<_xmlSAXHandlerV1>(),
            );
            c.userData = if userData.is_null() {
                ctxt as *mut c_void
            } else {
                userData
            };
        }

        c.wellFormed = 1;
        c.standalone = -1;
        c.errNo = XML_ERR_OK;
        c.valid = 1;
        c.nsWellFormed = 1;
        c.instate = xmlParserInputState::XML_PARSER_START as c_int;

        // UPSTREAM-PARITY (parserInternals.c xmlInitParserCtxt): the
        // `xml:space` stack starts with ONE entry holding -1 ("undefined"),
        // `space` aliases its top, and the backing array is allocated up
        // front. `areBlanks` reads `*ctxt->space`, so a NULL pointer (the
        // pre-Phase-16 state) silently disabled every `xml:space` and
        // sticky-blank rule.
        let space_tab = crate::libxml2::abi::allocator::xmlMallocImpl(
            INITIAL_SPACE_TAB_SIZE * core::mem::size_of::<c_int>(),
        ) as *mut c_int;
        if space_tab.is_null() {
            return -1;
        }
        *space_tab = -1;
        c.spaceTab = space_tab;
        c.spaceMax = INITIAL_SPACE_TAB_SIZE as c_int;
        c.spaceNr = 1;
        c.space = space_tab;

        c.keepBlanks = globals::get_keep_blanks_default();
        c.replaceEntities = globals::get_substitute_entities_default();
        c.linenumbers = 1;
        // UPSTREAM-PARITY (parserInternals.c xmlInitParserCtxt): when the
        // deprecated `xmlKeepBlanksDefaultValue` is 0 at context creation the
        // default `ignorableWhitespace` slot is replaced by the no-op
        // `xmlSAX2IgnorableWhitespace`. The swap is what makes the *global*
        // govern every later read of this context: `xmlCharacters` computes
        // `checkBlanks = !keepBlanks || sax->ignorableWhitespace !=
        // sax->characters`, so a re-raised `keepBlanks` cannot resurrect
        // ignorable blanks once the no-op handler is installed.
        if c.keepBlanks == 0 && !c.sax.is_null() {
            (*c.sax).ignorableWhitespace = Some(
                crate::libxml2::abi::exports_xml2::xmlSAX2IgnorableWhitespace
                    as crate::libxml2::abi::callbacks::ignorableWhitespaceSAXFunc,
            );
        }
        c.charset = xmlCharEncoding::XML_CHAR_ENCODING_UTF8 as c_int;
        c.pedantic = globals::get_pedantic_parser_default();
        c.loadsubset = globals::get_load_ext_dtd_default();
        c.docdict = 1;
        c.options = 0;
        // UPSTREAM-PARITY (parserInternals.c xmlInitParserCtxt): the
        // context's dictionary, created here (a draw from __xmlRandom).
        c.dict = crate::libxml2::abi::exports_xml2::xmlDictCreate();

        c.vctxt.userData = ctxt as *mut c_void;
        c.vctxt.valid = 1;
    }
    0
}

/// Mirror `options` into the parser context's historical struct members
/// (upstream `xmlCtxtSetOptionsInternal`).
///
/// `keepBlanks` is RE-DERIVED from the option bits (`NOBLANKS ? 0 : 1`),
/// exactly as upstream: option application both lowers and re-raises it. The
/// apparently "sticky" behaviour of `xmlKeepBlanksDefault(0)` comes from
/// `xmlInitParserCtxt`, which swaps the context's `ignorableWhitespace` slot
/// for the no-op `xmlSAX2IgnorableWhitespace` when the global is 0 — the
/// no-op handler, not a frozen `keepBlanks`, is what suppresses ignorable
/// whitespace for the rest of that context's life (empirically confirmed
/// against libxml2 2.15.3: `xmlKeepBlanksDefault(0); xmlNewParserCtxt();
/// xmlCtxtUseOptions(ctxt, 0)` leaves `keepBlanks == 1` yet still drops
/// whitespace-only text).
///
/// # Safety
///
/// `ctxt` must be a valid, writable parser context.
pub(crate) unsafe fn apply_options(ctxt: *mut _xmlParserCtxt, options: c_int) {
    unsafe {
        let c = &mut *ctxt;
        // libxml2 2.9.14 (parser.c xmlCtxtUseOptionsInternal) does not keep
        // XML_PARSE_NOWARNING and XML_PARSE_NOERROR in ctxt->options: it
        // clears the SAX channels (and, with XML_PARSE_DTDVALID, the
        // validity context's). An error still updates the last error and
        // still reaches a structured handler, and NOERROR leaves warnings on.
        if options & XML_PARSE_DTDVALID != 0 {
            if options & XML_PARSE_NOWARNING != 0 {
                c.vctxt.warning = None;
            }
            if options & XML_PARSE_NOERROR != 0 {
                c.vctxt.error = None;
            }
        }
        if !c.sax.is_null() {
            if options & XML_PARSE_NOWARNING != 0 {
                (*c.sax).warning = None;
            }
            if options & XML_PARSE_NOERROR != 0 {
                (*c.sax).error = None;
                (*c.sax).fatalError = None;
            }
        }
        c.options = options & !(XML_PARSE_NOWARNING | XML_PARSE_NOERROR);
        c.recovery = (options & XML_PARSE_RECOVER != 0) as c_int;
        c.replaceEntities = (options & XML_PARSE_NOENT != 0) as c_int;
        // UPSTREAM-PARITY (parser.c xmlCtxtUseOptions):
        //   ctxt->loadsubset = (options & XML_PARSE_DTDLOAD) ? XML_DETECT_IDS : 0;
        //   ctxt->loadsubset |= (options & XML_PARSE_DTDATTR) ? XML_COMPLETE_ATTRS : 0;
        //   ctxt->loadsubset |= (options & XML_PARSE_SKIP_IDS) ? XML_SKIP_IDS : 0;
        // `loadsubset` is an ABI-visible field; lxml's SAX target bridge reads
        // `loadsubset & XML_COMPLETE_ATTRS` to decide whether to deliver DTD
        // default attributes, so the bit values must be the upstream ones
        // (XML_DETECT_IDS=2, XML_COMPLETE_ATTRS=4, XML_SKIP_IDS=8).
        c.loadsubset = if options & XML_PARSE_DTDLOAD != 0 {
            XML_DETECT_IDS
        } else {
            0
        };
        if options & XML_PARSE_DTDATTR != 0 {
            c.loadsubset |= XML_COMPLETE_ATTRS;
        }
        if options & XML_PARSE_SKIP_IDS != 0 {
            c.loadsubset |= XML_SKIP_IDS;
        }
        c.validate = (options & XML_PARSE_DTDVALID != 0) as c_int;
        c.pedantic = (options & XML_PARSE_PEDANTIC != 0) as c_int;
        c.keepBlanks = if options & XML_PARSE_NOBLANKS != 0 {
            0
        } else {
            1
        };
        c.dictNames = if options & XML_PARSE_NODICT != 0 {
            0
        } else {
            1
        };
    }
}

/// Find the registered encoding handler for an `xmlCharEncoding` value, or NULL.
unsafe fn encoding_handler_for(enc: c_int) -> *mut _xmlCharEncodingHandler {
    let e: xmlCharEncoding = unsafe { core::mem::transmute(enc) };
    match encoding::encoding_name(e) {
        Some(name) => {
            let mut nul = name.to_vec();
            nul.push(0);
            encoding::find_encoding_handler(nul.as_ptr() as *const xmlChar)
        }
        None => ptr::null_mut(),
    }
}

/// Build a `_xmlParserInput` that references the data owned by `buf` (an input
/// buffer previously created by the xmlIO layer). The buffer keeps the data
/// alive; the returned input must be freed with `helpers::free_parser_input`.
///
/// # Safety
///
/// `buf` must be a valid input buffer or NULL, and must outlive the returned
/// input.
unsafe fn parser_input_from_buf(buf: *mut _xmlParserInputBuffer) -> *mut _xmlParserInput {
    let input =
        unsafe { xmlMallocZero(core::mem::size_of::<_xmlParserInput>()) } as *mut _xmlParserInput;
    if input.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        (*input).buf = buf;
        (*input).line = 1;
        (*input).col = 1;
        if !buf.is_null() {
            let b = &*buf;
            if !b.buffer.is_null() {
                let xbuf = &*(b.buffer as *mut _xmlBuffer);
                if !xbuf.content.is_null() {
                    (*input).base = xbuf.content;
                    (*input).cur = xbuf.content;
                    (*input).end = xbuf.content.add(xbuf.use_ as usize);
                    (*input).length = xbuf.use_ as c_int;
                }
            }
        }
    }
    input
}

/// Materialize the bytes of an external resource through the registered
/// external entity loader.
///
/// Returns `None` when the loader yields no input. Used by the XInclude
/// loader so a consumer's resolver (lxml's `xmlSetExternalEntityLoader`
/// registration) can supply included documents, matching upstream
/// `xmlXIncludeLoadDoc` -> `xmlReadFile` -> `xmlLoadResource`.
///
/// # Safety
///
/// - `url` must be a valid NUL-terminated C string or NULL.
pub(crate) unsafe fn load_external_entity_bytes(
    url: *const c_char,
    private: *mut c_void,
) -> Option<Vec<u8>> {
    if url.is_null() {
        return None;
    }
    // A non-NULL parser context is REQUIRED: consumer resolvers (lxml's
    // `_local_resolver`) treat the context argument as a `xmlParserCtxt*` and
    // dereference it. `private` is the xinclude context's `_private`, which
    // upstream propagates into the include parse context
    // (xinclude.c xmlXIncludeParseFile: `pctxt->_private = ctxt->_private`).
    let ctxt = unsafe { xmlNewParserCtxt() };
    if ctxt.is_null() {
        return None;
    }
    unsafe {
        (*ctxt)._private = private;
    }
    let input = unsafe { xmlLoadExternalEntity(url, ptr::null(), ctxt) };
    let bytes = if input.is_null() {
        None
    } else {
        let b = unsafe { parser_input_contents(input) };
        unsafe { crate::libxml2::abi::exports_xml2::xmlFreeInputStream(input) };
        Some(b)
    };
    unsafe { helpers::free_parser_ctxt(ctxt) };
    bytes
}

/// `pub(crate)` wrapper of [`parser_input_from_buf`] for the sibling
/// xmlNewInputFrom* family (11.1-X R-000165 closure).
pub(crate) unsafe fn parser_input_from_buf_pub(
    buf: *mut _xmlParserInputBuffer,
) -> *mut _xmlParserInput {
    unsafe { parser_input_from_buf(buf) }
}

/// Materialize the readable bytes of an external-entity input.
///
/// Prefers the `base..end` window (memory inputs); falls back to draining the
/// backing input buffer for IO-backed inputs (lxml's `resolve_file` document
/// loader builds one from a Python file object).
///
/// # Safety
///
/// - `input` must be NULL or a valid `_xmlParserInput` whose `buf` (when
///   non-NULL) stays alive for the call.
pub(crate) unsafe fn parser_input_contents(input: *mut _xmlParserInput) -> Vec<u8> {
    if input.is_null() {
        return Vec::new();
    }
    unsafe {
        let pi = &*input;
        if !pi.base.is_null() && !pi.end.is_null() && pi.end >= pi.base {
            let len = (pi.end as usize).saturating_sub(pi.base as usize);
            if len > 0 {
                return core::slice::from_raw_parts(pi.base, len).to_vec();
            }
        }
        if !pi.buf.is_null() {
            return input_buffer_data(pi.buf);
        }
        Vec::new()
    }
}

/// Open `filename` through the create-filename path and return a parser input
/// buffer, matching upstream `xmlNewInputFromFile` ->
/// `xmlParserInputBufferCreateFilename`.
///
/// The registered `xmlParserInputBufferCreateFilenameDefault` (php streams)
/// is consulted first; without one the built-in file open runs. Returns NULL
/// when the file cannot be read.
///
/// # Safety
///
/// - `filename` must be a valid NUL-terminated C string or NULL.
pub(crate) unsafe fn input_buffer_from_filename(
    filename: *const c_char,
    enc: c_int,
) -> *mut _xmlParserInputBuffer {
    if filename.is_null() {
        return ptr::null_mut();
    }
    if globals::get_parser_input_buffer_create_filename_value_cross_dso().is_some() {
        return match call_loader_materialize_enc(filename) {
            Ok((data, encoding)) => {
                let buf = if data.is_empty() {
                    crate::libxml2::xml::io::input_buffer_create_empty()
                } else {
                    io::input_buffer_create_mem(
                        data.as_ptr() as *const c_char,
                        data.len() as c_int,
                        enc,
                    )
                };
                keep_loader_encoder(buf, encoding);
                buf
            }
            Err(()) => ptr::null_mut(),
        };
    }
    crate::libxml2::xml::io::input_buffer_create_file(filename, enc)
}


/// Core of `xmlCtxtRead*`: reset the context, wire an input buffer, parse,
/// and return the resulting document (freed on hard error unless recovery).
///
/// # Safety
///
/// `ctxt` must be a valid parser context; `input` is consumed.
unsafe fn ctxt_read_doc(
    ctxt: *mut _xmlParserCtxt,
    input: InputBuffer,
    url: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    unsafe {
        xmlCtxtReset(ctxt);
        apply_options(ctxt, options);
        helpers::setup_parser_input(ctxt, input);
        // UPSTREAM-PARITY (xmlCtxtNewInputFromMemory): the caller-supplied URL
        // becomes the input's filename, which is the base against which a
        // relative external-subset system id is resolved
        // (xmlSAX2ResolveEntity -> xmlBuildURI(systemId, ctxt->input->filename)).
        if !url.is_null() && !(*ctxt).input.is_null() {
            (*(*ctxt).input).filename = string::xml_strdup(url as *const xmlChar) as *const c_char;
        }
        if helpers::parse_document(ctxt) != 0 {
            let doc = (*ctxt).myDoc;
            (*ctxt).myDoc = ptr::null_mut();
            if options & XML_PARSE_RECOVER != 0 {
                return doc;
            }
            if !doc.is_null() {
                tree::free_doc(doc);
            }
            return ptr::null_mut();
        }
        let doc = (*ctxt).myDoc;
        // UPSTREAM-PARITY (xmlDoRead/xmlCtxtReadMemory): the parsed document
        // is returned to the CALLER; the context no longer owns it. Nulling
        // myDoc here prevents xmlCtxtReset (the next ctxt_read_doc call) from
        // double-freeing a doc the caller already freed (parse_ctx_reuse).
        (*ctxt).myDoc = ptr::null_mut();
        if !doc.is_null() && !url.is_null() {
            (*doc).URL = string::xml_strdup(url as *const xmlChar);
        }
        doc
    }
}


// ═══════════════════════════════════════════════════════════════════════════════
// Context creation / lifecycle
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new parser context with a default SAX2 handler.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserCtxtPtr xmlNewParserCtxt(void);
/// ```
///
/// # SAFETY
///
/// The function touches crate-global state only; it is safe
/// as long as the caller respects the library's global
/// initialization/cleanup ordering (xmlInitParser before use,
/// xmlCleanupParser only after all users are done).
///
/// Violating the global lifecycle ordering, or calling this after
/// teardown or from a signal handler, is undefined behavior.
#[no_mangle]
pub unsafe extern "C" fn xmlNewParserCtxt() -> *mut _xmlParserCtxt {
    crate::libxml2::c_heap(|| unsafe {
        globals::init_parser();
        let ctxt = xmlMallocZero(core::mem::size_of::<_xmlParserCtxt>()) as *mut _xmlParserCtxt;
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        if init_sax_parser_ctxt(ctxt, ptr::null(), ptr::null_mut()) < 0 {
            helpers::free_parser_ctxt(ctxt);
            return ptr::null_mut();
        }
        ctxt
    })
}

/// Create a new parser context using the given SAX handler (or the default
/// SAX2 handler when `sax` is NULL).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserCtxtPtr xmlNewSAXParserCtxt(const xmlSAXHandler *sax, void *userData);
/// ```
///
/// # SAFETY
///
/// - `sax`, `userData` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe fn xmlNewSAXParserCtxt(
    sax: *const _xmlSAXHandler,
    userData: *mut c_void,
) -> *mut _xmlParserCtxt {
    crate::libxml2::c_heap(|| unsafe {
        globals::init_parser();
        let ctxt = xmlMallocZero(core::mem::size_of::<_xmlParserCtxt>()) as *mut _xmlParserCtxt;
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        if init_sax_parser_ctxt(ctxt, sax, userData) < 0 {
            helpers::free_parser_ctxt(ctxt);
            return ptr::null_mut();
        }
        ctxt
    })
}



/// Reset a parser context: drop the input stack, node/name stacks, strings,
/// document and error state so the context can be reused.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCtxtReset(xmlParserCtxtPtr ctxt);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe fn xmlCtxtReset(ctxt: *mut _xmlParserCtxt) {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return;
        }
        unsafe {
            let c = &mut *ctxt;

            // Free all inputs on the stack.
            let input_nr = c.inputNr;
            let input_tab = c.inputTab;
            if !input_tab.is_null() {
                for i in 0..input_nr {
                    let input = *input_tab.add(i as usize);
                    if !input.is_null() {
                        helpers::free_parser_input(input);
                    }
                }
                xmlFreeImpl(input_tab as *mut c_void);
            }
            c.inputTab = ptr::null_mut();
            c.inputMax = 0;
            c.inputNr = 0;
            c.input = ptr::null_mut();

            // Free the stored InputBuffer (stashed by setup_parser_input; the
            // side table keeps ctxt._private application data — 11.1-X).
            helpers::free_stashed_input_buffer(ctxt);
            // Drop any incremental-push state (SP-14.3.1-3).
            helpers::free_push_state(ctxt);
            // The ATTLIST tables (2.9.14 xmlCtxtReset frees both).
            helpers::free_attlist_tables(ctxt);

            // Node stack (array only; nodes are owned by the doc).
            if !c.nodeTab.is_null() {
                xmlFreeImpl(c.nodeTab as *mut c_void);
            }
            c.nodeTab = ptr::null_mut();
            c.nodeMax = 0;
            c.nodeNr = 0;
            c.node = ptr::null_mut();

            // Name stack: reclaim every live entry (heap NUL-terminated name
            // owned by the context nameTab) before the array (Phase 16 ASan fuzz
            // fix — mirrors free_parser_ctxt).
            if !c.nameTab.is_null() {
                for i in 0..c.nameNr {
                    let entry = *c.nameTab.add(i as usize);
                    if !entry.is_null() {
                        xmlFreeImpl(entry as *mut c_void);
                    }
                }
                xmlFreeImpl(c.nameTab as *mut c_void);
            }
            c.nameTab = ptr::null_mut();
            c.nameMax = 0;
            c.nameNr = 0;
            c.name = ptr::null();

            // Space stack: upstream xmlCtxtReset keeps the allocation, rewrites
            // slot 0 with -1 and aliases `space` to it (`spaceNr` drops to 0 so the
            // next element start pushes the -1 sentinel again).
            c.spaceNr = 0;
            if c.spaceTab.is_null() {
                c.space = ptr::null_mut();
            } else {
                *c.spaceTab = -1;
                c.space = c.spaceTab;
            }

            // Namespaces.
            c.nsNr = 0;

            // Strings owned by the context.
            if !c.version.is_null() {
                xmlFreeImpl(c.version as *mut c_void);
                c.version = ptr::null_mut();
            }
            if !c.encoding.is_null() {
                xmlFreeImpl(c.encoding as *mut c_void);
                c.encoding = ptr::null_mut();
            }
            if !c.intSubName.is_null() {
                xmlFreeImpl(c.intSubName as *mut c_void);
                c.intSubName = ptr::null();
            }
            if !c.extSubURI.is_null() {
                xmlFreeImpl(c.extSubURI as *mut c_void);
                c.extSubURI = ptr::null_mut();
            }
            if !c.extSubSystem.is_null() {
                xmlFreeImpl(c.extSubSystem as *mut c_void);
                c.extSubSystem = ptr::null_mut();
            }
            if !c.directory.is_null() {
                xmlFreeImpl(c.directory as *mut c_void);
                c.directory = ptr::null_mut();
            }

            // Document: the context owns it until reset/free.
            if !c.myDoc.is_null() {
                tree::free_doc(c.myDoc);
            }
            c.myDoc = ptr::null_mut();

            // Parser state.
            c.standalone = -1;
            c.hasExternalSubset = 0;
            c.hasPErefs = 0;
            c.instate = xmlParserInputState::XML_PARSER_START as c_int;
            c.wellFormed = 1;
            c.nsWellFormed = 1;
            c.disableSAX = 0;
            c.valid = 1;
            c.record_info = 0;
            c.checkIndex = 0;
            c.inSubset = 0;
            c.errNo = XML_ERR_OK;
            c.depth = 0;
            c.nbentities = 0;
            c.sizeentities = 0;
            c.nbErrors = 0;
            c.nbWarnings = 0;

            xmlInitNodeInfoSeq(&mut c.node_seq);

            if c.lastError.code != XML_ERR_OK {
                errors::reset_error(&mut c.lastError);
            }
        }
    })
}


/// Apply a full set of parser options, clearing options not present.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlCtxtSetOptions(xmlParserCtxtPtr ctxt, int options);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlCtxtSetOptions(ctxt: *mut _xmlParserCtxt, options: c_int) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return -1;
        }
        const ALL_MASK: c_int = XML_PARSE_RECOVER
            | XML_PARSE_NOENT
            | XML_PARSE_DTDLOAD
            | XML_PARSE_DTDATTR
            | XML_PARSE_DTDVALID
            | XML_PARSE_NOERROR
            | XML_PARSE_NOWARNING
            | XML_PARSE_PEDANTIC
            | XML_PARSE_NOBLANKS
            | XML_PARSE_SAX1
            | XML_PARSE_NONET
            | XML_PARSE_NODICT
            | XML_PARSE_NSCLEAN
            | XML_PARSE_NOCDATA
            | XML_PARSE_COMPACT
            | XML_PARSE_OLD10
            | XML_PARSE_HUGE
            | XML_PARSE_OLDSAX
            | XML_PARSE_IGNORE_ENC
            | XML_PARSE_BIG_LINES;

        unsafe {
            apply_options(ctxt, options & ALL_MASK);
        }
        options & !ALL_MASK
    })
}



/// Get the last error raised on the context, or NULL.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// const xmlError *xmlCtxtGetLastError(void *ctx);
/// ```
///
/// # SAFETY
///
/// - `ctx` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlCtxtGetLastError(ctx: *mut c_void) -> *const _xmlError {
    crate::libxml2::c_heap(|| {
        if ctx.is_null() {
            return ptr::null();
        }
        let ctxt = ctx as *mut _xmlParserCtxt;
        unsafe {
            if (*ctxt).lastError.code == XML_ERR_OK {
                return ptr::null();
            }
            &(*ctxt).lastError
        }
    })
}


/// Handle an out-of-memory error on a parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlCtxtErrMemory(xmlParserCtxtPtr ctxt);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe fn xmlCtxtErrMemory(ctxt: *mut _xmlParserCtxt) {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return;
        }
        unsafe {
            let c = &mut *ctxt;
            c.errNo = XML_ERR_NO_MEMORY;
            c.instate = xmlParserInputState::XML_PARSER_EOF as c_int;
            c.wellFormed = 0;
            c.disableSAX = 2;

            c.lastError.domain = XML_FROM_PARSER;
            c.lastError.code = XML_ERR_NO_MEMORY;
            c.lastError.level = xmlErrorLevel::XML_ERR_FATAL as c_int;
            // Owned copy (upstream xmlRaiseMemoryError): the per-context last
            // error strings are freed on reset/free, so static literals would be
            // a double-free/UB hazard.
            c.lastError.message =
                crate::libxml2::abi::allocator::xmlMemStrdupImpl(c"out of memory\n".as_ptr())
                    as *mut c_char;

            if let Some(handler) = c.errorHandler {
                handler(c.errorCtxt, &c.lastError);
            } else if !c.sax.is_null() {
                if let Some(serror) = (*c.sax).serror {
                    serror(c.userData, &c.lastError);
                }
            }
        }
    })
}

/// Stop the parser: no further processing will happen.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlStopParser(xmlParserCtxtPtr ctxt);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlStopParser(ctxt: *mut _xmlParserCtxt) {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return;
        }
        unsafe {
            (*ctxt).disableSAX = 2;
            if (*ctxt).errNo == XML_ERR_OK {
                (*ctxt).errNo = XML_ERR_USER_STOP;
                (*ctxt).lastError.code = XML_ERR_USER_STOP;
                (*ctxt).wellFormed = 0;
            }
        }
    })
}





// ═══════════════════════════════════════════════════════════════════════════════
// Context creation from sources
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a parser context for an in-memory document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserCtxtPtr xmlCreateMemoryParserCtxt(const char *buffer, int size);
/// ```
///
/// # SAFETY
///
///
/// - `buffer` must point to valid NUL-terminated
///   strings (or NULL where the C contract allows) for the lifetime
///   of the call.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlCreateMemoryParserCtxt(
    buffer: *const c_char,
    size: c_int,
) -> *mut _xmlParserCtxt {
    crate::libxml2::c_heap(|| {
        if buffer.is_null() || size < 0 {
            return ptr::null_mut();
        }
        unsafe {
            let ctxt = xmlNewParserCtxt();
            if ctxt.is_null() {
                return ptr::null_mut();
            }
            let input = helpers::input_from_memory(buffer, size);
            helpers::setup_parser_input(ctxt, input);
            ctxt
        }
    })
}

/// Create a parser context for push parsing.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserCtxtPtr xmlCreatePushParserCtxt(xmlSAXHandler *sax, void *user_data,
///                                          const char *chunk, int size,
///                                          const char *filename);
/// ```
///
/// # SAFETY
///
/// - `sax`, `user_data` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// - `chunk`, `filename` must point to valid NUL-terminated
///   strings (or NULL where the C contract allows) for the lifetime
///   of the call.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlCreatePushParserCtxt(
    sax: *mut _xmlSAXHandler,
    user_data: *mut c_void,
    chunk: *const c_char,
    size: c_int,
    filename: *const c_char,
) -> *mut _xmlParserCtxt {
    crate::libxml2::c_heap(|| {
        unsafe {
            let ctxt = xmlNewSAXParserCtxt(sax, user_data);
            if ctxt.is_null() {
                return ptr::null_mut();
            }
            // UPSTREAM-PARITY (parser.c xmlCreatePushParserCtxt): the push
            // context forces dictNames on (and clears XML_PARSE_NODICT), so
            // element/attribute names are interned in the document dictionary
            // and pointer-identical to xmlDictLookup results — lxml's
            // _MultiTagMatcher (iterparse tag=...) compares name pointers.
            (*ctxt).options &= !crate::libxml2::abi::types::XML_PARSE_NODICT;
            (*ctxt).dictNames = 1;
            let slice = if size > 0 && !chunk.is_null() {
                core::slice::from_raw_parts(chunk as *const u8, size as usize)
            } else {
                &[]
            };
            let uri = if filename.is_null() {
                None
            } else {
                CStr::from_ptr(filename).to_str().ok()
            };
            let input = InputBuffer::for_push_undecided(slice, uri);
            helpers::setup_parser_input(ctxt, input);
            // This is a push context: the persistent driver's eligibility gate
            // (helpers.rs). Recorded after `xmlCtxtReset`, which clears the map.
            helpers::mark_push_context(ctxt);
            ctxt
        }
    })
}


/// Create a parser context for a file or URL.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserCtxtPtr xmlCreateURLParserCtxt(const char *filename, int options);
/// ```
///
/// # SAFETY
///
///
/// - `filename` must point to valid NUL-terminated
///   strings (or NULL where the C contract allows) for the lifetime
///   of the call.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlCreateURLParserCtxt(
    filename: *const c_char,
    options: c_int,
) -> *mut _xmlParserCtxt {
    crate::libxml2::c_heap(|| {
        if filename.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            let ctxt = xmlNewParserCtxt();
            if ctxt.is_null() {
                return ptr::null_mut();
            }
            apply_options(ctxt, options);
            let input = match open_filename_routed(filename, ctxt) {
                RoutedFileOpen::Loaded(i) => i,
                RoutedFileOpen::Failed => {
                    // UPSTREAM-PARITY (parserInternals.c xmlNewInputFromFile via
                    // the registered loader): NULL loader result is XML_IO_ENOENT
                    // — raise xmlCtxtErrIO, no built-in fallback.
                    emit_io_warning(ctxt, io_load_failure_message(filename));
                    helpers::free_parser_ctxt(ctxt);
                    return ptr::null_mut();
                }
                RoutedFileOpen::EntityLoaderFailed => {
                    // UPSTREAM-PARITY (parser.c xmlCreateURLParserCtxt ->
                    // xmlLoadResource): a custom entity loader returning NULL
                    // fails the open SILENTLY.
                    helpers::free_parser_ctxt(ctxt);
                    return ptr::null_mut();
                }
                RoutedFileOpen::Builtin => match helpers::input_from_file(filename) {
                    Ok(i) => i,
                    Err(_) => {
                        helpers::free_parser_ctxt(ctxt);
                        return ptr::null_mut();
                    }
                },
            };
            helpers::setup_parser_input(ctxt, input);
            ctxt
        }
    })
}


// ═══════════════════════════════════════════════════════════════════════════════
// CtxtRead family
// ═══════════════════════════════════════════════════════════════════════════════


/// Parse an XML file with a given context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlCtxtReadFile(xmlParserCtxtPtr ctxt, const char *filename,
///                           const char *encoding, int options);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// - `filename`, `_encoding` must point to valid NUL-terminated
///   strings (or NULL where the C contract allows) for the lifetime
///   of the call.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlCtxtReadFile(
    ctxt: *mut _xmlParserCtxt,
    filename: *const c_char,
    _encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || filename.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            // UPSTREAM-PARITY (parser.c xmlCtxtReadFile -> xmlCtxtNewInputFromUrl
            // -> xmlLoadResource): a registered external entity loader governs the
            // open; below it the xmlParserInputBufferCreateFilenameDefault (php
            // streams loader) is consulted; a NULL loader result raises
            // xmlCtxtErrIO(XML_IO_ENOENT, filename) — "I/O warning : failed to
            // load \"%s\": %s\n" — and parsing fails.
            match open_filename_routed(filename, ctxt) {
                RoutedFileOpen::Loaded(input) => ctxt_read_doc(ctxt, input, filename, options),
                RoutedFileOpen::Failed => {
                    emit_io_warning(ctxt, io_load_failure_message(filename));
                    ptr::null_mut()
                }
                RoutedFileOpen::EntityLoaderFailed => {
                    // UPSTREAM-PARITY (parser.c xmlCtxtReadFile): a custom entity
                    // loader returning NULL fails the read SILENTLY.
                    ptr::null_mut()
                }
                RoutedFileOpen::Builtin => match helpers::input_from_file(filename) {
                    Ok(input) => ctxt_read_doc(ctxt, input, filename, options),
                    Err(_) => ptr::null_mut(),
                },
            }
        }
    })
}

/// Parse an XML in-memory block with a given context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlDocPtr xmlCtxtReadMemory(xmlParserCtxtPtr ctxt, const char *buffer,
///                             int size, const char *URL, const char *encoding,
///                             int options);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// - `buffer`, `URL`, `_encoding` must point to valid NUL-terminated
///   strings (or NULL where the C contract allows) for the lifetime
///   of the call.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlCtxtReadMemory(
    ctxt: *mut _xmlParserCtxt,
    buffer: *const c_char,
    size: c_int,
    URL: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || buffer.is_null() || size < 0 {
            return ptr::null_mut();
        }
        unsafe {
            let mut input = helpers::input_from_memory(buffer, size);
            // UPSTREAM-PARITY (xmlCtxtNewInputFromMemory): an explicit `encoding`
            // argument switches the input to that encoding BEFORE the parse, so
            // the parser never sees raw UCS-2/UCS-4/Latin-1 bytes (lxml feeds
            // PEP-393 python strings this way). Best-effort: when the name is
            // unknown or the buffer was already converted the raw bytes stay and
            // BOM/declaration detection decides as usual.
            if !encoding.is_null() {
                let name = core::ffi::CStr::from_ptr(encoding).to_bytes();
                input.apply_explicit_input_encoding(name);
            }
            ctxt_read_doc(ctxt, input, URL, options)
        }
    })
}




// ═══════════════════════════════════════════════════════════════════════════════
// Parser input buffers / streams
// ═══════════════════════════════════════════════════════════════════════════════








/// Create a new (empty) parser input stream.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserInputPtr xmlNewInputStream(xmlParserCtxtPtr ctxt);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe fn xmlNewInputStream(ctxt: *mut _xmlParserCtxt) -> *mut _xmlParserInput {
    crate::libxml2::c_heap(|| unsafe {
        let input = xmlMallocZero(core::mem::size_of::<_xmlParserInput>()) as *mut _xmlParserInput;
        if input.is_null() {
            if !ctxt.is_null() {
                xmlCtxtErrMemory(ctxt);
            }
            return ptr::null_mut();
        }
        (*input).line = 1;
        (*input).col = 1;
        input
    })
}

/// Wrap an input buffer in a parser input stream.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserInputPtr xmlNewIOInputStream(xmlParserCtxtPtr ctxt,
///                                       xmlParserInputBufferPtr input,
///                                       xmlCharEncoding enc);
/// ```
///
/// # SAFETY
///
/// - `ctxt`, `input` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlNewIOInputStream(
    ctxt: *mut _xmlParserCtxt,
    input: *mut _xmlParserInputBuffer,
    enc: c_int,
) -> *mut _xmlParserInput {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || input.is_null() {
            return ptr::null_mut();
        }
        unsafe {
            let pi = xmlNewInputStream(ctxt);
            if pi.is_null() {
                return ptr::null_mut();
            }
            (*pi).buf = input;
            if enc != xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int
                && enc != xmlCharEncoding::XML_CHAR_ENCODING_ERROR as c_int
            {
                let handler = encoding_handler_for(enc);
                if !handler.is_null() {
                    io::input_buffer_set_encoder(input, handler);
                }
            }
            pi
        }
    })
}





// ═══════════════════════════════════════════════════════════════════════════════
// Encoding switching
// ═══════════════════════════════════════════════════════════════════════════════




/// Switch the encoding of the current input using an encoding handler.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSwitchToEncoding(xmlParserCtxtPtr ctxt,
///                         xmlCharEncodingHandlerPtr handler);
/// ```
///
/// # SAFETY
///
/// - `ctxt`, `handler` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub unsafe extern "C" fn xmlSwitchToEncoding(
    ctxt: *mut _xmlParserCtxt,
    handler: *mut _xmlCharEncodingHandler,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return -1;
        }
        unsafe {
            let input = (*ctxt).input;
            if input.is_null() {
                return -1;
            }
            // Memory-parser inputs (xmlCreateMemoryParserCtxt) carry buf == NULL;
            // their bytes live in the Rust-side InputBuffer (helpers.rs side
            // table), which already transcoded any BOM/declared encoding. A
            // caller-driven switch (PHP dom overrideEncoding) must therefore
            // transcode the whole buffered stream there (upstream applies the
            // input-buffer encoder before any read).
            if (*input).buf.is_null() && !(*handler).name.is_null() {
                return helpers::apply_memory_encoding_override(ctxt, (*handler).name);
            }
            io::input_buffer_set_encoder((*input).buf, handler);
        }
        0
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// Node info sequence (deprecated, parser.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Initialise a node info sequence.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlInitNodeInfoSeq(xmlParserNodeInfoSeqPtr seq);
/// ```
///
/// # SAFETY
///
/// - `seq` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe fn xmlInitNodeInfoSeq(seq: *mut _xmlParserNodeInfoSeq) {
    crate::libxml2::c_heap(|| {
        if seq.is_null() {
            return;
        }
        unsafe {
            (*seq).length = 0;
            (*seq).maximum = 0;
            (*seq).buffer = ptr::null_mut();
        }
    })
}






// ═══════════════════════════════════════════════════════════════════════════════
// I/O callback registration (xmlIO.h)
// ═══════════════════════════════════════════════════════════════════════════════





/// The input buffer of the newest registered input callbacks that match
/// and open `uri` (xmlIO.c `__xmlParserInputBufferCreateFilename`), with
/// the handler of `enc`; `None` when no registered pair opens it.
///
/// # Safety
///
/// - `uri` must be a valid NUL-terminated C string live for the call.
pub(crate) unsafe fn input_buffer_from_callbacks(
    uri: *const c_char,
    enc: c_int,
) -> Option<*mut _xmlParserInputBuffer> {
    let entries: Vec<_> = INPUT_CALLBACKS
        .lock()
        .iter()
        .rev()
        .map(|e| (e.matchcb, e.opencb, e.readcb, e.closecb))
        .collect();
    for (matchcb, opencb, readcb, closecb) in entries {
        let (Some(matchcb), Some(opencb)) = (matchcb, opencb) else {
            continue;
        };
        // SAFETY: callbacks registered through xmlRegisterInputCallbacks
        // uphold the xmlInput*Callback contracts.
        if unsafe { matchcb(uri) } == 0 {
            continue;
        }
        let ctx = unsafe { opencb(uri) };
        if ctx.is_null() {
            continue;
        }
        let buf = helpers::alloc_parser_input_buffer();
        if buf.is_null() {
            if let Some(close) = closecb {
                unsafe { close(ctx) };
            }
            return Some(ptr::null_mut());
        }
        unsafe {
            (*buf).context = ctx;
            (*buf).readcallback = readcb;
            (*buf).closecallback = closecb;
            if enc != xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int {
                (*buf).encoder = crate::libxml2::xml::encoding::xmlGetCharEncodingHandler(enc);
            }
        }
        return Some(buf);
    }
    None
}

/// Read a URI through the registered input callbacks (upstream
/// `xmlParserInputBufferCreateFilename`): the first registered pair whose
/// match callback accepts the URI is opened, read to EOF, and closed.
/// Returns `None` when no registered pair matches — callers fall back to
/// the regular file path. NULL callbacks inside a matching pair are treated
/// like upstream (an entry whose match callback is NULL is skipped).
///
/// Used by the XInclude loader so custom I/O schemes registered through
/// `xmlRegisterInputCallbacks` are honored (upstream xmlXIncludeLoadDoc →
/// xmlNewInputFromFile; Phase-12 EXTERNAL-CONSUMERS court: io1.c registers
/// an sql: scheme and XInclude hrefs route through it).
///
/// # SAFETY
///
/// - `uri` must be a valid NUL-terminated C string live for the call.
pub(crate) unsafe fn read_uri_via_input_callbacks(uri: *const c_char) -> Option<Vec<u8>> {
    let table = INPUT_CALLBACKS.lock();
    for e in table.iter() {
        let Some(matchcb) = e.matchcb else {
            continue;
        };
        // SAFETY: callbacks were registered by the caller and must uphold
        // the xmlInput*Callback contracts.
        if unsafe { matchcb(uri) } == 0 {
            continue;
        }
        let (Some(opencb), Some(readcb)) = (e.opencb, e.readcb) else {
            return None;
        };
        // SAFETY: the open callback returns a context for read/close.
        let ctx = unsafe { opencb(uri) };
        if ctx.is_null() {
            return None;
        }
        let mut data = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            // SAFETY: readcb fills `buf` per the xmlInputReadCallback contract.
            let n = unsafe { readcb(ctx, buf.as_mut_ptr() as *mut c_char, buf.len() as c_int) };
            if n < 0 {
                if let Some(closecb) = e.closecb {
                    unsafe { closecb(ctx) };
                }
                return None;
            }
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n as usize]);
        }
        if let Some(closecb) = e.closecb {
            unsafe { closecb(ctx) };
        }
        return Some(data);
    }
    None
}






// ═══════════════════════════════════════════════════════════════════════════════
// External entity loaders (parser.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Default external entity loader: resolve `url` against the filesystem,
/// honouring XML_PARSE_NONET.
///
/// # Safety
///
/// `url`/`publicId` must be valid C strings or NULL; `ctxt` may be NULL.
unsafe extern "C" fn default_external_entity_loader(
    url: *const c_char,
    public_id: *const c_char,
    ctxt: *mut _xmlParserCtxt,
) -> *mut _xmlParserInput {
    if url.is_null() {
        // UPSTREAM-PARITY (xmlIO.c xmlDefaultExternalEntityLoader, 2.9.14):
        // with no URL (and no catalog) the load fails, named by the public
        // ID.
        let id = if public_id.is_null() {
            "NULL".to_string()
        } else {
            // SAFETY: public_id is a valid NUL-terminated C string.
            unsafe { std::ffi::CStr::from_ptr(public_id) }
                .to_string_lossy()
                .into_owned()
        };
        // SAFETY: ctxt is NULL or a live parser context.
        unsafe { emit_io_warning(ctxt, format!("failed to load external entity \"{id}\"\n")) };
        return ptr::null_mut();
    }
    unsafe {
        // Refuse network access when NONET is set.
        if !ctxt.is_null() && (*ctxt).options & XML_PARSE_NONET != 0 {
            let len = libc::strlen(url);
            if len >= 7 && libc::strncasecmp(url, c"http://".as_ptr() as *const c_char, 7) == 0 {
                return ptr::null_mut();
            }
        }
        // UPSTREAM-PARITY (parserInternals.c xmlDefaultExternalEntityLoader
        // -> xmlNewInputFromFile -> xmlNewInputFromUrl): the registered
        // xmlParserInputBufferCreateFilenameDefault (php streams loader) is
        // consulted BEFORE the input-callback table and the built-in open. A
        // NULL loader result is XML_IO_ENOENT — xmlCtxtErrIO is raised and
        // there is no fallback.
        if globals::get_parser_input_buffer_create_filename_value_cross_dso().is_some() {
            // SAFETY: url is a valid NUL-terminated C string for the call.
            return match call_loader_materialize_enc(url) {
                Err(()) => {
                    emit_io_warning(ctxt, io_load_failure_message(url));
                    ptr::null_mut()
                }
                Ok((data, encoding)) => {
                    // Build a MEMORY-backed C input: the entity machinery
                    // consumes the loader result through base/end (upstream
                    // buffers the external entity content the same way). A
                    // zero-length result (php://memory, 0-byte file) is a
                    // VALID empty input — the parse reports "Document is
                    // empty" (php DOM createFromFile).
                    let mem = if data.is_empty() {
                        crate::libxml2::xml::io::input_buffer_create_empty()
                    } else {
                        io::input_buffer_create_mem(
                            data.as_ptr() as *const c_char,
                            data.len() as c_int,
                            xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int,
                        )
                    };
                    if mem.is_null() {
                        return ptr::null_mut();
                    }
                    // SAFETY: mem is a fresh buffer.
                    keep_loader_encoder(mem, encoding);
                    parser_input_from_buf(mem)
                }
            };
        }
        // Try the registered input callbacks first.
        let table = INPUT_CALLBACKS.lock();
        for entry in table.iter() {
            if let (Some(match_cb), Some(open_cb)) = (entry.matchcb, entry.opencb) {
                if match_cb(url) != 0 {
                    let ctx = open_cb(url);
                    if !ctx.is_null() {
                        let buf = helpers::alloc_parser_input_buffer();
                        if buf.is_null() {
                            if let Some(close_cb) = entry.closecb {
                                close_cb(ctx);
                            }
                            return ptr::null_mut();
                        }
                        (*buf).context = ctx;
                        (*buf).readcallback = entry.readcb;
                        (*buf).closecallback = entry.closecb;
                        return parser_input_from_buf(buf);
                    }
                }
            }
        }

        // Fall back to a plain file open.
        let buf =
            io::input_buffer_create_file(url, xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int);
        if buf.is_null() {
            // UPSTREAM-PARITY (parserInternals.c xmlNewInputFromFile): a
            // failed load raises xmlCtxtErrIO(ctxt, XML_IO_ENOENT, url) —
            // "I/O warning : failed to load \"%s\": %s\n" with the
            // strerror text (HOSTILE-FAILURE F7). Use the single message
            // builder so this site and the loaders agree byte-for-byte.
            emit_io_warning(ctxt, io_load_failure_message(url));
            return ptr::null_mut();
        }
        parser_input_from_buf(buf)
    }
}

/// UPSTREAM-PARITY (parserInternals.c __xmlLoaderErr, libxml2 2.9.14): raise
/// a failed load (XML_FROM_IO, XML_IO_LOAD_ERROR) through the parser's
/// channel, at warning level ("I/O warning : <message>"), or at error level
/// when the context validates.
/// The file, line and column __xmlRaiseError takes from a parser context.
///
/// # Safety
///
/// `ctxt` is NULL or a live parser context whose input stack is valid.
unsafe fn input_position(ctxt: *mut _xmlParserCtxt) -> (*const c_char, c_int, c_int) {
    if ctxt.is_null() {
        return (ptr::null(), 0, 0);
    }
    // SAFETY: the caller guarantees a live context and input stack.
    unsafe {
        let c = &*ctxt;
        let mut input = c.input;
        if !input.is_null() && (*input).filename.is_null() && c.inputNr > 1 && !c.inputTab.is_null()
        {
            input = *c.inputTab.add((c.inputNr - 2) as usize);
        }
        if input.is_null() {
            return (ptr::null(), 0, 0);
        }
        ((*input).filename, (*input).line, (*input).col)
    }
}

pub(crate) unsafe fn emit_io_warning(ctxt: *mut _xmlParserCtxt, message: String) {
    const XML_IO_LOAD_ERROR: c_int = 1549;
    let msg_c = std::ffi::CString::new(message).unwrap_or_default();
    let level = if !ctxt.is_null() && unsafe { (*ctxt).validate } != 0 {
        crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int
    } else {
        crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_WARNING as c_int
    };
    let delivery = if ctxt.is_null() {
        crate::libxml2::xml::errors::GenericDelivery::Stream
    } else {
        unsafe { crate::libxml2::xml::errors::parser_delivery(ctxt) }
    };
    // UPSTREAM-PARITY (error.c __xmlRaiseError, 2.9.14): the error takes the
    // file, line and column of the parser's input, or of the one below an
    // unnamed entity input.
    let (file, line, col) = unsafe { input_position(ctxt) };
    unsafe {
        crate::libxml2::xml::errors::raise_error_streamed(
            ctxt as *mut c_void,
            crate::libxml2::abi::types::XML_FROM_IO,
            XML_IO_LOAD_ERROR,
            level,
            file,
            line,
            col,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            0,
            msg_c.as_ptr(),
            None,
            None,
            delivery,
            None,
        );
    }
}

/// Result of routing a filename open through the registered loaders
/// (upstream 2.14+ `xmlLoadResource` layering).
pub(crate) enum RoutedFileOpen {
    /// No custom loader is registered — the caller falls back to the built-in
    /// file open (`helpers::input_from_file`).
    Builtin,
    /// A registered loader returned NULL: upstream reports `XML_IO_ENOENT`
    /// with NO built-in fallback (php streams loader: missing file, percent-
    /// encoded-NUL guard, disabled entity loader).
    Failed,
    /// A registered EXTERNAL ENTITY loader (`xmlSetExternalEntityLoader`)
    /// returned NULL for a file/URL open. Upstream `xmlCtxtNewInputFromUrl`
    /// propagates that NULL silently (no `xmlCtxtErrIO` — the custom loader
    /// owns its own error reporting), so callers fail without a warning.
    EntityLoaderFailed,
    /// The loader produced an input buffer whose bytes were materialized
    /// (filename = the original URI).
    Loaded(InputBuffer),
}

/// UPSTREAM-PARITY (parserInternals.c `xmlNewInputFromUrl`): when a custom
/// `xmlParserInputBufferCreateFilenameDefault` is registered (PHP installs
/// its streams loader at request init), filename opens consult it FIRST —
/// php streams unescape `file://` URIs, enforce the percent-encoded-NUL
/// guard, honor stream contexts and emit their own failure warnings. A NULL
/// loader result is `XML_IO_ENOENT`; upstream does NOT fall back to the
/// built-in open in that case. Without a registered loader the caller keeps
/// the built-in path.
///
/// Invoke the registered loader and materialize the produced buffer's bytes
/// through its read callback, releasing the C buffer/stream exactly once
/// (the close callback runs when the buffer is freed). Returns `Err(())` on
/// a NULL loader result or a read-callback error.
///
/// # Safety
///
/// - `uri` must be a valid NUL-terminated C string live for the call; the
///   registered loader callback (if any) must uphold the
///   `xmlParserInputBufferCreateFilenameFunc` contract.
pub(crate) unsafe fn call_loader_materialize(uri: *const c_char) -> Result<Vec<u8>, ()> {
    unsafe { call_loader_materialize_enc(uri) }.map(|(data, _)| data)
}

/// Give a buffer built from a loader's bytes the encoder the loader's own
/// buffer carried (an HTTP charset), as the loader's buffer would have
/// decoded them.
///
/// # Safety
///
/// `buf` must be NULL or a live `_xmlParserInputBuffer`.
unsafe fn keep_loader_encoder(buf: *mut _xmlParserInputBuffer, encoding: Option<Vec<u8>>) {
    if let Some(mut name) = encoding {
        // SAFETY: buf is live; the handler is registry-owned.
        unsafe {
            if !buf.is_null() && (*buf).encoder.is_null() {
                name.push(0);
                (*buf).encoder = encoding::find_encoding_handler(name.as_ptr()) as *mut c_void;
            }
        }
    }
}

/// The name of the encoder an input buffer carries (set from the `enc` its
/// creator passed, xmlAllocParserInputBuffer), if any.
///
/// # Safety
///
/// `buf` must be NULL or a live `_xmlParserInputBuffer`.
pub(crate) unsafe fn input_buffer_encoder_name(
    buf: *const _xmlParserInputBuffer,
) -> Option<Vec<u8>> {
    if buf.is_null() {
        return None;
    }
    // SAFETY: a non-NULL encoder is a live handler with a C-string name.
    unsafe {
        let enc = (*buf).encoder as *const _xmlCharEncodingHandler;
        if enc.is_null() || (*enc).name.is_null() {
            None
        } else {
            Some(CStr::from_ptr((*enc).name).to_bytes().to_vec())
        }
    }
}

/// [`call_loader_materialize`] that also returns the name of the encoder the
/// loader's buffer carries: PHP's loader (ext/libxml
/// php_libxml_input_buffer_create_filename) passes an HTTP response's
/// charset to xmlAllocParserInputBuffer, whose encoder then decodes the
/// bytes before the parser sees them (libxml2 2.9.14).
///
/// # Safety
///
/// As [`call_loader_materialize`].
pub(crate) unsafe fn call_loader_materialize_enc(
    uri: *const c_char,
) -> Result<(Vec<u8>, Option<Vec<u8>>), ()> {
    crate::libxml2::c_heap(|| {
        // SAFETY: reads the per-thread loader slot — through the R-000177
        // cross-DSO bridge so the whole-archive facade copies observe the
        // loader a consumer registered via the core DSO's exported setter
        // (upstream: single core DSO, registration visible everywhere).
        let Some(func) = globals::get_parser_input_buffer_create_filename_value_cross_dso() else {
            return Err(());
        };
        // SAFETY: `func` is the consumer-registered C loader and must uphold the
        // xmlParserInputBufferCreateFilenameFunc contract (uri + enc in, buffer
        // out, or NULL on failure).
        let buf = unsafe { func(uri, xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int) };
        if buf.is_null() {
            return Err(());
        }
        let (read, ctx) = unsafe {
            let b = &*buf;
            (b.readcallback, b.context)
        };
        // SAFETY: buf is the loader's live buffer.
        let encoding = unsafe { input_buffer_encoder_name(buf) };
        let mut data: Vec<u8> = Vec::new();
        let mut result = Err(());
        if let Some(read) = read {
            let mut tmp = [0u8; 4096];
            loop {
                // SAFETY: the loader's buffer carries the consumer's read
                // callback + context (xmlParserInputBufferCreateIO contract).
                let n = unsafe { read(ctx, tmp.as_mut_ptr() as *mut c_char, tmp.len() as c_int) };
                if n < 0 {
                    break;
                }
                if n == 0 {
                    result = Ok(());
                    break;
                }
                data.extend_from_slice(&tmp[..n as usize]);
            }
        } else {
            // A memory-backed loader buffer (no read callback): copy its content.
            unsafe {
                let b = &*buf;
                if !b.buffer.is_null() {
                    let xbuf = &*(b.buffer as *mut _xmlBuffer);
                    if !xbuf.content.is_null() && xbuf.use_ > 0 {
                        data.extend_from_slice(std::slice::from_raw_parts(
                            xbuf.content as *const u8,
                            xbuf.use_ as usize,
                        ));
                    }
                }
            }
            result = Ok(());
        }
        // Release the loader's C buffer: the close callback (php streams IO
        // close) runs exactly once now that the bytes are owned here.
        io::input_buffer_free(buf);
        result.map(|()| (data, encoding))
    })
}

/// Route a filename open through the registered loaders, materializing the
/// result into an owned [`InputBuffer`] (filename = the original URI).
///
/// UPSTREAM LAYERING (2.14+ `xmlLoadResource`, R-000177): a REGISTERED
/// external entity loader (`xmlSetExternalEntityLoader`) is consulted first
/// for file/URL opens — main documents go through the same resource loader
/// as entities (`xmlCtxtNewInputFromUrl` -> `xmlLoadResource` ->
/// `xmlCurrentExternalEntityLoader`). A NULL custom-loader result is
/// `EntityLoaderFailed` (silent upstream — no `xmlCtxtErrIO`, the custom
/// loader reports its own errors). With NO custom entity loader the default
/// loader's tail is the `xmlParserInputBufferCreateFilenameDefault` (php
/// streams) loader, which is what the rest of this function implements
/// (upstream `xmlNewInputFromUrl`).
///
/// The registration is read through the R-000177 cross-DSO bridge (facade
/// copies must see a loader registered via the core DSO's exported setter).
///
/// # Safety
///
/// - `uri` must be a valid NUL-terminated C string live for the call.
/// - `ctxt` must be NULL or a valid parser context live for the call (passed
///   to the entity loader exactly as upstream `xmlLoadResource` does).
pub(crate) unsafe fn open_filename_routed(
    uri: *const c_char,
    ctxt: *mut _xmlParserCtxt,
) -> RoutedFileOpen {
    open_filename_routed_id(uri, ptr::null(), ctxt)
}

/// [`open_filename_routed`] with the public identifier the entity loader
/// gets: libxml2 2.9.14's `xmlSAXParseDTD` resolves the external subset
/// with `resolveEntity(ExternalID, SystemID)`, so a PHP resolver sees the
/// DTD's public ID.
///
/// # Safety
///
/// As [`open_filename_routed`]; `id` is NULL or a C string.
pub(crate) unsafe fn open_filename_routed_id(
    uri: *const c_char,
    id: *const c_char,
    ctxt: *mut _xmlParserCtxt,
) -> RoutedFileOpen {
    // A custom external entity loader governs file/URL opens too.
    if external_entity_loader_active() {
        // SAFETY: uri is a valid C string; ctxt is NULL or valid.
        let input = xmlLoadExternalEntity(uri, id, ctxt);
        if input.is_null() {
            return RoutedFileOpen::EntityLoaderFailed;
        }
        // Materialize the loader's bytes into an owned InputBuffer (the
        // loader result is freed here; the parse consumes the copy). The
        // buffer's encoder (an HTTP charset) decodes them, as in 2.9.14.
        let encoding = unsafe { input_buffer_encoder_name((*input).buf) };
        let loaded = input_bytes_owned(input);
        let named = if uri.is_null() {
            None
        } else {
            // SAFETY: uri is a valid NUL-terminated C string.
            Some(
                unsafe { CStr::from_ptr(uri) }
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        let mut buffer =
            InputBuffer::from_memory(loaded.as_deref().unwrap_or(&[]), named.as_deref());
        if let Some(name) = encoding {
            buffer.apply_explicit_input_encoding(&name);
        }
        return RoutedFileOpen::Loaded(buffer);
    }
    // No registered loader: the caller keeps the built-in open. The slot is
    // read through the R-000177 cross-DSO bridge (facade copies must see a
    // loader registered via the core DSO's exported setter).
    if globals::get_parser_input_buffer_create_filename_value_cross_dso().is_none() {
        return RoutedFileOpen::Builtin;
    }
    // SAFETY: uri is a valid NUL-terminated C string for the call.
    let loaded = unsafe { call_loader_materialize_enc(uri) };
    match loaded {
        Err(()) => RoutedFileOpen::Failed,
        Ok((bytes, encoding)) => {
            let named = if uri.is_null() {
                None
            } else {
                // SAFETY: uri is a valid NUL-terminated C string.
                Some(
                    unsafe { CStr::from_ptr(uri) }
                        .to_string_lossy()
                        .into_owned(),
                )
            };
            let mut input = InputBuffer::from_memory(&bytes, named.as_deref());
            if let Some(name) = encoding {
                input.apply_explicit_input_encoding(&name);
            }
            RoutedFileOpen::Loaded(input)
        }
    }
}

/// True when a custom external entity loader is registered
/// (`xmlSetExternalEntityLoader`).
fn external_entity_loader_active() -> bool {
    EXTERNAL_ENTITY_LOADER.lock().is_some()
}

/// Route a filename open through the `xmlParserInputBufferCreateFilenameDefault`
/// (php streams) loader ONLY — no external-entity-loader consult.
///
/// The xmlTextReader family reads through `xmlNewInputFromFile` upstream,
/// which does NOT go through the external entity loader (verified against
/// the executed 2.15.3 oracle), so the reader must not pick up an
/// `xmlSetExternalEntityLoader` registration.
///
/// # Safety
///
/// - `uri` must be a valid NUL-terminated C string live for the call.
pub(crate) unsafe fn open_filename_routed_input_only(uri: *const c_char) -> RoutedFileOpen {
    // No registered loader: the caller keeps the built-in open. The slot is
    // read through the R-000177 cross-DSO bridge (facade copies must see a
    // loader registered via the core DSO's exported setter).
    if globals::get_parser_input_buffer_create_filename_value_cross_dso().is_none() {
        return RoutedFileOpen::Builtin;
    }
    // SAFETY: uri is a valid NUL-terminated C string for the call.
    let loaded = unsafe { call_loader_materialize_enc(uri) };
    match loaded {
        Err(()) => RoutedFileOpen::Failed,
        Ok((bytes, encoding)) => {
            let named = if uri.is_null() {
                None
            } else {
                // SAFETY: uri is a valid NUL-terminated C string.
                Some(
                    unsafe { CStr::from_ptr(uri) }
                        .to_string_lossy()
                        .into_owned(),
                )
            };
            let mut input = InputBuffer::from_memory(&bytes, named.as_deref());
            if let Some(name) = encoding {
                input.apply_explicit_input_encoding(&name);
            }
            RoutedFileOpen::Loaded(input)
        }
    }
}

/// Copy the bytes of a loader-produced `_xmlParserInput` into an owned
/// `Vec` and release the input (upstream `xmlCtxtParseDocument` consumes the
/// input; the candidate's parse paths own an [`InputBuffer`]). The input's
/// underlying buffer is freed with the input (xmlFreeInputStream).
///
/// # Safety
///
/// - `input` must be a valid `_xmlParserInput` produced by a registered
///   loader / `xmlLoadExternalEntity`, not yet freed.
pub(crate) unsafe fn input_bytes_owned(input: *mut _xmlParserInput) -> Option<Vec<u8>> {
    unsafe {
        // `parser_input_contents` also drains an input whose bytes are still
        // behind its buffer's read callback (php's loader returns a stream
        // as xmlNewIOInputStream, with base/end NULL until it is read).
        let bytes = parser_input_contents(input);
        crate::libxml2::abi::exports_xml2::xmlFreeInputStream(input);
        if bytes.is_empty() {
            None
        } else {
            Some(bytes)
        }
    }
}

/// Compose the upstream `xmlCtxtErrIO(XML_IO_ENOENT, uri)` message text:
/// `failed to load "<uri>": <errno text>\n`. When errno is stale (the
/// registered php streams loader returned NULL without touching errno, e.g.
/// the percent-NUL guard) the `XML_IO_ENOENT` table text is used.
///
/// # Safety
///
/// - `uri` must be NULL or a valid NUL-terminated C string live for the call.
pub(crate) fn io_load_failure_message(uri: *const c_char) -> String {
    // UPSTREAM-PARITY (parserInternals.c xmlNewInputFromFile, libxml2
    // 2.9.14): __xmlLoaderErr(ctxt, "failed to load external entity
    // \"%s\"\n", filename). (2.13+ says `failed to load "%s": <strerror>`.)
    let url_str = if uri.is_null() {
        String::new()
    } else {
        // SAFETY: uri is a valid NUL-terminated C string.
        unsafe { std::ffi::CStr::from_ptr(uri) }
            .to_string_lossy()
            .into_owned()
    };
    format!("failed to load external entity \"{url_str}\"\n")
}

/// Set the application-wide external entity loader.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSetExternalEntityLoader(xmlExternalEntityLoader f);
/// ```
///
/// # SAFETY
///
///
/// - `f` must be a valid callback (or None);
///   the callback is invoked with the documented context pointer and
///   must itself uphold the same pointer invariants.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
#[no_mangle]
pub extern "C" fn xmlSetExternalEntityLoader(f: Option<xmlExternalEntityLoader>) {
    crate::libxml2::c_heap(|| {
        *EXTERNAL_ENTITY_LOADER.lock() = f;
    })
}

/// Get the current external entity loader.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlExternalEntityLoader xmlGetExternalEntityLoader(void);
/// ```
///
/// # SAFETY
///
/// The function touches crate-global state only; it is safe
/// as long as the caller respects the library's global
/// initialization/cleanup ordering (xmlInitParser before use,
/// xmlCleanupParser only after all users are done).
///
/// Violating the global lifecycle ordering, or calling this after
/// teardown or from a signal handler, is undefined behavior.
#[no_mangle]
pub extern "C" fn xmlGetExternalEntityLoader() -> Option<xmlExternalEntityLoader> {
    crate::libxml2::c_heap(|| *EXTERNAL_ENTITY_LOADER.lock())
}


/// Load an external entity using the registered loader.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlParserInputPtr xmlLoadExternalEntity(const char *URL, const char *ID,
///                                         xmlParserCtxtPtr ctxt);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// - `URL`, `ID` must point to valid NUL-terminated
///   strings (or NULL where the C contract allows) for the lifetime
///   of the call.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe fn xmlLoadExternalEntity(
    URL: *const c_char,
    ID: *const c_char,
    ctxt: *mut _xmlParserCtxt,
) -> *mut _xmlParserInput {
    crate::libxml2::c_heap(|| {
        let loader = *EXTERNAL_ENTITY_LOADER.lock();
        match loader {
            Some(f) => unsafe { f(URL, ID, ctxt) },
            None => unsafe { default_external_entity_loader(URL, ID, ctxt) },
        }
    })
}

/// Load an external general entity's bytes as libxml2 2.9.14 does.
///
/// UPSTREAM-PARITY (parser.c xmlParseExternalEntityPrivate ->
/// xmlCreateEntityParserCtxtInternal, libxml2 2.9.14): the entity is loaded
/// in a context of its own, a fresh `xmlNewParserCtxt` that takes only the
/// parent's options and `input_id + 1`. The loader is handed that context,
/// with no input and no DTD names, so php's `$context` array is all NULL and
/// its "resolver function returned null" warning has no position. A failed
/// load reaches that context's default SAX warning handler, which prints
/// "I/O warning : failed to load external entity ..." through the generic
/// channel with no file, line or source excerpt. (The parent's `_private` is
/// not copied: here it holds the parent's own input buffer, which
/// `xmlFreeParserCtxt` frees, and no loader reads it.)
///
/// Returns the entity's bytes, or `None` when it cannot be loaded.
///
/// # Safety
///
/// - `url` and `id` must be NULL or valid NUL-terminated C strings.
/// - `parent` must be NULL or a live parser context.
pub(crate) unsafe fn load_external_general_entity(
    url: *const c_char,
    id: *const c_char,
    parent: *mut _xmlParserCtxt,
) -> Option<Vec<u8>> {
    unsafe {
        let ctxt = xmlNewParserCtxt();
        if ctxt.is_null() {
            return None;
        }
        if !parent.is_null() {
            (*ctxt).options = (*parent).options;
            (*ctxt).input_id = (*parent).input_id + 1;
        }
        let input = xmlLoadExternalEntity(url, id, ctxt);
        let bytes = if input.is_null() {
            None
        } else {
            // The loader's input may still hold its bytes behind a read
            // callback (a php stream).
            let bytes = parser_input_contents(input);
            crate::libxml2::abi::exports_xml2::xmlFreeInputStream(input);
            Some(bytes)
        };
        crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt);
        bytes
    }
}


// ═══════════════════════════════════════════════════════════════════════════════
// xmlFile* I/O callbacks (xmlIO.c)
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// Low-level character scanning (parserInternals.c)
// ═══════════════════════════════════════════════════════════════════════════════
















// ═══════════════════════════════════════════════════════════════════════════════
// Error reporting helpers (xmlerror.h)
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// SAX/DTD parse front-ends
// ═══════════════════════════════════════════════════════════════════════════════




/// Extract the buffered data of an input buffer as an owned byte vector.
unsafe fn input_buffer_data(buf: *mut _xmlParserInputBuffer) -> Vec<u8> {
    unsafe {
        if buf.is_null() {
            return Vec::new();
        }
        let b = &*buf;
        if let Some(read) = b.readcallback {
            let mut out = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                let n = read(
                    b.context,
                    tmp.as_mut_ptr() as *mut c_char,
                    tmp.len() as c_int,
                );
                if n <= 0 {
                    break;
                }
                out.extend_from_slice(&tmp[..n as usize]);
            }
            return out;
        }
        if !b.buffer.is_null() {
            let xbuf = &*(b.buffer as *mut _xmlBuffer);
            if !xbuf.content.is_null() && xbuf.use_ > 0 {
                return core::slice::from_raw_parts(xbuf.content, xbuf.use_ as usize).to_vec();
            }
        }
        Vec::new()
    }
}


// ═══════════════════════════════════════════════════════════════════════════════
// C14N: xmlC14NDocSave
// ═══════════════════════════════════════════════════════════════════════════════


// ═══════════════════════════════════════════════════════════════════════════════
// Parser-internal stack primitives (parserInternals.h)
//
// Debian/2.9-era distro binaries link these directly (they are exported data
// in the distro DSO, not hidden). They manipulate the parser context's
// deprecated `inputTab`/`nameTab`/`nodeTab` arrays exactly as upstream
// parserInternals.c does. `valuePush`/`valuePop` operate on the XPath parser
// context value stack (xpath.c valuePush/valuePop).
// ═══════════════════════════════════════════════════════════════════════════════







/// `valuePush` (xpath.c) — push an XPath object onto the parser value stack.
#[no_mangle]
pub unsafe extern "C" fn valuePush(
    ctxt: *mut crate::libxml2::xml::xpath::parser_context::XmlXPathParserContext,
    value: *mut _xmlXPathObject,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if crate::libxml2::xml::xpath::parser_context::value_push(ctxt, value).is_null() {
            -1
        } else {
            0
        }
    })
}

/// `valuePop` (xpath.c) — pop an XPath object off the parser value stack.
#[no_mangle]
pub unsafe extern "C" fn valuePop(
    ctxt: *mut crate::libxml2::xml::xpath::parser_context::XmlXPathParserContext,
) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| crate::libxml2::xml::xpath::parser_context::value_pop(ctxt))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A read-callback state pair mirroring PHP's streams IO loader: the
    /// registered `xmlParserInputBufferCreateFilenameDefault` serves bytes
    /// through an `xmlParserInputBufferCreateIO` buffer (php builds exactly
    /// this shape with php_libxml_streams_IO_read/close over a php_stream).
    /// The loader reaches the state through a thread-local pointer (the
    /// loader slot itself is per-thread TLS, so there is no cross-thread
    /// aliasing).
    struct ServeState {
        data: &'static [u8],
        pos: usize,
        closed: bool,
    }

    thread_local! {
        static SERVE_STATE: std::cell::Cell<*mut ServeState> =
            std::cell::Cell::new(std::ptr::null_mut());
    }

    unsafe fn serve_read(ctx: *mut c_void, buffer: *mut c_char, len: c_int) -> c_int {
        // SAFETY: ctx is the ServeState set up by the test; buffer is a
        // writable len-byte region per the xmlInputReadCallback contract.
        let st = unsafe { &mut *(ctx as *mut ServeState) };
        if st.pos >= st.data.len() {
            return 0;
        }
        let n = (len as usize).min(st.data.len() - st.pos);
        unsafe {
            core::ptr::copy_nonoverlapping(st.data.as_ptr().add(st.pos), buffer as *mut u8, n);
        }
        st.pos += n;
        n as c_int
    }

    unsafe fn serve_close(ctx: *mut c_void) -> c_int {
        // SAFETY: ctx is the ServeState set up by the test.
        let st = unsafe { &mut *(ctx as *mut ServeState) };
        st.closed = true;
        0
    }

    /// The php-shaped loader: build an IO buffer over the thread-local serve
    /// state. `uri` is deliberately ignored — php's loader opens whatever the
    /// php streams layer resolves, so a "file://" URI or a non-existent path
    /// both reach the stream; this guard proves the ENGINE consults the
    /// loader instead of the built-in path (which would fail on the bogus
    /// URI used here).
    unsafe fn serving_loader(
        _uri: *const c_char,
        _enc: c_int,
    ) -> *mut _xmlParserInputBuffer {
        SERVE_STATE.with(|cell| {
            let st = cell.get();
            if st.is_null() {
                return ptr::null_mut();
            }
            crate::libxml2::abi::exports_xml2::xmlParserInputBufferCreateIO(
                Some(serve_read as xmlInputReadCallback),
                Some(serve_close as xmlInputCloseCallback),
                st as *mut c_void,
                xmlCharEncoding::XML_CHAR_ENCODING_NONE as c_int,
            )
        })
    }

    unsafe fn record_message(ctx: *mut c_void, err: *const _xmlError) {
        if err.is_null() {
            return;
        }
        // SAFETY: ctx is the recording Vec set up by the test; the error is
        // live for the call and its message is NUL-terminated.
        let out = unsafe { &mut *(ctx as *mut Vec<u8>) };
        let msg = unsafe { (*err).message };
        if !msg.is_null() {
            // SAFETY: message is a NUL-terminated C string for the call.
            let bytes = unsafe { std::ffi::CStr::from_ptr(msg) }.to_bytes();
            out.extend_from_slice(bytes);
        }
    }

    /// SP-14.3.2 S8 / dom-L2 (bug79971_1): a registered
    /// `xmlParserInputBufferCreateFilenameDefault` (PHP's streams loader) is
    /// consulted by the main-document file open (`xmlReadFile`/
    /// `xmlCtxtReadFile` -> xmlNewInputFromFile -> xmlNewInputFromUrl): its
    /// bytes are parsed even when the URI is not a real file, and a NULL
    /// loader result reports the xmlCtxtErrIO "failed to load" warning with
    /// NO built-in fallback.
    ///
    /// # Safety
    ///
    /// - the callbacks and stack state are valid for the duration of each
    ///   call; the loader/generic-handler TLS slots are restored before the
    ///   test ends (serialized via the error-handler test lock).
    #[test]
    fn test_main_doc_open_consults_registered_input_loader() {
        use crate::libxml2::xml::globals::ERROR_HANDLER_TEST_LOCK;

        // Serialize against the handler-slot tests (the generic func slot is
        // shared global state); the loader slot is this thread's TLS but it
        // is restored so later engine state stays pristine.
        let _guard = ERROR_HANDLER_TEST_LOCK.lock();
        let old_loader = globals::get_parser_input_buffer_create_filename_value();
        let old_struct = globals::get_structured_error_func();
        let old_struct_ctx = globals::get_structured_error_ctx();

        let mut captured: Vec<u8> = Vec::new();
        let captured_ptr = &mut captured as *mut Vec<u8> as *mut c_void;
        // SAFETY: set/restore of the handler slots is serialized under
        // ERROR_HANDLER_TEST_LOCK for the test's duration.
        unsafe {
            globals::set_structured_error_func(
                captured_ptr,
                Some(record_message as xmlStructuredErrorFunc),
            );
        }

        unsafe {
            let mut serve = ServeState {
                data: b"<root><a>1</a></root>",
                pos: 0,
                closed: false,
            };
            SERVE_STATE.with(|cell| cell.set(&mut serve as *mut ServeState));
            globals::set_parser_input_buffer_create_filename_value(Some(serving_loader));

            // The URI names no real file — only the loader can satisfy it.
            let ctxt = helpers::create_parser_ctxt();
            assert!(!ctxt.is_null());
            let doc = xmlCtxtReadFile(
                ctxt,
                c"file:///definitely-not-a-file.xml".as_ptr(),
                ptr::null(),
                0,
            );
            assert!(
                !doc.is_null(),
                "registered loader must be consulted for the main document open"
            );
            let root = (*doc).children;
            assert!(
                !root.is_null() && !(*root).name.is_null(),
                "served document must produce a root element"
            );
            assert_eq!(
                crate::libxml2::xml::string::xmlstr_to_bytes((*root).name as *const u8),
                b"root",
                "document served by the loader must be parsed"
            );
            assert!(serve.closed, "loader stream must be closed exactly once");
            tree::free_doc(doc);
            helpers::free_parser_ctxt(ctxt);

            // A loader result of NULL is XML_IO_ENOENT: the built-in open is
            // NOT attempted and the xmlCtxtErrIO ENOENT report ("failed to
            // load") reaches the structured handler.
            globals::set_parser_input_buffer_create_filename_value(None);
            SERVE_STATE.with(|cell| cell.set(ptr::null_mut()));
            unsafe fn null_loader(
                _uri: *const c_char,
                _enc: c_int,
            ) -> *mut _xmlParserInputBuffer {
                ptr::null_mut()
            }
            globals::set_parser_input_buffer_create_filename_value(Some(null_loader));
            let ctxt2 = helpers::create_parser_ctxt();
            assert!(!ctxt2.is_null());
            let doc2 = xmlCtxtReadFile(
                ctxt2,
                c"file:///definitely-not-a-file.xml".as_ptr(),
                ptr::null(),
                0,
            );
            assert!(doc2.is_null(), "NULL loader result must fail the open");
            let got = String::from_utf8_lossy(&captured);
            assert!(
                got.contains("failed to load"),
                "xmlCtxtErrIO report must reach the error channel: {got:?}"
            );
            helpers::free_parser_ctxt(ctxt2);
        }

        // Restore both slots.
        unsafe {
            globals::set_parser_input_buffer_create_filename_value(old_loader);
            globals::set_structured_error_func(old_struct_ctx, old_struct);
        }
    }
}
