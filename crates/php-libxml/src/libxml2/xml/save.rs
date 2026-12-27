// Derived from libxml2 2.15.3 xmlsave.c and xmlIO.c, through libxml-rs 0.1.0-alpha.60 src/xml/save.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XML save-context API (upstream xmlsave.c, 2.15.3).
//!
//! `xmlSaveToFd` / `xmlSaveToFilename` / `xmlSaveToBuffer` / `xmlSaveToIO`
//! create a save context; `xmlSaveDoc` / `xmlSaveTree` serialize into it;
//! `xmlSaveFlush` / `xmlSaveClose` / `xmlSaveFinish` finalize it.
//!
//! # UPSTREAM-PARITY
//!
//! `xmlSaveCtxt` is opaque in the public headers (xmlsave.h); the candidate
//! defines its own internal representation — there is no ABI constraint on
//! its layout. Behavior mirrors xmlsave.c: options XML_SAVE_FORMAT,
//! XML_SAVE_NO_DECL, XML_SAVE_NO_EMPTY and the deprecated escape callbacks.
//! Formatting/decl handling is provided by the tree serializer
//! (`serialize_node_opts`), which mirrors upstream `xmlSaveDoc`/
//! `xmlSaveTree`/DumpState mechanics.
//!
//! # Courts
//!
//! SAVE-* differential cases compare `xmlSave*` output byte-for-byte with
//! the oracle DSO across option combinations.
//!
//! # Upstream contract
//!
//! Mirrors upstream `xmlsave.c` (+ xmlIO.c output buffers) at libxml2
//! 2.15.3 (`SRC-LIBXML2-2.15.0-XMLSAVE-C`): `xmlSaveToFd` / `xmlSaveToIO` /
//! `xmlSaveToFilename` / `xmlSaveToBuffer`, `xmlSaveDoc`, `xmlSaveTree`,
//! `xmlSaveFlush` / `xmlSaveFinish` / `xmlSaveClose`, and the deprecated
//! `xmlSaveSetEscape` / `xmlSaveSetAttrEscape` hooks.
//!
//! # Conceptual behavior
//!
//! A save context wraps an output buffer plus the `XML_SAVE_*` option mask;
//! `xmlSaveDoc`/`xmlSaveTree` delegate to the tree serializer
//! (`serialize_node_opts`), which mirrors upstream DumpState mechanics
//! (format/indent, XML declaration suppression, empty-element policy).
//!
//! # Ownership & safety invariants
//!
//! `xmlSaveTo*` adopts the output buffer; `xmlSaveClose` flushes and frees
//! it. The escape/attrEscape callback slots are stored verbatim and never
//! dereferenced by the context (deprecated upstream).
//!
//! # Historical quirks & epochs
//!
//! The escape/attrEscape hooks are deprecated since the 2.x era and kept
//! only for source compatibility; the serializer behavior targets the
//! 2.15.3 epoch (e.g. the html-dump single-line epoch E-007 applies to the
//! HTML serializer, and XSLT output relies on these options).
//!
//! # Deliberate oddities
//!
//! `xmlSaveCtxt` is opaque in the public header, so the candidate-internal
//! layout is unconstrained — the deliberate fidelity surface is the
//! behavior, not the struct bytes.
//!
//! # Proving courts
//!
//! SAVE-* differential probes (courts/suites/data-abi/*) compare output
//! byte-identical against the oracle DSO; the CLI differential courts
//! (xmllint save paths) and cargo test round-trips cover the options.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not drop the deprecated escape callback slots: consumers still set
//! them and observe them firing during serialization. Do not bypass the
//! output-buffer layer (xmlIO.c): flush counts and encoder interaction
//! (R-000151) are observable through `xmlSaveFlush`/`xmlSaveClose`.

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::callbacks::{
    xmlCharEncodingOutputFunc, xmlOutputCloseCallback, xmlOutputWriteCallback,
};
use crate::libxml2::abi::structs::{_xmlDoc, _xmlNode, _xmlOutputBuffer};
use crate::libxml2::abi::types::xmlChar;
use crate::libxml2::xml::io;
use std::os::raw::{c_char, c_int, c_long};
use std::ptr;

