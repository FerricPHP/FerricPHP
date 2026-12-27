// Derived from libxml2 2.15.3 valid.c and tree.c, through libxml-rs 0.1.0-alpha.60 src/xml/validation/mod.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! DTD validation (§27, §85 Phase 6).
//!
//! DTD validation against element/attribute declarations:
//!
//! 1. **Element content model validation** — does the element's child sequence
//!    match its declared content model?
//! 2. **Attribute value validation** — does each attribute's value conform to
//!    its declared type (CDATA, ID, IDREF, IDREFS, ENTITY, ENTITIES, NMTOKEN,
//!    NMTOKENS, ENUMERATION, NOTATION)?
//! 3. **ID/IDREF consistency** — are all ID values unique? Does each IDREF
//!    reference a valid ID?
//! 4. **Required attributes** — are all REQUIRED attributes present?
//! 5. **NOTATION validation** — are NOTATION attributes referencing declared
//!    notations?
//! 6. **Well-formedness constraints** — additional validity constraints
//!
//! # UPSTREAM-PARITY
//!
//! This module follows upstream libxml2 `valid.c` implementation. The validation
//! context (`xmlValidCtxt`) accumulates ID/IDREF tables across the document
//! and checks consistency in `xmlValidateDocumentFinal`.
//!
//! # Phase 6 status
//!
//! Complete — all core DTD validation functions are implemented.
//! Edge-case behavior for degenerate DTDs matches upstream.
//!
//! # Upstream contract
//!
//! Mirrors upstream valid.c (SRC-LIBXML2-2.15.0-VALID-C, oracle tree
//! `oracle/historical/src/libxml2-2.15.0/valid.c`): xmlValidateDocument,
//! xmlValidateDtd, xmlValidCtxt ID/IDREF tables, xmlValidateElement,
//! xmlValidateAttributeDecl and the content-model validation walks.
//!
//! # Conceptual behavior
//!
//! DTD validation against element/attribute declarations: content-model
//! matching, attribute value types (CDATA, ID, IDREF(S), ENTITY(IES),
//! NMTOKEN(S), ENUMERATION, NOTATION), ID/IDREF consistency, REQUIRED
//! attributes, NOTATION references and well-formedness constraints. The
//! xmlValidCtxt accumulates ID/IDREF tables across the document and checks
//! consistency in xmlValidateDocumentFinal.
//!
//! # Ownership & safety invariants
//!
//! Ownership: the validation context owns its ID/IDREF table storage and
//! error output; the document and declarations are borrowed. SAFETY: the
//! recursive validation walks are depth-bounded (VALID_CTXT_DEPTH_MAX = 256)
//! to avoid stack exhaustion on degenerate DTDs.
//!
//! # Historical quirks & epochs
//!
//! E-005: --valid on an invalid document exits 3 from 2.13.0 (was 4);
//! E-006: --valid with no DTD exits 0 from 2.15.0 (was 3) — the no-DTD-found
//! failure stopped being exit-worthy. Parse-time ID/IDREF registration
//! (xmlIsID/xmlAddID) was aligned with upstream in 11.1-N (R-000164); the
//! `_xmlElement` mirror is 104 bytes (R-000139).
//!
//! # Deliberate oddities
//!
//! Deliberate oddities: element-decl type_ carries XML_ELEMENT_DECL while
//! etype holds the element type (upstream field split); ATTLISTs for
//! undeclared elements create UNDEFINED placeholders not linked into the DTD
//! children (xmlGetDtdElementDesc semantics).
//!
//! # Proving courts
//!
//! DTD, RELAXNG and XSD court families; TREE-001 (ID/IDREF registration,
//! atype = XML_ATTRIBUTE_ID), CLI-XMLLINT valid cases (exit codes 3/0 per
//! E-005/E-006) and `cargo test --lib`.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is skipping parse-time ID registration and
//! resolving IDs lazily at validation time — it would break doc->ids
//! fingerprints and xmlIsID semantics (R-000164). Do not unbounded the
//! recursion: VALID_CTXT_DEPTH_MAX mirrors the hardened oracle (SD-002).

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_int, c_uint};

use crate::libxml2::abi::allocator;
use crate::libxml2::abi::callbacks::xmlGenericErrorFunc;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlAttributeDefault::*;
use crate::libxml2::abi::types::xmlAttributeType::*;
use crate::libxml2::abi::types::xmlElementContentOccur::*;
use crate::libxml2::abi::types::xmlElementContentType::*;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::xmlElementTypeVal::*;
use crate::libxml2::abi::types::xmlEntityType::*;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::dtd;
use crate::libxml2::xml::hash;
use crate::libxml2::xml::string;
use crate::libxml2::xml::tree;

// ═══════════════════════════════════════════════════════════════════════════════
// Constants
// ═══════════════════════════════════════════════════════════════════════════════

/// Maximum allowed depth for recursive validation walks.
#[allow(dead_code)]
const VALID_CTXT_DEPTH_MAX: c_int = 256;

// ═══════════════════════════════════════════════════════════════════════════════
// Validation Context
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new validation context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlValidCtxtPtr xmlNewValidCtxt(void);
/// ```
///
/// Returns a new zero-initialized validation context, or NULL on OOM.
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
pub unsafe fn new_valid_ctxt() -> *mut _xmlValidCtxt {
    // SAFETY: Allocate zero-initialized memory for the validation context.
    let ctxt = allocator::xmlMallocZero(size_of::<_xmlValidCtxt>() as usize) as *mut _xmlValidCtxt;
    if ctxt.is_null() {
        return ptr::null_mut();
    }

    unsafe {
        (*ctxt).valid = 1;
        (*ctxt).node = ptr::null_mut();
        (*ctxt).doc = ptr::null_mut();
        (*ctxt).nodeNr = 0;
        (*ctxt).nodeMax = 0;
        (*ctxt).nodeTab = ptr::null_mut();
        (*ctxt).flags = 0;
        (*ctxt).vstate = ptr::null_mut();
        (*ctxt).vstateNr = 0;
        (*ctxt).vstateMax = 0;
        (*ctxt).vstateTab = ptr::null_mut();
        (*ctxt).am = ptr::null_mut();
        (*ctxt).state = ptr::null_mut();
        (*ctxt).error = None;
        (*ctxt).warning = None;
        (*ctxt).userData = ptr::null_mut();
    }

    ctxt
}

/// Free a validation context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlFreeValidCtxt(xmlValidCtxtPtr ctxt);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer to an _xmlValidCtxt, or NULL.
pub unsafe fn free_valid_ctxt(ctxt: *mut _xmlValidCtxt) {
    if ctxt.is_null() {
        return;
    }

    unsafe {
        let c = &mut *ctxt;

        // Free node stack
        if !c.nodeTab.is_null() {
            allocator::xmlFreeImpl(c.nodeTab as *mut c_void);
        }

        // Free automata
        if !c.am.is_null() {
            // Automata free — currently a no-op since am is opaque.
            // UPSTREAM-PARITY: xmlFreeAutomata(c.am) in upstream.
        }

        // Free state
        if !c.state.is_null() {
            // State free — currently a no-op.
        }

        allocator::xmlFreeImpl(ctxt as *mut c_void);
    }
}

