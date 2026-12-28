// Derived from libxslt 1.1.45 xslt.c, preproc.c, extensions.c, imports.c, documents.c, variables.c, attributes.c and attrvt.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_xslt_compile.rs. Similarity metric to original: 26%
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI exports for libxslt.so.1 — the "compile" family (§16, Phase 8).
//!
//! This module implements the stylesheet-compilation entry points of the
//! libxslt 1.1.45 C ABI:
//!
//! - Stylesheet creation: `xsltNewStylesheet`, `xsltParseStylesheetProcess`,
//!   `xsltParseStylesheetUser`, `xsltParseStylesheetImportedDoc`
//! - Imports/includes: `xsltParseStylesheetImport`, `xsltParseStylesheetInclude`
//! - Top-level constructs: `xsltParseStylesheetOutput`,
//!   `xsltParseStylesheetAttributeSet`, `xsltParseGlobalVariable`,
//!   `xsltParseGlobalParam`
//! - Content preprocessing: `xsltParseTemplateContent`, `xsltCompileAttr`
//! - Precomputed instructions: `xsltDocumentComp`, `xsltStylePreCompute`,
//!   `xsltPreComputeExtModuleElement`, `xsltNormalizeCompSteps`,
//!   `xsltFreeStylePreComps`
//! - Style documents: `xsltNewStyleDocument`, `xsltLoadStyleDocument`,
//!   `xsltFreeStyleDocuments`
//! - Global state: `xsltInitGlobals`, `xsltUninit`, `xsltFreeExts`,
//!   `xsltShutdownExts`, `xsltDebugDumpExtensions`
//!
//! # UPSTREAM-PARITY
//!
//! Every function is a faithful port of the upstream libxslt 1.1.45 sources
//! in `archaeology/libxslt-git/libxslt/` (xslt.c, imports.c, preproc.c,
//! attributes.c, attrvt.c, documents.c, variables.c, extensions.c, pattern.c).
//! The oracle build has `XSLT_REFACTORED` disabled, so the *old* (non
//! refactored) code paths are the authoritative semantics.
//!
//! # Engine wiring
//!
//! The native-Rust engine in `src/xslt/compiler` compiles stylesheets
//! eagerly (top-level constructs) but compiles *instructions* lazily: at
//! transform time the runtime dispatches on the raw instruction node
//! (`src/xslt/transform`, `xsltProcessInstruction`) and never consults
//! `node->psvi`. Consequently the upstream per-instruction compilers
//! (`xsltApplyTemplatesComp` et al.) have no data to store; the ABI
//! functions below keep their *observable* semantics (the grammar checks
//! that bump `style->errors` / `style->warnings`, the return values, the
//! `style->preComps` chain for the structures that genuinely exist) and
//! skip the dead precomp allocation. Each such divergence is documented
//! at the function.
//!
//! # Upstream contract
//!
//! Parity target is upstream libxslt 1.1.45 (`xslt.c`, `imports.c`, `preproc.c`,
//! `attributes.c`, `attrvt.c`, `documents.c`, `variables.c`, `extensions.c`,
//! `pattern.c`) with the upstream headers; the oracle build has
//! XSLT_REFACTORED disabled, so the old code paths are the authoritative
//! semantics. The BUILD-CONFIG-SCRIPT, CLI-XSLTPROC, EXSLT, ORACLE-IDENTITY,
//! PREPROCESSOR-SURFACE and XSLT court families cover this module.
//!
//! # Conceptual behavior
//!
//! This module implements the stylesheet-compilation ABI: stylesheet creation
//! and the Parse entry points, import/include handling, top-level construct
//! parsing (output, attribute sets, global variables/params), content
//! preprocessing (`xsltParseTemplateContent`, `xsltCompileAttr`),
//! precomputed-instruction management and style document lifecycle. The
//! engine compiles eagerly; instruction compilers keep their observable
//! semantics (grammar checks, error counts, preComps chain) and skip dead
//! precomp allocation — each divergence is documented at the function.
//!
//! # Ownership & safety invariants
//!
//! Stylesheets are caller-owned (freed with `xsltFreeStylesheet`, which
//! releases imports, templates, key defs and style docs per OWNERSHIP_ATLAS
//! section 4); style documents are owned by the stylesheets docList;
//! `xsltNewStyleDocument`/`xsltLoadStyleDocument` wrappers are freed by
//! `xsltFreeStyleDocuments`.
//!
//! # Historical quirks & epochs
//!
//! The XSLT_REFACTORED flag (2.7-era refactor, never enabled in the oracle
//! build) is the key historical quirk — the candidate implements the
//! non-refactored semantics the oracle DSO actually ships. E-008: the
//! stylesheet compilation feeds the frozen 2009+ transform epoch.
//!
//! # Deliberate oddities
//!
//! The per-instruction compilers that keep observable semantics but skip dead
//! precomp allocation (documented at each function) and the
//! XSLT_REFACTORED-disabled orientation are the deliberate oddities of this
//! module.
//!
//! # Proving courts
//!
//! The BUILD-CONFIG-SCRIPT, CLI-XSLTPROC, EXSLT, ORACLE-IDENTITY and
//! PREPROCESSOR-SURFACE court families plus DSO-LOADER and
//! HEADER-COMPILE cover this module; the compiler unit tests run
//! under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to enable the refactored code paths because
//! they are the upstream default in source — the oracle DSO was built with
//! XSLT_REFACTORED disabled, so the stylesheet struct layout (R-000140 mirror)
//! and behavior would diverge from the oracle. Another shortcut, dropping the
//! preComps chain entirely, would break the public `xsltStylePreCompute`/
//! `xsltFreeStylePreComps` API consumers.

#![allow(non_snake_case)]
#![allow(unused_variables)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_int};

use crate::libxml2::abi::allocator::{xmlFreeImpl, xmlMallocImpl};
use crate::libxml2::abi::exports_xml2::*;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::*;