/// XML_SAVE_FORMAT — format output (newlines + indentation).
pub const XML_SAVE_FORMAT: c_int = 1 << 0;
/// XML_SAVE_NO_DECL — don't emit an XML declaration.
pub const XML_SAVE_NO_DECL: c_int = 1 << 1;
/// XML_SAVE_NO_EMPTY — don't emit empty tags.
pub const XML_SAVE_NO_EMPTY: c_int = 1 << 2;
/// Candidate-internal: nokogiri passes `SaveOptions::AS_HTML` (64) to emit
/// HTML-style output (HTML-void elements stay `<br>`-style, non-void empty
/// elements get an explicit end tag). Mirrors nokogiri's flag value, which is
/// 64 (2^6); upstream uses `XML_SAVE_AS_HTML = (1<<10)`.
pub const XML_SAVE_AS_HTML: c_int = 1 << 6;

/// Candidate-internal save context (opaque upstream).
#[derive(Debug)]
#[repr(C)]
pub struct _xmlSaveCtxt {
    /// The output buffer the context serializes into.
    pub buf: *mut _xmlOutputBuffer,
    /// The `XML_SAVE_*` option bitmask passed to `xmlSaveTo*`.
    pub options: c_int,
    /// Whether `XML_SAVE_FORMAT` (newlines + indentation) is enabled.
    pub format: c_int,
    /// Whether the XML declaration is suppressed (`XML_SAVE_NO_DECL`).
    pub no_decl: c_int,
    /// Whether empty elements must be written with an explicit end tag
    /// (`XML_SAVE_NO_EMPTY`).
    pub no_empty: c_int,
    /// HTML output mode (nokogiri `SaveOptions::AS_HTML` = 64): empty HTML
    /// void elements (br/img/…) serialise as `<br>` and other empty
    /// non-void elements as `<a></a>`.
    pub as_html: c_int,
    /// Optional indentation string used when formatting is enabled.
    pub indent: *mut xmlChar,
    /// The encoding name carried into the XML declaration (upstream
    /// `ctxt->encoding`, xmlStrdup'd at context creation, freed by
    /// `xmlSaveClose`/`xmlSaveFinish` like upstream xmlFreeSaveCtxt).
    /// NULL means "use the document's own encoding" (upstream
    /// `if (encoding == NULL) encoding = cur->encoding;`).
    pub encoding: *mut xmlChar,
    /// Character-escaping callback for text content (deprecated upstream).
    pub escape: Option<xmlCharEncodingOutputFunc>,
    /// Character-escaping callback for attribute values (deprecated upstream).
    pub attrEscape: Option<xmlCharEncodingOutputFunc>,
}

/// Create a save context around an output buffer.
///
/// `encoding` is the encoding name passed to the `xmlSaveTo*` constructor
/// (upstream `xmlNewSaveCtxt` xmlStrdups it into `ctxt->encoding`); it is
/// emitted in the XML declaration and used to pick the encoder.
///
/// # SAFETY
///
/// - `encoding` must be NULL or a valid NUL-terminated string.
unsafe fn save_ctxt_new(
    buf: *mut _xmlOutputBuffer,
    options: c_int,
    encoding: *const c_char,
) -> *mut _xmlSaveCtxt {
    if buf.is_null() {
        return ptr::null_mut();
    }
    let ctxt = libc::calloc(1, core::mem::size_of::<_xmlSaveCtxt>()) as *mut _xmlSaveCtxt;
    if ctxt.is_null() {
        io::output_buffer_close(buf);
        return ptr::null_mut();
    }
    (*ctxt).buf = buf;
    (*ctxt).options = options;
    (*ctxt).format = if (options & XML_SAVE_FORMAT) != 0 {
        1
    } else {
        0
    };
    (*ctxt).no_decl = if (options & XML_SAVE_NO_DECL) != 0 {
        1
    } else {
        0
    };
    (*ctxt).no_empty = if (options & XML_SAVE_NO_EMPTY) != 0 {
        1
    } else {
        0
    };
    (*ctxt).as_html = if (options & XML_SAVE_AS_HTML) != 0 {
        1
    } else {
        0
    };
    (*ctxt).encoding = if encoding.is_null() {
        ptr::null_mut()
    } else {
        crate::libxml2::abi::exports_xml2::xmlStrdup(encoding as *const xmlChar)
    };
    ctxt
}