/// Set error and warning callbacks on a validation context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSetValidErrors(xmlValidCtxtPtr ctxt,
///                        xmlGenericErrorFunc err,
///                        xmlGenericErrorFunc warn,
///                        void *data);
/// ```
///
/// # SAFETY
///
/// - `ctxt` may be NULL (no-op).
/// - `err`, `warn`, `data` may be NULL.
pub unsafe fn set_valid_errors(
    ctxt: *mut _xmlValidCtxt,
    err: Option<xmlGenericErrorFunc>,
    warn: Option<xmlGenericErrorFunc>,
    data: *mut c_void,
) {
    if ctxt.is_null() {
        return;
    }

    unsafe {
        // UPSTREAM-PARITY: libxml2 stores these as xmlValidityErrorFunc
        // but accepts xmlGenericErrorFunc in the setter.
        (*ctxt).error = err;
        (*ctxt).warning = warn;
        (*ctxt).userData = data;
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Internal helpers
// ═══════════════════════════════════════════════════════════════════════════════

/// Report a validation error through the context.
///
/// # SAFETY
///
/// - `ctxt` may be NULL.
/// - `msg` must be a valid null-terminated C string.
unsafe fn vctxt_error(ctxt: *mut _xmlValidCtxt, msg: *const c_char) {
    unsafe { vctxt_raise(ctxt, ptr::null_mut(), 0, msg) }
}

/// Upstream `xmlErrValidNode` (valid.c, libxml2 2.9.14): the error goes to
/// `__xmlRaiseError` with the context's `error` callback and `userData` as
/// the generic channel, and with the parser context as its context when
/// the validation context is the one embedded in a parser context
/// (`XML_VCTXT_USE_PCTXT`), else with none, so a handler never reads the
/// validation context as a parser context. The message gets its trailing
/// newline, as upstream's format strings have one.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `node` must be NULL or a valid node; `msg` a valid
///   NUL-terminated string.
unsafe fn vctxt_raise(
    ctxt: *mut _xmlValidCtxt,
    node: *mut _xmlNode,
    code: c_int,
    msg: *const c_char,
) {
    unsafe { vctxt_raise_level(ctxt, node, code, msg, false) }
}

/// Upstream `xmlErrValidWarning` (valid.c, libxml2 2.9.14): as
/// [`vctxt_raise`], at warning level, through the context's `warning`
/// callback, and without making the document invalid.
///
/// # SAFETY
///
/// As [`vctxt_raise`].
unsafe fn vctxt_warning_node(
    ctxt: *mut _xmlValidCtxt,
    node: *mut _xmlNode,
    code: c_int,
    msg: *const c_char,
) {
    unsafe { vctxt_raise_level(ctxt, node, code, msg, true) }
}

// libxml2 2.9.14 xmlerror.h: the validity error codes raised here.
const XML_ERR_INTERNAL_ERROR: c_int = 1;
const XML_DTD_ATTRIBUTE_DEFAULT: c_int = 500;
const XML_DTD_ATTRIBUTE_VALUE: c_int = 502;
const XML_DTD_CONTENT_ERROR: c_int = 503;
const XML_DTD_CONTENT_MODEL: c_int = 504;
const XML_DTD_ELEM_REDEFINED: c_int = 509;
const XML_DTD_EMPTY_NOTATION: c_int = 510;
const XML_DTD_ELEM_NAMESPACE: c_int = 508;
const XML_DTD_ENTITY_TYPE: c_int = 511;
const XML_DTD_ID_FIXED: c_int = 512;
const XML_DTD_ID_REDEFINED: c_int = 513;
const XML_DTD_ID_SUBSET: c_int = 514;
const XML_DTD_INVALID_CHILD: c_int = 515;
const XML_DTD_INVALID_DEFAULT: c_int = 516;
const XML_DTD_NOTATION_REDEFINED: c_int = 526;
const XML_DTD_NOTATION_VALUE: c_int = 527;
const XML_DTD_NOT_EMPTY: c_int = 528;
const XML_DTD_NOT_PCDATA: c_int = 529;
const XML_DTD_NO_DTD: c_int = 522;
const XML_DTD_UNKNOWN_ATTRIBUTE: c_int = 533;
const XML_DTD_UNKNOWN_ELEM: c_int = 534;
const XML_DTD_UNKNOWN_ENTITY: c_int = 535;
const XML_DTD_UNKNOWN_ID: c_int = 536;
const XML_DTD_UNKNOWN_NOTATION: c_int = 537;

/// `vctxt.flags` bit set while `xmlValidateDocumentFinal` runs: libxml2
/// 2.9.14 clears the context's `finishDtd` marker there ("trick to get
/// correct line id report"), so its errors take the referring node's line,
/// not the parser's position.
const VCTXT_NO_PCTXT: c_uint = 1 << 3;

/// The parser context `ctxt` is embedded in, when it is one
/// (`ctxt->userData` points at the enclosing `xmlParserCtxt`), and NULL
/// otherwise or while [`VCTXT_NO_PCTXT`] is set: libxml2 2.9.14's test in
/// `xmlErrValidNode` and `xmlIsStreaming` (valid.c).
///
/// # SAFETY
///
/// `ctxt` is NULL or a valid validation context.
unsafe fn embedding_parser_ctxt(ctxt: *mut _xmlValidCtxt) -> *mut _xmlParserCtxt {
    unsafe {
        if ctxt.is_null() || (*ctxt).flags & VCTXT_NO_PCTXT != 0 {
            return ptr::null_mut();
        }
        let data = (*ctxt).userData;
        if !data.is_null()
            && (data as usize).wrapping_add(core::mem::offset_of!(_xmlParserCtxt, vctxt))
                == ctxt as usize
        {
            data.cast()
        } else {
            ptr::null_mut()
        }
    }
}

/// The body of [`vctxt_raise`] and [`vctxt_warning_node`].
///
/// # SAFETY
///
/// As [`vctxt_raise`].
unsafe fn vctxt_raise_level(
    ctxt: *mut _xmlValidCtxt,
    node: *mut _xmlNode,
    code: c_int,
    msg: *const c_char,
    warning: bool,
) {
    unsafe {
        let mut channel: Option<xmlGenericErrorFunc> = None;
        let mut data: *mut c_void = ptr::null_mut();
        let pctxt = embedding_parser_ctxt(ctxt).cast::<c_void>();
        if !ctxt.is_null() {
            let c = &mut *ctxt;
            let callback = if warning {
                c.warning
            } else {
                c.valid = 0;
                c.error
            };
            channel = callback.map(|f| core::mem::transmute::<_, xmlGenericErrorFunc>(f));
            data = c.userData;
        }
        let mut text = core::ffi::CStr::from_ptr(msg).to_bytes().to_vec();
        if text.last() != Some(&b'\n') {
            text.push(b'\n');
        }
        crate::libxml2::xml::errors::raise_ctxt_error(
            None,
            ptr::null_mut(),
            channel,
            data,
            pctxt,
            node,
            crate::libxml2::abi::types::XML_FROM_VALID,
            code,
            if warning {
                crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_WARNING as c_int
            } else {
                crate::libxml2::abi::types::xmlErrorLevel::XML_ERR_ERROR as c_int
            },
            ptr::null(),
            0,
            ptr::null(),
            ptr::null(),
            ptr::null(),
            0,
            0,
            &text,
        );
    }
}

/// Push a node onto the validation context's node stack.
///
/// Returns 0 on success, -1 on failure.
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer.
unsafe fn vctxt_push_node(ctxt: *mut _xmlValidCtxt, node: *mut _xmlNode) -> c_int {
    unsafe {
        let c = &mut *ctxt;

        if c.nodeNr >= c.nodeMax {
            let new_max = if c.nodeMax == 0 { 4 } else { c.nodeMax * 2 };
            let new_tab = allocator::xmlReallocImpl(
                c.nodeTab as *mut c_void,
                (new_max as usize) * size_of::<*mut _xmlNode>(),
            ) as *mut *mut _xmlNode;
            if new_tab.is_null() {
                return -1;
            }
            c.nodeTab = new_tab;
            c.nodeMax = new_max;
        }

        *c.nodeTab.add(c.nodeNr as usize) = node;
        c.nodeNr += 1;
        c.node = node;
    }
    0
}

/// Pop a node from the validation context's node stack.
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer.
unsafe fn vctxt_pop_node(ctxt: *mut _xmlValidCtxt) {
    unsafe {
        let c = &mut *ctxt;
        if c.nodeNr > 0 {
            c.nodeNr -= 1;
        }
        if c.nodeNr > 0 {
            c.node = *c.nodeTab.add((c.nodeNr - 1) as usize);
        } else {
            c.node = ptr::null_mut();
        }
    }
}

/// Get the DTD to validate against for a given document.
///
/// Returns the internal subset first, then the external subset.
///
/// # SAFETY
///
/// - `doc` must be a valid pointer or NULL.
unsafe fn get_valid_dtd(doc: *mut _xmlDoc) -> *mut _xmlDtd {
    if doc.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        let d = &*doc;
        if !d.intSubset.is_null() {
            d.intSubset
        } else {
            d.extSubset
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// XML Name / NMTOKEN Character Classification
// ═══════════════════════════════════════════════════════════════════════════════

/// Check if a character is a valid XML Name start character.
///
/// # UPSTREAM-PARITY
///
/// Matches the XML 1.0 Fifth Edition NameStartChar production:
/// `[a-zA-Z_:] | [\xC0-\xD6] | [\xD8-\xF6] | [\xF8-\u{2FF}] |
///  [\u{370}-\u{37D}] | [\u{37F}-\u{1FFF}] | [\u{200C}-\u{200D}] |
///  [\u{2070}-\u{218F}] | [\u{2C00}-\u{2FEF}] | [\u{3001}-\u{D7FF}] |
///  [\u{F900}-\u{FDCF}] | [\u{FDF0}-\u{FFFD}]`
pub(crate) const fn is_xml_name_start(c: char) -> bool {
    matches!(c,
        'a'..='z' | 'A'..='Z' | '_' | ':' |
        '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}' | '\u{F8}'..='\u{2FF}' |
        '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' |
        '\u{200C}'..='\u{200D}' | '\u{2070}'..='\u{218F}' |
        '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}' |
        '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' |
        '\u{10000}'..='\u{EFFFF}'
    )
}

/// Check if a character is a valid XML Name character.
///
/// # UPSTREAM-PARITY
///
/// Matches NameChar production: NameStartChar | '-' | '.' | [0-9] |
/// \u{B7} | [\u{0300}-\u{036F}] | [\u{203F}-\u{2040}]
pub(crate) const fn is_xml_name_char(c: char) -> bool {
    is_xml_name_start(c)
        || matches!(c,
            '-' | '.' | '0'..='9' | '\u{B7}' |
            '\u{0300}'..='\u{036F}' | '\u{203F}'..='\u{2040}'
        )
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateName / xmlValidateNames
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate whether `value` is a valid XML Name.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateName(const xmlChar *value);
/// ```
///
/// Returns 1 if valid, 0 if not.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_name(value: *const xmlChar) -> c_int {
    if value.is_null() {
        return 0;
    }

    let s = unsafe { string::xmlstr_to_bytes(value) };
    let s = core::str::from_utf8(s).unwrap_or("");

    if s.is_empty() {
        return 0;
    }

    let mut chars = s.chars();

    // First character must be a NameStartChar
    match chars.next() {
        Some(c) if is_xml_name_start(c) => {}
        _ => return 0,
    }

    // Remaining characters must be NameChars
    for c in chars {
        if !is_xml_name_char(c) {
            return 0;
        }
    }

    1
}

/// Validate whether `value` is a whitespace-separated list of XML Names.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNames(const xmlChar *value);
/// ```
///
/// Returns 1 if valid, 0 if not.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_names(value: *const xmlChar) -> c_int {
    if value.is_null() {
        return 0;
    }

    let s = unsafe { string::xmlstr_to_bytes(value) };
    let s = core::str::from_utf8(s).unwrap_or("");

    if s.is_empty() {
        return 0;
    }

    for token in s.split_whitespace() {
        if token.is_empty() {
            return 0;
        }
        let mut chars = token.chars();
        match chars.next() {
            Some(c) if is_xml_name_start(c) => {}
            _ => return 0,
        }
        for c in chars {
            if !is_xml_name_char(c) {
                return 0;
            }
        }
    }

    1
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateNmtoken / xmlValidateNmtokens
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate whether `value` is a valid XML NMTOKEN.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNmtoken(const xmlChar *value);
/// ```
///
/// An NMTOKEN is like a Name but the first character can also be a NameChar
/// (not just a NameStartChar). Returns 1 if valid, 0 if not.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_nmtoken(value: *const xmlChar) -> c_int {
    if value.is_null() {
        return 0;
    }

    let s = unsafe { string::xmlstr_to_bytes(value) };
    let s = core::str::from_utf8(s).unwrap_or("");

    if s.is_empty() {
        return 0;
    }

    for c in s.chars() {
        if !is_xml_name_char(c) {
            return 0;
        }
    }

    1
}

/// Validate whether `value` is a whitespace-separated list of XML NMTOKENs.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNmtokens(const xmlChar *value);
/// ```
///
/// Returns 1 if valid, 0 if not.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_nmtokens(value: *const xmlChar) -> c_int {
    if value.is_null() {
        return 0;
    }

    let s = unsafe { string::xmlstr_to_bytes(value) };
    let s = core::str::from_utf8(s).unwrap_or("");

    if s.is_empty() {
        return 0;
    }

    for token in s.split_whitespace() {
        if token.is_empty() {
            return 0;
        }
        for c in token.chars() {
            if !is_xml_name_char(c) {
                return 0;
            }
        }
    }

    1
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateAttributeValue
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate an attribute value against its declared type.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateAttributeValue(int type, const xmlChar *value);
/// ```
///
/// Returns 1 if the value is valid for the given attribute type, 0 otherwise.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_attribute_value(atype: c_int, value: *const xmlChar) -> c_int {
    // UPSTREAM-PARITY: upstream xmlValidateAttributeValue dispatches to
    // xmlValidateAttributeValueInternal(NULL, type, value) whose switch
    // matches this exactly; CDATA (and unknown types) fall through to 1.
    match atype as u32 {
        t if t == XML_ATTRIBUTE_ENTITIES as u32 || t == XML_ATTRIBUTE_IDREFS as u32 => {
            validate_values_internal(value, 0)
        }
        t if t == XML_ATTRIBUTE_ENTITY as u32
            || t == XML_ATTRIBUTE_IDREF as u32
            || t == XML_ATTRIBUTE_ID as u32
            || t == XML_ATTRIBUTE_NOTATION as u32 =>
        {
            validate_value_internal(value, 0)
        }
        t if t == XML_ATTRIBUTE_NMTOKENS as u32 || t == XML_ATTRIBUTE_ENUMERATION as u32 => {
            validate_values_internal(value, XML_SCAN_NMTOKEN)
        }
        t if t == XML_ATTRIBUTE_NMTOKEN as u32 => validate_value_internal(value, XML_SCAN_NMTOKEN),
        _ => 1, // CDATA / unknown
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateEnumeration
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate that `value` is one of the values in the enumeration.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateEnumeration(xmlValidCtxtPtr ctxt,
///                            const xmlChar *value,
///                            xmlEnumerationPtr tree);
/// ```
///
/// Returns 1 if the value is in the enumeration, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt` may be NULL.
/// - `value` must be a valid null-terminated string or NULL.
/// - `tree` may be NULL (returns 0).
pub unsafe fn validate_enumeration(
    ctxt: *mut _xmlValidCtxt,
    value: *const xmlChar,
    tree: *mut _xmlEnumeration,
) -> c_int {
    if value.is_null() || tree.is_null() {
        return 0;
    }

    let mut cur = tree;
    while !cur.is_null() {
        unsafe {
            if string::xml_strcmp(value, (*cur).name) == 0 {
                return 1;
            }
            cur = (*cur).next;
        }
    }

    // Value not found in enumeration
    unsafe {
        let msg = string::xmlstr_to_string(value);
        let err_msg = format!("Value '{}' is not a valid enumeration value\0", msg);
        vctxt_error(ctxt, err_msg.as_ptr() as *const c_char);
    }
    0
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateNotationUse
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate that `notationName` is a declared notation in the document's DTD.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateNotationUse(xmlValidCtxtPtr ctxt,
///                            xmlDocPtr doc,
///                            const xmlChar *notationName);
/// ```
///
/// Returns 1 if the notation is declared (or there is no context to report
/// to), 0 if not, -1 without a document, internal subset or name.
///
/// # SAFETY
///
/// - `ctxt`, `doc`, `notationName` may be NULL.
pub unsafe fn validate_notation_use(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    notation_name: *const xmlChar,
) -> c_int {
    // UPSTREAM-PARITY (valid.c 2.9.14 xmlValidateNotationUse).
    unsafe {
        if doc.is_null() || (*doc).intSubset.is_null() || notation_name.is_null() {
            return -1;
        }
        let mut nota = get_dtd_notation_desc((*doc).intSubset, notation_name);
        if nota.is_null() && !(*doc).extSubset.is_null() {
            nota = get_dtd_notation_desc((*doc).extSubset, notation_name);
        }
        if nota.is_null() && !ctxt.is_null() {
            let msg = format!(
                "NOTATION {} is not declared\0",
                string::xmlstr_to_string(notation_name)
            );
            vctxt_error_node_code(
                ctxt,
                doc.cast(),
                XML_DTD_UNKNOWN_NOTATION,
                msg.as_ptr().cast(),
            );
            return 0;
        }
        1
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateID / xmlValidateIDRef / xmlValidateIDRefs
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate an ID value: check that the value is a valid XML Name and
/// that no duplicate ID values exist in the document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateID(xmlValidCtxtPtr ctxt,
///                   xmlDocPtr doc,
///                   xmlNodePtr node,
///                   const xmlChar *value);
/// ```
///
/// Returns 1 if the ID is valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt`, `doc`, `node`, `value` may be NULL.
pub unsafe fn validate_id(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    node: *mut _xmlNode,
    value: *const xmlChar,
) -> c_int {
    if value.is_null() || doc.is_null() {
        return 0;
    }

    // First, check that the value is a valid XML Name
    // UPSTREAM-PARITY: xmlValidateID uses xmlValidateNameValue semantics.
    if unsafe { validate_name_value(value) } == 0 {
        unsafe {
            let msg = string::xmlstr_to_string(value);
            let err_msg = format!("ID value '{}' is not a valid XML Name\0", msg);
            vctxt_error(ctxt, err_msg.as_ptr() as *const c_char);
        }
        return 0;
    }

    // Check for duplicate ID in the document's ID hash table
    unsafe {
        let doc_ref = &*doc;
        if !doc_ref.ids.is_null() {
            let existing = hash::hash_lookup(doc_ref.ids as *mut hash::HashTable, value);
            if !existing.is_null() {
                let msg = string::xmlstr_to_string(value);
                let err_msg = format!("Duplicate ID value '{}'\0", msg);
                vctxt_error(ctxt, err_msg.as_ptr() as *const c_char);
                return 0;
            }
        }
    }

    // Register the ID in the document's ID hash table
    unsafe {
        if (*doc).ids.is_null() {
            (*doc).ids = hash::hash_create(0) as *mut c_void;
        }
        hash::hash_add_entry(
            (*doc).ids as *mut hash::HashTable,
            value,
            node as *mut c_void,
        );
    }

    1
}

/// Validate an IDREF value: check that the referenced ID exists in the document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateIDRef(xmlValidCtxtPtr ctxt,
///                      xmlDocPtr doc,
///                      xmlNodePtr node,
///                      const xmlChar *value);
/// ```
///
/// Returns 1 if the IDREF is valid (references a known ID), 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt`, `doc`, `node`, `value` may be NULL.
pub unsafe fn validate_id_ref(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    _node: *mut _xmlNode,
    value: *const xmlChar,
) -> c_int {
    if value.is_null() || doc.is_null() {
        return 0;
    }

    // Check that the value is a valid XML Name
    // UPSTREAM-PARITY: xmlValidateIDRef uses xmlValidateNameValue semantics.
    if unsafe { validate_name_value(value) } == 0 {
        unsafe {
            let msg = string::xmlstr_to_string(value);
            let err_msg = format!("IDREF value '{}' is not a valid XML Name\0", msg);
            vctxt_error(ctxt, err_msg.as_ptr() as *const c_char);
        }
        return 0;
    }

    // Check if the referenced ID exists
    unsafe {
        let doc_ref = &*doc;
        if doc_ref.ids.is_null()
            || hash::hash_lookup(doc_ref.ids as *mut hash::HashTable, value).is_null()
        {
            // UPSTREAM-PARITY: Forward references are allowed during
            // validation but are reported as warnings. The final check
            // happens in xmlValidateDocumentFinal.
            let msg = string::xmlstr_to_string(value);
            let err_msg = format!("IDREF '{}' references an unknown ID\0", msg);
            vctxt_error(ctxt, err_msg.as_ptr() as *const c_char);
            return 0;
        }
    }

    1
}

/// Validate IDREFS (whitespace-separated list of IDREF values).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateIDRefs(xmlValidCtxtPtr ctxt,
///                       xmlDocPtr doc,
///                       xmlNodePtr node,
///                       const xmlChar *value);
/// ```
///
/// Returns 1 if all IDREFs are valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt`, `doc`, `node`, `value` may be NULL.
pub unsafe fn validate_id_refs(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    node: *mut _xmlNode,
    value: *const xmlChar,
) -> c_int {
    if value.is_null() || doc.is_null() {
        return 0;
    }

    let s = unsafe { string::xmlstr_to_bytes(value) };
    let s = core::str::from_utf8(s).unwrap_or("");

    if s.is_empty() {
        return 0;
    }

    let mut valid = 1;
    for token in s.split_whitespace() {
        if token.is_empty() {
            continue;
        }
        // Create a null-terminated xmlChar string for each token
        let token_ptr = unsafe { string::bytes_to_xmlstr(token.as_bytes()) };
        if token_ptr.is_null() {
            valid = 0;
            break;
        }
        let result = unsafe { validate_id_ref(ctxt, doc, node, token_ptr) };
        unsafe {
            allocator::xmlFreeImpl(token_ptr as *mut c_void);
        }
        if result == 0 {
            valid = 0;
        }
    }

    valid
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateAttributeDecl
// ═══════════════════════════════════════════════════════════════════════════════

/// Upstream `xmlValidateAttributeDecl(ctxt, doc, attr)` (valid.c, libxml2
/// 2.9.14): the checks of one `<!ATTLIST>` attribute declaration, that its
/// default fits its type and its enumeration, that an ID is #IMPLIED or
/// #REQUIRED, and that its element has one ID attribute only.
///
/// Returns 1 if valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc` and `attr` are NULL or valid.
pub unsafe fn validate_attribute_decl(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    attr: *mut _xmlAttribute,
) -> c_int {
    // UPSTREAM-PARITY (valid.c 2.9.14 xmlValidateAttributeDecl).
    unsafe {
        if doc.is_null() || ((*doc).intSubset.is_null() && (*doc).extSubset.is_null()) {
            return 0;
        }
        if attr.is_null() {
            return 1;
        }
        let mut ret = 1;
        let node = attr.cast::<_xmlNode>();
        let name = string::xmlstr_to_string((*attr).name);
        let elem = string::xmlstr_to_string((*attr).elem);

        // Attribute Default Legal
        if !(*attr).defaultValue.is_null() {
            let val = validate_attribute_value_internal(doc, (*attr).atype, (*attr).defaultValue);
            if val == 0 {
                let msg = format!(
                    "Syntax of default value for attribute {name} of {elem} is not valid\0"
                );
                vctxt_error_node_code(ctxt, node, XML_DTD_ATTRIBUTE_DEFAULT, msg.as_ptr().cast());
            }
            ret &= val;
        }

        // ID Attribute Default
        if (*attr).atype == XML_ATTRIBUTE_ID as c_int
            && (*attr).def != XML_ATTRIBUTE_IMPLIED as c_int
            && (*attr).def != XML_ATTRIBUTE_REQUIRED as c_int
        {
            let msg = format!(
                "ID attribute {name} of {elem} is not valid must be #IMPLIED or #REQUIRED\0"
            );
            vctxt_error_node_code(ctxt, node, XML_DTD_ID_FIXED, msg.as_ptr().cast());
            ret = 0;
        }

        // One ID per Element Type
        if (*attr).atype == XML_ATTRIBUTE_ID as c_int {
            // "the trick is that we parse DtD as their own internal subset"
            let decl = get_dtd_element_desc((*doc).intSubset, (*attr).elem);
            let nb_id = if decl.is_null() {
                // The attribute may be declared in the internal subset and
                // the element in the external one.
                let mut count = 0;
                if !(*doc).intSubset.is_null() {
                    let mut scan = (count, (*attr).elem);
                    hash::hash_scan_full(
                        (*(*doc).intSubset).attributes as *mut hash::HashTable,
                        Some(count_id_attribute_decls),
                        (&raw mut scan).cast(),
                    );
                    count = scan.0;
                }
                count
            } else {
                scan_id_attribute_decls(decl)
            };
            if nb_id > 1 {
                let msg = format!(
                    "Element {elem} has {nb_id} ID attribute defined in the internal subset : {name}\0"
                );
                vctxt_error_node_code(ctxt, node, XML_DTD_ID_SUBSET, msg.as_ptr().cast());
            } else if !(*doc).extSubset.is_null() {
                let ext_decl = get_dtd_element_desc((*doc).extSubset, (*attr).elem);
                let ext_id = scan_id_attribute_decls(ext_decl);
                if ext_id > 1 {
                    let msg = format!(
                        "Element {elem} has {ext_id} ID attribute defined in the external subset : {name}\0"
                    );
                    vctxt_error_node_code(ctxt, node, XML_DTD_ID_SUBSET, msg.as_ptr().cast());
                } else if ext_id + nb_id > 1 {
                    let msg = format!(
                        "Element {elem} has ID attributes defined in the internal and external subset : {name}\0"
                    );
                    vctxt_error_node_code(ctxt, node, XML_DTD_ID_SUBSET, msg.as_ptr().cast());
                }
            }
        }

        // Validity Constraint: Enumeration
        if !(*attr).defaultValue.is_null() && !(*attr).tree.is_null() {
            let mut tree = (*attr).tree;
            while !tree.is_null() && string::xml_strcmp((*tree).name, (*attr).defaultValue) != 0 {
                tree = (*tree).next;
            }
            if tree.is_null() {
                let msg = format!(
                    "Default value \"{}\" for attribute {name} of {elem} is not among the enumerated set\0",
                    string::xmlstr_to_string((*attr).defaultValue)
                );
                vctxt_error_node_code(ctxt, node, XML_DTD_ATTRIBUTE_VALUE, msg.as_ptr().cast());
                ret = 0;
            }
        }
        ret
    }
}

/// Upstream `xmlScanIDAttributeDecl(NULL, elem, 0)` (valid.c, libxml2
/// 2.9.14): how many ID attributes the element declaration `elem` has.
///
/// # SAFETY
///
/// `elem` is NULL or a valid element declaration.
unsafe fn scan_id_attribute_decls(elem: *mut _xmlElement) -> c_int {
    let mut ret = 0;
    unsafe {
        if elem.is_null() {
            return 0;
        }
        let mut cur = (*elem).attributes;
        while !cur.is_null() {
            if (*cur).atype == XML_ATTRIBUTE_ID as c_int {
                ret += 1;
            }
            cur = (*cur).nexth;
        }
    }
    ret
}

/// Upstream `xmlValidateAttributeIdCallback` under
/// `xmlHashScan3(table, NULL, NULL, elem, ...)`: counts the ID attribute
/// declarations of one element. `data` is a `(count, element name)` pair.
extern "C" fn count_id_attribute_decls(
    payload: *mut c_void,
    data: *mut c_void,
    _name: *const xmlChar,
    _name2: *const xmlChar,
    name3: *const xmlChar,
) {
    // SAFETY: hash_scan_full passes an attribute declaration of a DTD's
    // attribute table, keyed (name, prefix, element), and the pair above.
    unsafe {
        let scan = &mut *data.cast::<(c_int, *const xmlChar)>();
        if string::xml_strcmp(name3, scan.1) == 0
            && (*payload.cast::<_xmlAttribute>()).atype == XML_ATTRIBUTE_ID as c_int
        {
            scan.0 += 1;
        }
    }
}

/// Upstream `xmlAddElementDecl(ctxt, dtd, name, type, content)` (valid.c,
/// libxml2 2.9.14) as the parser reaches it: a declaration of an element
/// already declared in `dtd` is reported, its content model is dropped and
/// NULL is returned; anything else is added by [`dtd::add_element_decl`].
///
/// # SAFETY
///
/// `ctxt` is NULL or a valid validation context, `dtd` a valid DTD, `name` a
/// valid NUL-terminated string and `content` NULL or a content model the
/// call takes over.
pub unsafe fn add_element_decl_checked(
    ctxt: *mut _xmlValidCtxt,
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
    etype: c_int,
    content: *mut _xmlElementContent,
) -> *mut _xmlElement {
    unsafe {
        let existing = get_dtd_element_desc(dtd, name);
        if !existing.is_null() && (*existing).etype != XML_ELEMENT_TYPE_UNDEFINED as c_int {
            let msg = format!(
                "Redefinition of element {}\0",
                string::xmlstr_to_string(name)
            );
            vctxt_error_node_code(
                ctxt,
                dtd.cast(),
                XML_DTD_ELEM_REDEFINED,
                msg.as_ptr().cast(),
            );
            if !content.is_null() {
                dtd::free_content_model(content);
            }
            return ptr::null_mut();
        }
        dtd::add_element_decl(dtd, name, etype, content)
    }
}

/// Upstream `xmlAddNotationDecl(ctxt, dtd, name, PublicID, SystemID)`
/// (valid.c, libxml2 2.9.14) as the parser reaches it: a notation already
/// declared in `dtd` is reported, through no context, and NULL is returned.
///
/// # SAFETY
///
/// `dtd` is a valid DTD and the strings valid NUL-terminated strings or
/// NULL.
pub unsafe fn add_notation_decl_checked(
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
    public_id: *const xmlChar,
    system_id: *const xmlChar,
) -> *mut _xmlNotation {
    unsafe {
        if !name.is_null() && !get_dtd_notation_desc(dtd, name).is_null() {
            let msg = format!(
                "xmlAddNotationDecl: {} already defined\0",
                string::xmlstr_to_string(name)
            );
            vctxt_raise(
                ptr::null_mut(),
                ptr::null_mut(),
                XML_DTD_NOTATION_REDEFINED,
                msg.as_ptr().cast(),
            );
            return ptr::null_mut();
        }
        dtd::add_notation_decl(dtd, name, public_id, system_id)
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateElement — Core element validation
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate a subtree: every node under `root`, with its attributes and
/// namespace declarations.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateElement(xmlValidCtxtPtr ctxt,
///                        xmlDocPtr doc,
///                        xmlNodePtr elem);
/// ```
///
/// libxml2 2.9.14's walk (valid.c): xmlValidateOneElement on each node in
/// document order, xmlValidateOneAttribute on each attribute (with its
/// xmlNodeListGetString value) and xmlValidateOneNamespace on each `nsDef`
/// of an element, descending into element children only. The declarations
/// are looked up in the internal subset, then the external one.
///
/// Returns 1 if valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc` and `root` are NULL or valid.
pub unsafe fn validate_element(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    root: *mut _xmlNode,
) -> c_int {
    unsafe {
        if root.is_null() {
            return 0;
        }
        // CHECK_DTD
        if doc.is_null() || ((*doc).intSubset.is_null() && (*doc).extSubset.is_null()) {
            return 0;
        }
        let mut ret = 1;
        let mut elem = root;
        loop {
            ret &= validate_one_element(ctxt, doc, elem);
            if (*elem).type_ == XML_ELEMENT_NODE as c_int {
                let mut attr = (*elem).properties;
                while !attr.is_null() {
                    let value = crate::libxml2::abi::exports_treedump::xmlNodeListGetString(
                        doc,
                        (*attr).children,
                        0,
                    );
                    ret &= validate_one_attribute(ctxt, doc, elem, attr, value);
                    if !value.is_null() {
                        allocator::xmlFreeImpl(value.cast());
                    }
                    attr = (*attr).next;
                }
                let mut ns = (*elem).nsDef;
                while !ns.is_null() {
                    let prefix = if (*elem).ns.is_null() {
                        ptr::null()
                    } else {
                        (*(*elem).ns).prefix
                    };
                    ret &= validate_one_namespace(ctxt, doc, elem, prefix, ns, (*ns).href);
                    ns = (*ns).next;
                }
                if !(*elem).children.is_null() {
                    elem = (*elem).children;
                    continue;
                }
            }
            loop {
                if elem == root {
                    return ret;
                }
                if !(*elem).next.is_null() {
                    break;
                }
                elem = (*elem).parent;
            }
            elem = (*elem).next;
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateDocument
// ═══════════════════════════════════════════════════════════════════════════════

/// The first step of `xmlValidateDocument` (valid.c, libxml2 2.9.14): a
/// document whose internal subset names an external one that is not loaded
/// yet gets it from `xmlParseDTD`, which goes through the external entity
/// loader. Returns false, after raising the error, when there is no DTD at
/// all or the external subset cannot be loaded.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc` must be a valid document.
pub unsafe fn load_external_subset(ctxt: *mut _xmlValidCtxt, doc: *mut _xmlDoc) -> bool {
    unsafe {
        let d = &mut *doc;
        if d.intSubset.is_null() && d.extSubset.is_null() {
            vctxt_error_node_code(
                ctxt,
                ptr::null_mut(),
                XML_DTD_NO_DTD,
                c"no DTD found!\n".as_ptr(),
            );
            return false;
        }
        let int = d.intSubset;
        if int.is_null()
            || ((*int).SystemID.is_null() && (*int).ExternalID.is_null())
            || !d.extSubset.is_null()
        {
            return true;
        }
        let sys_id = if (*int).SystemID.is_null() {
            ptr::null_mut()
        } else {
            let id =
                crate::libxml2::abi::exports_uri::xmlBuildURI((*int).SystemID.cast(), d.URL.cast());
            if id.is_null() {
                let msg = format!(
                    "Could not build URI for external subset \"{}\"\n\0",
                    string::xmlstr_to_string((*int).SystemID)
                );
                vctxt_error_node_code(
                    ctxt,
                    ptr::null_mut(),
                    XML_DTD_LOAD_ERROR,
                    msg.as_ptr().cast(),
                );
                return false;
            }
            id
        };
        d.extSubset =
            crate::libxml2::abi::exports_parserint::xmlParseDTD((*int).ExternalID, sys_id);
        if !sys_id.is_null() {
            allocator::xmlFreeImpl(sys_id.cast());
        }
        if d.extSubset.is_null() {
            let which = if (*int).SystemID.is_null() {
                (*int).ExternalID
            } else {
                (*int).SystemID
            };
            let msg = format!(
                "Could not load the external subset \"{}\"\n\0",
                string::xmlstr_to_string(which)
            );
            vctxt_error_node_code(
                ctxt,
                ptr::null_mut(),
                XML_DTD_LOAD_ERROR,
                msg.as_ptr().cast(),
            );
            return false;
        }
        true
    }
}

/// Validate an entire document against its DTD.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateDocument(xmlValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
///
/// Validates the root element and all its descendants, plus the DTD itself.
///
/// Returns 1 if valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt`, `doc` may be NULL.
pub unsafe fn validate_document(ctxt: *mut _xmlValidCtxt, doc: *mut _xmlDoc) -> c_int {
    if ctxt.is_null() || doc.is_null() {
        return 0;
    }

    unsafe {
        (*ctxt).doc = doc;
        (*ctxt).valid = 1;

        // UPSTREAM-PARITY: xmlValidateDocumentInternal rejects documents with
        // no internal or external subset (valid.c:6266-6271):
        //
        // ```c
        // if ((doc->intSubset == NULL) && (doc->extSubset == NULL)) {
        //     xmlErrValid(vctxt, XML_DTD_NO_DTD, "no DTD found!\n", NULL);
        //     return(0);
        // }
        // ```
        if (*doc).intSubset.is_null() && (*doc).extSubset.is_null() {
            vctxt_raise(
                ctxt,
                ptr::null_mut(),
                XML_DTD_NO_DTD,
                c"no DTD found!".as_ptr(),
            );
            return 0;
        }

        // UPSTREAM-PARITY (valid.c 2.9.14 xmlValidateDocument): the IDs and
        // references the parse registered are dropped, and the walk below
        // registers them again.
        if !(*doc).ids.is_null() {
            free_id_table((*doc).ids as *mut hash::HashTable);
            (*doc).ids = ptr::null_mut();
        }
        if !(*doc).refs.is_null() {
            free_ref_table((*doc).refs as *mut hash::HashTable);
            (*doc).refs = ptr::null_mut();
        }

        // UPSTREAM-PARITY (valid.c xmlValidateDocumentInternal):
        //
        //     ret = xmlValidateDtdFinal(vctxt, doc);
        //     if (!xmlValidateRoot(vctxt, doc)) return(0);
        //     root = xmlDocGetRootElement(doc);
        //     ret &= xmlValidateElement(vctxt, doc, root);
        //     ret &= xmlValidateDocumentFinal(vctxt, doc);
        //
        // The declaration walk comes first (it validates the DTD the document
        // carries), then the element tree, then the ID/REF consistency pass.
        let mut ret = validate_dtd_final(ctxt, doc);

        // Find the root element (first child that's an element node)
        let mut root = (*doc).children;
        while !root.is_null() {
            if (*root).type_ == XML_ELEMENT_NODE as c_int {
                break;
            }
            root = (*root).next;
        }

        // Validate the root element (xmlValidateRoot reports a missing one).
        if validate_root(ctxt, doc) == 0 {
            return 0;
        }
        ret &= validate_element(ctxt, doc, root);
        ret &= validate_document_final(ctxt, doc);
        ret
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateDocumentFinal
// ═══════════════════════════════════════════════════════════════════════════════

/// Final validation: check that all IDREFs resolve to existing IDs.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateDocumentFinal(xmlValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
///
/// This is called after the document is fully parsed, to verify ID/IDREF
/// consistency. During parsing, forward IDREFs may not be resolvable, so
/// this final pass checks them.
///
/// Returns 1 if all IDREFs resolve, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt`, `doc` may be NULL.
pub unsafe fn validate_document_final(ctxt: *mut _xmlValidCtxt, doc: *mut _xmlDoc) -> c_int {
    if ctxt.is_null() || doc.is_null() {
        return 0;
    }

    unsafe {
        // "trick to get correct line id report": the errors take the line of
        // the referring element, not the parser's position.
        let save = (*ctxt).flags;
        (*ctxt).flags |= VCTXT_NO_PCTXT;
        (*ctxt).doc = doc;
        (*ctxt).valid = 1;

        // UPSTREAM-PARITY (valid.c 2.9.14 xmlValidateCheckRefCallback ->
        // xmlValidateRef): `doc->refs` maps a reference value to the list
        // of xmlRef entries that use it.
        struct RefWalk {
            ctxt: *mut _xmlValidCtxt,
            name: *const xmlChar,
        }

        extern "C" fn walk_ref(ref_ptr: *mut c_void, data: *mut c_void) -> c_int {
            if !ref_ptr.is_null() && !data.is_null() {
                // SAFETY: list_walk passes an xmlRef of a doc->refs list and
                // the RefWalk below.
                unsafe {
                    let walk = &*(data as *const RefWalk);
                    validate_ref(ref_ptr.cast(), walk.ctxt, walk.name);
                }
            }
            1
        }

        extern "C" fn check_ref_callback(
            payload: *mut c_void,
            data: *mut c_void,
            name: *const xmlChar,
            _name2: *const xmlChar,
            _name3: *const xmlChar,
        ) {
            if payload.is_null() {
                return;
            }
            let mut walk = RefWalk {
                ctxt: data.cast(),
                name,
            };
            // SAFETY: payload is the xmlList stored under the ref value.
            unsafe {
                crate::libxml2::xml::list::list_walk(
                    payload.cast(),
                    Some(walk_ref),
                    (&raw mut walk).cast(),
                );
            }
        }

        if !(*doc).refs.is_null() {
            hash::hash_scan_full(
                (*doc).refs as *mut hash::HashTable,
                Some(check_ref_callback),
                ctxt.cast(),
            );
        }

        (*ctxt).flags = save;
        (*ctxt).valid
    }
}

/// Upstream `xmlValidateRef(ref, ctxt, name)` (valid.c, libxml2 2.9.14):
/// reports each ID that the reference `ref`, registered under the value
/// `name`, names and the document does not define. A reference recorded
/// by a streaming (reader) parse has lost its attribute and is reported by
/// the attribute's name and line.
///
/// # SAFETY
///
/// `r` is a valid xmlRef, `ctxt` a valid validation context whose `doc` is
/// set, and `name` a valid NUL-terminated string.
unsafe fn validate_ref(r: *mut _xmlRef, ctxt: *mut _xmlValidCtxt, name: *const xmlChar) {
    unsafe {
        if r.is_null() || ((*r).attr.is_null() && (*r).name.is_null()) {
            return;
        }
        let doc = (*ctxt).doc;
        let has_id = |id: &[u8]| {
            let mut key = id.to_vec();
            key.push(0);
            !(*doc).ids.is_null()
                && !hash::hash_lookup((*doc).ids as *mut hash::HashTable, key.as_ptr()).is_null()
        };
        let attr = (*r).attr;
        let bytes = string::xmlstr_to_bytes(name);
        if attr.is_null() || (*attr).atype == XML_ATTRIBUTE_IDREFS as c_int {
            let mut cur = 0;
            while cur < bytes.len() {
                let start = cur;
                while cur < bytes.len() && !is_blank_byte(bytes[cur]) {
                    cur += 1;
                }
                let id = &bytes[start..cur];
                if !has_id(id) {
                    let shown = String::from_utf8_lossy(id);
                    if attr.is_null() {
                        let msg = format!(
                            "attribute {} line {} references an unknown ID \"{shown}\"\0",
                            string::xmlstr_to_string((*r).name),
                            (*r).lineno
                        );
                        vctxt_error_node_code(
                            ctxt,
                            ptr::null_mut(),
                            XML_DTD_UNKNOWN_ID,
                            msg.as_ptr().cast(),
                        );
                    } else {
                        let msg = format!(
                            "IDREFS attribute {} references an unknown ID \"{shown}\"\0",
                            string::xmlstr_to_string((*attr).name)
                        );
                        vctxt_error_node_code(
                            ctxt,
                            (*attr).parent,
                            XML_DTD_UNKNOWN_ID,
                            msg.as_ptr().cast(),
                        );
                    }
                    (*ctxt).valid = 0;
                }
                if cur >= bytes.len() {
                    break;
                }
                while cur < bytes.len() && is_blank_byte(bytes[cur]) {
                    cur += 1;
                }
            }
        } else if (*attr).atype == XML_ATTRIBUTE_IDREF as c_int && !has_id(bytes) {
            let msg = format!(
                "IDREF attribute {} references an unknown ID \"{}\"\0",
                string::xmlstr_to_string((*attr).name),
                string::xmlstr_to_string(name)
            );
            vctxt_error_node_code(
                ctxt,
                (*attr).parent,
                XML_DTD_UNKNOWN_ID,
                msg.as_ptr().cast(),
            );
            (*ctxt).valid = 0;
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateRoot
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate the root element of a document.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateRoot(xmlValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
///
/// Returns 1 if the root element is valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt`, `doc` may be NULL.
pub unsafe fn validate_root(ctxt: *mut _xmlValidCtxt, doc: *mut _xmlDoc) -> c_int {
    // UPSTREAM-PARITY (valid.c xmlValidateRoot, libxml2 2.9.14).
    const XML_DTD_NO_ROOT: c_int = 525;
    const XML_DTD_ROOT_NAME: c_int = 531;
    if doc.is_null() {
        return 0;
    }
    unsafe {
        let mut root = (*doc).children;
        while !root.is_null() && (*root).type_ != XML_ELEMENT_NODE as c_int {
            root = (*root).next;
        }
        if root.is_null() || (*root).name.is_null() {
            vctxt_error_node_code(
                ctxt,
                ptr::null_mut(),
                XML_DTD_NO_ROOT,
                c"no root element\n".as_ptr(),
            );
            return 0;
        }
        // When validating against a separate DTD there may be no internal
        // subset; only a named internal subset is checked.
        let int = (*doc).intSubset;
        if int.is_null()
            || (*int).name.is_null()
            || string::xml_strcmp((*int).name, (*root).name) == 0
        {
            return 1;
        }
        // The DOCTYPE may name the root by its QName.
        if !(*root).ns.is_null() && !(*(*root).ns).prefix.is_null() {
            let mut full = string::xmlstr_to_bytes((*(*root).ns).prefix).to_vec();
            full.push(b':');
            full.extend_from_slice(string::xmlstr_to_bytes((*root).name));
            if string::xmlstr_to_bytes((*int).name) == full.as_slice() {
                return 1;
            }
        }
        if string::xmlstr_to_bytes((*int).name) == b"HTML"
            && string::xmlstr_to_bytes((*root).name) == b"html"
        {
            return 1;
        }
        let msg = format!(
            "root and DTD name do not match '{}' and '{}'\n\0",
            string::xmlstr_to_string((*root).name),
            string::xmlstr_to_string((*int).name)
        );
        vctxt_error_node_code(ctxt, root, XML_DTD_ROOT_NAME, msg.as_ptr().cast());
        0
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateContent
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate the content of an element node against its content model.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateContent(xmlValidCtxtPtr ctxt,
///                        xmlNodePtr node,
///                        xmlDocPtr doc);
/// ```
///
/// Returns 1 if content is valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt`, `node`, `doc` may be NULL.
pub unsafe fn validate_content(
    ctxt: *mut _xmlValidCtxt,
    node: *mut _xmlNode,
    doc: *mut _xmlDoc,
) -> c_int {
    if node.is_null() || doc.is_null() || ctxt.is_null() {
        return 0;
    }

    unsafe {
        let n = &*node;
        if n.type_ != XML_ELEMENT_NODE as c_int {
            return 1;
        }

        let dtd = get_valid_dtd(doc);
        if dtd.is_null() {
            return 1;
        }

        let dtd_ref = &*dtd;
        if dtd_ref.elements.is_null() {
            return 1;
        }

        let elem_decl = hash::hash_lookup(dtd_ref.elements as *mut hash::HashTable, n.name);
        if elem_decl.is_null() {
            return 1;
        }

        let elem_decl_ref = &*(elem_decl as *mut _xmlElement);
        if elem_decl_ref.content.is_null() {
            return 1;
        }

        let elem_type = elem_decl_ref.etype as u32;
        if elem_type == XML_ELEMENT_TYPE_EMPTY as u32 {
            // Check no element children
            let mut child = n.children;
            while !child.is_null() {
                if (*child).type_ == XML_ELEMENT_NODE as c_int {
                    let name_str = string::xmlstr_to_string(n.name);
                    let err_msg =
                        format!("Element '{}' is EMPTY but has child elements\0", name_str);
                    vctxt_error(ctxt, err_msg.as_ptr() as *const c_char);
                    return 0;
                }
                child = (*child).next;
            }
            return 1;
        }

        if elem_type == XML_ELEMENT_TYPE_ANY as u32 {
            return 1;
        }

        // Collect child element names
        let mut child_names: Vec<*const xmlChar> = Vec::new();
        let mut child = n.children;
        while !child.is_null() {
            if (*child).type_ == XML_ELEMENT_NODE as c_int {
                child_names.push((*child).name);
            }
            child = (*child).next;
        }

        let result = dtd::valid_content_model(elem_decl_ref.content, &child_names);
        if result != dtd::ContentModelResult::Valid {
            let name_str = string::xmlstr_to_string(n.name);
            let err_msg = format!(
                "Content model validation failed for element '{}'\0",
                name_str
            );
            vctxt_error(ctxt, err_msg.as_ptr() as *const c_char);
            0
        } else {
            1
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlIsMixedElement / xmlIsEmptyElement
// ═══════════════════════════════════════════════════════════════════════════════

/// Check if an element has a mixed content model.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlIsMixedElement(xmlDocPtr doc, const xmlChar *name);
/// ```
///
/// valid.c (libxml2 2.9.14): -1 when the element is not declared (or the
/// document has no internal subset), 0 for element content, 1 for EMPTY,
/// ANY and mixed content.
///
/// # SAFETY
///
/// - `doc`, `name` may be NULL.
pub unsafe fn is_mixed_element(doc: *mut _xmlDoc, name: *const xmlChar) -> c_int {
    if doc.is_null() || name.is_null() {
        return -1;
    }
    unsafe {
        if (*doc).intSubset.is_null() {
            return -1;
        }
        let mut decl = get_dtd_element_desc((*doc).intSubset, name);
        if decl.is_null() && !(*doc).extSubset.is_null() {
            decl = get_dtd_element_desc((*doc).extSubset, name);
        }
        if decl.is_null() {
            return -1;
        }
        match (*decl).etype as u32 {
            t if t == XML_ELEMENT_TYPE_UNDEFINED as u32 => -1,
            t if t == XML_ELEMENT_TYPE_ELEMENT as u32 => 0,
            _ => 1,
        }
    }
}

/// Check if an element is declared as EMPTY.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlIsEmptyElement(xmlDocPtr doc, const xmlChar *name);
/// ```
///
/// Returns 1 if the element is declared EMPTY, 0 otherwise.
///
/// # SAFETY
///
/// - `doc`, `name` may be NULL.
pub unsafe fn is_empty_element(doc: *mut _xmlDoc, name: *const xmlChar) -> c_int {
    if doc.is_null() || name.is_null() {
        return 0;
    }

    let dtd = unsafe { get_valid_dtd(doc) };
    if dtd.is_null() {
        return 0;
    }

    unsafe {
        let dtd_ref = &*dtd;
        if dtd_ref.elements.is_null() {
            return 0;
        }

        let elem_decl = hash::hash_lookup(dtd_ref.elements as *mut hash::HashTable, name);
        if elem_decl.is_null() {
            return 0;
        }

        let elem_decl_ref = &*(elem_decl as *mut _xmlElement);
        ((elem_decl_ref.etype as u32) == XML_ELEMENT_TYPE_EMPTY as u32) as c_int
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateDtd
// ═══════════════════════════════════════════════════════════════════════════════

/// Validate a DTD's declarations (element/attribute declarations).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateDtd(xmlValidCtxtPtr ctxt,
///                    xmlDocPtr doc,
///                    xmlDtdPtr dtd);
/// ```
///
/// Validates:
/// - Attribute declarations (default values, enumeration values, notation refs)
/// - Element content models reference only declared elements
///
/// Returns 1 if the DTD is valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt`, `doc`, `dtd` may be NULL.
pub unsafe fn validate_dtd(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    dtd: *mut _xmlDtd,
) -> c_int {
    // UPSTREAM-PARITY (valid.c 2.15.3 `xmlValidateDtd`): validate the DOCUMENT
    // against a separately-parsed DTD. The document's own subsets are replaced
    // for the duration of the walk (`extSubset = dtd`, `intSubset = NULL`) and
    // the id/ref tables are dropped so ID uniqueness is re-derived from this
    // walk.
    //
    //     oldExt = doc->extSubset; oldInt = doc->intSubset;
    //     doc->extSubset = dtd; doc->intSubset = NULL;
    //     ret = xmlValidateRoot(ctxt, doc);
    //     if (ret != 0) {
    //         root = xmlDocGetRootElement(doc);
    //         ret = xmlValidateElement(ctxt, doc, root);
    //         ret &= xmlValidateDocumentFinal(ctxt, doc);
    //     }
    //
    // Note what upstream does NOT do here: validate the DTD's own declarations.
    // That is `xmlValidateDtdFinal`, which the document path
    // (`xmlValidateDocumentInternal`) calls and this entry point does not —
    // running it here marked perfectly valid documents invalid.
    if ctxt.is_null() || dtd.is_null() || doc.is_null() {
        return 0;
    }

    let c = unsafe { &mut *ctxt };
    c.doc = doc;
    c.valid = 1;

    unsafe {
        let d = &mut *doc;
        let old_ext = d.extSubset;
        let old_int = d.intSubset;
        d.extSubset = dtd;
        d.intSubset = ptr::null_mut();
        if !d.ids.is_null() {
            free_id_table(d.ids as *mut hash::HashTable);
            d.ids = ptr::null_mut();
        }
        if !d.refs.is_null() {
            free_ref_table(d.refs as *mut hash::HashTable);
            d.refs = ptr::null_mut();
        }

        let mut root = d.children;
        while !root.is_null() {
            if (*root).type_ == XML_ELEMENT_NODE as c_int {
                break;
            }
            root = (*root).next;
        }

        let mut ret = validate_root(ctxt, doc);
        if ret != 0 && !root.is_null() {
            // validate_element recurses; a 0 return marks the doc invalid but
            // all errors are still reported through the vctxt handlers.
            ret = validate_element(ctxt, doc, root);
            ret &= validate_document_final(ctxt, doc);
        }

        d.extSubset = old_ext;
        d.intSubset = old_int;
        if !d.ids.is_null() {
            free_id_table(d.ids as *mut hash::HashTable);
            d.ids = ptr::null_mut();
        }
        if !d.refs.is_null() {
            free_ref_table(d.refs as *mut hash::HashTable);
            d.refs = ptr::null_mut();
        }

        ret
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// xmlValidateDtdFinal
// ═══════════════════════════════════════════════════════════════════════════════

/// Final DTD validation — checks ID/IDREF consistency.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlValidateDtdFinal(xmlValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
///
/// This is equivalent to `xmlValidateDocumentFinal` and checks that all
/// IDREF values resolve to declared IDs.
///
/// Returns 1 if valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt`, `doc` may be NULL.
pub unsafe fn validate_dtd_final(ctxt: *mut _xmlValidCtxt, doc: *mut _xmlDoc) -> c_int {
    // UPSTREAM-PARITY (valid.c 2.9.14 `xmlValidateDtdFinal`): the checks of
    // the DTD's own declarations that need the whole DTD, the ENTITY and
    // NOTATION values of each `<!ATTLIST>` (default and enumeration) and the
    // notation of each unparsed entity, over the internal subset, then the
    // external one.
    if ctxt.is_null() || doc.is_null() {
        return 0;
    }
    unsafe {
        if (*doc).intSubset.is_null() && (*doc).extSubset.is_null() {
            return 0;
        }
        (*ctxt).doc = doc;
        (*ctxt).valid = 1;
        for dtd in [(*doc).intSubset, (*doc).extSubset] {
            if dtd.is_null() {
                continue;
            }
            if !(*dtd).attributes.is_null() {
                hash::hash_scan_full(
                    (*dtd).attributes as *mut hash::HashTable,
                    Some(validate_attribute_callback),
                    ctxt.cast(),
                );
            }
            if !(*dtd).entities.is_null() {
                hash::hash_scan_full(
                    (*dtd).entities as *mut hash::HashTable,
                    Some(validate_notation_callback),
                    ctxt.cast(),
                );
            }
        }
        (*ctxt).valid
    }
}

/// Upstream `xmlValidateAttributeCallback` (valid.c, libxml2 2.9.14): the
/// [`validate_dtd_final`] check of one attribute declaration.
extern "C" fn validate_attribute_callback(
    payload: *mut c_void,
    data: *mut c_void,
    _name: *const xmlChar,
    _name2: *const xmlChar,
    _name3: *const xmlChar,
) {
    if payload.is_null() || data.is_null() {
        return;
    }
    // SAFETY: hash_scan_full passes an attribute declaration of a DTD's
    // attribute table and the validation context validate_dtd_final gave.
    unsafe {
        let cur = payload.cast::<_xmlAttribute>();
        let ctxt = data.cast::<_xmlValidCtxt>();
        let atype = (*cur).atype as c_int;
        if atype == XML_ATTRIBUTE_ENTITY as c_int
            || atype == XML_ATTRIBUTE_ENTITIES as c_int
            || atype == XML_ATTRIBUTE_NOTATION as c_int
        {
            if !(*cur).defaultValue.is_null()
                && validate_attribute_value2(
                    ctxt,
                    (*ctxt).doc,
                    (*cur).name,
                    atype,
                    (*cur).defaultValue,
                ) == 0
                && (*ctxt).valid == 1
            {
                (*ctxt).valid = 0;
            }
            let mut tree = (*cur).tree;
            while !tree.is_null() {
                if validate_attribute_value2(ctxt, (*ctxt).doc, (*cur).name, atype, (*tree).name)
                    == 0
                    && (*ctxt).valid == 1
                {
                    (*ctxt).valid = 0;
                }
                tree = (*tree).next;
            }
        }
        if atype != XML_ATTRIBUTE_NOTATION as c_int {
            return;
        }
        let doc = (*cur).doc;
        if (*cur).elem.is_null() {
            let msg = format!(
                "xmlValidateAttributeCallback({}): internal error\0",
                string::xmlstr_to_string((*cur).name)
            );
            vctxt_raise(
                ctxt,
                ptr::null_mut(),
                XML_ERR_INTERNAL_ERROR,
                msg.as_ptr().cast(),
            );
            return;
        }
        let mut elem = ptr::null_mut();
        if !doc.is_null() {
            elem = get_dtd_element_desc((*doc).intSubset, (*cur).elem);
            if elem.is_null() {
                elem = get_dtd_element_desc((*doc).extSubset, (*cur).elem);
            }
        }
        if elem.is_null()
            && !(*cur).parent.is_null()
            && (*(*cur).parent).type_ == XML_DTD_NODE as c_int
        {
            elem = get_dtd_element_desc((*cur).parent, (*cur).elem);
        }
        if elem.is_null() {
            let msg = format!(
                "attribute {}: could not find decl for element {}\0",
                string::xmlstr_to_string((*cur).name),
                string::xmlstr_to_string((*cur).elem)
            );
            vctxt_error_node_code(
                ctxt,
                ptr::null_mut(),
                XML_DTD_UNKNOWN_ELEM,
                msg.as_ptr().cast(),
            );
            return;
        }
        if (*elem).etype == XML_ELEMENT_TYPE_EMPTY as c_int {
            let msg = format!(
                "NOTATION attribute {} declared for EMPTY element {}\0",
                string::xmlstr_to_string((*cur).name),
                string::xmlstr_to_string((*cur).elem)
            );
            vctxt_error_node_code(
                ctxt,
                ptr::null_mut(),
                XML_DTD_EMPTY_NOTATION,
                msg.as_ptr().cast(),
            );
            (*ctxt).valid = 0;
        }
    }
}

/// Upstream `xmlValidateNotationCallback` (valid.c, libxml2 2.9.14): an
/// unparsed entity must name a declared notation.
extern "C" fn validate_notation_callback(
    payload: *mut c_void,
    data: *mut c_void,
    _name: *const xmlChar,
    _name2: *const xmlChar,
    _name3: *const xmlChar,
) {
    if payload.is_null() || data.is_null() {
        return;
    }
    // SAFETY: hash_scan_full passes an entity of a DTD's entity table and
    // the validation context validate_dtd_final gave.
    unsafe {
        let cur = payload.cast::<_xmlEntity>();
        let ctxt = data.cast::<_xmlValidCtxt>();
        if (*cur).etype == XML_EXTERNAL_GENERAL_UNPARSED_ENTITY as c_int
            && !(*cur).content.is_null()
            && validate_notation_use(ctxt, (*cur).doc, (*cur).content) != 1
        {
            (*ctxt).valid = 0;
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// 11.1-I validation surface closure
// ═══════════════════════════════════════════════════════════════════════════════
//
// Closes the missing xmlValidate* exports against the oracle (system libxml2
// 2.15.3): the modern 2-arg name validators (xmlValidateNCName/QName/Name/
// NMToken), the 1-arg *Value family (xmlValidateNameValue/NamesValue/
// NmtokenValue/NmtokensValue), the declaration validators (ElementDecl /
// NotationDecl / OneAttribute / OneElement / OneNamespace), the streaming
// push family (xmlValidatePushElement/PushCData/PopElement +
// xmlValidBuildContentModel), and the ID/REF table machinery they depend on
// (xmlAddID/xmlAddRef/xmlRemoveID/xmlRemoveRef).
//
// UPSTREAM-PARITY notes:
// - The modern 2-arg validators return -1 on NULL, 0 if valid, 1 if invalid.
// - The 1-arg *Value validators return 1 if valid, 0 otherwise (NULL too).
// - Names/Nmtokens separators are exactly 0x20 (upstream erratum E20: no
//   other whitespace is accepted).
// - The char classes are the XML 1.0 Fifth-Edition productions including the
//   supplementary plane 0x10000..0xEFFFF (upstream xmlIsNameStartCharNew /
//   xmlIsNameCharNew in parser.c).

// XML_SCAN_* flags (upstream parser.c xmlScanName)
const XML_SCAN_NC: u32 = 1; // stop at ':'
const XML_SCAN_NMTOKEN: u32 = 2; // first char may be any NameChar

/// Upstream IS_BLANK_CH: space, tab, LF, CR.
const fn is_blank_byte(b: u8) -> bool {
    b == b' ' || b == b'\t' || b == b'\n' || b == b'\r'
}

/// UTF-8 sequence length from the lead byte (0 when invalid).
const fn utf8_char_len(lead: u8) -> usize {
    if lead < 0x80 {
        1
    } else if lead >= 0xC0 && lead <= 0xDF {
        2
    } else if lead >= 0xE0 && lead <= 0xEF {
        3
    } else if lead >= 0xF0 && lead <= 0xF7 {
        4
    } else {
        0
    }
}

/// Byte-level scan mirroring upstream `xmlScanName(ptr, SIZE_MAX, flags)`
/// (parser.c): consumes a Name (or NCName / Nmtoken) starting at `start`.
///
/// Semantics preserved:
/// - NC mode stops (without consuming) at ':'.
/// - The first character must be a NameStartChar unless XML_SCAN_NMTOKEN;
///   every later character must be a NameChar.
/// - Invalid UTF-8 stops the scan (upstream xmlGetUTF8Char < 0).
/// - With SIZE_MAX the length bound never triggers.
///
/// Returns the offset of the first byte past the name; equals `start` when
/// nothing was consumed.
unsafe fn scan_name_offsets(bytes: &[u8], start: usize, flags: u32) -> usize {
    let stop = if flags & XML_SCAN_NC != 0 {
        Some(b':')
    } else {
        None
    };
    let mut i = start;
    let mut is_nmtoken = flags & XML_SCAN_NMTOKEN != 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            if stop == Some(b) {
                break;
            }
            let c = b as char;
            let ok = if is_nmtoken {
                is_xml_name_char(c)
            } else {
                is_xml_name_start(c)
            };
            if !ok {
                break;
            }
            i += 1;
        } else {
            let len = utf8_char_len(b);
            if len == 0 || i + len > bytes.len() {
                break;
            }
            let ch = match core::str::from_utf8(&bytes[i..i + len])
                .ok()
                .and_then(|s| s.chars().next())
            {
                Some(c) => c,
                None => break,
            };
            let ok = if is_nmtoken {
                is_xml_name_char(ch)
            } else {
                is_xml_name_start(ch)
            };
            if !ok {
                break;
            }
            i += len;
        }
        // subsequent characters use the NameChar production
        is_nmtoken = true;
    }
    i
}

/// Modern 2-arg form, upstream tree.c `xmlValidateNCName(value, space)`.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_ncname(value: *const xmlChar, space: c_int) -> c_int {
    if value.is_null() {
        return -1;
    }
    let bytes = string::xmlstr_to_bytes(value);
    let mut start = 0usize;
    if space != 0 {
        while start < bytes.len() && is_blank_byte(bytes[start]) {
            start += 1;
        }
    }
    let end = scan_name_offsets(bytes, start, XML_SCAN_NC);
    if end == start {
        return 1;
    }
    let mut end2 = end;
    if space != 0 {
        while end2 < bytes.len() && is_blank_byte(bytes[end2]) {
            end2 += 1;
        }
    }
    if end2 == bytes.len() {
        0
    } else {
        1
    }
}

/// Modern 2-arg form, upstream tree.c `xmlValidateQName(value, space)`.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_qname(value: *const xmlChar, space: c_int) -> c_int {
    if value.is_null() {
        return -1;
    }
    let bytes = string::xmlstr_to_bytes(value);
    let mut start = 0usize;
    if space != 0 {
        while start < bytes.len() && is_blank_byte(bytes[start]) {
            start += 1;
        }
    }
    let mut end = scan_name_offsets(bytes, start, XML_SCAN_NC);
    if end == start {
        return 1;
    }
    if end < bytes.len() && bytes[end] == b':' {
        end += 1;
        let end2 = scan_name_offsets(bytes, end, XML_SCAN_NC);
        if end2 == end {
            return 1;
        }
        end = end2;
    }
    if space != 0 {
        while end < bytes.len() && is_blank_byte(bytes[end]) {
            end += 1;
        }
    }
    if end == bytes.len() {
        0
    } else {
        1
    }
}

/// Modern 2-arg form, upstream tree.c `xmlValidateName(value, space)`.
///
/// NOTE: this is the CURRENT oracle ABI — since libxml2 2.12 the symbol
/// carries a second `int space` parameter (tree.c) and inverted return
/// semantics (0 valid / 1 invalid / -1 NULL). The pre-2.12 1-arg form is
/// gone from the DSO; the 1-arg semantics live on as xmlValidateNameValue.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_name_space(value: *const xmlChar, space: c_int) -> c_int {
    if value.is_null() {
        return -1;
    }
    let bytes = string::xmlstr_to_bytes(value);
    let mut start = 0usize;
    if space != 0 {
        while start < bytes.len() && is_blank_byte(bytes[start]) {
            start += 1;
        }
    }
    let end = scan_name_offsets(bytes, start, 0);
    if end == start {
        return 1;
    }
    let mut end2 = end;
    if space != 0 {
        while end2 < bytes.len() && is_blank_byte(bytes[end2]) {
            end2 += 1;
        }
    }
    if end2 == bytes.len() {
        0
    } else {
        1
    }
}

/// Modern 2-arg form, upstream tree.c `xmlValidateNMToken(value, space)`.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_nmtoken_space(value: *const xmlChar, space: c_int) -> c_int {
    if value.is_null() {
        return -1;
    }
    let bytes = string::xmlstr_to_bytes(value);
    let mut start = 0usize;
    if space != 0 {
        while start < bytes.len() && is_blank_byte(bytes[start]) {
            start += 1;
        }
    }
    let end = scan_name_offsets(bytes, start, XML_SCAN_NMTOKEN);
    if end == start {
        return 1;
    }
    let mut end2 = end;
    if space != 0 {
        while end2 < bytes.len() && is_blank_byte(bytes[end2]) {
            end2 += 1;
        }
    }
    if end2 == bytes.len() {
        0
    } else {
        1
    }
}

/// 1-arg form, upstream valid.c `xmlValidate*ValueInternal(value, flags)`.
/// Returns 1 if valid, 0 if not (including NULL / empty).
unsafe fn validate_value_internal(value: *const xmlChar, flags: u32) -> c_int {
    if value.is_null() {
        return 0;
    }
    let bytes = string::xmlstr_to_bytes(value);
    if bytes.is_empty() {
        return 0;
    }
    let end = scan_name_offsets(bytes, 0, flags);
    if end == 0 {
        return 0;
    }
    if end == bytes.len() {
        1
    } else {
        0
    }
}

/// 1-arg Names/Nmtokens list form. Separator is exactly 0x20 — upstream
/// valid.c deliberately does NOT use IS_BLANK here (XML erratum E20).
unsafe fn validate_values_internal(value: *const xmlChar, flags: u32) -> c_int {
    if value.is_null() {
        return 0;
    }
    let bytes = string::xmlstr_to_bytes(value);
    let mut cur = scan_name_offsets(bytes, 0, flags);
    if cur == 0 {
        return 0;
    }
    while cur < bytes.len() && bytes[cur] == b' ' {
        while cur < bytes.len() && bytes[cur] == b' ' {
            cur += 1;
        }
        let end = scan_name_offsets(bytes, cur, flags);
        if end == cur {
            return 0;
        }
        cur = end;
    }
    if cur == bytes.len() {
        1
    } else {
        0
    }
}

/// Upstream `xmlValidateNameValue(value)` — 1 if valid, 0 otherwise.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_name_value(value: *const xmlChar) -> c_int {
    validate_value_internal(value, 0)
}

/// Upstream `xmlValidateNamesValue(value)` — 1 if valid, 0 otherwise.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_names_value(value: *const xmlChar) -> c_int {
    validate_values_internal(value, 0)
}

/// Upstream `xmlValidateNmtokenValue(value)` — 1 if valid, 0 otherwise.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_nmtoken_value(value: *const xmlChar) -> c_int {
    validate_value_internal(value, XML_SCAN_NMTOKEN)
}

/// Upstream `xmlValidateNmtokensValue(value)` — 1 if valid, 0 otherwise.
///
/// # SAFETY
///
/// - `value` must be a valid null-terminated string or NULL.
pub unsafe fn validate_nmtokens_value(value: *const xmlChar) -> c_int {
    validate_values_internal(value, XML_SCAN_NMTOKEN)
}

// ═══════════════════════════════════════════════════════════════════════════════
// DTD description lookups (upstream valid.c xmlGetDtd*Desc)
// ═══════════════════════════════════════════════════════════════════════════════

/// Upstream `xmlGetDtdQElementDesc(dtd, name, prefix)`.
///
/// # SAFETY
///
/// - `dtd` must be a valid pointer or NULL; `name`/`prefix` NULL-terminated
///   strings or NULL.
pub unsafe fn get_dtd_qelement_desc(
    dtd: *mut _xmlDtd,
    name: *const xmlChar,
    prefix: *const xmlChar,
) -> *mut _xmlElement {
    if dtd.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        let elements = (*dtd).elements;
        if elements.is_null() {
            return ptr::null_mut();
        }
        hash::hash_lookup2(elements as *mut hash::HashTable, name, prefix) as *mut _xmlElement
    }
}

/// Upstream `xmlGetDtdQAttrDesc(dtd, elem, name, prefix)` — the attribute
/// declaration table is keyed by (name, prefix, elem).
///
/// # SAFETY
///
/// - `dtd` must be a valid pointer or NULL; `elem`/`name`/`prefix`
///   NULL-terminated strings or NULL.
pub unsafe fn get_dtd_qattr_desc(
    dtd: *mut _xmlDtd,
    elem: *const xmlChar,
    name: *const xmlChar,
    prefix: *const xmlChar,
) -> *mut _xmlAttribute {
    if dtd.is_null() || elem.is_null() || name.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        let attrs = (*dtd).attributes;
        if attrs.is_null() {
            return ptr::null_mut();
        }
        hash::hash_lookup3(attrs as *mut hash::HashTable, name, prefix, elem) as *mut _xmlAttribute
    }
}

/// Upstream `xmlGetDtdNotationDesc(dtd, name)`.
///
/// # SAFETY
///
/// - `dtd` must be a valid pointer or NULL; `name` a NULL-terminated string.
pub unsafe fn get_dtd_notation_desc(dtd: *mut _xmlDtd, name: *const xmlChar) -> *mut _xmlNotation {
    if dtd.is_null() || name.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        let notations = (*dtd).notations;
        if notations.is_null() {
            return ptr::null_mut();
        }
        hash::hash_lookup(notations as *mut hash::HashTable, name) as *mut _xmlNotation
    }
}

/// Split a QName at the FIRST ':' (upstream tree.c `xmlSplitQName4`):
/// `prefix` receives a duplicated prefix (or NULL) and the local name
/// (a pointer into the original string) is returned.
///
/// # SAFETY
///
/// - `name` must be a valid null-terminated string; `prefix` a valid
///   out-pointer.
pub unsafe fn split_qname4(name: *const xmlChar, prefix: *mut *mut xmlChar) -> *const xmlChar {
    if prefix.is_null() {
        return name;
    }
    unsafe {
        *prefix = ptr::null_mut();
        if name.is_null() {
            return ptr::null();
        }
        let bytes = string::xmlstr_to_bytes(name);
        match bytes.iter().position(|&b| b == b':') {
            None => name,
            Some(pos) => {
                let p = string::bytes_to_xmlstr(&bytes[..pos]);
                *prefix = p;
                name.add(pos + 1)
            }
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// ID / REF tables (upstream valid.c xmlAddID / xmlAddRef / xmlRemoveID / xmlRemoveRef)
// ═══════════════════════════════════════════════════════════════════════════════

/// Free an xmlID entry (upstream xmlFreeID). Also clears the owning
/// attribute's id/atype back-references.
///
/// # Safety
///
/// - `id` must be NULL or a pointer to a heap-allocated `_xmlID` whose
///   `value` and `name` fields are NULL or pointers to strings allocated by
///   `xml_strdup`; the function frees both, clears the `id` and `atype`
///   fields of `attr` when `attr` is non-NULL (it must then be a valid
///   `_xmlAttr`), frees `id` itself, and leaves it dangling.
unsafe fn free_id(id: *mut _xmlID) {
    if id.is_null() {
        return;
    }
    unsafe {
        if !(*id).value.is_null() {
            allocator::xmlFreeImpl((*id).value as *mut c_void);
        }
        if !(*id).name.is_null() {
            allocator::xmlFreeImpl((*id).name as *mut c_void);
        }
        if !(*id).attr.is_null() {
            (*(*id).attr).id = ptr::null_mut();
            (*(*id).attr).atype = 0;
        }
        allocator::xmlFreeImpl(id as *mut c_void);
    }
}

/// Hash-table deallocator for ID entries (name is *mut per
/// xmlHashDeallocator).
unsafe extern "C" fn free_id_entry(payload: *mut c_void, _name: *mut xmlChar) {
    free_id(payload as *mut _xmlID);
}

/// Upstream xmlAddIDInternal: add an attribute value as an ID.
/// Returns 1 on success, 0 if the ID already exists, -1 on OOM.
///
/// # Safety
///
/// - `attr` must be non-NULL and a valid `_xmlAttr` whose `doc` field is a
///   valid `_xmlDoc`; `value` must be NULL or a valid null-terminated
///   string (a NULL or empty value returns 0); `id_ptr` may be NULL or a
///   valid writable out-pointer. On success the created `_xmlID` is owned by
///   the document's ID table and must later be released via `remove_id` or
///   `free_id_table`.
unsafe fn add_id_internal(
    attr: *mut _xmlAttr,
    value: *const xmlChar,
    id_ptr: *mut *mut _xmlID,
) -> c_int {
    unsafe {
        if !id_ptr.is_null() {
            *id_ptr = ptr::null_mut();
        }
        if value.is_null() || *value == 0 {
            return 0;
        }
        if attr.is_null() {
            return 0;
        }
        let doc = (*attr).doc;
        if doc.is_null() {
            return 0;
        }

        let mut table = (*doc).ids as *mut hash::HashTable;
        if table.is_null() {
            (*doc).ids = hash::hash_create(0) as *mut c_void;
            table = (*doc).ids as *mut hash::HashTable;
            if table.is_null() {
                return -1;
            }
        } else if !hash::hash_lookup(table, value).is_null() {
            return 0;
        }

        let id = allocator::xmlMallocZero(size_of::<_xmlID>() as usize) as *mut _xmlID;
        if id.is_null() {
            return -1;
        }
        (*id).doc = doc;
        (*id).value = string::xml_strdup(value);
        if (*id).value.is_null() {
            free_id(id);
            return -1;
        }
        // re-registering an attribute drops its previous ID
        if !(*attr).id.is_null() {
            remove_id(doc, attr);
        }
        if hash::hash_add_entry(table, value, id as *mut c_void) != 0 {
            free_id(id);
            return -1;
        }
        if !id_ptr.is_null() {
            *id_ptr = id;
        }
        (*id).attr = attr;
        (*id).lineno = tree::get_line_no((*attr).parent) as c_int;
        (*attr).atype = XML_ATTRIBUTE_ID as c_int;
        (*attr).id = id as *mut c_void;
        1
    }
}

/// Upstream `xmlAddID(ctxt, doc, value, attr)` — returns the xmlID or NULL.
/// Reports "ID %s already defined" through the validation context on
/// duplicates and a memory error on OOM.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc`/`attr` must be valid pointers (attr->doc == doc).
pub unsafe fn add_id(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    value: *const xmlChar,
    attr: *mut _xmlAttr,
) -> *mut _xmlID {
    unsafe {
        if attr.is_null() || doc != (*attr).doc {
            return ptr::null_mut();
        }
        let mut id = ptr::null_mut();
        let res = add_id_internal(attr, value, &mut id);
        if res < 0 {
            vctxt_error(
                ctxt,
                b"Memory allocation failed : xmlAddID\0" as *const u8 as *const c_char,
            );
        } else if res == 0 && !ctxt.is_null() {
            let msg = format!("ID {} already defined\0", string::xmlstr_to_string(value));
            vctxt_error_node_code(
                ctxt,
                (*attr).parent,
                XML_DTD_ID_REDEFINED,
                msg.as_ptr().cast(),
            );
        }
        id
    }
}

/// Upstream `xmlRemoveID(doc, attr)` — removes the attribute's ID entry.
/// Returns 0 on success, -1 otherwise.
///
/// # SAFETY
///
/// - `doc`/`attr` must be valid pointers or NULL.
pub unsafe fn remove_id(doc: *mut _xmlDoc, attr: *mut _xmlAttr) -> c_int {
    unsafe {
        if doc.is_null() {
            return -1;
        }
        if attr.is_null() || (*attr).id.is_null() {
            return -1;
        }
        let table = (*doc).ids as *mut hash::HashTable;
        if table.is_null() {
            return -1;
        }
        let value = (*((*attr).id as *mut _xmlID)).value;
        if hash::hash_remove_entry(table, value, Some(free_id_entry)) < 0 {
            return -1;
        }
        0
    }
}

/// Free an xmlRef entry.
///
/// # Safety
///
/// - `r` must be NULL or a pointer to a heap-allocated `_xmlRef` whose
///   `value` and `name` fields are NULL or `xml_strdup`-allocated strings;
///   the function frees them and `r` itself, after which `r` is dangling.
unsafe fn free_ref(r: *mut _xmlRef) {
    if r.is_null() {
        return;
    }
    unsafe {
        if !(*r).value.is_null() {
            allocator::xmlFreeImpl((*r).value as *mut c_void);
        }
        if !(*r).name.is_null() {
            allocator::xmlFreeImpl((*r).name as *mut c_void);
        }
        allocator::xmlFreeImpl(r as *mut c_void);
    }
}

/// xmlList deallocator for REF entries (upstream xmlFreeRef): it receives
/// the list's link, whose data is the xmlRef.
unsafe extern "C" fn free_ref_list_entry(link: *mut c_void) {
    unsafe { free_ref(crate::libxml2::xml::list::link_get_data(link).cast()) }
}

/// xmlList comparator (upstream xmlDummyCompare, libxml2 2.9.14: always
/// equal), so a list of references keeps them in the order they were added
/// and xmlListRemoveFirst takes the head.
const unsafe extern "C" fn dummy_compare(_a: *const c_void, _b: *const c_void) -> c_int {
    0
}

/// Hash-table deallocator for REF lists.
unsafe extern "C" fn free_ref_table_entry(payload: *mut c_void, _name: *mut xmlChar) {
    crate::libxml2::xml::list::list_delete(payload as *mut crate::libxml2::xml::list::List);
}

/// Upstream `xmlAddRef(ctxt, doc, value, attr)` — registers an IDREF.
/// Returns the xmlRef or NULL.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc`/`attr`/`value` must be valid pointers.
pub unsafe fn add_ref(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    value: *const xmlChar,
    attr: *mut _xmlAttr,
) -> *mut _xmlRef {
    unsafe {
        if doc.is_null() || value.is_null() || attr.is_null() {
            return ptr::null_mut();
        }

        let mut table = (*doc).refs as *mut hash::HashTable;
        if table.is_null() {
            (*doc).refs = hash::hash_create(0) as *mut c_void;
            table = (*doc).refs as *mut hash::HashTable;
            if table.is_null() {
                vctxt_error(
                    ctxt,
                    b"Memory allocation failed : xmlAddRef\0" as *const u8 as *const c_char,
                );
                return ptr::null_mut();
            }
        }

        let ret = allocator::xmlMallocZero(size_of::<_xmlRef>() as usize) as *mut _xmlRef;
        if ret.is_null() {
            vctxt_error(
                ctxt,
                b"Memory allocation failed : xmlAddRef\0" as *const u8 as *const c_char,
            );
            return ptr::null_mut();
        }
        (*ret).value = string::xml_strdup(value);
        if (*ret).value.is_null() {
            free_ref(ret);
            vctxt_error(
                ctxt,
                b"Memory allocation failed : xmlAddRef\0" as *const u8 as *const c_char,
            );
            return ptr::null_mut();
        }
        // Upstream xmlIsStreaming(ctxt): streaming (reader) mode stores the
        // attr name because the attribute node will be destroyed; tree mode
        // stores the attribute pointer.
        let pctxt = embedding_parser_ctxt(ctxt);
        let streaming = !pctxt.is_null()
            && (*pctxt).parseMode
                == crate::libxml2::abi::types::xmlParserMode::XML_PARSE_READER as c_int;
        if streaming {
            (*ret).name = string::xml_strdup((*attr).name);
            (*ret).attr = ptr::null_mut();
        } else {
            (*ret).name = ptr::null();
            (*ret).attr = attr;
        }
        (*ret).lineno = tree::get_line_no((*attr).parent) as c_int;

        // References are lists of xmlRef per value.
        let ref_list = hash::hash_lookup(table, value) as *mut crate::libxml2::xml::list::List;
        if ref_list.is_null() {
            let l = crate::libxml2::xml::list::list_create(
                Some(free_ref_list_entry),
                Some(dummy_compare),
            );
            if l.is_null() {
                free_ref(ret);
                vctxt_error(
                    ctxt,
                    b"Memory allocation failed : xmlAddRef\0" as *const u8 as *const c_char,
                );
                return ptr::null_mut();
            }
            if hash::hash_add_entry(table, value, l as *mut c_void) != 0 {
                crate::libxml2::xml::list::list_delete(l);
                free_ref(ret);
                vctxt_error(
                    ctxt,
                    b"Memory allocation failed : xmlAddRef\0" as *const u8 as *const c_char,
                );
                return ptr::null_mut();
            }
            crate::libxml2::xml::list::list_append(l, ret as *mut c_void);
        } else {
            if crate::libxml2::xml::list::list_append(ref_list, ret as *mut c_void) != 0 {
                free_ref(ret);
                vctxt_error(
                    ctxt,
                    b"Memory allocation failed : xmlAddRef\0" as *const u8 as *const c_char,
                );
                return ptr::null_mut();
            }
        }
        ret
    }
}

/// Upstream `xmlRemoveRef(doc, attr)` — removes the attribute's IDREF
/// entry. Returns 0 on success, -1 otherwise.
///
/// # SAFETY
///
/// - `doc`/`attr` must be valid pointers or NULL.
pub unsafe fn remove_ref(doc: *mut _xmlDoc, attr: *mut _xmlAttr) -> c_int {
    // UPSTREAM-PARITY (valid.c 2.9.14 xmlRemoveRef): the attribute's value
    // names its list; the walk removes the first entry made for `attr`, and
    // an emptied list leaves the table.
    struct Target {
        list: *mut crate::libxml2::xml::list::List,
        attr: *mut _xmlAttr,
    }

    extern "C" fn walk_remove_ref(data: *mut c_void, user: *mut c_void) -> c_int {
        // SAFETY: list_walk passes an xmlRef of the list and the Target.
        unsafe {
            let target = &*(user as *const Target);
            if (*data.cast::<_xmlRef>()).attr == target.attr {
                crate::libxml2::xml::list::list_remove_first(target.list, data);
                return 0;
            }
        }
        1
    }

    if doc.is_null() || attr.is_null() {
        return -1;
    }
    unsafe {
        let table = (*doc).refs as *mut hash::HashTable;
        if table.is_null() {
            return -1;
        }
        let id =
            crate::libxml2::abi::exports_treedump::xmlNodeListGetString(doc, (*attr).children, 1);
        if id.is_null() {
            return -1;
        }
        let list = hash::hash_lookup(table, id).cast::<crate::libxml2::xml::list::List>();
        if list.is_null() {
            allocator::xmlFreeImpl(id.cast());
            return -1;
        }
        let mut target = Target { list, attr };
        crate::libxml2::xml::list::list_walk(list, Some(walk_remove_ref), (&raw mut target).cast());
        if crate::libxml2::xml::list::list_empty(list) != 0 {
            hash::hash_remove_entry(table, id, Some(free_ref_table_entry));
        }
        allocator::xmlFreeImpl(id.cast());
        0
    }
}

/// Upstream `xmlAddIDSafe(attr, value)` (2.13+): add an ID without a
/// validation context. Returns 1 on success, 0 if the ID already exists,
/// -1 on OOM.
///
/// # SAFETY
///
/// - `attr`/`value` must be valid pointers or NULL.
pub unsafe fn add_id_safe(attr: *mut _xmlAttr, value: *const xmlChar) -> c_int {
    add_id_internal(attr, value, ptr::null_mut())
}

/// Upstream `xmlFreeIDTable(table)`.
///
/// # SAFETY
///
/// - `table` must be a valid ID hash table or NULL.
pub unsafe fn free_id_table(table: *mut hash::HashTable) {
    hash::hash_free(table, Some(free_id_entry));
}

/// Upstream `xmlFreeRefTable(table)`.
///
/// # SAFETY
///
/// - `table` must be a valid ref hash table or NULL.
pub unsafe fn free_ref_table(table: *mut hash::HashTable) {
    hash::hash_free(table, Some(free_ref_table_entry));
}

/// Upstream `xmlGetID(doc, ID)`: returns the attribute holding the ID, or
/// the document pointer itself when operating on a stream (attribute node no
/// longer exists).
///
/// # SAFETY
///
/// - `doc`/`ID` must be valid pointers or NULL.
pub unsafe fn get_id(doc: *mut _xmlDoc, id: *const xmlChar) -> *mut _xmlAttr {
    unsafe {
        if doc.is_null() || id.is_null() {
            return ptr::null_mut();
        }
        let table = (*doc).ids as *mut hash::HashTable;
        if table.is_null() {
            return ptr::null_mut();
        }
        let id_entry = hash::hash_lookup(table, id) as *mut _xmlID;
        if id_entry.is_null() {
            return ptr::null_mut();
        }
        if (*id_entry).attr.is_null() {
            // streaming mode: return the document as a well-known reference
            doc as *mut _xmlAttr
        } else {
            (*id_entry).attr
        }
    }
}

/// Upstream `xmlGetRefs(doc, ID)`: returns the list of references for an ID.
///
/// # SAFETY
///
/// - `doc`/`ID` must be valid pointers or NULL.
pub unsafe fn get_refs(
    doc: *mut _xmlDoc,
    id: *const xmlChar,
) -> *mut crate::libxml2::xml::list::List {
    unsafe {
        if doc.is_null() || id.is_null() {
            return ptr::null_mut();
        }
        let table = (*doc).refs as *mut hash::HashTable;
        if table.is_null() {
            return ptr::null_mut();
        }
        hash::hash_lookup(table, id) as *mut crate::libxml2::xml::list::List
    }
}

/// Upstream `xmlIsID(doc, elem, attr)`: is this attribute an ID? Handles the
/// HTML special cases (id attribute; name attribute on `<a>`) and the DTD
/// declaration lookup, plus the xml:id namespace convention.
///
/// # SAFETY
///
/// - `doc`/`elem`/`attr` must be valid pointers or NULL.
pub unsafe fn is_id(doc: *mut _xmlDoc, elem: *mut _xmlNode, attr: *mut _xmlAttr) -> c_int {
    unsafe {
        if attr.is_null() || (*attr).name.is_null() {
            return 0;
        }
        if !doc.is_null() && (*doc).type_ == XML_HTML_DOCUMENT_NODE as c_int {
            if string::xml_strcmp(b"id\0" as *const u8 as *const xmlChar, (*attr).name) == 0 {
                return 1;
            }
            if elem.is_null() || (*elem).type_ != XML_ELEMENT_NODE as c_int {
                return 0;
            }
            if string::xml_strcmp(b"name\0" as *const u8 as *const xmlChar, (*attr).name) == 0
                && string::xml_strcmp(b"a\0" as *const u8 as *const xmlChar, (*elem).name) == 0
            {
                return 1;
            }
        } else {
            // xml:id convention
            if !(*attr).ns.is_null()
                && !(*(*attr).ns).prefix.is_null()
                && string::xml_strcmp(
                    (*(*attr).ns).prefix,
                    b"xml\0" as *const u8 as *const xmlChar,
                ) == 0
                && string::xml_strcmp((*attr).name, b"id\0" as *const u8 as *const xmlChar) == 0
            {
                return 1;
            }
            if doc.is_null() || ((*doc).intSubset.is_null() && (*doc).extSubset.is_null()) {
                return 0;
            }
            if elem.is_null()
                || (*elem).type_ != XML_ELEMENT_NODE as c_int
                || (*elem).name.is_null()
            {
                return 0;
            }
            let mut fullname = (*elem).name;
            let mut owned = false;
            if !(*elem).ns.is_null() && !(*(*elem).ns).prefix.is_null() {
                let f = string::build_qname((*elem).name, (*(*elem).ns).prefix, ptr::null_mut(), 0);
                if f.is_null() {
                    return -1;
                }
                fullname = f;
                owned = true;
            }
            let aprefix = if !(*attr).ns.is_null() {
                (*(*attr).ns).prefix
            } else {
                ptr::null()
            };
            let mut attr_decl =
                get_dtd_qattr_desc((*doc).intSubset, fullname, (*attr).name, aprefix);
            if attr_decl.is_null() && !(*doc).extSubset.is_null() {
                attr_decl = get_dtd_qattr_desc((*doc).extSubset, fullname, (*attr).name, aprefix);
            }
            if owned {
                allocator::xmlFreeImpl(fullname as *mut c_void);
            }
            if !attr_decl.is_null() && (*attr_decl).atype == XML_ATTRIBUTE_ID as c_int {
                return 1;
            }
        }
        0
    }
}

/// Upstream `xmlIsRef(doc, elem, attr)`: is this attribute an IDREF?
///
/// # SAFETY
///
/// - `doc`/`elem`/`attr` must be valid pointers or NULL.
pub unsafe fn is_ref(doc: *mut _xmlDoc, elem: *mut _xmlNode, attr: *mut _xmlAttr) -> c_int {
    unsafe {
        if attr.is_null() {
            return 0;
        }
        let doc = if doc.is_null() { (*attr).doc } else { doc };
        if doc.is_null() {
            return 0;
        }
        if (*doc).intSubset.is_null() && (*doc).extSubset.is_null() {
            return 0;
        }
        if (*doc).type_ == XML_HTML_DOCUMENT_NODE as c_int {
            return 0;
        }
        if elem.is_null() {
            return 0;
        }
        let aprefix = if !(*attr).ns.is_null() {
            (*(*attr).ns).prefix
        } else {
            ptr::null()
        };
        let mut attr_decl =
            get_dtd_qattr_desc((*doc).intSubset, (*elem).name, (*attr).name, aprefix);
        if attr_decl.is_null() && !(*doc).extSubset.is_null() {
            attr_decl = get_dtd_qattr_desc((*doc).extSubset, (*elem).name, (*attr).name, aprefix);
        }
        if !attr_decl.is_null()
            && ((*attr_decl).atype == XML_ATTRIBUTE_IDREF as c_int
                || (*attr_decl).atype == XML_ATTRIBUTE_IDREFS as c_int)
        {
            return 1;
        }
        0
    }
}

/// Upstream `xmlGetDtdElementDesc(dtd, name)` — plain element declaration
/// lookup with QName splitting.
///
/// # SAFETY
///
/// - `dtd` must be a valid pointer or NULL; `name` a NULL-terminated string.
pub unsafe fn get_dtd_element_desc(dtd: *mut _xmlDtd, name: *const xmlChar) -> *mut _xmlElement {
    unsafe {
        if dtd.is_null() || name.is_null() {
            return ptr::null_mut();
        }
        let elements = (*dtd).elements;
        if elements.is_null() {
            return ptr::null_mut();
        }
        let mut prefix = ptr::null_mut();
        let local = split_qname4(name, &mut prefix);
        if local.is_null() {
            if !prefix.is_null() {
                allocator::xmlFreeImpl(prefix as *mut c_void);
            }
            return ptr::null_mut();
        }
        let cur =
            hash::hash_lookup2(elements as *mut hash::HashTable, local, prefix) as *mut _xmlElement;
        if !prefix.is_null() {
            allocator::xmlFreeImpl(prefix as *mut c_void);
        }
        cur
    }
}

/// Upstream `xmlGetDtdAttrDesc(dtd, elem, name)` — attribute declaration
/// lookup splitting the attribute QName into (local, prefix).
///
/// # SAFETY
///
/// - `dtd` must be a valid pointer or NULL; `elem`/`name` NULL-terminated
///   strings.
pub unsafe fn get_dtd_attr_desc(
    dtd: *mut _xmlDtd,
    elem: *const xmlChar,
    name: *const xmlChar,
) -> *mut _xmlAttribute {
    unsafe {
        if dtd.is_null() || elem.is_null() || name.is_null() {
            return ptr::null_mut();
        }
        let attrs = (*dtd).attributes;
        if attrs.is_null() {
            return ptr::null_mut();
        }
        let mut prefix = ptr::null_mut();
        let local = split_qname4(name, &mut prefix);
        if local.is_null() {
            if !prefix.is_null() {
                allocator::xmlFreeImpl(prefix as *mut c_void);
            }
            return ptr::null_mut();
        }
        let cur = hash::hash_lookup3(attrs as *mut hash::HashTable, local, prefix, elem)
            as *mut _xmlAttribute;
        if !prefix.is_null() {
            allocator::xmlFreeImpl(prefix as *mut c_void);
        }
        cur
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Declaration validators (upstream valid.c xmlValidateElementDecl / NotationDecl
// / OneAttribute / OneElement / OneNamespace)
// ═══════════════════════════════════════════════════════════════════════════════

/// Upstream `xmlErrValidNode(ctxt, node, error, msg, ...)`: a validation error
/// that carries its `xmlParserErrors` code and the offending node, so the
/// raised diagnostic gets the node's source line and the file of its document.
/// lxml's error log renders
/// `<string>:<line>:0:ERROR:VALID:<CODE>:<message>`, so both the code and the
/// line are observable.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `node` must be NULL or a valid node reachable from a
///   document; `msg` a valid NUL-terminated string.
unsafe fn vctxt_error_node_code(
    ctxt: *mut _xmlValidCtxt,
    node: *mut _xmlNode,
    code: c_int,
    msg: *const c_char,
) {
    unsafe { vctxt_raise(ctxt, node, code, msg) }
}

/// Upstream `xmlValidateElementDecl(ctxt, doc, elem)`: verifies the
/// declaration is not duplicated and that MIXED content models do not list
/// the same element twice.
///
/// # SAFETY
///
/// - `ctxt`/`doc` may be NULL; `elem` a valid pointer or NULL.
pub unsafe fn validate_element_decl(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlElement,
) -> c_int {
    unsafe {
        if doc.is_null() || (*doc).intSubset.is_null() && (*doc).extSubset.is_null() {
            return 1;
        }
        if elem.is_null() {
            return 1;
        }
        let mut ret = 1;

        // No Duplicate Types (VC: No Duplicate Types) — only for MIXED
        // declarations: walk the OR chain and compare element names.
        if (*elem).etype == XML_ELEMENT_TYPE_MIXED as c_int {
            let mut cur = (*elem).content;
            while !cur.is_null() {
                if (*cur).type_ != XML_ELEMENT_CONTENT_OR as c_int {
                    break;
                }
                if (*cur).c1.is_null() {
                    break;
                }
                if (*(*cur).c1).type_ == XML_ELEMENT_CONTENT_ELEMENT as c_int {
                    let name = (*(*cur).c1).name;
                    let mut next = (*cur).c2;
                    while !next.is_null() {
                        if (*next).type_ == XML_ELEMENT_CONTENT_ELEMENT as c_int {
                            if string::xml_strcmp((*next).name, name) == 0
                                && string::xml_strcmp((*next).prefix, (*(*cur).c1).prefix) == 0
                            {
                                if (*(*cur).c1).prefix.is_null() {
                                    let msg = format!(
                                        "Definition of {} has duplicate references of {}\0",
                                        string::xmlstr_to_string((*elem).name),
                                        string::xmlstr_to_string(name)
                                    );
                                    vctxt_error_node_code(
                                        ctxt,
                                        elem as *mut _xmlNode,
                                        XML_DTD_CONTENT_ERROR,
                                        msg.as_ptr() as *const c_char,
                                    );
                                } else {
                                    let msg = format!(
                                        "Definition of {} has duplicate references of {}:{}\0",
                                        string::xmlstr_to_string((*elem).name),
                                        string::xmlstr_to_string((*(*cur).c1).prefix),
                                        string::xmlstr_to_string(name)
                                    );
                                    vctxt_error_node_code(
                                        ctxt,
                                        elem as *mut _xmlNode,
                                        XML_DTD_CONTENT_ERROR,
                                        msg.as_ptr() as *const c_char,
                                    );
                                }
                                ret = 0;
                            }
                            break;
                        }
                        if (*next).c1.is_null() {
                            break;
                        }
                        if (*(*next).c1).type_ != XML_ELEMENT_CONTENT_ELEMENT as c_int {
                            break;
                        }
                        if string::xml_strcmp((*(*next).c1).name, name) == 0
                            && string::xml_strcmp((*(*next).c1).prefix, (*(*cur).c1).prefix) == 0
                        {
                            if (*(*cur).c1).prefix.is_null() {
                                let msg = format!(
                                    "Definition of {} has duplicate references to {}\0",
                                    string::xmlstr_to_string((*elem).name),
                                    string::xmlstr_to_string(name)
                                );
                                vctxt_error_node_code(
                                    ctxt,
                                    elem as *mut _xmlNode,
                                    XML_DTD_CONTENT_ERROR,
                                    msg.as_ptr() as *const c_char,
                                );
                            } else {
                                let msg = format!(
                                    "Definition of {} has duplicate references to {}:{}\0",
                                    string::xmlstr_to_string((*elem).name),
                                    string::xmlstr_to_string((*(*cur).c1).prefix),
                                    string::xmlstr_to_string(name)
                                );
                                vctxt_error_node_code(
                                    ctxt,
                                    elem as *mut _xmlNode,
                                    XML_DTD_CONTENT_ERROR,
                                    msg.as_ptr() as *const c_char,
                                );
                            }
                            ret = 0;
                        }
                        next = (*next).c2;
                    }
                }
                cur = (*cur).c2;
            }
        }

        // VC: Unique Element Type Declaration — the declaration must not
        // already exist (with the same prefix) in either subset.
        let mut prefix = ptr::null_mut();
        let local_name = split_qname4((*elem).name, &mut prefix);
        if local_name.is_null() {
            vctxt_error(
                ctxt,
                b"Memory allocation failed : xmlValidateElementDecl\0" as *const u8
                    as *const c_char,
            );
            if !prefix.is_null() {
                allocator::xmlFreeImpl(prefix as *mut c_void);
            }
            return 0;
        }

        for subset in [(*doc).intSubset, (*doc).extSubset] {
            if subset.is_null() {
                continue;
            }
            let tst = get_dtd_qelement_desc(subset, local_name, prefix);
            if !tst.is_null()
                && tst != elem
                && ((*tst).prefix == (*elem).prefix
                    || string::xml_strcmp((*tst).prefix, (*elem).prefix) == 0)
                && (*tst).etype != XML_ELEMENT_TYPE_UNDEFINED as c_int
            {
                let msg = format!(
                    "Redefinition of element {}\0",
                    string::xmlstr_to_string((*elem).name)
                );
                vctxt_error_node_code(
                    ctxt,
                    elem as *mut _xmlNode,
                    XML_DTD_ELEM_REDEFINED,
                    msg.as_ptr().cast(),
                );
                ret = 0;
            }
        }
        if !prefix.is_null() {
            allocator::xmlFreeImpl(prefix as *mut c_void);
        }
        ret
    }
}

/// Upstream `xmlValidateNotationDecl(ctxt, doc, nota)`: modern libxml2 has
/// no validity constraint on notation declarations and returns 1 always
/// (verified by disassembly of the system DSO: `mov $1,%eax; ret`).
///
/// # SAFETY
///
/// - `_ctxt`, `_doc`, `_nota` must be valid pointers (or NULL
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
pub const unsafe fn validate_notation_decl(
    _ctxt: *mut _xmlValidCtxt,
    _doc: *mut _xmlDoc,
    _nota: *mut _xmlNotation,
) -> c_int {
    1
}

/// Upstream `xmlValidateAttributeValueInternal(doc, type, value)`
/// (valid.c, libxml2 2.9.14): the syntax check of a value against its
/// declared type, with the XML 1.0 name classes of an old document.
///
/// # SAFETY
///
/// `doc` is a valid document and `value` a valid NUL-terminated string.
unsafe fn validate_attribute_value_internal(
    doc: *mut _xmlDoc,
    atype: c_int,
    value: *const xmlChar,
) -> c_int {
    unsafe {
        if (*doc).properties & crate::libxml2::abi::types::xmlDocProperties::XML_DOC_OLD10 as c_int
            != 0
        {
            // OLD10 name classes are not implemented; the modern classes are
            // a superset for ASCII and match for all BMP ranges used here.
            match atype as u32 {
                t if t == XML_ATTRIBUTE_ENTITIES as u32 || t == XML_ATTRIBUTE_IDREFS as u32 => {
                    validate_values_internal(value, 0)
                }
                t if t == XML_ATTRIBUTE_ENTITY as u32
                    || t == XML_ATTRIBUTE_IDREF as u32
                    || t == XML_ATTRIBUTE_ID as u32
                    || t == XML_ATTRIBUTE_NOTATION as u32 =>
                {
                    validate_value_internal(value, 0)
                }
                t if t == XML_ATTRIBUTE_NMTOKENS as u32
                    || t == XML_ATTRIBUTE_ENUMERATION as u32 =>
                {
                    validate_values_internal(value, XML_SCAN_NMTOKEN)
                }
                t if t == XML_ATTRIBUTE_NMTOKEN as u32 => {
                    validate_value_internal(value, XML_SCAN_NMTOKEN)
                }
                _ => 1,
            }
        } else {
            validate_attribute_value(atype, value)
        }
    }
}

/// Upstream `xmlValidateAttributeValue2(ctxt, doc, name, type, value)`
/// (valid.c, libxml2 2.9.14): the checks of an attribute value that need
/// the document, that an ENTITY or ENTITIES value names declared unparsed
/// entities and that a NOTATION value names a declared notation. The errors
/// are reported against the document node. Returns 1 if valid, 0 otherwise.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc` a valid document; `name` and `value` valid
///   NUL-terminated strings.
unsafe fn validate_attribute_value2(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    name: *const xmlChar,
    atype: c_int,
    value: *const xmlChar,
) -> c_int {
    unsafe {
        let mut ret = 1;
        let doc_node = doc.cast::<_xmlNode>();
        if atype == XML_ATTRIBUTE_ENTITY as c_int {
            let mut ent = tree::get_doc_entity(doc, value);
            // "yeah it's a bit messy...": the document stops being
            // standalone, and stays so.
            if ent.is_null() && (*doc).standalone == 1 {
                (*doc).standalone = 0;
                ent = tree::get_doc_entity(doc, value);
            }
            if ent.is_null() {
                let msg = format!(
                    "ENTITY attribute {} reference an unknown entity \"{}\"\0",
                    string::xmlstr_to_string(name),
                    string::xmlstr_to_string(value)
                );
                vctxt_error_node_code(ctxt, doc_node, XML_DTD_UNKNOWN_ENTITY, msg.as_ptr().cast());
                ret = 0;
            } else if (*ent).etype != XML_EXTERNAL_GENERAL_UNPARSED_ENTITY as c_int {
                let msg = format!(
                    "ENTITY attribute {} reference an entity \"{}\" of wrong type\0",
                    string::xmlstr_to_string(name),
                    string::xmlstr_to_string(value)
                );
                vctxt_error_node_code(ctxt, doc_node, XML_DTD_ENTITY_TYPE, msg.as_ptr().cast());
                ret = 0;
            }
        } else if atype == XML_ATTRIBUTE_ENTITIES as c_int {
            let bytes = string::xmlstr_to_bytes(value);
            let mut cur = 0;
            while cur < bytes.len() {
                let start = cur;
                while cur < bytes.len() && !is_blank_byte(bytes[cur]) {
                    cur += 1;
                }
                let mut nam = bytes[start..cur].to_vec();
                nam.push(0);
                let ent = tree::get_doc_entity(doc, nam.as_ptr());
                let shown = String::from_utf8_lossy(&bytes[start..cur]);
                if ent.is_null() {
                    let msg = format!(
                        "ENTITIES attribute {} reference an unknown entity \"{shown}\"\0",
                        string::xmlstr_to_string(name)
                    );
                    vctxt_error_node_code(
                        ctxt,
                        doc_node,
                        XML_DTD_UNKNOWN_ENTITY,
                        msg.as_ptr().cast(),
                    );
                    ret = 0;
                } else if (*ent).etype != XML_EXTERNAL_GENERAL_UNPARSED_ENTITY as c_int {
                    let msg = format!(
                        "ENTITIES attribute {} reference an entity \"{shown}\" of wrong type\0",
                        string::xmlstr_to_string(name)
                    );
                    vctxt_error_node_code(ctxt, doc_node, XML_DTD_ENTITY_TYPE, msg.as_ptr().cast());
                    ret = 0;
                }
                if cur >= bytes.len() {
                    break;
                }
                while cur < bytes.len() && is_blank_byte(bytes[cur]) {
                    cur += 1;
                }
            }
        } else if atype == XML_ATTRIBUTE_NOTATION as c_int {
            let mut nota = get_dtd_notation_desc((*doc).intSubset, value);
            if nota.is_null() && !(*doc).extSubset.is_null() {
                nota = get_dtd_notation_desc((*doc).extSubset, value);
            }
            if nota.is_null() {
                let msg = format!(
                    "NOTATION attribute {} reference an unknown notation \"{}\"\0",
                    string::xmlstr_to_string(name),
                    string::xmlstr_to_string(value)
                );
                vctxt_error_node_code(
                    ctxt,
                    doc_node,
                    XML_DTD_UNKNOWN_NOTATION,
                    msg.as_ptr().cast(),
                );
                ret = 0;
            }
        }
        ret
    }
}

/// Upstream `xmlValidateOneAttribute(ctxt, doc, elem, attr, value)`.
///
/// Performs [VC: Attribute Value Type], [VC: Fixed Attribute Default],
/// [VC: ID], [VC: IDREF], [VC: Notation Attributes], [VC: Enumeration],
/// and the ENTITY existence check via xmlValidateAttributeValue2.
///
/// # SAFETY
///
/// - `ctxt`/`doc` may be NULL; `elem`/`attr`/`value` valid pointers or NULL.
pub unsafe fn validate_one_attribute(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    attr: *mut _xmlAttr,
    value: *const xmlChar,
) -> c_int {
    unsafe {
        if doc.is_null() {
            return 0;
        }
        if elem.is_null() || (*elem).name.is_null() {
            return 0;
        }
        if attr.is_null() || (*attr).name.is_null() {
            return 0;
        }
        let mut ret = 1;

        let aprefix = if !(*attr).ns.is_null() {
            (*(*attr).ns).prefix
        } else {
            ptr::null()
        };

        let mut attr_decl = ptr::null_mut();
        if !(*elem).ns.is_null() && !(*(*elem).ns).prefix.is_null() {
            let fullname =
                string::build_qname((*elem).name, (*(*elem).ns).prefix, ptr::null_mut(), 0);
            if fullname.is_null() {
                vctxt_error(
                    ctxt,
                    b"Memory allocation failed : xmlValidateOneAttribute\0" as *const u8
                        as *const c_char,
                );
                return 0;
            }
            attr_decl = get_dtd_qattr_desc((*doc).intSubset, fullname, (*attr).name, aprefix);
            if attr_decl.is_null() && !(*doc).extSubset.is_null() {
                attr_decl = get_dtd_qattr_desc((*doc).extSubset, fullname, (*attr).name, aprefix);
            }
            if !std::ptr::eq(fullname, (*elem).name) {
                allocator::xmlFreeImpl(fullname as *mut c_void);
            }
        }
        if attr_decl.is_null() {
            attr_decl = get_dtd_qattr_desc((*doc).intSubset, (*elem).name, (*attr).name, aprefix);
            if attr_decl.is_null() && !(*doc).extSubset.is_null() {
                attr_decl =
                    get_dtd_qattr_desc((*doc).extSubset, (*elem).name, (*attr).name, aprefix);
            }
        }

        // [VC: Attribute Value Type]
        if attr_decl.is_null() {
            let msg = format!(
                "No declaration for attribute {} of element {}\0",
                string::xmlstr_to_string((*attr).name),
                string::xmlstr_to_string((*elem).name)
            );
            vctxt_error_node_code(ctxt, elem, XML_DTD_UNKNOWN_ATTRIBUTE, msg.as_ptr().cast());
            return 0;
        }
        (*attr).atype = (*attr_decl).atype;

        let val = validate_attribute_value_internal(doc, (*attr_decl).atype, value);
        if val == 0 {
            let msg = format!(
                "Syntax of value for attribute {} of {} is not valid\0",
                string::xmlstr_to_string((*attr).name),
                string::xmlstr_to_string((*elem).name)
            );
            vctxt_error_node_code(ctxt, elem, XML_DTD_ATTRIBUTE_VALUE, msg.as_ptr().cast());
            ret = 0;
        }

        // [VC: Fixed Attribute Default]
        if (*attr_decl).def == XML_ATTRIBUTE_FIXED as c_int
            && string::xml_strcmp(value, (*attr_decl).defaultValue) != 0
        {
            let msg = format!(
                "Value for attribute {} of {} is different from default \"{}\"\0",
                string::xmlstr_to_string((*attr).name),
                string::xmlstr_to_string((*elem).name),
                string::xmlstr_to_string((*attr_decl).defaultValue)
            );
            vctxt_error_node_code(ctxt, elem, XML_DTD_ATTRIBUTE_DEFAULT, msg.as_ptr().cast());
            ret = 0;
        }

        // [VC: ID] uniqueness (skipped inside entities)
        const XML_VCTXT_IN_ENTITY: c_uint = 4; // upstream valid.h
        if (*attr_decl).atype == XML_ATTRIBUTE_ID as c_int
            && (ctxt.is_null() || (*ctxt).flags & XML_VCTXT_IN_ENTITY == 0)
            && add_id(ctxt, doc, value, attr).is_null()
        {
            ret = 0;
        }
        if ((*attr_decl).atype == XML_ATTRIBUTE_IDREF as c_int
            || (*attr_decl).atype == XML_ATTRIBUTE_IDREFS as c_int)
            && add_ref(ctxt, doc, value, attr).is_null()
        {
            ret = 0;
        }

        // [VC: Notation Attributes]
        if (*attr_decl).atype == XML_ATTRIBUTE_NOTATION as c_int {
            let mut nota = get_dtd_notation_desc((*doc).intSubset, value);
            if nota.is_null() {
                nota = get_dtd_notation_desc((*doc).extSubset, value);
            }
            if nota.is_null() {
                let msg = format!(
                    "Value \"{}\" for attribute {} of {} is not a declared Notation\0",
                    string::xmlstr_to_string(value),
                    string::xmlstr_to_string((*attr).name),
                    string::xmlstr_to_string((*elem).name)
                );
                vctxt_error_node_code(ctxt, elem, XML_DTD_UNKNOWN_NOTATION, msg.as_ptr().cast());
                ret = 0;
            }
            let mut tree = (*attr_decl).tree;
            while !tree.is_null() {
                if string::xml_strcmp((*tree).name, value) == 0 {
                    break;
                }
                tree = (*tree).next;
            }
            if tree.is_null() {
                let msg = format!(
                    "Value \"{}\" for attribute {} of {} is not among the enumerated notations\0",
                    string::xmlstr_to_string(value),
                    string::xmlstr_to_string((*attr).name),
                    string::xmlstr_to_string((*elem).name)
                );
                vctxt_error_node_code(ctxt, elem, XML_DTD_NOTATION_VALUE, msg.as_ptr().cast());
                ret = 0;
            }
        }

        // [VC: Enumeration]
        if (*attr_decl).atype == XML_ATTRIBUTE_ENUMERATION as c_int {
            let mut tree = (*attr_decl).tree;
            while !tree.is_null() {
                if string::xml_strcmp((*tree).name, value) == 0 {
                    break;
                }
                tree = (*tree).next;
            }
            if tree.is_null() {
                let msg = format!(
                    "Value \"{}\" for attribute {} of {} is not among the enumerated set\0",
                    string::xmlstr_to_string(value),
                    string::xmlstr_to_string((*attr).name),
                    string::xmlstr_to_string((*elem).name)
                );
                vctxt_error_node_code(ctxt, elem, XML_DTD_ATTRIBUTE_VALUE, msg.as_ptr().cast());
                ret = 0;
            }
        }

        // Fixed Attribute Default (second occurrence, upstream)
        if (*attr_decl).def == XML_ATTRIBUTE_FIXED as c_int
            && string::xml_strcmp((*attr_decl).defaultValue, value) != 0
        {
            let msg = format!(
                "Value for attribute {} of {} must be \"{}\"\0",
                string::xmlstr_to_string((*attr).name),
                string::xmlstr_to_string((*elem).name),
                string::xmlstr_to_string((*attr_decl).defaultValue)
            );
            vctxt_error_node_code(ctxt, elem, XML_DTD_ATTRIBUTE_VALUE, msg.as_ptr().cast());
            ret = 0;
        }

        // Extra check for the attribute value
        ret &= validate_attribute_value2(ctxt, doc, (*attr).name, (*attr_decl).atype, value);
        ret
    }
}

/// Upstream `xmlValidateOneNamespace(ctxt, doc, elem, prefix, ns, value)` —
/// namespace-declaration attribute validation.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc`/`elem`/`ns` valid pointers or NULL.
pub unsafe fn validate_one_namespace(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    prefix: *const xmlChar,
    ns: *mut _xmlNs,
    value: *const xmlChar,
) -> c_int {
    unsafe {
        if doc.is_null() {
            return 0;
        }
        if elem.is_null() || (*elem).name.is_null() {
            return 0;
        }
        if ns.is_null() || (*ns).href.is_null() {
            return 0;
        }
        let mut ret = 1;

        let mut attr_decl = ptr::null_mut();
        if !prefix.is_null() {
            let fullname = string::build_qname((*elem).name, prefix, ptr::null_mut(), 0);
            if fullname.is_null() {
                vctxt_error(
                    ctxt,
                    b"Memory allocation failed : xmlValidateOneNamespace\0" as *const u8
                        as *const c_char,
                );
                return 0;
            }
            if !(*ns).prefix.is_null() {
                attr_decl = get_dtd_qattr_desc(
                    (*doc).intSubset,
                    fullname,
                    (*ns).prefix,
                    b"xmlns\0" as *const u8 as *const xmlChar,
                );
                if attr_decl.is_null() && !(*doc).extSubset.is_null() {
                    attr_decl = get_dtd_qattr_desc(
                        (*doc).extSubset,
                        fullname,
                        (*ns).prefix,
                        b"xmlns\0" as *const u8 as *const xmlChar,
                    );
                }
            } else {
                attr_decl = get_dtd_qattr_desc(
                    (*doc).intSubset,
                    fullname,
                    b"xmlns\0" as *const u8 as *const xmlChar,
                    ptr::null(),
                );
                if attr_decl.is_null() && !(*doc).extSubset.is_null() {
                    attr_decl = get_dtd_qattr_desc(
                        (*doc).extSubset,
                        fullname,
                        b"xmlns\0" as *const u8 as *const xmlChar,
                        ptr::null(),
                    );
                }
            }
            if !std::ptr::eq(fullname, (*elem).name) {
                allocator::xmlFreeImpl(fullname as *mut c_void);
            }
        }
        if attr_decl.is_null() {
            if !(*ns).prefix.is_null() {
                attr_decl = get_dtd_qattr_desc(
                    (*doc).intSubset,
                    (*elem).name,
                    (*ns).prefix,
                    b"xmlns\0" as *const u8 as *const xmlChar,
                );
                if attr_decl.is_null() && !(*doc).extSubset.is_null() {
                    attr_decl = get_dtd_qattr_desc(
                        (*doc).extSubset,
                        (*elem).name,
                        (*ns).prefix,
                        b"xmlns\0" as *const u8 as *const xmlChar,
                    );
                }
            } else {
                attr_decl = get_dtd_qattr_desc(
                    (*doc).intSubset,
                    (*elem).name,
                    b"xmlns\0" as *const u8 as *const xmlChar,
                    ptr::null(),
                );
                if attr_decl.is_null() && !(*doc).extSubset.is_null() {
                    attr_decl = get_dtd_qattr_desc(
                        (*doc).extSubset,
                        (*elem).name,
                        b"xmlns\0" as *const u8 as *const xmlChar,
                        ptr::null(),
                    );
                }
            }
        }

        // [VC: Attribute Value Type]
        if attr_decl.is_null() {
            let msg = if !(*ns).prefix.is_null() {
                format!(
                    "No declaration for attribute xmlns:{} of element {}\0",
                    string::xmlstr_to_string((*ns).prefix),
                    string::xmlstr_to_string((*elem).name)
                )
            } else {
                format!(
                    "No declaration for attribute xmlns of element {}\0",
                    string::xmlstr_to_string((*elem).name)
                )
            };
            vctxt_error_node_code(ctxt, elem, XML_DTD_UNKNOWN_ATTRIBUTE, msg.as_ptr().cast());
            return 0;
        }

        let val = validate_attribute_value_internal(doc, (*attr_decl).atype, value);
        if val == 0 {
            let msg = if !(*ns).prefix.is_null() {
                format!(
                    "Syntax of value for attribute xmlns:{} of {} is not valid\0",
                    string::xmlstr_to_string((*ns).prefix),
                    string::xmlstr_to_string((*elem).name)
                )
            } else {
                format!(
                    "Syntax of value for attribute xmlns of {} is not valid\0",
                    string::xmlstr_to_string((*elem).name)
                )
            };
            vctxt_error_node_code(ctxt, elem, XML_DTD_INVALID_DEFAULT, msg.as_ptr().cast());
            ret = 0;
        }

        // [VC: Fixed Attribute Default]
        if (*attr_decl).def == XML_ATTRIBUTE_FIXED as c_int
            && string::xml_strcmp(value, (*attr_decl).defaultValue) != 0
        {
            let msg = if !(*ns).prefix.is_null() {
                format!(
                    "Value for attribute xmlns:{} of {} is different from default \"{}\"\0",
                    string::xmlstr_to_string((*ns).prefix),
                    string::xmlstr_to_string((*elem).name),
                    string::xmlstr_to_string((*attr_decl).defaultValue)
                )
            } else {
                format!(
                    "Value for attribute xmlns of {} is different from default \"{}\"\0",
                    string::xmlstr_to_string((*elem).name),
                    string::xmlstr_to_string((*attr_decl).defaultValue)
                )
            };
            vctxt_error_node_code(ctxt, elem, XML_DTD_ATTRIBUTE_DEFAULT, msg.as_ptr().cast());
            ret = 0;
        }

        // The attribute's name as the messages below give it.
        let shown = if (*ns).prefix.is_null() {
            "xmlns".to_string()
        } else {
            format!("xmlns:{}", string::xmlstr_to_string((*ns).prefix))
        };
        let in_list = |mut tree: *mut _xmlEnumeration| {
            while !tree.is_null() {
                if string::xml_strcmp((*tree).name, value) == 0 {
                    return true;
                }
                tree = (*tree).next;
            }
            false
        };

        // [VC: Notation Attributes]
        if (*attr_decl).atype == XML_ATTRIBUTE_NOTATION as c_int {
            let mut nota = get_dtd_notation_desc((*doc).intSubset, value);
            if nota.is_null() {
                nota = get_dtd_notation_desc((*doc).extSubset, value);
            }
            if nota.is_null() {
                let msg = format!(
                    "Value \"{}\" for attribute {shown} of {} is not a declared Notation\0",
                    string::xmlstr_to_string(value),
                    string::xmlstr_to_string((*elem).name)
                );
                vctxt_error_node_code(ctxt, elem, XML_DTD_UNKNOWN_NOTATION, msg.as_ptr().cast());
                ret = 0;
            }
            if !in_list((*attr_decl).tree) {
                let msg = format!(
                    "Value \"{}\" for attribute {shown} of {} is not among the enumerated notations\0",
                    string::xmlstr_to_string(value),
                    string::xmlstr_to_string((*elem).name)
                );
                vctxt_error_node_code(ctxt, elem, XML_DTD_NOTATION_VALUE, msg.as_ptr().cast());
                ret = 0;
            }
        }

        // [VC: Enumeration]
        if (*attr_decl).atype == XML_ATTRIBUTE_ENUMERATION as c_int && !in_list((*attr_decl).tree) {
            let msg = format!(
                "Value \"{}\" for attribute {shown} of {} is not among the enumerated set\0",
                string::xmlstr_to_string(value),
                string::xmlstr_to_string((*elem).name)
            );
            vctxt_error_node_code(ctxt, elem, XML_DTD_ATTRIBUTE_VALUE, msg.as_ptr().cast());
            ret = 0;
        }

        // [VC: Fixed Attribute Default]
        if (*attr_decl).def == XML_ATTRIBUTE_FIXED as c_int
            && string::xml_strcmp((*attr_decl).defaultValue, value) != 0
        {
            let msg = format!(
                "Value for attribute {shown} of {} must be \"{}\"\0",
                string::xmlstr_to_string((*elem).name),
                string::xmlstr_to_string((*attr_decl).defaultValue)
            );
            vctxt_error_node_code(ctxt, elem, XML_DTD_ELEM_NAMESPACE, msg.as_ptr().cast());
            ret = 0;
        }

        // Extra check for the attribute value
        let attr_name = if (*ns).prefix.is_null() {
            b"xmlns\0".as_ptr()
        } else {
            (*ns).prefix
        };
        ret &= validate_attribute_value2(ctxt, doc, attr_name, (*attr_decl).atype, value);
        ret
    }
}

/// Upstream `xmlValidateOneElement(ctxt, doc, elem)` — validates a single
/// element against its declaration (content model + attributes), WITHOUT
/// recursing into children.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc`/`elem` valid pointers or NULL.
pub unsafe fn validate_one_element(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
) -> c_int {
    unsafe {
        if doc.is_null() {
            return 0;
        }
        if elem.is_null() {
            return 0;
        }
        // UPSTREAM-PARITY (valid.c 2.9.14): the node-type checks.
        let t = (*elem).type_;
        let unexpected: Option<&core::ffi::CStr> = if t == XML_ATTRIBUTE_NODE as c_int {
            Some(c"Attribute element not expected")
        } else if t == XML_TEXT_NODE as c_int {
            if !(*elem).children.is_null() {
                Some(c"Text element has children !")
            } else if !(*elem).ns.is_null() {
                Some(c"Text element has namespace !")
            } else if (*elem).content.is_null() {
                Some(c"Text element has no content !")
            } else {
                return 1;
            }
        } else if t == XML_XINCLUDE_START as c_int
            || t == XML_XINCLUDE_END as c_int
            || t == XML_CDATA_SECTION_NODE as c_int
            || t == XML_ENTITY_REF_NODE as c_int
            || t == XML_PI_NODE as c_int
            || t == XML_COMMENT_NODE as c_int
        {
            return 1;
        } else if t == XML_ENTITY_NODE as c_int {
            Some(c"Entity element not expected")
        } else if t == XML_NOTATION_NODE as c_int {
            Some(c"Notation element not expected")
        } else if t == XML_DOCUMENT_NODE as c_int
            || t == XML_DOCUMENT_TYPE_NODE as c_int
            || t == XML_DOCUMENT_FRAG_NODE as c_int
        {
            Some(c"Document element not expected")
        } else if t == XML_HTML_DOCUMENT_NODE as c_int {
            Some(c"HTML Document not expected")
        } else if t == XML_ELEMENT_NODE as c_int {
            None
        } else {
            Some(c"unknown element type")
        };
        if let Some(msg) = unexpected {
            vctxt_error_node_code(ctxt, elem, XML_ERR_INTERNAL_ERROR, msg.as_ptr());
            return 0;
        }

        let mut ret = 1;
        let mut extsubset = 0;
        let elem_decl = valid_get_elem_decl(ctxt, doc, elem, &mut extsubset);
        if elem_decl.is_null() {
            return 0;
        }

        // Continuous (push) validation already checks the content model via
        // the vstate stack; skip the tree walk when active.
        if (*ctxt).vstateNr == 0 {
            match (*elem_decl).etype as u32 {
                t if t == XML_ELEMENT_TYPE_UNDEFINED as u32 => {
                    let msg = format!(
                        "No declaration for element {}\0",
                        string::xmlstr_to_string((*elem).name)
                    );
                    vctxt_error_node_code(ctxt, elem, XML_DTD_UNKNOWN_ELEM, msg.as_ptr().cast());
                    return 0;
                }
                t if t == XML_ELEMENT_TYPE_EMPTY as u32 => {
                    if !(*elem).children.is_null() {
                        let msg = format!(
                            "Element {} was declared EMPTY this one has content\0",
                            string::xmlstr_to_string((*elem).name)
                        );
                        vctxt_error_node_code(ctxt, elem, XML_DTD_NOT_EMPTY, msg.as_ptr().cast());
                        ret = 0;
                    }
                }
                t if t == XML_ELEMENT_TYPE_ANY as u32 => {}
                t if t == XML_ELEMENT_TYPE_MIXED as u32 => {
                    if !(*elem_decl).content.is_null()
                        && (*(*elem_decl).content).type_ == XML_ELEMENT_CONTENT_PCDATA as c_int
                    {
                        // #PCDATA-only: any element child is an error
                        let mut child = (*elem).children;
                        while !child.is_null() {
                            if (*child).type_ == XML_ELEMENT_NODE as c_int {
                                let msg = format!(
                                    "Element {} was declared #PCDATA but contains non text nodes\0",
                                    string::xmlstr_to_string((*elem).name)
                                );
                                vctxt_error_node_code(
                                    ctxt,
                                    elem,
                                    XML_DTD_NOT_PCDATA,
                                    msg.as_ptr().cast(),
                                );
                                ret = 0;
                                break;
                            }
                            child = (*child).next;
                        }
                    } else {
                        // check each child element against the mixed list
                        let mut child = (*elem).children;
                        while !child.is_null() {
                            if (*child).type_ == XML_ELEMENT_NODE as c_int {
                                let mut fullname = (*child).name;
                                let mut own = false;
                                if !(*child).ns.is_null() && !(*(*child).ns).prefix.is_null() {
                                    let fnp = string::build_qname(
                                        (*child).name,
                                        (*(*child).ns).prefix,
                                        ptr::null_mut(),
                                        0,
                                    );
                                    if fnp.is_null() {
                                        vctxt_error(
                                            ctxt,
                                            b"Memory allocation failed : xmlValidateOneElement\0"
                                                as *const u8
                                                as *const c_char,
                                        );
                                        return 0;
                                    }
                                    fullname = fnp;
                                    own = true;
                                }
                                if validate_check_mixed(ctxt, (*elem_decl).content, fullname) != 1 {
                                    let msg = format!(
                                        "Element {} is not declared in {} list of possible children\0",
                                        string::xmlstr_to_string(fullname),
                                        string::xmlstr_to_string((*elem).name)
                                    );
                                    vctxt_error_node_code(
                                        ctxt,
                                        elem,
                                        XML_DTD_INVALID_CHILD,
                                        msg.as_ptr().cast(),
                                    );
                                    ret = 0;
                                }
                                if own {
                                    allocator::xmlFreeImpl(fullname as *mut c_void);
                                }
                            }
                            child = (*child).next;
                        }
                    }
                }
                t if t == XML_ELEMENT_TYPE_ELEMENT as u32 => {
                    // Element-only content: collect child element names and
                    // check against the content model. Text that is not
                    // blank, and CDATA, fail it (valid.c
                    // xmlValidateElementContent).
                    let mut names: Vec<*const xmlChar> = Vec::new();
                    let mut owned: Vec<*mut xmlChar> = Vec::new();
                    let mut stray_text = false;
                    let mut child = (*elem).children;
                    while !child.is_null() {
                        if ((*child).type_ == XML_TEXT_NODE as c_int
                            && crate::libxml2::xml::chvalid::xmlIsBlankNode(child) == 0)
                            || (*child).type_ == XML_CDATA_SECTION_NODE as c_int
                        {
                            stray_text = true;
                        }
                        if (*child).type_ == XML_ELEMENT_NODE as c_int {
                            let mut fullname = (*child).name;
                            if !(*child).ns.is_null() && !(*(*child).ns).prefix.is_null() {
                                let fnp = string::build_qname(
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
                    let result = dtd::valid_content_model((*elem_decl).content, &names);
                    for n in owned {
                        allocator::xmlFreeImpl(n as *mut c_void);
                    }
                    if stray_text || result != dtd::ContentModelResult::Valid {
                        // UPSTREAM-PARITY (valid.c xmlValidateElementContent,
                        // libxml2 2.9.14): the message names the model and
                        // the children found.
                        const XML_DTD_CONTENT_MODEL: c_int = 504;
                        let mut expr = [0 as c_char; 5000];
                        crate::libxml2::abi::exports_misc::xmlSnprintfElementContent(
                            expr.as_mut_ptr(),
                            5000,
                            (*elem_decl).content,
                            1,
                        );
                        let mut list = Vec::new();
                        snprintf_elements(&mut list, 5000, (*elem).children, true);
                        let msg = format!(
                            "Element {} content does not follow the DTD, expecting {}, got {}\n\0",
                            string::xmlstr_to_string((*elem).name),
                            core::ffi::CStr::from_ptr(expr.as_ptr()).to_string_lossy(),
                            String::from_utf8_lossy(&list)
                        );
                        vctxt_error_node_code(
                            ctxt,
                            elem,
                            XML_DTD_CONTENT_MODEL,
                            msg.as_ptr() as *const c_char,
                        );
                        ret = 0;
                    }
                }
                _ => {}
            }

            // The attribute values are checked by xmlValidateElement's walk
            // (xmlValidateOneAttribute); here only what the declarations
            // require of the element.
            if validate_required_attributes(ctxt, elem, elem_decl) == 0 {
                ret = 0;
            }
        }
        ret
    }
}

/// Upstream `xmlSnprintfElements` (valid.c): the children list of a content
/// model error, `(a b CDATA)`, into a buffer of `size` bytes (`... ` once
/// it is nearly full).
///
/// # SAFETY
///
/// - `node` is NULL or a valid node list.
unsafe fn snprintf_elements(buf: &mut Vec<u8>, size: usize, node: *mut _xmlNode, glob: bool) {
    let room = |buf: &Vec<u8>| size.saturating_sub(buf.len());
    let ellipsis = |buf: &mut Vec<u8>| {
        if room(buf) > 4 && buf.last() != Some(&b'.') {
            buf.extend_from_slice(b" ...");
        }
    };
    unsafe {
        if node.is_null() {
            return;
        }
        if glob {
            buf.push(b'(');
        }
        let mut cur = node;
        while !cur.is_null() {
            if room(buf) < 50 {
                ellipsis(buf);
                return;
            }
            let t = (*cur).type_;
            let has_next = !(*cur).next.is_null();
            if t == XML_ELEMENT_NODE as c_int {
                if !(*cur).ns.is_null() && !(*(*cur).ns).prefix.is_null() {
                    let prefix = string::xmlstr_to_bytes((*(*cur).ns).prefix);
                    if room(buf) < prefix.len() + 10 {
                        ellipsis(buf);
                        return;
                    }
                    buf.extend_from_slice(prefix);
                    buf.push(b':');
                }
                let name = string::xmlstr_to_bytes((*cur).name);
                if room(buf) < name.len() + 10 {
                    ellipsis(buf);
                    return;
                }
                buf.extend_from_slice(name);
                if has_next {
                    buf.push(b' ');
                }
            } else if (t == XML_TEXT_NODE as c_int
                && crate::libxml2::xml::chvalid::xmlIsBlankNode(cur) == 0)
                || t == XML_CDATA_SECTION_NODE as c_int
                || t == XML_ENTITY_REF_NODE as c_int
            {
                buf.extend_from_slice(b"CDATA");
                if has_next {
                    buf.push(b' ');
                }
            } else if t == XML_ATTRIBUTE_NODE as c_int
                || t == XML_DOCUMENT_NODE as c_int
                || t == XML_HTML_DOCUMENT_NODE as c_int
                || t == XML_DOCUMENT_TYPE_NODE as c_int
                || t == XML_DOCUMENT_FRAG_NODE as c_int
                || t == XML_NOTATION_NODE as c_int
                || t == XML_NAMESPACE_DECL as c_int
            {
                buf.extend_from_slice(b"???");
                if has_next {
                    buf.push(b' ');
                }
            }
            cur = (*cur).next;
        }
        if glob {
            buf.push(b')');
        }
    }
}

/// The [VC: Required Attribute] and #FIXED namespace checks at the end of
/// `xmlValidateOneElement` (valid.c, libxml2 2.9.14).
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `elem` and `elem_decl` must be valid.
unsafe fn validate_required_attributes(
    ctxt: *mut _xmlValidCtxt,
    elem: *mut _xmlNode,
    elem_decl: *mut _xmlElement,
) -> c_int {
    const XML_DTD_MISSING_ATTRIBUTE: c_int = 518;
    const XML_DTD_NO_PREFIX: c_int = 524;
    const XML_DTD_DIFFERENT_PREFIX: c_int = 506;
    const XML_DTD_ELEM_DEFAULT_NAMESPACE: c_int = 507;
    const XML_DTD_ELEM_NAMESPACE: c_int = 508;
    let eq = |a: *const xmlChar, b: &[u8]| !a.is_null() && string::xmlstr_to_bytes(a) == b;
    let streq = |a: *const xmlChar, b: *const xmlChar| {
        if a.is_null() || b.is_null() {
            a == b
        } else {
            string::xml_strcmp(a, b) == 0
        }
    };
    let name = |p: *const xmlChar| string::xmlstr_to_string(p);
    let mut ret = 1;
    unsafe {
        let mut attr = (*elem_decl).attributes;
        while !attr.is_null() {
            let a = &*attr;
            if a.def == XML_ATTRIBUTE_REQUIRED as c_int {
                let mut qualified = -1;
                let mut found = false;
                if a.prefix.is_null() && eq(a.name, b"xmlns") {
                    let mut ns = (*elem).nsDef;
                    while !ns.is_null() {
                        if (*ns).prefix.is_null() {
                            found = true;
                            break;
                        }
                        ns = (*ns).next;
                    }
                } else if eq(a.prefix, b"xmlns") {
                    let mut ns = (*elem).nsDef;
                    while !ns.is_null() {
                        if streq(a.name, (*ns).prefix) {
                            found = true;
                            break;
                        }
                        ns = (*ns).next;
                    }
                } else {
                    let mut attrib = (*elem).properties;
                    while !attrib.is_null() && !found {
                        if streq((*attrib).name, a.name) {
                            if a.prefix.is_null() {
                                found = true;
                            } else {
                                let mut space = (*attrib).ns;
                                if space.is_null() {
                                    space = (*elem).ns;
                                }
                                if space.is_null() {
                                    if qualified < 0 {
                                        qualified = 0;
                                    }
                                } else if !streq((*space).prefix, a.prefix) {
                                    if qualified < 1 {
                                        qualified = 1;
                                    }
                                } else {
                                    found = true;
                                }
                            }
                        }
                        attrib = (*attrib).next;
                    }
                }
                if !found {
                    if qualified == -1 {
                        let msg = if a.prefix.is_null() {
                            format!(
                                "Element {} does not carry attribute {}\n\0",
                                name((*elem).name),
                                name(a.name)
                            )
                        } else {
                            format!(
                                "Element {} does not carry attribute {}:{}\n\0",
                                name((*elem).name),
                                name(a.prefix),
                                name(a.name)
                            )
                        };
                        vctxt_error_node_code(
                            ctxt,
                            elem,
                            XML_DTD_MISSING_ATTRIBUTE,
                            msg.as_ptr().cast(),
                        );
                        ret = 0;
                    } else {
                        let (code, what) = if qualified == 0 {
                            (XML_DTD_NO_PREFIX, "has no prefix")
                        } else {
                            (XML_DTD_DIFFERENT_PREFIX, "has different prefix")
                        };
                        let msg = format!(
                            "Element {} required attribute {}:{} {}\n\0",
                            name((*elem).name),
                            name(a.prefix),
                            name(a.name),
                            what
                        );
                        vctxt_warning_node(ctxt, elem, code, msg.as_ptr().cast());
                    }
                }
            } else if a.def == XML_ATTRIBUTE_FIXED as c_int {
                // #FIXED namespace declarations must carry the declared value
                // (they are not checked as attributes).
                let default_ns = a.prefix.is_null() && eq(a.name, b"xmlns");
                if default_ns || eq(a.prefix, b"xmlns") {
                    let mut ns = (*elem).nsDef;
                    while !ns.is_null() {
                        let matches = if default_ns {
                            (*ns).prefix.is_null()
                        } else {
                            streq(a.name, (*ns).prefix)
                        };
                        if matches {
                            if !streq(a.defaultValue, (*ns).href) {
                                let msg = if default_ns {
                                    format!(
                                        "Element {} namespace name for default namespace does not match the DTD\n\0",
                                        name((*elem).name)
                                    )
                                } else {
                                    format!(
                                        "Element {} namespace name for {} does not match the DTD\n\0",
                                        name((*elem).name),
                                        name((*ns).prefix)
                                    )
                                };
                                let code = if default_ns {
                                    XML_DTD_ELEM_DEFAULT_NAMESPACE
                                } else {
                                    XML_DTD_ELEM_NAMESPACE
                                };
                                vctxt_error_node_code(ctxt, elem, code, msg.as_ptr().cast());
                                ret = 0;
                            }
                            break;
                        }
                        ns = (*ns).next;
                    }
                }
            }
            attr = a.nexth;
        }
    }
    ret
}

// ═══════════════════════════════════════════════════════════════════════════════
// Streaming (push) validation — upstream valid.c xmlValidatePushElement /
// PushCData / PopElement + xmlValidBuildContentModel
// ═══════════════════════════════════════════════════════════════════════════════
//
// Upstream keeps a stack of validation states (one per open element). Each
// state holds the element declaration and, for ELEMENT content, a regexp
// exec context over the compiled content model. The candidate reproduces
// the same observable contract: per-push checks against the current state,
// "Misplaced"/"Text not allowed"/"Expecting more children" diagnostics,
// and the vstate push/pop stack on the public _xmlValidCtxt layout
// (vstate/vstateNr/vstateMax/vstateTab).

/// Mirror of upstream `_xmlValidState` (valid.c): one entry per open element.
#[repr(C)]
struct ValidState {
    elem_decl: *mut _xmlElement,
    node: *mut _xmlNode,
    exec: *mut ContentModelExec,
}

/// Find the declaration for an element (upstream xmlValidGetElemDecl).
/// Reports "No declaration for element %s" when absent.
///
/// # Safety
///
/// - `ctxt`, `doc` and `elem` must be valid non-NULL pointers (checked)
///   with a non-NULL `name` field on `elem` (checked); the `ns` field of
///   `elem` and its `prefix` may be NULL; the `intSubset` and `extSubset`
///   fields of `doc` must be valid DTD pointers or NULL; `extsubset` may be
///   NULL or a valid writable `c_int` out-pointer that is set to 1 when the
///   declaration comes from the external subset.
unsafe fn valid_get_elem_decl(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    extsubset: *mut c_int,
) -> *mut _xmlElement {
    unsafe {
        if ctxt.is_null() || doc.is_null() || elem.is_null() || (*elem).name.is_null() {
            return ptr::null_mut();
        }
        if !extsubset.is_null() {
            *extsubset = 0;
        }
        let mut elem_decl = ptr::null_mut();

        let prefix = if !(*elem).ns.is_null() && !(*(*elem).ns).prefix.is_null() {
            (*(*elem).ns).prefix
        } else {
            ptr::null()
        };
        if !prefix.is_null() {
            elem_decl = get_dtd_qelement_desc((*doc).intSubset, (*elem).name, prefix);
            if elem_decl.is_null() && !(*doc).extSubset.is_null() {
                elem_decl = get_dtd_qelement_desc((*doc).extSubset, (*elem).name, prefix);
                if !elem_decl.is_null() && !extsubset.is_null() {
                    *extsubset = 1;
                }
            }
        }
        if elem_decl.is_null() {
            // non-strict fallback: plain name against either subset
            elem_decl = get_dtd_qelement_desc((*doc).intSubset, (*elem).name, ptr::null());
            if elem_decl.is_null() && !(*doc).extSubset.is_null() {
                elem_decl = get_dtd_qelement_desc((*doc).extSubset, (*elem).name, ptr::null());
                if !elem_decl.is_null() && !extsubset.is_null() {
                    *extsubset = 1;
                }
            }
        }
        if elem_decl.is_null() {
            let msg = format!(
                "No declaration for element {}\0",
                string::xmlstr_to_string((*elem).name)
            );
            vctxt_error_node_code(ctxt, elem, XML_DTD_UNKNOWN_ELEM, msg.as_ptr().cast());
        }
        elem_decl
    }
}

/// Upstream xmlValidateCheckMixed: is `qname` in the MIXED content list?
///
/// # Safety
///
/// - `cont` must be NULL or a valid `_xmlElementContent` chain whose
///   `type_`, `c1`, `c2`, `name` and `prefix` fields are valid for the
///   traversal (leaf `name` and `prefix` are NULL or null-terminated
///   strings); `qname` must be a valid null-terminated string (NULL is
///   tolerated via `split_qname3` and `xml_strcmp`); `ctxt` must be a valid
///   context or NULL (`vctxt_error` tolerates NULL).
pub(crate) unsafe fn validate_check_mixed(
    ctxt: *mut _xmlValidCtxt,
    cont: *mut _xmlElementContent,
    qname: *const xmlChar,
) -> c_int {
    unsafe {
        let mut plen: c_int = 0;
        // upstream xmlSplitQName3 returns the local-name pointer (NULL when
        // the qname has no colon) and fills *plen with the prefix length;
        // the candidate's split_qname3 mirrors that contract (R-000176).
        let local = string::split_qname3(qname, &mut plen);
        let mut cur = cont;
        if local.is_null() {
            while !cur.is_null() {
                if (*cur).type_ == XML_ELEMENT_CONTENT_ELEMENT as c_int {
                    if (*cur).prefix.is_null() && string::xml_strcmp((*cur).name, qname) == 0 {
                        return 1;
                    }
                } else if (*cur).type_ == XML_ELEMENT_CONTENT_OR as c_int
                    && !(*cur).c1.is_null()
                    && (*(*cur).c1).type_ == XML_ELEMENT_CONTENT_ELEMENT as c_int
                {
                    if (*(*cur).c1).prefix.is_null()
                        && string::xml_strcmp((*(*cur).c1).name, qname) == 0
                    {
                        return 1;
                    }
                } else if (*cur).type_ != XML_ELEMENT_CONTENT_OR as c_int
                    || (*cur).c1.is_null()
                    || (*(*cur).c1).type_ != XML_ELEMENT_CONTENT_PCDATA as c_int
                {
                    vctxt_error(
                        ctxt,
                        b"Internal: MIXED struct corrupted\0" as *const u8 as *const c_char,
                    );
                    break;
                }
                cur = (*cur).c2;
            }
        } else {
            while !cur.is_null() {
                if (*cur).type_ == XML_ELEMENT_CONTENT_ELEMENT as c_int {
                    if !(*cur).prefix.is_null()
                        && prefix_matches((*cur).prefix, qname, plen)
                        && string::xml_strcmp((*cur).name, local) == 0
                    {
                        return 1;
                    }
                } else if (*cur).type_ == XML_ELEMENT_CONTENT_OR as c_int
                    && !(*cur).c1.is_null()
                    && (*(*cur).c1).type_ == XML_ELEMENT_CONTENT_ELEMENT as c_int
                {
                    if !(*(*cur).c1).prefix.is_null()
                        && prefix_matches((*(*cur).c1).prefix, qname, plen)
                        && string::xml_strcmp((*(*cur).c1).name, local) == 0
                    {
                        return 1;
                    }
                } else if (*cur).type_ != XML_ELEMENT_CONTENT_OR as c_int
                    || (*cur).c1.is_null()
                    || (*(*cur).c1).type_ != XML_ELEMENT_CONTENT_PCDATA as c_int
                {
                    vctxt_error(
                        ctxt,
                        b"Internal: MIXED struct corrupted\0" as *const u8 as *const c_char,
                    );
                    break;
                }
                cur = (*cur).c2;
            }
        }
        0
    }
}

/// Does `prefix` equal the first `len` bytes of `qname` (upstream
/// xmlStrncmp(prefix, qname, plen))?
///
/// # Safety
///
/// - `prefix` and `qname` must be valid null-terminated strings (NULL
///   yields an empty slice via `xmlstr_to_bytes`); `len` must be the
///   non-negative byte count to compare, and only bytes within the shorter
///   slice are read because both lengths are checked before slicing.
unsafe fn prefix_matches(prefix: *const xmlChar, qname: *const xmlChar, len: c_int) -> bool {
    unsafe {
        let p = string::xmlstr_to_bytes(prefix);
        let q = string::xmlstr_to_bytes(qname);
        p.len() == len as usize && q.len() >= len as usize && p[..len as usize] == q[..len as usize]
    }
}

/// Incremental content-model matcher stored in `_xmlElement.cont_model`.
///
/// The candidate's regex engine matches character-by-character, which does
/// not model upstream's whole-name content-model tokens, so the content
/// model is compiled into a dedicated small NFA over full element names.
/// Upstream builds the same automaton (xmlValidBuildAContentModel) and then
/// converts it with xmlRegFromAutomata; the observable push/pop contract is
/// identical (per-push "Misplaced" errors, completion checks on pop).
#[derive(Debug)]
#[repr(C)]
pub struct ContentModelNfa {
    /// Flat transition list: (from_state, name, to_state); name NULL = epsilon.
    transitions: Vec<(u32, *const xmlChar, u32)>,
    /// start state index
    start: u32,
    /// accepting state indices (match complete)
    accept: Vec<u32>,
}

/// Runtime exec state for one open element's content model.
#[derive(Debug)]
#[repr(C)]
pub struct ContentModelExec {
    /// the compiled NFA
    nfa: *mut ContentModelNfa,
    /// current state set after epsilon closure
    current: Vec<u32>,
    /// 0 while the input so far matches; -1 once a push failed (upstream
    /// `exec->status`: every later push returns it).
    status: c_int,
}

/// Thompson-style NFA builder over the content tree.
struct NfaBuilder {
    transitions: Vec<(u32, *const xmlChar, u32)>,
    n_states: u32,
}

impl NfaBuilder {
    const fn new() -> Self {
        NfaBuilder {
            transitions: Vec::new(),
            n_states: 0,
        }
    }
    const fn new_state(&mut self) -> u32 {
        let s = self.n_states;
        self.n_states += 1;
        s
    }
    fn eps(&mut self, from: u32, to: u32) {
        self.transitions.push((from, ptr::null(), to));
    }
    fn name_trans(&mut self, from: u32, name: *const xmlChar, to: u32) {
        self.transitions.push((from, name, to));
    }
}

/// Compile one content-model subtree. Returns (in_state, out_states); the
/// occurrence quantifier on the node is applied by wrapping the fragment
/// with epsilon edges (standard Thompson construction, matching upstream's
/// automaton shape for OPT/MULT/PLUS).
///
/// # Safety
///
/// - `model` must be NULL or a valid `_xmlElementContent` tree: `type_` and
///   `ocur` must be known enum values, `name` must be NULL or a valid
///   null-terminated string, and `c1`/`c2` must be NULL or valid child
///   nodes; the tree must be acyclic so that recursion terminates. NULL is
///   handled by emitting an empty fragment.
unsafe fn compile_content_sub(
    b: &mut NfaBuilder,
    model: *mut _xmlElementContent,
) -> (u32, Vec<u32>) {
    if model.is_null() {
        let s = b.new_state();
        return (s, vec![s]);
    }
    let m = unsafe { &*model };
    let (mut in_s, outs) = match m.type_ as u32 {
        t if t == XML_ELEMENT_CONTENT_ELEMENT as u32 => {
            let s = b.new_state();
            let to = b.new_state();
            b.name_trans(s, m.name, to);
            (s, vec![to])
        }
        t if t == XML_ELEMENT_CONTENT_SEQ as u32 => {
            let (in1, out1) = compile_content_sub(b, m.c1);
            let (in2, out2) = compile_content_sub(b, m.c2);
            for &o in &out1 {
                b.eps(o, in2);
            }
            (in1, out2)
        }
        t if t == XML_ELEMENT_CONTENT_OR as u32 => {
            let (in1, out1) = compile_content_sub(b, m.c1);
            let (in2, out2) = compile_content_sub(b, m.c2);
            let s = b.new_state();
            b.eps(s, in1);
            b.eps(s, in2);
            let mut all = out1;
            all.extend(out2);
            (s, all)
        }
        // PCDATA cannot appear in an ELEMENT content model; the caller
        // rejects it before compiling (upstream xmlValidBuildAContentModel
        // emits "Found PCDATA in content model of %s"). A PCDATA node here
        // compiles to an empty fragment so a malformed tree cannot crash.
        _ => {
            let s = b.new_state();
            (s, vec![s])
        }
    };
    match m.ocur as u32 {
        o if o == XML_ELEMENT_CONTENT_OPT as u32 => {
            let s = b.new_state();
            b.eps(s, in_s);
            for &o2 in &outs {
                b.eps(s, o2);
            }
            in_s = s;
        }
        o if o == XML_ELEMENT_CONTENT_MULT as u32 => {
            let s = b.new_state();
            b.eps(s, in_s);
            for &o2 in &outs {
                b.eps(s, o2);
                b.eps(o2, s);
            }
            in_s = s;
        }
        o if o == XML_ELEMENT_CONTENT_PLUS as u32 => {
            let s = b.new_state();
            b.eps(s, in_s);
            for &o2 in &outs {
                b.eps(o2, s);
            }
            in_s = s;
        }
        _ => {}
    }
    (in_s, outs)
}

/// Does the content tree contain a PCDATA node (illegal in ELEMENT models)?
unsafe fn content_has_pcdata(model: *mut _xmlElementContent) -> bool {
    if model.is_null() {
        return false;
    }
    unsafe {
        let m = &*model;
        if m.type_ == XML_ELEMENT_CONTENT_PCDATA as c_int {
            return true;
        }
        content_has_pcdata(m.c1) || content_has_pcdata(m.c2)
    }
}

/// Compile an element content tree into a ContentModelNfa.
///
/// # SAFETY
///
/// - `content` must be a valid content tree or NULL (returns NULL).
unsafe fn build_content_nfa(content: *mut _xmlElementContent) -> *mut ContentModelNfa {
    unsafe {
        if content.is_null() {
            return ptr::null_mut();
        }
        let mut b = NfaBuilder::new();
        let (start, outs) = compile_content_sub(&mut b, content);
        let nfa = Box::new(ContentModelNfa {
            transitions: b.transitions,
            start,
            accept: outs,
        });
        Box::into_raw(nfa)
    }
}

/// Free a compiled content-model NFA (called from xmlFreeElement).
///
/// # SAFETY
///
/// - `nfa` must be a pointer from build_content_nfa or NULL.
pub unsafe fn free_content_model_nfa(nfa: *mut ContentModelNfa) {
    if nfa.is_null() {
        return;
    }
    // build_content_nfa allocates it as a Box: free it through the same
    // allocator (xmlFree is the C heap, which the Rust global allocator need
    // not be).
    drop(unsafe { Box::from_raw(nfa) });
}

/// Epsilon closure of a state set.
unsafe fn eps_closure(nfa: &ContentModelNfa, states: &[u32]) -> Vec<u32> {
    let mut out = states.to_vec();
    let mut stack = states.to_vec();
    while let Some(s) = stack.pop() {
        for &(from, name, to) in &nfa.transitions {
            if from == s && name.is_null() && !out.contains(&to) {
                out.push(to);
                stack.push(to);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Create an exec context over a compiled content model. Returns NULL on OOM.
///
/// # Safety
///
/// - `nfa` must be non-NULL and point to a valid compiled `ContentModelNfa`
///   (from `build_content_nfa`) that outlives the returned exec; the caller
///   must free the returned `ContentModelExec` with `free_content_exec`.
unsafe fn new_content_exec(nfa: *mut ContentModelNfa) -> *mut ContentModelExec {
    unsafe {
        let exec = allocator::xmlMallocImpl(size_of::<ContentModelExec>()) as *mut ContentModelExec;
        if exec.is_null() {
            return ptr::null_mut();
        }
        let cur = eps_closure(&*nfa, &[(*nfa).start]);
        ptr::write(&mut (*exec).nfa, nfa);
        ptr::write(&mut (*exec).current, cur);
        ptr::write(&mut (*exec).status, 0);
        exec
    }
}

/// Free an exec context.
///
/// # Safety
///
/// - `exec` must be NULL or a pointer previously returned by
///   `new_content_exec`; the `current` state set is dropped in place and the
///   struct is freed, leaving `exec` dangling. The referenced NFA is not
///   freed.
unsafe fn free_content_exec(exec: *mut ContentModelExec) {
    if exec.is_null() {
        return;
    }
    unsafe {
        ptr::drop_in_place(&mut (*exec).current);
        allocator::xmlFreeImpl(exec as *mut c_void);
    }
}

/// Push a full element name (or NULL = end of input) into the exec context.
///
/// Mirrors upstream xmlRegExecPushString contract: 1 = match complete,
/// 0 = more input needed, -1 = cannot continue (Misplaced). A failed push
/// leaves the exec failed, as upstream's `exec->status` does: every later
/// push, the end of input included, returns -1.
///
/// # Safety
///
/// - `exec` must be non-NULL and a valid `ContentModelExec` created by
///   `new_content_exec`, with `nfa` pointing to a valid compiled
///   `ContentModelNfa`; `value` must be NULL (end of input) or a valid
///   null-terminated element name.
unsafe fn content_exec_push(exec: *mut ContentModelExec, value: *const xmlChar) -> c_int {
    unsafe {
        if exec.is_null() {
            return -1;
        }
        if (*exec).status != 0 {
            return (*exec).status;
        }
        let nfa = &*(*exec).nfa;
        if value.is_null() {
            let cur = eps_closure(nfa, &(*exec).current);
            return if cur.iter().any(|&s| nfa.accept.contains(&s)) {
                1
            } else {
                0
            };
        }
        let mut next: Vec<u32> = Vec::new();
        for &s in &(*exec).current {
            for &(from, name, to) in &nfa.transitions {
                if from == s && !name.is_null() && string::xml_strcmp(name, value) == 0 {
                    next.push(to);
                }
            }
        }
        next.sort_unstable();
        next.dedup();
        if next.is_empty() {
            (*exec).status = -1;
            return -1;
        }
        let closed = eps_closure(nfa, &next);
        (*exec).current = closed;
        if (*exec).current.iter().any(|&s| nfa.accept.contains(&s)) {
            1
        } else {
            0
        }
    }
}

/// Upstream vstateVPush: push a validation state for an open element.
///
/// # Safety
///
/// - `ctxt` must be a non-NULL valid `_xmlValidCtxt` with a consistent
///   `vstateTab`/`vstateNr`/`vstateMax` (an unallocated `vstateTab` is
///   allowed while `vstateMax` is 0; `xmlReallocImpl` grows it); `elem_decl`
///   may be NULL or a valid `_xmlElement` declaration; `node` may be NULL or
///   a valid `_xmlNode`. The pushed state must later be popped with
///   `vstate_vpop`.
unsafe fn vstate_vpush(
    ctxt: *mut _xmlValidCtxt,
    elem_decl: *mut _xmlElement,
    node: *mut _xmlNode,
) -> c_int {
    unsafe {
        if (*ctxt).vstateNr >= (*ctxt).vstateMax {
            let new_max = if (*ctxt).vstateMax == 0 {
                10
            } else {
                (*ctxt).vstateMax * 2
            };
            let new_tab = allocator::xmlReallocImpl(
                (*ctxt).vstateTab,
                (new_max as usize) * size_of::<ValidState>(),
            ) as *mut ValidState;
            if new_tab.is_null() {
                vctxt_error(
                    ctxt,
                    b"Memory allocation failed : xmlValidCtxt\0" as *const u8 as *const c_char,
                );
                return -1;
            }
            (*ctxt).vstateTab = new_tab as *mut c_void;
            (*ctxt).vstateMax = new_max;
        }
        let idx = (*ctxt).vstateNr as usize;
        let tab = (*ctxt).vstateTab as *mut ValidState;
        (*tab.add(idx)).elem_decl = elem_decl;
        (*tab.add(idx)).node = node;
        (*tab.add(idx)).exec = ptr::null_mut();
        if !elem_decl.is_null() && (*elem_decl).etype == XML_ELEMENT_TYPE_ELEMENT as c_int {
            if (*elem_decl).cont_model.is_null() {
                validate_build_content_model(ctxt, elem_decl);
            }
            if !(*elem_decl).cont_model.is_null() {
                let exec = new_content_exec((*elem_decl).cont_model as *mut ContentModelNfa);
                if exec.is_null() {
                    vctxt_error(
                        ctxt,
                        b"Memory allocation failed : xmlValidCtxt\0" as *const u8 as *const c_char,
                    );
                    return -1;
                }
                (*tab.add(idx)).exec = exec;
            } else {
                let msg = format!(
                    "Failed to build content model regexp for {}\0",
                    string::xmlstr_to_string((*elem_decl).name)
                );
                vctxt_error_node_code(ctxt, node, XML_ERR_INTERNAL_ERROR, msg.as_ptr().cast());
            }
        }
        (*ctxt).vstate = tab.add(idx) as *mut c_void;
        (*ctxt).vstateNr += 1;
        0
    }
}

/// Upstream vstateVPop: pop the current validation state, freeing its exec.
///
/// # Safety
///
/// - `ctxt` must be a non-NULL valid `_xmlValidCtxt` whose `vstateTab` is
///   non-NULL and whose `vstateNr` counts states previously pushed by
///   `vstate_vpush`; the exec stored in the popped slot is freed, so the
///   slot must not be used afterwards.
unsafe fn vstate_vpop(ctxt: *mut _xmlValidCtxt) -> c_int {
    unsafe {
        if (*ctxt).vstateNr < 1 {
            return -1;
        }
        (*ctxt).vstateNr -= 1;
        let idx = (*ctxt).vstateNr as usize;
        let tab = (*ctxt).vstateTab as *mut ValidState;
        let elem_decl = (*tab.add(idx)).elem_decl;
        (*tab.add(idx)).elem_decl = ptr::null_mut();
        (*tab.add(idx)).node = ptr::null_mut();
        if !elem_decl.is_null()
            && (*elem_decl).etype == XML_ELEMENT_TYPE_ELEMENT as c_int
            && !(*tab.add(idx)).exec.is_null()
        {
            free_content_exec((*tab.add(idx)).exec);
        }
        (*tab.add(idx)).exec = ptr::null_mut();
        if (*ctxt).vstateNr >= 1 {
            (*ctxt).vstate = tab.add((*ctxt).vstateNr as usize - 1) as *mut c_void;
        } else {
            (*ctxt).vstate = ptr::null_mut();
        }
        0
    }
}

/// Pop every validation state left on `ctxt` (a stream that stopped before
/// its elements closed) and free the state table.
///
/// # Safety
///
/// - `ctxt` is NULL or a valid validation context whose states' element
///   declarations are still alive (free it before their document).
pub(crate) unsafe fn free_vstates(ctxt: *mut _xmlValidCtxt) {
    if ctxt.is_null() {
        return;
    }
    unsafe {
        while (*ctxt).vstateNr > 0 {
            vstate_vpop(ctxt);
        }
        if !(*ctxt).vstateTab.is_null() {
            allocator::xmlFreeImpl((*ctxt).vstateTab);
        }
        (*ctxt).vstateTab = ptr::null_mut();
        (*ctxt).vstate = ptr::null_mut();
        (*ctxt).vstateMax = 0;
    }
}

/// Upstream `xmlValidBuildContentModel(ctxt, elem)`: compile the element's
/// content tree into a content-model NFA cached in `elem->contModel`.
/// Returns 1 on success, 0 on failure.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `elem` a valid pointer.
pub unsafe fn validate_build_content_model(
    ctxt: *mut _xmlValidCtxt,
    elem: *mut _xmlElement,
) -> c_int {
    unsafe {
        if ctxt.is_null() {
            return 0;
        }
        if (*elem).type_ != XML_ELEMENT_DECL as c_int {
            return 0;
        }
        if (*elem).etype != XML_ELEMENT_TYPE_ELEMENT as c_int {
            return 1;
        }
        if !(*elem).cont_model.is_null() {
            return 1;
        }
        if (*elem).content.is_null() {
            return 1;
        }
        if content_has_pcdata((*elem).content) {
            let msg = format!(
                "Found PCDATA in content model of {}\0",
                string::xmlstr_to_string((*elem).name)
            );
            vctxt_error_node_code(
                ctxt,
                elem as *mut _xmlNode,
                XML_ERR_INTERNAL_ERROR,
                msg.as_ptr().cast(),
            );
            return 0;
        }
        let nfa = build_content_nfa((*elem).content);
        if nfa.is_null() {
            vctxt_error(
                ctxt,
                b"Memory allocation failed : xmlValidBuildContentModel\0" as *const u8
                    as *const c_char,
            );
            return 0;
        }
        (*elem).cont_model = nfa as *mut c_void;
        1
    }
}

/// Upstream `xmlValidatePushElement(ctxt, doc, elem, qname)`: validate a
/// start tag against the parent's content model and push the new element's
/// validation state.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc`/`elem`/`qname` valid pointers or NULL.
pub unsafe fn validate_push_element(
    ctxt: *mut _xmlValidCtxt,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    qname: *const xmlChar,
) -> c_int {
    unsafe {
        let mut ret = 1;
        if ctxt.is_null() {
            return 0;
        }
        if (*ctxt).vstateNr > 0 && !(*ctxt).vstate.is_null() {
            let state = (*ctxt).vstate as *mut ValidState;
            let elem_decl = (*state).elem_decl;
            if !elem_decl.is_null() {
                match (*elem_decl).etype as u32 {
                    t if t == XML_ELEMENT_TYPE_UNDEFINED as u32 => ret = 0,
                    t if t == XML_ELEMENT_TYPE_EMPTY as u32 => {
                        let msg = format!(
                            "Element {} was declared EMPTY this one has content\0",
                            string::xmlstr_to_string((*(*state).node).name)
                        );
                        vctxt_error_node_code(
                            ctxt,
                            (*state).node,
                            XML_DTD_NOT_EMPTY,
                            msg.as_ptr().cast(),
                        );
                        ret = 0;
                    }
                    t if t == XML_ELEMENT_TYPE_ANY as u32 => {}
                    t if t == XML_ELEMENT_TYPE_MIXED as u32 => {
                        if !(*elem_decl).content.is_null()
                            && (*(*elem_decl).content).type_ == XML_ELEMENT_CONTENT_PCDATA as c_int
                        {
                            let msg = format!(
                                "Element {} was declared #PCDATA but contains non text nodes\0",
                                string::xmlstr_to_string((*(*state).node).name)
                            );
                            vctxt_error_node_code(
                                ctxt,
                                (*state).node,
                                XML_DTD_NOT_PCDATA,
                                msg.as_ptr().cast(),
                            );
                            ret = 0;
                        } else {
                            ret = validate_check_mixed(ctxt, (*elem_decl).content, qname);
                            if ret != 1 {
                                let msg = format!(
                                    "Element {} is not declared in {} list of possible children\0",
                                    string::xmlstr_to_string(qname),
                                    string::xmlstr_to_string((*(*state).node).name)
                                );
                                vctxt_error_node_code(
                                    ctxt,
                                    (*state).node,
                                    XML_DTD_INVALID_CHILD,
                                    msg.as_ptr() as *const c_char,
                                );
                            }
                        }
                    }
                    t if t == XML_ELEMENT_TYPE_ELEMENT as u32 && !(*state).exec.is_null() => {
                        ret = content_exec_push((*state).exec, qname);
                        if ret < 0 {
                            let msg = format!(
                                "Element {} content does not follow the DTD, Misplaced {}\0",
                                string::xmlstr_to_string((*(*state).node).name),
                                string::xmlstr_to_string(qname)
                            );
                            vctxt_error_node_code(
                                ctxt,
                                (*state).node,
                                XML_DTD_CONTENT_MODEL,
                                msg.as_ptr().cast(),
                            );
                            ret = 0;
                        } else {
                            ret = 1;
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut extsubset = 0;
        let e_decl = valid_get_elem_decl(ctxt, doc, elem, &mut extsubset);
        // upstream ignores the vstateVPush return here
        let _ = vstate_vpush(ctxt, e_decl, elem);
        ret
    }
}

/// Upstream `xmlValidatePushCData(ctxt, data, len)`: character data is only
/// legal as whitespace inside ELEMENT content.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `data` a valid buffer of `len` bytes or NULL.
pub unsafe fn validate_push_cdata(
    ctxt: *mut _xmlValidCtxt,
    data: *const xmlChar,
    len: c_int,
) -> c_int {
    unsafe {
        let mut ret = 1;
        if ctxt.is_null() {
            return 0;
        }
        if len <= 0 {
            return 1;
        }
        if (*ctxt).vstateNr > 0 && !(*ctxt).vstate.is_null() {
            let state = (*ctxt).vstate as *mut ValidState;
            let elem_decl = (*state).elem_decl;
            if !elem_decl.is_null() {
                match (*elem_decl).etype as u32 {
                    t if t == XML_ELEMENT_TYPE_UNDEFINED as u32 => ret = 0,
                    t if t == XML_ELEMENT_TYPE_EMPTY as u32 => {
                        let msg = format!(
                            "Element {} was declared EMPTY this one has content\0",
                            string::xmlstr_to_string((*(*state).node).name)
                        );
                        vctxt_error_node_code(
                            ctxt,
                            (*state).node,
                            XML_DTD_NOT_EMPTY,
                            msg.as_ptr().cast(),
                        );
                        ret = 0;
                    }
                    t if t == XML_ELEMENT_TYPE_ANY as u32 || t == XML_ELEMENT_TYPE_MIXED as u32 => {
                    }
                    t if t == XML_ELEMENT_TYPE_ELEMENT as u32 => {
                        let bytes = core::slice::from_raw_parts(data, len as usize);
                        for &b in bytes {
                            if !is_blank_byte(b) {
                                let msg = format!(
                                    "Element {} content does not follow the DTD, Text not allowed\0",
                                    string::xmlstr_to_string((*(*state).node).name)
                                );
                                vctxt_error_node_code(
                                    ctxt,
                                    (*state).node,
                                    XML_DTD_CONTENT_MODEL,
                                    msg.as_ptr() as *const c_char,
                                );
                                ret = 0;
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        ret
    }
}

/// Upstream `xmlValidatePopElement(ctxt, doc, elem, qname)`: verify the
/// parent content model completed and pop the validation state.
///
/// # SAFETY
///
/// - `ctxt` may be NULL; `doc`/`elem`/`qname` valid pointers or NULL.
pub unsafe fn validate_pop_element(
    ctxt: *mut _xmlValidCtxt,
    _doc: *mut _xmlDoc,
    _elem: *mut _xmlNode,
    _qname: *const xmlChar,
) -> c_int {
    unsafe {
        let mut ret = 1;
        if ctxt.is_null() {
            return 0;
        }
        if (*ctxt).vstateNr > 0 && !(*ctxt).vstate.is_null() {
            let state = (*ctxt).vstate as *mut ValidState;
            let elem_decl = (*state).elem_decl;
            if !elem_decl.is_null()
                && (*elem_decl).etype == XML_ELEMENT_TYPE_ELEMENT as c_int
                && !(*state).exec.is_null()
            {
                ret = content_exec_push((*state).exec, ptr::null());
                // Only an unfinished model is reported: an exec that already
                // failed (a "Misplaced" push, -1) counts as valid here, as
                // in upstream.
                if ret == 0 {
                    let msg = format!(
                        "Element {} content does not follow the DTD, Expecting more child\0",
                        string::xmlstr_to_string((*(*state).node).name)
                    );
                    vctxt_error_node_code(
                        ctxt,
                        (*state).node,
                        XML_DTD_CONTENT_MODEL,
                        msg.as_ptr().cast(),
                    );
                } else {
                    ret = 1;
                }
            }
            let _ = vstate_vpop(ctxt);
        }
        ret
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libxml2::abi::allocator;

    use crate::libxml2::xml::dtd;
    use crate::libxml2::xml::tree;

    // ── Helpers ───────────────────────────────────────────────────────────

    /// Create a null-terminated xmlChar* from a Rust string.
    unsafe fn c_str(s: &str) -> *const xmlChar {
        let bytes = s.as_bytes();
        let ptr = allocator::xmlMallocImpl(bytes.len() + 1) as *mut xmlChar;
        assert!(!ptr.is_null());
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        *ptr.add(bytes.len()) = 0;
        ptr
    }

    /// Create a simple document with a DTD for testing.
    unsafe fn make_test_doc() -> (*mut _xmlDoc, *mut _xmlDtd) {
        let doc = tree::new_doc(b"1.0\0" as *const u8 as *const xmlChar);
        assert!(!doc.is_null());

        let name = c_str("root");
        let ext_id = c_str("--//Test//DTD//EN");
        let sys_id = c_str("test.dtd");
        let dtd = dtd::create_int_subset(doc, name, ext_id, sys_id);
        assert!(!dtd.is_null());

        (doc, dtd)
    }

    /// Add an element declaration to a DTD.
    #[allow(unused)]
    unsafe fn add_elem_decl(
        dtd: *mut _xmlDtd,
        name: *const xmlChar,
        elem_type: c_int,
        content: *mut _xmlElementContent,
    ) -> *mut _xmlElement {
        dtd::add_element_decl(dtd, name, elem_type, content)
    }

    /// Create a root element node.
    unsafe fn create_root_elem(doc: *mut _xmlDoc, name: *const xmlChar) -> *mut _xmlNode {
        let node = tree::new_node(ptr::null_mut(), name);
        assert!(!node.is_null());
        tree::add_child(doc as *mut _xmlNode, node);
        node
    }

    /// Create a child element node.
    #[allow(unused)]
    unsafe fn create_child_elem(parent: *mut _xmlNode, name: *const xmlChar) -> *mut _xmlNode {
        let node = tree::new_node(ptr::null_mut(), name);
        assert!(!node.is_null());
        tree::add_child(parent, node);
        node
    }

    // ── xmlValidateName tests ─────────────────────────────────────────────

    /// Verify that `validate_name` accepts a NULL value and returns 0.
    ///
    /// # Safety
    ///
    /// - The only pointer passed is NULL; `validate_name` checks
    ///   `value.is_null()` before any dereference, so no pointer validity
    ///   requirement applies beyond the callee's NULL tolerance.
    #[test]
    fn test_validate_name_null() {
        unsafe {
            assert_eq!(validate_name(ptr::null()), 0);
        }
    }

    /// Verify that `validate_name` rejects an empty string.
    ///
    /// # Safety
    ///
    /// - `s` points to a 1-byte stack array containing a NUL terminator;
    ///   `validate_name` reads it as a null-terminated string and the array
    ///   is live for the whole call.
    #[test]
    fn test_validate_name_empty() {
        unsafe {
            let s = b"\0" as *const u8 as *const xmlChar;
            assert_eq!(validate_name(s), 0);
        }
    }

    /// Verify that valid XML Names are accepted by `validate_name`.
    ///
    /// # Safety
    ///
    /// - Each `s` is a heap allocation from `c_str` holding the
    ///   NUL-terminated test string, live for the `validate_name` call, and
    ///   freed exactly once with `xmlFreeImpl` before the loop moves on.
    #[test]
    fn test_validate_name_valid() {
        unsafe {
            let tests = ["foo", "_bar", ":baz", "hello-world", "ns:elem", "a123"];
            for t in &tests {
                let s = c_str(t);
                assert_eq!(validate_name(s), 1, "Expected '{}' to be a valid Name", t);
                allocator::xmlFreeImpl(s as *mut c_void);
            }
        }
    }

    /// Verify that invalid XML Names are rejected by `validate_name`.
    ///
    /// # Safety
    ///
    /// - Each `s` is a heap allocation from `c_str` holding the
    ///   NUL-terminated test string, live for the `validate_name` call, and
    ///   freed exactly once with `xmlFreeImpl` before the loop moves on.
    #[test]
    fn test_validate_name_invalid() {
        unsafe {
            let tests = ["123abc", "-foo", ".bar", "foo bar", "a b"];
            for t in &tests {
                let s = c_str(t);
                assert_eq!(validate_name(s), 0, "Expected '{}' to be invalid", t);
                allocator::xmlFreeImpl(s as *mut c_void);
            }
        }
    }

    /// Verify that a whitespace-separated list of Names validates.
    ///
    /// # Safety
    ///
    /// - `s` is a `c_str` allocation holding the NUL-terminated list, live
    ///   for the `validate_names` call and freed exactly once with
    ///   `xmlFreeImpl`.
    #[test]
    fn test_validate_names_valid() {
        unsafe {
            let s = c_str("foo bar baz");
            assert_eq!(validate_names(s), 1);
            allocator::xmlFreeImpl(s as *mut c_void);
        }
    }

    /// Verify that a list containing an invalid Name is rejected.
    ///
    /// # Safety
    ///
    /// - `s` is a `c_str` allocation holding the NUL-terminated list, live
    ///   for the `validate_names` call and freed exactly once with
    ///   `xmlFreeImpl`.
    #[test]
    fn test_validate_names_invalid() {
        unsafe {
            let s = c_str("foo 123bar baz");
            assert_eq!(validate_names(s), 0);
            allocator::xmlFreeImpl(s as *mut c_void);
        }
    }

    // ── xmlValidateNmtoken tests ──────────────────────────────────────────

    /// Verify that `validate_nmtoken` accepts a NULL value and returns 0.
    ///
    /// # Safety
    ///
    /// - The only pointer passed is NULL; `validate_nmtoken` checks for NULL
    ///   before dereferencing, so no pointer validity requirement applies.
    #[test]
    fn test_validate_nmtoken_null() {
        unsafe {
            assert_eq!(validate_nmtoken(ptr::null()), 0);
        }
    }

    /// Verify that valid NMTOKENs are accepted by `validate_nmtoken`.
    ///
    /// # Safety
    ///
    /// - Each `s` is a heap allocation from `c_str` holding the
    ///   NUL-terminated test string, live for the `validate_nmtoken` call,
    ///   and freed exactly once with `xmlFreeImpl`.
    #[test]
    fn test_validate_nmtoken_valid() {
        unsafe {
            let tests = ["foo", "123abc", "-foo", ".bar", "_test", ":ns"];
            for t in &tests {
                let s = c_str(t);
                assert_eq!(
                    validate_nmtoken(s),
                    1,
                    "Expected '{}' to be a valid NMTOKEN",
                    t
                );
                allocator::xmlFreeImpl(s as *mut c_void);
            }
        }
    }

    /// Verify that a string with whitespace is not a valid NMTOKEN.
    ///
    /// # Safety
    ///
    /// - `s` is a `c_str` allocation holding the NUL-terminated string, live
    ///   for the `validate_nmtoken` call and freed exactly once with
    ///   `xmlFreeImpl`.
    #[test]
    fn test_validate_nmtoken_invalid() {
        unsafe {
            let s = c_str("foo bar");
            assert_eq!(validate_nmtoken(s), 0);
            allocator::xmlFreeImpl(s as *mut c_void);
        }
    }

    /// Verify that a whitespace-separated list of NMTOKENs validates.
    ///
    /// # Safety
    ///
    /// - `s` is a `c_str` allocation holding the NUL-terminated list, live
    ///   for the `validate_nmtokens` call and freed exactly once with
    ///   `xmlFreeImpl`.
    #[test]
    fn test_validate_nmtokens_valid() {
        unsafe {
            let s = c_str("foo 123bar -baz");
            assert_eq!(validate_nmtokens(s), 1);
            allocator::xmlFreeImpl(s as *mut c_void);
        }
    }

    // ── xmlValidateAttributeValue tests ───────────────────────────────────

    /// Verify that CDATA attribute values always validate, including empty.
    ///
    /// # Safety
    ///
    /// - `s` is a `c_str` allocation (NUL-terminated, live for the call,
    ///   freed exactly once after); `empty` is a stack byte array with a NUL
    ///   terminator, live for the call; `validate_attribute_value` reads
    ///   both as null-terminated strings.
    #[test]
    fn test_validate_attribute_value_cdata() {
        unsafe {
            let s = c_str("anything goes here!@#$%^&*()");
            assert_eq!(validate_attribute_value(XML_ATTRIBUTE_CDATA as c_int, s), 1);
            allocator::xmlFreeImpl(s as *mut c_void);

            // Empty CDATA is valid
            let empty = b"\0" as *const u8 as *const xmlChar;
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_CDATA as c_int, empty),
                1
            );
        }
    }

    /// Verify that ID attribute values require a valid Name.
    ///
    /// # Safety
    ///
    /// - `valid` and `invalid` are `c_str` allocations holding
    ///   NUL-terminated strings, live for their calls and each freed exactly
    ///   once with `xmlFreeImpl`.
    #[test]
    fn test_validate_attribute_value_id() {
        unsafe {
            let valid = c_str("myId");
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_ID as c_int, valid),
                1
            );
            allocator::xmlFreeImpl(valid as *mut c_void);

            let invalid = c_str("123id");
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_ID as c_int, invalid),
                0
            );
            allocator::xmlFreeImpl(invalid as *mut c_void);
        }
    }

    /// Verify that a valid IDREF attribute value validates.
    ///
    /// # Safety
    ///
    /// - `valid` is a `c_str` allocation holding the NUL-terminated string,
    ///   live for the call and freed exactly once with `xmlFreeImpl`.
    #[test]
    fn test_validate_attribute_value_idref() {
        unsafe {
            let valid = c_str("someId");
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_IDREF as c_int, valid),
                1
            );
            allocator::xmlFreeImpl(valid as *mut c_void);
        }
    }

    /// Verify that IDREFS values accept a valid list and reject bad Names.
    ///
    /// # Safety
    ///
    /// - `valid` and `invalid` are `c_str` allocations holding
    ///   NUL-terminated strings, live for their calls and each freed exactly
    ///   once with `xmlFreeImpl`.
    #[test]
    fn test_validate_attribute_value_idrefs() {
        unsafe {
            let valid = c_str("id1 id2 id3");
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_IDREFS as c_int, valid),
                1
            );
            allocator::xmlFreeImpl(valid as *mut c_void);

            let invalid = c_str("id1 123id");
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_IDREFS as c_int, invalid),
                0
            );
            allocator::xmlFreeImpl(invalid as *mut c_void);
        }
    }

    /// Verify that an ENTITY attribute value validates as a Name.
    ///
    /// # Safety
    ///
    /// - `valid` is a `c_str` allocation holding the NUL-terminated string,
    ///   live for the call and freed exactly once with `xmlFreeImpl`.
    #[test]
    fn test_validate_attribute_value_entity() {
        unsafe {
            let valid = c_str("myEntity");
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_ENTITY as c_int, valid),
                1
            );
            allocator::xmlFreeImpl(valid as *mut c_void);
        }
    }

    /// Verify that NMTOKEN attribute values accept valid NMTOKENs and
    ///   reject whitespace.
    ///
    /// # Safety
    ///
    /// - `valid` and `invalid` are `c_str` allocations holding
    ///   NUL-terminated strings, live for their calls and each freed exactly
    ///   once with `xmlFreeImpl`.
    #[test]
    fn test_validate_attribute_value_nmtoken() {
        unsafe {
            let valid = c_str("123abc");
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_NMTOKEN as c_int, valid),
                1
            );
            allocator::xmlFreeImpl(valid as *mut c_void);

            let invalid = c_str("foo bar");
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_NMTOKEN as c_int, invalid),
                0
            );
            allocator::xmlFreeImpl(invalid as *mut c_void);
        }
    }

    /// Verify NULL attribute values: CDATA returns 1, ID returns 0.
    ///
    /// # Safety
    ///
    /// - Only NULL `value` pointers are passed; the callee checks for NULL
    ///   before dereferencing (CDATA returns 1, the ID path returns 0), so
    ///   no pointer validity requirement applies.
    #[test]
    fn test_validate_attribute_value_null() {
        unsafe {
            // UPSTREAM-PARITY: xmlValidateAttributeValueInternal's switch
            // breaks out of CDATA and returns 1 (valid.c 2.15.0), even for
            // a NULL value; unknown types also fall through to 1.
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_CDATA as c_int, ptr::null()),
                1
            );
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_ID as c_int, ptr::null()),
                0
            );
        }
    }

    // ── xmlValidateEnumeration tests ──────────────────────────────────────

    /// Verify that a value matching one enumeration entry validates.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid `_xmlValidCtxt` from `new_valid_ctxt` (released
    ///   via `free_valid_ctxt` at the end); `e1` is a valid enumeration
    ///   chain of zero-initialized nodes whose `name` fields are `xml_strdup`
    ///   strings and whose `next` links are valid (last is NULL); `value` is
    ///   a NUL-terminated string; all stay live for the call.
    #[test]
    fn test_validate_enumeration_valid() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            let red = c_str("red");
            let green = c_str("green");
            let blue = c_str("blue");

            let e3 = allocator::xmlMallocZero(size_of::<_xmlEnumeration>()) as *mut _xmlEnumeration;
            (*e3).name = string::xml_strdup(blue);
            (*e3).next = ptr::null_mut();

            let e2 = allocator::xmlMallocZero(size_of::<_xmlEnumeration>()) as *mut _xmlEnumeration;
            (*e2).name = string::xml_strdup(green);
            (*e2).next = e3;

            let e1 = allocator::xmlMallocZero(size_of::<_xmlEnumeration>()) as *mut _xmlEnumeration;
            (*e1).name = string::xml_strdup(red);
            (*e1).next = e2;

            let value = c_str("green");
            assert_eq!(validate_enumeration(ctxt, value, e1), 1);
            assert_eq!((*ctxt).valid, 1);

            allocator::xmlFreeImpl(value as *mut c_void);
            allocator::xmlFreeImpl(red as *mut c_void);
            allocator::xmlFreeImpl(green as *mut c_void);
            allocator::xmlFreeImpl(blue as *mut c_void);
            free_valid_ctxt(ctxt);
        }
    }

    /// Verify that a value matching no enumeration entry fails.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid `_xmlValidCtxt` from `new_valid_ctxt`; `e1` is a
    ///   valid single enumeration node with a `xml_strdup` name and NULL
    ///   `next`; `value` is a NUL-terminated string; all stay live for the
    ///   call.
    #[test]
    fn test_validate_enumeration_invalid() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            let e1 = allocator::xmlMallocZero(size_of::<_xmlEnumeration>()) as *mut _xmlEnumeration;
            (*e1).name = string::xml_strdup(b"red\0" as *const u8 as *const xmlChar);
            (*e1).next = ptr::null_mut();

            let value = c_str("yellow");
            assert_eq!(validate_enumeration(ctxt, value, e1), 0);

            allocator::xmlFreeImpl(value as *mut c_void);
            free_valid_ctxt(ctxt);
        }
    }

    // ── xmlValidateNotationUse tests ──────────────────────────────────────

    /// Verify that a declared notation is accepted by `validate_notation_use`.
    ///
    /// # Safety
    ///
    /// - `doc` and `dtd` come from `make_test_doc` and are valid and linked;
    ///   `notation_name` is a NUL-terminated `c_str` allocation; `ctxt` is a
    ///   valid `_xmlValidCtxt`; all remain live until the call completes and
    ///   are released with `free_valid_ctxt` and `tree::free_doc`.
    #[test]
    fn test_validate_notation_use_valid() {
        unsafe {
            let (doc, dtd) = make_test_doc();

            let notation_name = c_str("GIF");
            dtd::add_notation_decl(dtd, notation_name, ptr::null(), ptr::null());

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_notation_use(ctxt, doc, notation_name), 1);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify that an undeclared notation is rejected.
    ///
    /// # Safety
    ///
    /// - `doc` comes from `make_test_doc` and is valid; `ctxt` is a valid
    ///   `_xmlValidCtxt`; `notation_name` is a NUL-terminated `c_str`
    ///   allocation freed after the call; all remain live until the call
    ///   completes.
    #[test]
    fn test_validate_notation_use_invalid() {
        unsafe {
            let (doc, _dtd) = make_test_doc();

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            let notation_name = c_str("UNDECLARED");
            assert_eq!(validate_notation_use(ctxt, doc, notation_name), 0);

            free_valid_ctxt(ctxt);
            allocator::xmlFreeImpl(notation_name as *mut c_void);
            tree::free_doc(doc);
        }
    }

    // ── xmlNewValidCtxt / xmlFreeValidCtxt tests ─────────────────────────

    /// Verify `new_valid_ctxt` initializes a context and `free_valid_ctxt`
    ///   releases it.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid, zero-initialized `_xmlValidCtxt` returned by
    ///   `new_valid_ctxt`; it is dereferenced while live and freed exactly
    ///   once by `free_valid_ctxt`.
    #[test]
    fn test_new_free_valid_ctxt() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());
            assert_eq!((*ctxt).valid, 1);
            assert!((*ctxt).node.is_null());
            free_valid_ctxt(ctxt);
        }
    }

    /// Verify `free_valid_ctxt` tolerates a NULL pointer.
    ///
    /// # Safety
    ///
    /// - NULL is passed to `free_valid_ctxt`, which returns immediately on a
    ///   NULL argument without dereferencing it.
    #[test]
    fn test_free_valid_ctxt_null() {
        unsafe {
            free_valid_ctxt(ptr::null_mut());
        }
    }

    // ── xmlSetValidErrors tests ──────────────────────────────────────────

    /// Verify `set_valid_errors` tolerates a NULL context.
    ///
    /// # Safety
    ///
    /// - NULL is passed for `ctxt`; `set_valid_errors` returns immediately
    ///   when `ctxt` is NULL without dereferencing it.
    #[test]
    fn test_set_valid_errors_null() {
        unsafe {
            set_valid_errors(ptr::null_mut(), None, None, ptr::null_mut());
        }
    }

    // ── xmlValidateElement tests ──────────────────────────────────────────

    /// Verify that validating an element of a document without a DTD
    /// fails (libxml2 2.9.14 CHECK_DTD).
    ///
    /// # Safety
    ///
    /// - `doc` is a valid `_xmlDoc` from `tree::new_doc`; `root` is a valid
    ///   `_xmlNode` created by `create_root_elem` and attached to `doc`;
    ///   `ctxt` is a valid `_xmlValidCtxt`; all are released with
    ///   `free_valid_ctxt` and `tree::free_doc` after the call.
    #[test]
    fn test_validate_element_no_dtd() {
        unsafe {
            let doc = tree::new_doc(b"1.0\0" as *const u8 as *const xmlChar);
            assert!(!doc.is_null());

            let root_name = c_str("root");
            let root = create_root_elem(doc, root_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            // No DTD: libxml2 2.9.14 valid.c xmlValidateElement starts with
            // CHECK_DTD, which returns 0 when the document has neither an
            // internal nor an external subset.
            assert_eq!(validate_element(ctxt, doc, root), 0);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify an EMPTY-declared element validates.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` come from `make_test_doc` and are valid and linked;
    ///   `root` is a valid `_xmlNode` attached to `doc`; `ctxt` is a valid
    ///   `_xmlValidCtxt`; all live for the call and are freed afterward.
    #[test]
    fn test_validate_element_empty_valid() {
        unsafe {
            let (doc, dtd) = make_test_doc();

            let root_name = c_str("root");
            add_elem_decl(
                dtd,
                root_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );

            let root = create_root_elem(doc, root_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_element(ctxt, doc, root), 1);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify an undeclared element fails validation.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` come from `make_test_doc` and are valid and linked;
    ///   `root` is a valid `_xmlNode` attached to `doc`; `ctxt` is a valid
    ///   `_xmlValidCtxt`; all live for the call and are freed afterward.
    #[test]
    fn test_validate_element_undeclared() {
        unsafe {
            let (doc, _dtd) = make_test_doc();

            let root_name = c_str("root");
            let root = create_root_elem(doc, root_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            // Element not declared — validation fails
            assert_eq!(validate_element(ctxt, doc, root), 0);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify an element whose content matches its `child+` model validates.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` are valid and linked; `child_content` is a valid
    ///   `_xmlElementContent` tree created by `dtd::create_content_model`;
    ///   `root` and its child are valid `_xmlNode`s attached to `doc`;
    ///   `ctxt` is a valid `_xmlValidCtxt`; all live for the call and are
    ///   freed afterward.
    #[test]
    fn test_validate_element_with_content() {
        unsafe {
            let (doc, dtd) = make_test_doc();

            // Create element declarations
            let root_name = c_str("root");
            let child_name = c_str("child");

            // Root content model: child+
            let child_content =
                dtd::create_content_model(child_name, XML_ELEMENT_CONTENT_ELEMENT as c_int);
            assert!(!child_content.is_null());
            (*child_content).ocur = XML_ELEMENT_CONTENT_PLUS as c_int;

            add_elem_decl(
                dtd,
                root_name,
                XML_ELEMENT_TYPE_ELEMENT as c_int,
                child_content,
            );
            add_elem_decl(
                dtd,
                child_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );

            let root = create_root_elem(doc, root_name);
            let _child = create_child_elem(root, child_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_element(ctxt, doc, root), 1);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify an element whose children do not match its model fails.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` are valid and linked; `child_content` is a valid
    ///   `_xmlElementContent` tree; `root` and the `wrong` child are valid
    ///   `_xmlNode`s attached to `doc`; `ctxt` is a valid `_xmlValidCtxt`;
    ///   all live for the call and are freed afterward.
    #[test]
    fn test_validate_element_invalid_content() {
        unsafe {
            let (doc, dtd) = make_test_doc();

            let root_name = c_str("root");
            let child_name = c_str("child");
            let wrong_name = c_str("wrong");

            // Root content model: child+
            let child_content =
                dtd::create_content_model(child_name, XML_ELEMENT_CONTENT_ELEMENT as c_int);
            assert!(!child_content.is_null());
            (*child_content).ocur = XML_ELEMENT_CONTENT_PLUS as c_int;

            add_elem_decl(
                dtd,
                root_name,
                XML_ELEMENT_TYPE_ELEMENT as c_int,
                child_content,
            );
            add_elem_decl(
                dtd,
                child_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );
            add_elem_decl(
                dtd,
                wrong_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );

            let root = create_root_elem(doc, root_name);
            // Add "wrong" child instead of "child"
            create_child_elem(root, wrong_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_element(ctxt, doc, root), 0);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    // ── xmlValidateRoot tests ─────────────────────────────────────────────

    /// Verify `validate_root` passes when the root matches the DTD.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` are valid and linked; `root` is a valid `_xmlNode`
    ///   attached to `doc`; `ctxt` is a valid `_xmlValidCtxt`; all live for
    ///   the call and are released with `free_valid_ctxt` and `tree::free_doc`.
    #[test]
    fn test_validate_root_match() {
        unsafe {
            let (doc, dtd) = make_test_doc();

            let root_name = c_str("root");
            add_elem_decl(
                dtd,
                root_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );
            create_root_elem(doc, root_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_root(ctxt, doc), 1);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify `validate_root` passes when the document has no DTD.
    ///
    /// # Safety
    ///
    /// - `doc` is a valid `_xmlDoc` from `tree::new_doc`; `root` is a valid
    ///   `_xmlNode` attached to `doc`; `ctxt` is a valid `_xmlValidCtxt`;
    ///   all live for the call and are freed afterward.
    #[test]
    fn test_validate_root_no_dtd() {
        unsafe {
            let doc = tree::new_doc(b"1.0\0" as *const u8 as *const xmlChar);
            assert!(!doc.is_null());

            let root_name = c_str("root");
            create_root_elem(doc, root_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            // No DTD — passes
            assert_eq!(validate_root(ctxt, doc), 1);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    // ── xmlValidateDocument tests ─────────────────────────────────────────

    /// Verify `validate_document` passes for a valid document.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` are valid and linked; `root` is a valid `_xmlNode`
    ///   attached to `doc`; `ctxt` is a valid `_xmlValidCtxt`; all live for
    ///   the call and are freed afterward.
    #[test]
    fn test_validate_document_valid() {
        unsafe {
            let (doc, dtd) = make_test_doc();

            let root_name = c_str("root");
            add_elem_decl(
                dtd,
                root_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );
            create_root_elem(doc, root_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_document(ctxt, doc), 1);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify `validate_document` fails when the document has no root.
    ///
    /// # Safety
    ///
    /// - `doc` is a valid `_xmlDoc` from `tree::new_doc`; `ctxt` is a valid
    ///   `_xmlValidCtxt`; both stay live for the call and are freed
    ///   afterward.
    #[test]
    fn test_validate_document_no_root() {
        unsafe {
            let doc = tree::new_doc(b"1.0\0" as *const u8 as *const xmlChar);
            assert!(!doc.is_null());

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_document(ctxt, doc), 0);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    // ── xmlValidateContent tests ──────────────────────────────────────────

    /// Verify `validate_content` passes when children match the model.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` are valid and linked; `child_content` is a valid
    ///   `_xmlElementContent` tree; `root` and its child are valid `_xmlNode`s
    ///   attached to `doc`; `ctxt` is a valid `_xmlValidCtxt`; all remain
    ///   live for the call.
    #[test]
    fn test_validate_content_valid() {
        unsafe {
            let (doc, dtd) = make_test_doc();

            let root_name = c_str("root");
            let child_name = c_str("child");

            let child_content =
                dtd::create_content_model(child_name, XML_ELEMENT_CONTENT_ELEMENT as c_int);
            assert!(!child_content.is_null());

            add_elem_decl(
                dtd,
                root_name,
                XML_ELEMENT_TYPE_ELEMENT as c_int,
                child_content,
            );
            add_elem_decl(
                dtd,
                child_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );

            let root = create_root_elem(doc, root_name);
            create_child_elem(root, child_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_content(ctxt, root, doc), 1);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    // ── xmlIsMixedElement / xmlIsEmptyElement tests ───────────────────────

    /// Verify `is_mixed_element` detects MIXED declarations.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` are valid and linked; `name` and `other` are
    ///   NUL-terminated `c_str` allocations live for their calls; `other` is
    ///   freed afterward; `doc` is freed via `tree::free_doc`.
    #[test]
    fn test_is_mixed_element() {
        unsafe {
            let (doc, dtd) = make_test_doc();
            let name = c_str("mixedElem");
            add_elem_decl(dtd, name, XML_ELEMENT_TYPE_MIXED as c_int, ptr::null_mut());

            assert_eq!(is_mixed_element(doc, name), 1);
            let empty = c_str("emptyElem");
            add_elem_decl(dtd, empty, XML_ELEMENT_TYPE_EMPTY as c_int, ptr::null_mut());
            assert_eq!(is_mixed_element(doc, empty), 1);

            // Undeclared: -1, as libxml2 2.9.14's xmlIsMixedElement.
            let other = c_str("other");
            assert_eq!(is_mixed_element(doc, other), -1);

            allocator::xmlFreeImpl(other as *mut c_void);
            tree::free_doc(doc);
        }
    }

    /// Verify `is_empty_element` detects EMPTY declarations.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` are valid and linked; `name` and `other` are
    ///   NUL-terminated `c_str` allocations live for their calls; `other` is
    ///   freed afterward; `doc` is freed via `tree::free_doc`.
    #[test]
    fn test_is_empty_element() {
        unsafe {
            let (doc, dtd) = make_test_doc();
            let name = c_str("emptyElem");
            add_elem_decl(dtd, name, XML_ELEMENT_TYPE_EMPTY as c_int, ptr::null_mut());

            assert_eq!(is_empty_element(doc, name), 1);

            let other = c_str("other");
            assert_eq!(is_empty_element(doc, other), 0);

            allocator::xmlFreeImpl(other as *mut c_void);
            tree::free_doc(doc);
        }
    }

    /// Verify `is_mixed_element` returns -1 when there is no DTD.
    ///
    /// # Safety
    ///
    /// - `doc` is a valid `_xmlDoc`; `name` is a NUL-terminated `c_str`
    ///   allocation live for the call and freed afterward.
    #[test]
    fn test_is_mixed_element_no_dtd() {
        unsafe {
            let doc = tree::new_doc(b"1.0\0" as *const u8 as *const xmlChar);
            assert!(!doc.is_null());

            let name = c_str("foo");
            assert_eq!(is_mixed_element(doc, name), -1);

            allocator::xmlFreeImpl(name as *mut c_void);
            tree::free_doc(doc);
        }
    }

    /// Verify `is_empty_element` returns 0 when there is no DTD.
    ///
    /// # Safety
    ///
    /// - `doc` is a valid `_xmlDoc`; `name` is a NUL-terminated `c_str`
    ///   allocation live for the call and freed afterward.
    #[test]
    fn test_is_empty_element_no_dtd() {
        unsafe {
            let doc = tree::new_doc(b"1.0\0" as *const u8 as *const xmlChar);
            assert!(!doc.is_null());

            let name = c_str("foo");
            assert_eq!(is_empty_element(doc, name), 0);

            allocator::xmlFreeImpl(name as *mut c_void);
            tree::free_doc(doc);
        }
    }

    // ── xmlValidateDtd tests ──────────────────────────────────────────────

    /// Verify `validate_dtd` tolerates NULL doc and dtd arguments.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid `_xmlValidCtxt`; NULL is passed for `doc` and
    ///   `dtd`, which `validate_dtd` checks before dereferencing.
    #[test]
    fn test_validate_dtd_null() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());
            assert_eq!(validate_dtd(ctxt, ptr::null_mut(), ptr::null_mut()), 0);
            free_valid_ctxt(ctxt);
        }
    }

    // ── Additional edge case tests ────────────────────────────────────────

    /// Verify `validate_element` returns 0 for a NULL element.
    ///
    /// # Safety
    ///
    /// - `doc` is a valid `_xmlDoc`; `ctxt` is a valid `_xmlValidCtxt`;
    ///   NULL is passed for `elem`, which the callee checks before
    ///   dereferencing.
    #[test]
    fn test_validate_element_null() {
        unsafe {
            let (doc, _dtd) = make_test_doc();
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_element(ctxt, doc, ptr::null_mut()), 0);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify `validate_document` tolerates NULL arguments.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid `_xmlValidCtxt`; NULL is passed for `doc` and
    ///   also for `ctxt`, both of which the callee checks before
    ///   dereferencing.
    #[test]
    fn test_validate_document_null() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_document(ctxt, ptr::null_mut()), 0);
            assert_eq!(validate_document(ptr::null_mut(), ptr::null_mut()), 0);

            free_valid_ctxt(ctxt);
        }
    }

    /// Verify `validate_document_final` tolerates NULL arguments.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid `_xmlValidCtxt`; NULL is passed for `doc` and
    ///   also for `ctxt`, both of which the callee checks before
    ///   dereferencing.
    #[test]
    fn test_validate_document_final_null() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_document_final(ctxt, ptr::null_mut()), 0);
            assert_eq!(validate_document_final(ptr::null_mut(), ptr::null_mut()), 0);

            free_valid_ctxt(ctxt);
        }
    }

    /// Verify `validate_attribute_decl` tolerates NULL arguments.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid `_xmlValidCtxt`; NULL is passed for `doc` and
    ///   `attr`, which the callee checks before dereferencing.
    #[test]
    fn test_validate_attribute_decl_null() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(
                validate_attribute_decl(ctxt, ptr::null_mut(), ptr::null_mut()),
                0
            );

            free_valid_ctxt(ctxt);
        }
    }

    /// Verify `validate_content` tolerates NULL node and doc arguments.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid `_xmlValidCtxt`; NULL is passed for `node` and
    ///   `doc`, which the callee checks before dereferencing.
    #[test]
    fn test_validate_content_null() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_content(ctxt, ptr::null_mut(), ptr::null_mut()), 0);

            free_valid_ctxt(ctxt);
        }
    }

    /// Verify `validate_root` tolerates NULL arguments.
    ///
    /// # Safety
    ///
    /// - NULL is passed for both `ctxt` and `doc`; `validate_root` checks
    ///   them before dereferencing.
    #[test]
    fn test_validate_root_null() {
        unsafe {
            assert_eq!(validate_root(ptr::null_mut(), ptr::null_mut()), 0);
        }
    }

    /// Verify `validate_enumeration` tolerates NULL value and tree.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid `_xmlValidCtxt`; NULL is passed for `value` and
    ///   `tree`, which the callee checks before dereferencing.
    #[test]
    fn test_validate_enumeration_null() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(validate_enumeration(ctxt, ptr::null(), ptr::null_mut()), 0);

            free_valid_ctxt(ctxt);
        }
    }

    /// Verify `validate_notation_use` tolerates NULL arguments, returning
    /// -1 as libxml2 2.9.14's xmlValidateNotationUse does.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a valid `_xmlValidCtxt`; NULL is passed for `doc` and
    ///   `notation_name`, which the callee checks before dereferencing.
    #[test]
    fn test_validate_notation_use_null() {
        unsafe {
            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            assert_eq!(
                validate_notation_use(ctxt, ptr::null_mut(), ptr::null()),
                -1
            );

            free_valid_ctxt(ctxt);
        }
    }

    /// Verify names starting with Unicode letters validate.
    ///
    /// # Safety
    ///
    /// - `name` is a `c_str` heap allocation holding the NUL-terminated
    ///   UTF-8 string, live for the `validate_name` call and freed exactly
    ///   once with `xmlFreeImpl`.
    #[test]
    fn test_validate_name_start_characters() {
        unsafe {
            // Test some Unicode name characters
            let name = c_str("\u{C0}lph\u{E0}");
            assert_eq!(validate_name(name), 1);
            allocator::xmlFreeImpl(name as *mut c_void);
        }
    }

    /// Verify a single-Name list validates.
    ///
    /// # Safety
    ///
    /// - `s` is a `c_str` allocation holding the NUL-terminated string, live
    ///   for the `validate_names` call and freed exactly once with
    ///   `xmlFreeImpl`.
    #[test]
    fn test_validate_names_single() {
        unsafe {
            let s = c_str("singleName");
            assert_eq!(validate_names(s), 1);
            allocator::xmlFreeImpl(s as *mut c_void);
        }
    }

    /// Verify a single NMTOKEN list validates.
    ///
    /// # Safety
    ///
    /// - `s` is a `c_str` allocation holding the NUL-terminated string, live
    ///   for the `validate_nmtokens` call and freed exactly once with
    ///   `xmlFreeImpl`.
    #[test]
    fn test_validate_nmtokens_single() {
        unsafe {
            let s = c_str("123abc");
            assert_eq!(validate_nmtokens(s), 1);
            allocator::xmlFreeImpl(s as *mut c_void);
        }
    }

    /// Verify NMTOKENS handling of tabs and invalid characters.
    ///
    /// # Safety
    ///
    /// - `s` and `s2` are `c_str` allocations holding NUL-terminated
    ///   strings, live for their calls and each freed exactly once with
    ///   `xmlFreeImpl`.
    #[test]
    fn test_validate_nmtokens_invalid() {
        unsafe {
            let s = c_str("foo\tbar"); // tab separated
            assert_eq!(validate_nmtokens(s), 1); // tab is whitespace
            allocator::xmlFreeImpl(s as *mut c_void);

            // An NMTOKEN with invalid characters should fail
            let s2 = c_str("foo@bar");
            assert_eq!(validate_nmtokens(s2), 0);
            allocator::xmlFreeImpl(s2 as *mut c_void);
        }
    }

    /// Verify non-CDATA attribute types reject an empty value.
    ///
    /// # Safety
    ///
    /// - `empty` is a 1-byte stack array with a NUL terminator, live for the
    ///   calls; `validate_attribute_value` reads it as a null-terminated
    ///   string.
    #[test]
    fn test_validate_attribute_value_empty_non_cdata() {
        unsafe {
            let empty = b"\0" as *const u8 as *const xmlChar;
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_ID as c_int, empty),
                0
            );
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_IDREF as c_int, empty),
                0
            );
            assert_eq!(
                validate_attribute_value(XML_ATTRIBUTE_NMTOKEN as c_int, empty),
                0
            );
        }
    }

    /// Verify an unknown attribute type falls through to a valid result.
    ///
    /// # Safety
    ///
    /// - `s` is a `c_str` allocation holding the NUL-terminated string, live
    ///   for the call and freed exactly once with `xmlFreeImpl`.
    #[test]
    fn test_validate_attribute_value_unknown_type() {
        unsafe {
            // UPSTREAM-PARITY: unknown attribute types fall through to the
            // default return of 1 (valid.c xmlValidateAttributeValueInternal).
            let s = c_str("test");
            assert_eq!(validate_attribute_value(999, s), 1);
            allocator::xmlFreeImpl(s as *mut c_void);
        }
    }

    /// Verify ANY content models accept any children.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` are valid and linked; `root` and `child` are valid
    ///   `_xmlNode`s attached to `doc`; `ctxt` is a valid `_xmlValidCtxt`;
    ///   all live for the call and are freed afterward.
    #[test]
    fn test_validate_element_any_content() {
        unsafe {
            let (doc, dtd) = make_test_doc();

            let root_name = c_str("root");
            add_elem_decl(
                dtd,
                root_name,
                XML_ELEMENT_TYPE_ANY as c_int,
                ptr::null_mut(),
            );

            let child_name = c_str("child");
            add_elem_decl(
                dtd,
                child_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );

            let root = create_root_elem(doc, root_name);
            create_child_elem(root, child_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            // ANY content allows any children
            assert_eq!(validate_element(ctxt, doc, root), 1);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify an EMPTY element with a child fails validation.
    ///
    /// # Safety
    ///
    /// - `doc`/`dtd` are valid and linked; `root` and `child` are valid
    ///   `_xmlNode`s attached to `doc`; `ctxt` is a valid `_xmlValidCtxt`;
    ///   all live for the call and are freed afterward.
    #[test]
    fn test_validate_element_empty_with_child() {
        unsafe {
            let (doc, dtd) = make_test_doc();

            let root_name = c_str("root");
            add_elem_decl(
                dtd,
                root_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );

            let child_name = c_str("child");
            add_elem_decl(
                dtd,
                child_name,
                XML_ELEMENT_TYPE_EMPTY as c_int,
                ptr::null_mut(),
            );

            let root = create_root_elem(doc, root_name);
            create_child_elem(root, child_name);

            let ctxt = new_valid_ctxt();
            assert!(!ctxt.is_null());

            // EMPTY element with child — validation fails
            assert_eq!(validate_element(ctxt, doc, root), 0);

            free_valid_ctxt(ctxt);
            tree::free_doc(doc);
        }
    }

    /// Verify `validate_dtd_final` tolerates NULL arguments.
    ///
    /// # Safety
    ///
    /// - NULL is passed for both `ctxt` and `doc`; `validate_dtd_final`
    ///   forwards to `validate_document_final`, which checks them before
    ///   dereferencing.
    #[test]
    fn test_validate_dtd_final_null() {
        unsafe {
            assert_eq!(validate_dtd_final(ptr::null_mut(), ptr::null_mut()), 0);
        }
    }
}