/// The XSLT namespace URI (upstream `XSLT_NAMESPACE`, xslt.h).
const XSLT_NAMESPACE: &[u8] = b"http://www.w3.org/1999/XSL/Transform\0";



/// `xsltStyleType` values (xsltInternals.h, non-refactored enum).
const XSLT_FUNC_DOCUMENT: c_int = 17;
pub(crate) const XSLT_FUNC_EXTENSION: c_int = 22;




/// `xsltExtMarker` (preproc.c) — the sentinel stored in `inst->psvi` for
/// extension elements with no registered precomputation.
///
/// # UPSTREAM-PARITY
///
/// Upstream exports `xsltExtMarker` as a variable; the marker is carried
/// as a private static here (the ext-family ABI exports own the exported
/// variable), which the transform tells apart with [`is_ext_marker`].
static XSLT_EXT_MARKER: [u8; 18] = *b"Extension Element\0";

/// Whether `psvi` is the `xsltExtMarker` of an extension element that has
/// no precomputed data.
pub(crate) fn is_ext_marker(psvi: *const c_void) -> bool {
    core::ptr::eq(psvi.cast::<u8>(), XSLT_EXT_MARKER.as_ptr())
}

// ═══════════════════════════════════════════════════════════════════════════════
// Types & structures
// ═══════════════════════════════════════════════════════════════════════════════

/// `xsltTransformFunction` (xsltInternals.h): the handling function of a
/// compiled instruction/extension element.
pub type xsltTransformFunction = unsafe fn(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    inst: *mut _xmlNode,
    comp: *mut c_void,
);

/// `xsltElemPreCompDeallocator` (xsltInternals.h): frees a precomp.
pub type xsltElemPreCompDeallocator = unsafe fn(comp: *mut c_void);

/// `xmlXPathFunction` (xpath.h): an XPath extension function callback.
pub type xmlXPathFunction =
    unsafe fn(
        ctxt: *mut crate::libxml2::xml::xpath::parser_context::XmlXPathParserContext,
        nargs: c_int,
    ) -> *mut crate::libxml2::abi::structs::_xmlXPathObject;

/// `xsltNewLocaleFunc` (xsltutils.h): allocate a locale object.
pub type xsltNewLocaleFunc =
    unsafe fn(lang: *const xmlChar, lower_first: c_int) -> *mut c_void;

/// `xsltFreeLocaleFunc` (xsltutils.h): free a locale object.
pub type xsltFreeLocaleFunc = unsafe fn(locale: *mut c_void);

/// `xsltGenSortKeyFunc` (xsltutils.h): generate a sort key for a locale.
pub type xsltGenSortKeyFunc =
    unsafe fn(locale: *mut c_void, lang: *const xmlChar) -> *mut xmlChar;

/// `xsltDocLoaderFunc` (documents.h): the document loader callback —
/// returns the loaded document (owned by the engine), NULL on error.
pub type xsltDocLoaderFunc = unsafe fn(
    URI: *const xmlChar,
    dict: *mut c_void, /* xmlDictPtr (opaque) */
    options: c_int,
    ctxt: *mut c_void,
    kind: c_int, /* xsltLoadType */
) -> *mut crate::libxml2::abi::structs::_xmlDoc;

/// `xsltPreComputeFunction` (extensions.h): precomputation callback of an
/// extension element.
pub type xsltPreComputeFunction = unsafe fn(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    function: Option<xsltTransformFunction>,
) -> *mut c_void;

/// `_xsltElemPreComp` (xsltInternals.h, non-refactored layout).
///
/// ```c
/// struct _xsltElemPreComp {
///     xsltElemPreCompPtr next;    /* next item in the global chained list
///                                    held by xsltStylesheet. */
///     xsltStyleType type;         /* type of the element */
///     xsltTransformFunction func; /* handling function */
///     xmlNodePtr inst;            /* the node in the stylesheet's tree
///                                    corresponding to this item */
///     /* end of common part */
///     xsltElemPreCompDeallocator free; /* the deallocator */
/// };
/// ```
#[derive(Debug)]
#[repr(C)]
pub struct _xsltElemPreComp {
    /// Next item in the stylesheet's global chained list of precompiled
    /// elements.
    pub next: *mut _xsltElemPreComp,
    /// Type of the stylesheet element (`xsltStyleType`).
    pub type_: c_int, // xsltStyleType
    /// The transform function that executes this instruction.
    pub func: Option<xsltTransformFunction>,
    /// The stylesheet-tree node corresponding to this item.
    pub inst: *mut _xmlNode,
    /// The deallocator for this precompiled item.
    pub free: Option<xsltElemPreCompDeallocator>,
}

/// The old (non-refactored) `_xsltStylePreComp` (xsltInternals.h) extends
/// `_xsltElemPreComp` with per-instruction precomputed values. The
/// candidate engine compiles instructions lazily, so only the fields that
/// the compile-family itself writes (`ver11`, `filename`, `has_filename`,
/// used by `xsltDocumentComp`) are carried; the remaining upstream fields
/// (sort/name/select/numdata/comp/nsList…) hold nothing in this engine and
/// are omitted (documented divergence — nothing reads them).
#[repr(C)]
struct _xsltStylePreComp {
    pub base: _xsltElemPreComp,
    pub ver11: c_int,
    pub filename: *const xmlChar,
    pub has_filename: c_int,
}

/// Extension-element registry entry (upstream `xsltElementsHash` payload
/// `_xsltExtElement { precomp, transform }`, extended with the lookup key).
// ═══════════════════════════════════════════════════════════════════════════════
// Helpers
// ═══════════════════════════════════════════════════════════════════════════════

/// IS_XSLT_ELEM (xsltutils.h).
unsafe fn is_xslt_elem(n: *mut _xmlNode) -> bool {
    if n.is_null() || (*n).type_ != XML_ELEMENT_NODE as c_int || (*n).ns.is_null() {
        return false;
    }
    xmlStrEqual((*(*n).ns).href, XSLT_NAMESPACE.as_ptr() as *const xmlChar) != 0
}