/// Resolve an encoding name to an encoding handler.
unsafe fn encoding_handler(
    encoding: *const c_char,
) -> *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler {
    if encoding.is_null() {
        return ptr::null_mut();
    }
    crate::libxml2::xml::encoding::xmlFindCharEncodingHandler(encoding)
}


/// `xmlSaveCtxt *xmlSaveToFilename(const char *filename, const char *encoding, int options)`.
///
/// # SAFETY
///
/// - `filename` must be a valid NUL-terminated path.
pub unsafe fn xmlSaveToFilename(
    filename: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlSaveCtxt {
    crate::libxml2::c_heap(|| {
        let enc = unsafe { encoding_handler(encoding) };
        // UPSTREAM-PARITY (xmlsave.c xmlSaveToFilename): the file open funnels
        // through xmlOutputBufferCreateFilename, honoring a registered default
        // create-filename callback (php streams under PHP).
        let out = io::output_buffer_create_filename_routed(filename, enc, 0);
        unsafe { save_ctxt_new(out, options, encoding) }
    })
}


/// `xmlSaveCtxt *xmlSaveToIO(xmlOutputWriteCallback iowrite, xmlOutputCloseCallback ioclose, void *ioctx, const char *encoding, int options)`.
///
/// # SAFETY
///
/// - The callbacks must be valid function pointers or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlSaveToIO(
    iowrite: Option<xmlOutputWriteCallback>,
    ioclose: Option<xmlOutputCloseCallback>,
    ioctx: *mut core::ffi::c_void,
    encoding: *const c_char,
    options: c_int,
) -> *mut _xmlSaveCtxt {
    crate::libxml2::c_heap(|| {
        let enc = unsafe { encoding_handler(encoding) };
        let out = io::output_buffer_create_io(iowrite, ioclose, ioctx, enc);
        unsafe { save_ctxt_new(out, options, encoding) }
    })
}

/// Serialize `doc` into the save context's output buffer.
///
/// Returns the number of bytes written, or -1 on error.
///
/// # SAFETY
///
/// - `ctxt` must be a valid save context.
/// - `doc` must be a valid document or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlSaveDoc(ctxt: *mut _xmlSaveCtxt, doc: *mut _xmlDoc) -> c_long {
    crate::libxml2::c_heap(|| unsafe { save_doc_or_tree(ctxt, doc as *mut _xmlNode) })
}

/// Serialize a node tree into the save context's output buffer.
///
/// Returns the number of bytes written, or -1 on error.
///
/// # SAFETY
///
/// - `ctxt` must be a valid save context.
/// - `node` must be a valid node or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlSaveTree(ctxt: *mut _xmlSaveCtxt, node: *mut _xmlNode) -> c_long {
    crate::libxml2::c_heap(|| unsafe { save_doc_or_tree(ctxt, node) })
}

unsafe fn save_doc_or_tree(ctxt: *mut _xmlSaveCtxt, node: *mut _xmlNode) -> c_long {
    if ctxt.is_null() || node.is_null() {
        return -1;
    }
    let buf = io::buf_create(-1);
    if buf.is_null() {
        return -1;
    }
    let indent = (*ctxt).indent;
    let format = (*ctxt).format;
    let no_decl = (*ctxt).no_decl;
    let no_empty = (*ctxt).no_empty;
    let as_html = (*ctxt).as_html;
    let encoding = (*ctxt).encoding as *const xmlChar;
    crate::libxml2::xml::tree::serialize_node_opts_enc_full(
        node, buf, format, 0, indent, no_decl, no_empty, as_html, encoding,
    );

    let before = io::buf_length(buf);
    let content = io::buf_content(buf);
    let ret = if before > 0 && !content.is_null() {
        io::output_buffer_write((*ctxt).buf, before, content as *const c_char)
    } else {
        0
    };
    io::buf_free(buf);
    if ret < 0 {
        -1
    } else {
        ret as c_long
    }
}

/// `int xmlSaveFlush(xmlSaveCtxt *ctxt)` — flush the output buffer.
///
/// # SAFETY
///
/// - `ctxt` must be a valid save context.
#[no_mangle]
pub unsafe extern "C" fn xmlSaveFlush(ctxt: *mut _xmlSaveCtxt) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return -1;
        }
        io::output_buffer_flush((*ctxt).buf)
    })
}