/// IS_XSLT_NAME (xsltutils.h).
unsafe fn is_xslt_name(n: *mut _xmlNode, val: &[u8]) -> bool {
    if n.is_null() || (*n).name.is_null() {
        return false;
    }
    let len = libc::strlen((*n).name as *const libc::c_char) as usize;
    len == val.len() && core::slice::from_raw_parts((*n).name, len) == val
}


/// Report a compile-time error (xsltTransformError; the candidate records
/// the literal message, matching the crate's non-variadic convention).
/// Render a NUL-terminated C string as a byte slice for `report_error`.
const unsafe fn cbytes(p: *const u8) -> &'static [u8] {
    if p.is_null() {
        return b"";
    }
    core::ffi::CStr::from_ptr(p as *const c_char).to_bytes()
}

unsafe fn report_error(style: *mut _xsltStylesheet, inst: *mut _xmlNode, msg: &[u8]) {
    let mut m = msg.to_vec();
    m.push(0);
    crate::libxml2::xslt::errors::xsltTransformError(
        ptr::null_mut(),
        style,
        inst,
        m.as_ptr() as *const c_char,
    );
}


/// `xsltDocDefaultLoader` (documents.c) for the candidate engine: parses the
/// URI as a file. Returns a parsed document or NULL.
pub(crate) unsafe fn xslt_doc_default_loader(
    uri: *const xmlChar,
    _dict: *mut c_void,
    options: c_int,
    _ctxt: *mut c_void,
    _kind: c_int,
) -> *mut _xmlDoc {
    xmlReadFile(uri as *const c_char, ptr::null(), options)
}

/// `xsltNewDecimalFormat` (xslt.c): create a decimal format with the
/// default values. `name`/`nsUri` are borrowed (not owned).
pub(crate) unsafe fn xslt_new_decimal_format(
    nsUri: *const xmlChar,
    name: *mut xmlChar,
) -> *mut _xsltDecimalFormat {
    let self_ =
        xmlMallocImpl(core::mem::size_of::<_xsltDecimalFormat>()) as *mut _xsltDecimalFormat;
    if !self_.is_null() {
        ptr::write_bytes(
            self_ as *mut u8,
            0,
            core::mem::size_of::<_xsltDecimalFormat>(),
        );
        (*self_).nsUri = nsUri;
        (*self_).name = name;
        // Default values (xslt.c, UTF-8 for U+2030 PER MILLE SIGN).
        (*self_).digit = xmlStrdup(c"#".as_ptr() as *const xmlChar);
        (*self_).patternSeparator = xmlStrdup(c";".as_ptr() as *const xmlChar);
        (*self_).decimalPoint = xmlStrdup(c".".as_ptr() as *const xmlChar);
        (*self_).grouping = xmlStrdup(c",".as_ptr() as *const xmlChar);
        (*self_).percent = xmlStrdup(c"%".as_ptr() as *const xmlChar);
        (*self_).permille = xmlStrdup(c"\u{2030}".as_ptr() as *const xmlChar);
        (*self_).zeroDigit = xmlStrdup(c"0".as_ptr() as *const xmlChar);
        (*self_).minusSign = xmlStrdup(c"-".as_ptr() as *const xmlChar);
        (*self_).infinity = xmlStrdup(c"Infinity".as_ptr() as *const xmlChar);
        (*self_).noNumber = xmlStrdup(c"NaN".as_ptr() as *const xmlChar);
    }
    self_
}


// ═══════════════════════════════════════════════════════════════════════════════
// 1. Stylesheet creation & parsing (xslt.c)
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// 2. Imports & includes (imports.c)
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// 3. Top-level constructs (xslt.c, attributes.c, variables.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// `xsltParseContentError` (xslt.c): report a misplaced child node.
pub(crate) unsafe fn xslt_parse_content_error(style: *mut _xsltStylesheet, node: *mut _xmlNode) {
    if style.is_null() || node.is_null() {
        return;
    }
    let mut msg = if is_xslt_elem(node) {
        b"The XSLT-element '".to_vec()
    } else {
        b"The element '".to_vec()
    };
    msg.extend_from_slice(cbytes((*node).name));
    msg.extend_from_slice(b"' is not allowed at this position.\n");
    report_error(style, node, &msg);
    (*style).errors += 1;
}