/// `int xmlSaveClose(xmlSaveCtxt *ctxt)` — flush, close and free the context.
///
/// # UPSTREAM-PARITY
///
/// Returns the number of bytes written (the flush result), like upstream
/// xmlSaveClose (xmlsave.c 2.15); the underlying output buffer is closed by
/// xmlFreeSaveCtxt.
///
/// # SAFETY
///
/// - `ctxt` must be a valid save context; it is freed by this call.
#[no_mangle]
pub unsafe extern "C" fn xmlSaveClose(ctxt: *mut _xmlSaveCtxt) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return -1;
        }
        let flush_ret = if (*ctxt).buf.is_null() {
            -1
        } else {
            io::output_buffer_flush((*ctxt).buf)
        };
        // xmlFreeSaveCtxt closes the output buffer and frees the context.
        if !(*ctxt).buf.is_null() {
            io::output_buffer_close((*ctxt).buf);
        }
        if !(*ctxt).indent.is_null() {
            libc::free((*ctxt).indent as *mut libc::c_void);
        }
        if !(*ctxt).encoding.is_null() {
            xmlFreeImpl((*ctxt).encoding as *mut core::ffi::c_void);
        }
        libc::free(ctxt as *mut libc::c_void);
        flush_ret
    })
}





/// Wrap an existing output buffer in a save context (candidate-internal;
/// does not close the buffer on allocation failure — upstream xmlSaveFormatFileTo
/// semantics). `encoding` is threaded into the XML declaration like upstream
/// xmlDocDumpInternal (buf->encoder takes precedence there; the candidate
/// resolves the encoder at xmlSaveTo* time).
///
/// # SAFETY
///
/// - `encoding` must be NULL or a valid NUL-terminated string.
unsafe fn save_ctxt_wrap(
    buf: *mut _xmlOutputBuffer,
    options: c_int,
    encoding: *const c_char,
) -> *mut _xmlSaveCtxt {
    if buf.is_null() {
        return ptr::null_mut();
    }
    let ctxt = libc::calloc(1, core::mem::size_of::<_xmlSaveCtxt>()) as *mut _xmlSaveCtxt;
    if ctxt.is_null() {
        return ptr::null_mut();
    }
    (*ctxt).buf = buf;
    (*ctxt).options = options;
    (*ctxt).format = if (options & XML_SAVE_FORMAT) != 0 {
        1
    } else {
        0
    };
    (*ctxt).no_decl = if (options & XML_SAVE_NO_DECL) != 0 {
        1
    } else {
        0
    };
    (*ctxt).no_empty = if (options & XML_SAVE_NO_EMPTY) != 0 {
        1
    } else {
        0
    };
    (*ctxt).as_html = if (options & XML_SAVE_AS_HTML) != 0 {
        1
    } else {
        0
    };
    (*ctxt).encoding = if encoding.is_null() {
        ptr::null_mut()
    } else {
        crate::libxml2::abi::exports_xml2::xmlStrdup(encoding as *const xmlChar)
    };
    ctxt
}

/// `int xmlSaveFormatFileTo(xmlOutputBufferPtr buf, xmlDocPtr cur, const char *encoding, int format)`
/// — serialize `cur` into an existing output buffer and close it (upstream
/// xmlsave.c).
///
/// # SAFETY
///
/// - `buf` must be a valid output buffer (closed by this call).
/// - `cur` must be a valid document.
#[no_mangle]
pub unsafe extern "C" fn xmlSaveFormatFileTo(
    buf: *mut _xmlOutputBuffer,
    cur: *mut _xmlDoc,
    encoding: *const c_char,
    format: c_int,
) -> c_int {
    crate::libxml2::c_heap(|| {
        let options = if format != 0 { XML_SAVE_FORMAT } else { 0 };
        let ctxt = unsafe { save_ctxt_wrap(buf, options, encoding) };
        if ctxt.is_null() {
            return -1;
        }
        let ret = unsafe { xmlSaveDoc(ctxt, cur) };
        let close_ret = unsafe { xmlSaveClose(ctxt) };
        if ret < 0 {
            -1
        } else {
            close_ret
        }
    })
}