/// The `cdata-section-elements` attribute of an `xsl:output` (xslt.c
/// xsltParseStylesheetOutput): each QName, expanded with the namespaces in
/// scope there (an unprefixed one takes the default namespace), keys
/// `style->cdataSection`; a value that is no QName, or whose prefix is
/// unbound, is an error. False when the table cannot be made, where C
/// returns from xsltParseStylesheetOutput.
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`; `cur` a valid element.
pub(crate) unsafe fn xslt_parse_cdata_section_elements(
    style: *mut _xsltStylesheet,
    cur: *mut _xmlNode,
) -> bool {
    let elements = xmlGetNsProp(
        cur,
        c"cdata-section-elements".as_ptr() as *const xmlChar,
        ptr::null(),
    );
    if !elements.is_null() {
        if (*style).cdataSection.is_null() {
            (*style).cdataSection = crate::libxml2::xml::hash::hash_create(10) as *mut c_void;
        }
        if (*style).cdataSection.is_null() {
            xmlFreeImpl(elements as *mut c_void);
            return false;
        }

        let mut element: *mut xmlChar = elements;
        while *element != 0 {
            while matches!(*element, b' ' | b'\t' | b'\n' | b'\r') {
                element = element.add(1);
            }
            if *element == 0 {
                break;
            }
            let mut end = element;
            while *end != 0 && !matches!(*end, b' ' | b'\t' | b'\n' | b'\r') {
                end = end.add(1);
            }
            let len = end.offset_from(element) as usize;
            let token = xmlMallocImpl(len + 1) as *mut xmlChar;
            if !token.is_null() {
                core::ptr::copy_nonoverlapping(element, token, len);
                *token.add(len) = 0;
                if xmlValidateQName(token, 0) != 0 {
                    let mut msg = b"Attribute 'cdata-section-elements': The value '".to_vec();
                    msg.extend_from_slice(core::slice::from_raw_parts(token, len));
                    msg.extend_from_slice(b"' is not a valid QName.\n");
                    report_error(style, cur, &msg);
                    xmlFreeImpl(token as *mut c_void);
                    (*style).errors += 1;
                } else {
                    let mut qname = token;
                    let quri =
                        crate::libxml2::abi::exports_xslt_avt::xsltGetQNameURI(cur, &mut qname);
                    if qname.is_null() {
                        report_error(
                            style,
                            cur,
                            b"Attribute 'cdata-section-elements': Not a valid QName.\n",
                        );
                        (*style).errors += 1;
                    } else {
                        let mut uri = quri;
                        // XSLT-1.0: QNames without a prefix use the default
                        // namespace in effect on xsl:output (bug #339570).
                        if uri.is_null() {
                            let ns = xmlSearchNs((*style).doc, cur, ptr::null());
                            if !ns.is_null() {
                                uri = (*ns).href;
                            }
                        }
                        crate::libxml2::xml::hash::hash_add_entry2(
                            (*style).cdataSection as *mut crate::libxml2::xml::hash::HashTable,
                            qname,
                            uri,
                            c"cdata".as_ptr() as *const c_void as *mut c_void,
                        );
                        xmlFreeImpl(qname as *mut c_void);
                    }
                }
            }
            element = end;
        }
        xmlFreeImpl(elements as *mut c_void);
    }
    true
}

/// xslt.c xsltParseStylesheetOutput's "invalid value for %s: %s\n".
///
/// # SAFETY
///
/// - `prop` must be a NUL-terminated string.
unsafe fn invalid_value(name: &[u8], prop: *const xmlChar) -> Vec<u8> {
    let mut msg = b"invalid value for ".to_vec();
    msg.extend_from_slice(name);
    msg.extend_from_slice(b": ");
    msg.extend_from_slice(cbytes(prop as *const u8));
    msg.push(b'\n');
    msg
}

/// Parse an XSLT stylesheet output element and record the output settings.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltParseStylesheetOutput(xsltStylesheetPtr style, xmlNodePtr cur);
/// ```
///
/// Ported from xslt.c 1.1.45: version/encoding/method (with QName
/// resolution via `xsltGetQNameURI`), doctype-system/public, standalone,
/// indent, omit-xml-declaration, cdata-section-elements (a
/// `{name, ns-URI}` hash holding the sentinel "cdata"), media-type, and
/// the content-error check for children. Invalid enum values bump
/// `style->errors`; an invalid method bumps `style->warnings`.
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`, or NULL.
/// - `cur` must be a valid `xsl:output` element node, or NULL.
pub unsafe fn xsltParseStylesheetOutput(
    style: *mut _xsltStylesheet,
    cur: *mut _xmlNode,
) {
    if cur.is_null() || style.is_null() || (*cur).type_ != XML_ELEMENT_NODE as c_int {
        return;
    }

    // version
    let mut prop = xmlGetNsProp(cur, c"version".as_ptr() as *const xmlChar, ptr::null());
    if !prop.is_null() {
        if !(*style).version.is_null() {
            xmlFreeImpl((*style).version as *mut c_void);
        }
        (*style).version = prop;
        prop = ptr::null_mut();
    }

    // encoding
    prop = xmlGetNsProp(cur, c"encoding".as_ptr() as *const xmlChar, ptr::null());
    if !prop.is_null() {
        if !(*style).encoding.is_null() {
            xmlFreeImpl((*style).encoding as *mut c_void);
        }
        (*style).encoding = prop;
        prop = ptr::null_mut();
    }

    // method (relaxed to support xt:document)
    prop = xmlGetNsProp(cur, c"method".as_ptr() as *const xmlChar, ptr::null());
    if !prop.is_null() {
        if !(*style).method.is_null() {
            xmlFreeImpl((*style).method as *mut c_void);
        }
        (*style).method = ptr::null_mut();
        if !(*style).methodURI.is_null() {
            xmlFreeImpl((*style).methodURI as *mut c_void);
        }
        (*style).methodURI = ptr::null_mut();

        let mut method = prop;
        let uri = crate::libxml2::abi::exports_xslt_avt::xsltGetQNameURI(cur, &mut method);
        if method.is_null() {
            if !style.is_null() {
                (*style).errors += 1;
            }
        } else if uri.is_null() {
            if xmlStrEqual(method, c"xml".as_ptr() as *const xmlChar) != 0
                || xmlStrEqual(method, c"html".as_ptr() as *const xmlChar) != 0
                || xmlStrEqual(method, c"text".as_ptr() as *const xmlChar) != 0
            {
                (*style).method = method;
            } else {
                let mut msg = b"invalid value for method: ".to_vec();
                msg.extend_from_slice(cbytes(method as *const u8));
                msg.push(b'\n');
                report_error(style, cur, &msg);
                if !style.is_null() {
                    (*style).warnings += 1;
                }
                xmlFreeImpl(method as *mut c_void);
            }
        } else {
            (*style).method = method;
            (*style).methodURI = xmlStrdup(uri);
        }
        prop = ptr::null_mut();
    }

    // doctype-system
    prop = xmlGetNsProp(
        cur,
        c"doctype-system".as_ptr() as *const xmlChar,
        ptr::null(),
    );
    if !prop.is_null() {
        if !(*style).doctypeSystem.is_null() {
            xmlFreeImpl((*style).doctypeSystem as *mut c_void);
        }
        (*style).doctypeSystem = prop;
        prop = ptr::null_mut();
    }

    // doctype-public
    prop = xmlGetNsProp(
        cur,
        c"doctype-public".as_ptr() as *const xmlChar,
        ptr::null(),
    );
    if !prop.is_null() {
        if !(*style).doctypePublic.is_null() {
            xmlFreeImpl((*style).doctypePublic as *mut c_void);
        }
        (*style).doctypePublic = prop;
        prop = ptr::null_mut();
    }

    // standalone
    prop = xmlGetNsProp(cur, c"standalone".as_ptr() as *const xmlChar, ptr::null());
    if !prop.is_null() {
        if xmlStrEqual(prop, c"yes".as_ptr() as *const xmlChar) != 0 {
            (*style).standalone = 1;
        } else if xmlStrEqual(prop, c"no".as_ptr() as *const xmlChar) != 0 {
            (*style).standalone = 0;
        } else {
            report_error(style, cur, &invalid_value(b"standalone", prop));
            (*style).errors += 1;
        }
        xmlFreeImpl(prop as *mut c_void);
    }

    // indent
    prop = xmlGetNsProp(cur, c"indent".as_ptr() as *const xmlChar, ptr::null());
    if !prop.is_null() {
        if xmlStrEqual(prop, c"yes".as_ptr() as *const xmlChar) != 0 {
            (*style).indent = 1;
        } else if xmlStrEqual(prop, c"no".as_ptr() as *const xmlChar) != 0 {
            (*style).indent = 0;
        } else {
            report_error(style, cur, &invalid_value(b"indent", prop));
            (*style).errors += 1;
        }
        xmlFreeImpl(prop as *mut c_void);
    }

    // omit-xml-declaration
    prop = xmlGetNsProp(
        cur,
        c"omit-xml-declaration".as_ptr() as *const xmlChar,
        ptr::null(),
    );
    if !prop.is_null() {
        if xmlStrEqual(prop, c"yes".as_ptr() as *const xmlChar) != 0 {
            (*style).omitXmlDeclaration = 1;
        } else if xmlStrEqual(prop, c"no".as_ptr() as *const xmlChar) != 0 {
            (*style).omitXmlDeclaration = 0;
        } else {
            report_error(style, cur, &invalid_value(b"omit-xml-declaration", prop));
            (*style).errors += 1;
        }
        xmlFreeImpl(prop as *mut c_void);
    }

    // cdata-section-elements
    if !xslt_parse_cdata_section_elements(style, cur) {
        return;
    }

    // media-type
    prop = xmlGetNsProp(cur, c"media-type".as_ptr() as *const xmlChar, ptr::null());
    if !prop.is_null() {
        if !(*style).mediaType.is_null() {
            xmlFreeImpl((*style).mediaType as *mut c_void);
        }
        (*style).mediaType = prop;
        prop = ptr::null_mut();
    }

    // Content of xsl:output must be empty (upstream checks the first
    // child only).
    if !(*cur).children.is_null() {
        xslt_parse_content_error(style, (*cur).children);
    }
}




// ═══════════════════════════════════════════════════════════════════════════════
// 4. Template content & attribute compilation (xslt.c, attrvt.c)
// ═══════════════════════════════════════════════════════════════════════════════


// ═══════════════════════════════════════════════════════════════════════════════
// 5. Precomputed instructions (preproc.c, extensions.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// Free a (non-extension) style precomp: upstream also releases the
/// compiled XPath expression, number patterns and ns-list; the candidate
/// engine compiles lazily, so none of those exist and only the struct is
/// freed.
unsafe fn xslt_free_style_pre_comp(comp: *mut c_void) {
    if comp.is_null() {
        return;
    }
    // An xsl:attribute's precomputed name and namespace are its own, an
    // xsl:number's strings and patterns, and an xsl:sort's strings.
    let type_ = (*(comp as *mut _xsltElemPreComp)).type_;
    if type_ == crate::libxml2::xslt::attributes::XSLT_FUNC_ATTRIBUTE {
        crate::libxml2::xslt::attributes::free_attribute_comp(comp.cast());
        return;
    }
    if type_ == crate::libxml2::xslt::numbering::comp::XSLT_FUNC_NUMBER {
        crate::libxml2::xslt::numbering::comp::free_number_comp(comp.cast());
        return;
    }
    if type_ == crate::libxml2::xslt::sorting::XSLT_FUNC_SORT {
        crate::libxml2::xslt::sorting::free_sort_comp(comp.cast());
        return;
    }
    xmlFreeImpl(comp);
}

/// `xsltNewStylePreComp` (preproc.c) for the non-refactored engine: build
/// an old-style precomp of the requested type and chain it onto
/// `style->preComps`.
///
/// # ENGINE-WIRING
///
/// The upstream per-type transform-function assignment (xsltCopy, xsltIf,
/// …) is omitted: the candidate dispatches instructions by node name at
/// runtime, so `func` is only meaningful to external readers of the
/// structure.
unsafe fn xslt_new_style_pre_comp(
    style: *mut _xsltStylesheet,
    type_: c_int,
) -> *mut _xsltStylePreComp {
    if style.is_null() {
        return ptr::null_mut();
    }
    let cur = xmlMallocImpl(core::mem::size_of::<_xsltStylePreComp>()) as *mut _xsltStylePreComp;
    if cur.is_null() {
        report_error(
            style,
            ptr::null_mut(),
            b"xsltNewStylePreComp : malloc failed\n",
        );
        (*style).errors += 1;
        return ptr::null_mut();
    }
    ptr::write_bytes(cur as *mut u8, 0, core::mem::size_of::<_xsltStylePreComp>());

    (*cur).base.type_ = type_;
    (*cur).base.next = (*style).preComps as *mut _xsltElemPreComp;
    (*style).preComps = cur as *mut c_void;

    cur
}

/// Preprocess an XSLT-1.1 `document` (and the saxon/xalan/xt/exslt
/// document-like extension) element.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xsltElemPreCompPtr
/// xsltDocumentComp(xsltStylesheetPtr style, xmlNodePtr inst,
///                  xsltTransformFunction function ATTRIBUTE_UNUSED);
/// ```
///
/// Allocates an old-style precomp of type `XSLT_FUNC_DOCUMENT`, evaluates
/// the static `file`/`href` attribute template (`has_filename`), and marks
/// `ver11` when the element is `xsl:document` in the XSLT namespace.
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`.
/// - `inst` must be a valid instruction element node.
pub unsafe fn xsltDocumentComp(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    _function: Option<xsltTransformFunction>,
) -> *mut _xsltElemPreComp {
    if style.is_null() || inst.is_null() || (*inst).type_ != XML_ELEMENT_NODE as c_int {
        return ptr::null_mut();
    }

    let comp = xslt_new_style_pre_comp(style, XSLT_FUNC_DOCUMENT);
    if comp.is_null() {
        return ptr::null_mut();
    }
    (*comp).base.inst = inst;
    (*comp).ver11 = 0;
    let mut filename: *const xmlChar = ptr::null();

    if is_xslt_name(inst, b"output") {
        // saxon:output — @file is an AVT.
        filename = crate::libxml2::abi::exports_xslt_avt::xsltEvalStaticAttrValueTemplate(
            style,
            inst,
            c"file".as_ptr() as *const xmlChar,
            ptr::null(),
            &mut (*comp).has_filename,
        );
    } else if is_xslt_name(inst, b"write") {
        // xalan:write — the filename is interpreted at run time.
    } else if is_xslt_name(inst, b"document") {
        if !(*inst).ns.is_null()
            && xmlStrEqual(
                (*(*inst).ns).href,
                XSLT_NAMESPACE.as_ptr() as *const xmlChar,
            ) != 0
        {
            // xsl:document from the abandoned XSLT 1.1 draft.
            (*comp).ver11 = 1;
        }
        // exslt:document / xt:document need no extra marking.
        filename = crate::libxml2::abi::exports_xslt_avt::xsltEvalStaticAttrValueTemplate(
            style,
            inst,
            c"href".as_ptr() as *const xmlChar,
            ptr::null(),
            &mut (*comp).has_filename,
        );
    }
    if (*comp).has_filename != 0 {
        (*comp).filename = filename;
    }
    // xsltNewStylePreComp's function for XSLT_FUNC_DOCUMENT, which the
    // transform calls for an extension element through its precomp.
    (*comp).base.func = Some(crate::libxml2::abi::exports_xslt_exec::xsltDocumentElem);

    &mut (*comp).base as *mut _xsltElemPreComp
}

/// [`xsltDocumentComp`] as the `xsltPreComputeFunction` that extra.c and
/// libexslt's common.c register it as.
///
/// # SAFETY
///
/// As for [`xsltDocumentComp`].
pub(crate) unsafe fn xslt_document_comp_fn(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    function: Option<xsltTransformFunction>,
) -> *mut c_void {
    xsltDocumentComp(style, inst, function).cast()
}

/// Free all precomputed blocks of a stylesheet.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltFreeStylePreComps(xsltStylesheetPtr style);
/// ```
///
/// Walks `style->preComps`; extension-typed precomps are released through
/// their registered deallocator, all others through `xsltFreeStylePreComp`
/// (which, in this engine, only frees the struct — no compiled
/// expressions or pattern lists exist).
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`, or NULL.
pub unsafe fn xsltFreeStylePreComps(style: *mut _xsltStylesheet) {
    if style.is_null() {
        return;
    }

    let mut cur = (*style).preComps as *mut _xsltElemPreComp;
    (*style).preComps = ptr::null_mut();
    while !cur.is_null() {
        let next = (*cur).next;
        if (*cur).type_ == XSLT_FUNC_EXTENSION {
            if let Some(free_func) = (*cur).free {
                free_func(cur as *mut c_void);
            } else {
                xslt_free_style_pre_comp(cur as *mut c_void);
            }
        } else {
            xslt_free_style_pre_comp(cur as *mut c_void);
        }
        cur = next;
    }
}

/// Precompute an XSLT stylesheet element.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void
/// xsltStylePreCompute(xsltStylesheetPtr style, xmlNodePtr inst);
/// ```
///
/// Ported from preproc.c 1.1.45 (old behaviour): the grammar checks
/// (`xsltCheckTopLevelElement` / `xsltCheckInstructionElement` /
/// `xsltCheckParentElement`) and the per-instruction dispatch, including
/// the `xsl:document` precomp and the extension-element fallback
/// (`xsltPreComputeExtModuleElement`, else the `xsltExtMarker` sentinel).
///
/// # ENGINE-WIRING
///
/// Most instructions are still compiled at transform time from the raw
/// node, so their compilers here allocate nothing and keep only the error
/// and warning counts. `xsl:number`, `xsl:document` and extension elements
/// get their precomputed data in `inst->psvi`, which the transform reads.
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`, or NULL.
/// - `inst` must be a valid element node, or NULL.
pub unsafe fn xsltStylePreCompute(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    if inst.is_null() || (*inst).type_ != XML_ELEMENT_NODE as c_int || !(*inst).psvi.is_null() {
        return;
    }

    if is_xslt_elem(inst) {
        if is_xslt_name(inst, b"apply-templates") {
            xslt_check_instruction_element(style, inst);
            // xsltApplyTemplatesComp — lazy in this engine.
        } else if is_xslt_name(inst, b"with-param") {
            xslt_check_parent_element(
                style,
                inst,
                b"apply-templates",
                c"call-template".as_ptr() as *const u8,
            );
            // xsltWithParamComp — lazy.
        } else if is_xslt_name(inst, b"value-of")
            || is_xslt_name(inst, b"copy")
            || is_xslt_name(inst, b"copy-of")
            || is_xslt_name(inst, b"if")
        {
            xslt_check_instruction_element(style, inst);
        } else if is_xslt_name(inst, b"when") {
            xslt_check_parent_element(style, inst, b"choose", ptr::null());
        } else if is_xslt_name(inst, b"choose")
            || is_xslt_name(inst, b"for-each")
            || is_xslt_name(inst, b"apply-imports")
        {
            xslt_check_instruction_element(style, inst);
        } else if is_xslt_name(inst, b"attribute") {
            let parent = (*inst).parent;
            let is_in_attr_set = !parent.is_null()
                && (*parent).type_ == XML_ELEMENT_NODE as c_int
                && !(*parent).ns.is_null()
                && xmlStrEqual(
                    (*(*parent).ns).href,
                    XSLT_NAMESPACE.as_ptr() as *const xmlChar,
                ) != 0
                && is_xslt_name(parent, b"attribute-set");
            if !is_in_attr_set {
                xslt_check_instruction_element(style, inst);
            }
            // xsltAttributeComp — lazy.
        } else if is_xslt_name(inst, b"element") {
            xslt_check_instruction_element(style, inst);
            xslt_element_comp(style, inst);
        } else if is_xslt_name(inst, b"text") {
            xslt_check_instruction_element(style, inst);
        } else if is_xslt_name(inst, b"sort") {
            xslt_check_parent_element(
                style,
                inst,
                b"apply-templates",
                c"for-each".as_ptr() as *const u8,
            );
        } else if is_xslt_name(inst, b"number") {
            xslt_check_instruction_element(style, inst);
            crate::libxml2::xslt::numbering::comp::xslt_number_comp(style, inst);
        } else if is_xslt_name(inst, b"comment")
            || is_xslt_name(inst, b"processing-instruction")
            || is_xslt_name(inst, b"call-template")
        {
            xslt_check_instruction_element(style, inst);
        } else if is_xslt_name(inst, b"param") || is_xslt_name(inst, b"variable") {
            if xslt_check_top_level_element(style, inst, 0) == 0 {
                xslt_check_instruction_element(style, inst);
            }
            // xsltParamComp / xsltVariableComp — lazy.
        } else if is_xslt_name(inst, b"otherwise") {
            xslt_check_parent_element(style, inst, b"choose", ptr::null());
            xslt_check_instruction_element(style, inst);
        } else if is_xslt_name(inst, b"template")
            || is_xslt_name(inst, b"output")
            || is_xslt_name(inst, b"preserve-space")
            || is_xslt_name(inst, b"strip-space")
        {
            xslt_check_top_level_element(style, inst, 1);
        } else if is_xslt_name(inst, b"stylesheet") || is_xslt_name(inst, b"transform") {
            let parent = (*inst).parent;
            if parent.is_null() || (*parent).type_ != XML_DOCUMENT_NODE as c_int {
                report_error(
                    style,
                    inst,
                    &named(inst, "only allowed only as root element"),
                );
                (*style).errors += 1;
            }
        } else if is_xslt_name(inst, b"key") {
            xslt_check_top_level_element(style, inst, 1);
        } else if is_xslt_name(inst, b"message") {
            xslt_check_instruction_element(style, inst);
        } else if is_xslt_name(inst, b"attribute-set")
            || is_xslt_name(inst, b"namespace-alias")
            || is_xslt_name(inst, b"include")
            || is_xslt_name(inst, b"import")
            || is_xslt_name(inst, b"decimal-format")
        {
            xslt_check_top_level_element(style, inst, 1);
        } else if is_xslt_name(inst, b"fallback") {
            xslt_check_instruction_element(style, inst);
        } else if is_xslt_name(inst, b"document") {
            xslt_check_instruction_element(style, inst);
            (*inst).psvi = xsltDocumentComp(style, inst, None) as *mut c_void;
        } else if style.is_null() || (*style).forwards_compatible == 0 {
            report_error(style, inst, &unknown_instruction(inst));
            if !style.is_null() {
                (*style).warnings += 1;
            }
        }
    } else {
        let ns = (*inst).ns;
        let comp = if ns.is_null() {
            ptr::null_mut()
        } else {
            crate::libxml2::abi::exports_xslt_ext::xsltPreComputeExtModuleElement(
                style,
                inst,
                (*ns).href,
            )
        };
        (*inst).psvi = if comp.is_null() {
            XSLT_EXT_MARKER.as_ptr() as *mut c_void
        } else {
            comp
        };
    }
}

/// The checks of xsltElementComp (preproc.c): a name that is no attribute
/// value template has to be a QName whose prefix is bound, unless the
/// instruction has a namespace.
unsafe fn xslt_element_comp(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    use crate::libxml2::xml::tree::{get_prop, search_ns};
    if style.is_null() {
        return;
    }
    let attribute = |name: &core::ffi::CStr| {
        let value = get_prop(inst, name.as_ptr().cast());
        if value.is_null() {
            return None;
        }
        let text = core::ffi::CStr::from_ptr(value.cast()).to_owned();
        libc::free(value.cast());
        Some(text)
    };
    let fail = |msg: String| {
        report_error(style, inst, msg.as_bytes());
        (*style).errors += 1;
    };
    let Some(name) = attribute(c"name") else {
        fail("xsl:element: The attribute 'name' is missing.\n".to_owned());
        return;
    };
    let bytes = name.as_bytes();
    if bytes.contains(&b'{') {
        return;
    }
    let shown = name.to_string_lossy();
    if crate::libxml2::xml::validation::validate_qname(name.as_ptr().cast(), 0) != 0 {
        fail(format!(
            "xsl:element: The value '{shown}' of the attribute 'name' is not a valid QName.\n"
        ));
        return;
    }
    let Some(colon) = bytes.iter().position(|&b| b == b':') else {
        return;
    };
    // A prefix that begins with "xml" makes the instruction do nothing.
    if colon >= 3 && bytes[..3].eq_ignore_ascii_case(b"xml") {
        return;
    }
    let prefix = std::ffi::CString::new(&bytes[..colon]).unwrap_or_default();
    if attribute(c"namespace").is_none()
        && search_ns((*inst).doc, inst, prefix.as_ptr().cast()).is_null()
    {
        fail(format!(
            "xsl:element: The prefixed QName '{shown}' has no namespace binding in scope in the \
             stylesheet; this is an error, since the namespace was not specified by the \
             instruction itself.\n"
        ));
    }
}

/// "element NAME ..." and a newline.
unsafe fn named(inst: *mut _xmlNode, rest: &str) -> Vec<u8> {
    let name = crate::libxml2::abi::versioning::c_str_to_bytes((*inst).name.cast());
    let mut msg = b"element ".to_vec();
    msg.extend_from_slice(name.unwrap_or_default());
    msg.push(b' ');
    msg.extend_from_slice(rest.as_bytes());
    msg.push(b'\n');
    msg
}

/// xsltStylePreCompute's word for an element XSLT doesn't have.
unsafe fn unknown_instruction(inst: *mut _xmlNode) -> Vec<u8> {
    let name = crate::libxml2::abi::versioning::c_str_to_bytes((*inst).name.cast());
    let mut msg = b"xsltStylePreCompute: unknown xsl:".to_vec();
    msg.extend_from_slice(name.unwrap_or_default());
    msg.push(b'\n');
    msg
}

/// Whether `node` is in the namespace of a module with data of its own in
/// the stylesheet (`style->extInfos`), below which instructions are
/// allowed. Of libexslt's modules that is `func`: it has data once its
/// prefix is an extension prefix, or a function has been compiled.
unsafe fn is_module_element(style: *mut _xsltStylesheet, node: *mut _xmlNode) -> bool {
    use crate::libxml2::abi::versioning::c_str_to_bytes;
    let functions = |node: *mut _xmlNode| {
        !(*node).ns.is_null()
            && c_str_to_bytes((*(*node).ns).href.cast())
                == Some(crate::libxml2::exslt::EXSLT_NS_FUNCTIONS.as_bytes())
    };
    if !functions(node) {
        return false;
    }
    if crate::libxml2::xslt::stylesheet::check_ext_prefix(
        style,
        c_str_to_bytes((*(*node).ns).prefix.cast()),
    ) {
        return true;
    }
    let mut before = (*node).prev;
    while !before.is_null() {
        if (*before).type_ == XML_ELEMENT_NODE as c_int && functions(before) {
            return true;
        }
        before = (*before).prev;
    }
    false
}

/// `xsltCheckTopLevelElement` (preproc.c): check that the instruction is
/// instantiated as a top-level element.
///
/// Returns -1 on invalid args, 0 if the check failed, 1 on success.
unsafe fn xslt_check_top_level_element(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    err: c_int,
) -> c_int {
    if style.is_null() || inst.is_null() || (*inst).ns.is_null() {
        return -1;
    }

    let parent = (*inst).parent;
    if parent.is_null() {
        if err != 0 {
            report_error(style, inst, b"internal problem: element has no parent\n");
            (*style).errors += 1;
        }
        return 0;
    }
    if (*parent).ns.is_null()
        || (*parent).type_ != XML_ELEMENT_NODE as c_int
        || (xmlStrEqual((*(*parent).ns).href, (*(*inst).ns).href) == 0)
        || (!is_xslt_name(parent, b"stylesheet") && !is_xslt_name(parent, b"transform"))
    {
        if err != 0 {
            report_error(
                style,
                inst,
                &named(inst, "only allowed as child of stylesheet"),
            );
            (*style).errors += 1;
        }
        return 0;
    }
    1
}

/// `xsltCheckInstructionElement` (preproc.c): check that the instruction
/// is instantiated as an instruction element.
unsafe fn xslt_check_instruction_element(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    if style.is_null() || inst.is_null() || (*inst).ns.is_null() || (*style).literal_result != 0 {
        return;
    }

    let mut parent = (*inst).parent;
    if parent.is_null() {
        report_error(style, inst, b"internal problem: element has no parent\n");
        (*style).errors += 1;
        return;
    }
    while !parent.is_null() && (*parent).type_ != XML_DOCUMENT_NODE as c_int {
        if ((*parent).ns == (*inst).ns
            || (!(*parent).ns.is_null()
                && xmlStrEqual((*(*parent).ns).href, (*(*inst).ns).href) != 0))
            && (is_xslt_name(parent, b"template")
                || is_xslt_name(parent, b"param")
                || is_xslt_name(parent, b"attribute")
                || is_xslt_name(parent, b"variable"))
        {
            return;
        }
        if is_module_element(style, parent) {
            return;
        }
        parent = (*parent).parent;
    }
    report_error(
        style,
        inst,
        &named(inst, "only allowed within a template, variable or param"),
    );
    (*style).errors += 1;
}

/// `xsltCheckParentElement` (preproc.c): check that the instruction is a
/// child of one of the possible parents.
unsafe fn xslt_check_parent_element(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    allow1: &[u8],
    allow2: *const u8,
) {
    if style.is_null() || inst.is_null() || (*inst).ns.is_null() || (*style).literal_result != 0 {
        return;
    }

    let parent = (*inst).parent;
    if parent.is_null() {
        report_error(style, inst, b"internal problem: element has no parent\n");
        (*style).errors += 1;
        return;
    }
    let allow2_bytes: &[u8] = if allow2.is_null() {
        b""
    } else {
        core::slice::from_raw_parts(allow2, libc::strlen(allow2 as *const libc::c_char) as usize)
    };
    if ((*parent).ns == (*inst).ns
        || (!(*parent).ns.is_null() && xmlStrEqual((*(*parent).ns).href, (*(*inst).ns).href) != 0))
        && (is_xslt_name(parent, allow1)
            || (!allow2_bytes.is_empty() && is_xslt_name(parent, allow2_bytes)))
    {
        return;
    }

    let mut above = parent;
    while !above.is_null() && (*above).type_ != XML_DOCUMENT_NODE as c_int {
        if is_module_element(style, above) {
            return;
        }
        above = (*above).parent;
    }
    report_error(
        style,
        inst,
        &named(inst, "is not allowed within that context"),
    );
    (*style).errors += 1;
}


// ═══════════════════════════════════════════════════════════════════════════════
// 6. Style documents (documents.c)
// ═══════════════════════════════════════════════════════════════════════════════




// ═══════════════════════════════════════════════════════════════════════════════
// 7. Global state & extensions (extensions.c, xslt.c)
// ═══════════════════════════════════════════════════════════════════════════════





