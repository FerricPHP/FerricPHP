// Derived from libxml2 2.15.3 xmlschemas.c, through libxml-rs 0.1.0-alpha.60 src/xml/schemas/mod.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XML Schema implementation (§27, §85 Phase 6).
//!
//! XML Schema (W3C XSD) validation and datatype machinery. Upstream libxml2
//! schema support is an UPSTREAM_EXTENSION known to deviate from the standard in
//! places — parity follows the oracle.
//!
//! Phase 6: Complete — schema parsing, datatype validation, document validation,
//! and C ABI exports are implemented.
//!
//! # UPSTREAM-PARITY
//!
//! A schema document and those it includes and imports are read into a model (`model`), whose
//! content models become automata when they are needed first (`content`). The document is walked
//! once (`validate`); values are checked by `simple`, `value` and `regex`. Verdicts, error codes
//! and messages are libxml2's. Deviations from the W3C specification that match libxml2 are
//! intentional.
//!
//! Not covered: identity constraints (`xs:key`, `xs:unique`, `xs:keyref`) and faults of the
//! schema itself, for which libxml2 refuses the schema. What a faulty schema leaves open is not
//! checked, so no document is refused because of it.
//!
//! # Upstream contract
//!
//! Mirrors upstream xmlschemas.c, xmlschemastypes.c and xmlschemavalues.c
//! (SRC-LIBXML2-2.15.0, oracle tree `oracle/historical/src/libxml2-2.15.0/`):
//! xmlSchema parse/valid contexts, component model, facet validation and the
//! built-in datatypes. Parity target: the system libxml2 2.15.3 oracle.
//!
//! # Conceptual behavior
//!
//! XML Schema (W3C XSD) validation and datatype machinery: schema parsing,
//! component classification, simple/complex type validation, facets and
//! document validation. Upstream libxml2 schema support is an
//! UPSTREAM_EXTENSION known to deviate from the standard in places — parity
//! follows the oracle.
//!
//! # Ownership & safety invariants
//!
//! Ownership: schemas own their component tree (xmlSchemaFree); parser and
//! valid contexts own their state (xmlSchemaFreeParserCtxt /
//! xmlSchemaFreeValidCtxt); the validated document and the schema
//! import/resource-loading are borrowed through xmlSchemaSetResourceLoader.
//! SAFETY: facet validation operates on owned string representations, never
//! on borrowed C buffers beyond the call.
//!
//! # Historical quirks & epochs
//!
//! XSD support was solidified in the 2.6 validation era (2003-2004,
//! atlas/HISTORY.md 1.5). R-000124 (11.1-G) closed the header-surface gap so
//! every public schema header declaration compiles against the DSO;
//! xmlSchemaFreeWildcard is a safe no-op (the candidate never allocates
//! wildcard objects; R-000138) and xmlSchemaCleanupTypes is a documented
//! no-op.
//!
//! # Deliberate oddities
//!
//! Deliberate oddities: deviations from the W3C XSD specification that match
//! upstream libxml2 are intentional; the exported entry points
//! (xmlSchemaNewParserCtxt, xmlSchemaNewMemParserCtxt, xmlSchemaFree,
//! xmlSchemaValidateDoc, xmlSchemaFreeParserCtxt, xmlSchemaFreeValidCtxt)
//! follow the upstream signatures.
//!
//! # Proving courts
//!
//! Exercised by the XSD court family, the header-compile court, the
//! dso-loader court and `cargo test --lib`. Receipts under
//! courts/receipts/phase-11.
//!
//! # Tempting simplifications that would break parity
//!
//! The tempting simplification is a clean-room full XSD 1.0 engine — the
//! oracle deviations (UPSTREAM_EXTENSION) would not be reproduced and
//! differential output would diverge. Do not drop the lazy/empty type-cleanup
//! entry points: they are part of the exported surface (R-000138).

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_int};
use std::rc::Rc;

use crate::libxml2::abi::structs::*;

mod content;
mod model;
mod node;
mod regex;
mod simple;
mod symbols;
mod validate;
mod value;

/// A compiled schema (`xmlSchema`). Its clones share the model.
#[derive(Debug, Clone)]
pub struct XsdSchema(Rc<model::Model>);

/// XML Schema validation context (`xmlSchemaValidCtxt`): the schema, and the errors of the last
/// validation.
#[derive(Debug, Default)]
pub struct XsdValidCtxt {
    /// The schema being validated against.
    pub schema: Option<XsdSchema>,
    /// Structured error diagnostics collected during validation.
    pub errors: Vec<XsdValidationError>,
}

/// A structured schema-validation diagnostic.
///
/// Carries the upstream `XML_SCHEMAV_*` error code and the instance node the
/// diagnostic refers to so consumers (lxml's `_ErrorLog`) can populate
/// `error.type` and `error.path` the way upstream does.
#[derive(Debug, Clone)]
pub struct XsdValidationError {
    /// Upstream `XML_SCHEMAV_*` error code.
    pub code: i32,
    /// The instance node the diagnostic refers to (NULL when document-level).
    pub node: *mut _xmlNode,
    /// Human-readable message, without a trailing newline.
    pub message: String,
}

/// Run XSD validation of a document against an already-compiled schema
/// (xmlSchemaPtr from xmlSchemaParse), collecting the diagnostics WITHOUT
/// dispatching them to any registered handler. Used by the xmlTextReader
/// (which validates deferred, at first Read, and raises the diagnostics
/// through the global libxml error channel itself — mirroring upstream's
/// streaming SAX-plug validation where errors surface at read time).
///
/// # SAFETY
///
/// - `schema` must be a valid compiled-schema pointer from xmlSchemaParse;
/// - `doc` must be a valid parsed document.
pub(crate) unsafe fn xsd_validate_doc_compiled(
    schema: *mut c_void,
    doc: *mut _xmlDoc,
    create_defaults: bool,
) -> (bool, Vec<String>) {
    if schema.is_null() || doc.is_null() {
        return (false, Vec::new());
    }
    // SAFETY: a schema that `xmlSchemaParse` made and a document, both alive per contract.
    let errors =
        unsafe { validate::validate(&(*schema.cast::<XsdSchema>()).0, doc, create_defaults) };
    (
        errors.is_empty(),
        errors.into_iter().map(|e| e.message).collect(),
    )
}

// ═══════════════════════════════════════════════════════════════════════════════
// C ABI Functions
// ═══════════════════════════════════════════════════════════════════════════════

// These are the C-compatible entry points that get exported via the ABI layer.
// They use raw pointers and follow libxml2's calling conventions.

/// XML Schema parser context (upstream `xmlSchemaParserCtxt`).
///
/// Owns the eagerly-parsed schema; `xmlSchemaParse` hands out a NEW schema
/// object (a clone) so the context and the schema have separate lifetimes,
/// exactly as upstream callers expect (lxml: `xmlSchemaParse` then
/// `xmlSchemaFreeParserCtxt`, with `xmlSchemaFree` on the schema at
/// dealloc). The pre-fix implementation returned the context as the schema
/// pointer, so `xmlSchemaFreeParserCtxt` freed the schema out from under
/// consumers — a use-after-free (Phase 14 lxml schema court).
/// Why an eager schema-document parse failed. Upstream `xmlSchemaParse`
/// reports a different diagnostic per failure stage, so the reason must be
/// remembered until the (php) caller invokes `xmlSchemaParse`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum XsdParseFail {
    /// The main schema resource could not be located/loaded
    /// ("Failed to locate the main schema resource at '%s'.").
    Resource,
    /// The schema document could not be parsed (not well-formed XML, or its
    /// root is not `<schema>`) ("Failed to parse the XML resource '%s'.").
    Document,
}

pub(crate) struct XsdParserCtxt {
    /// The parsed schema, if parsing succeeded.
    pub(crate) schema: Option<XsdSchema>,
    /// The failure stage, when `schema` is None.
    pub(crate) fail: Option<XsdParseFail>,
    /// The schema resource name. File contexts carry the path; memory
    /// contexts are None (upstream names the in-memory resource
    /// "in_memory_buffer").
    pub(crate) url: Option<String>,
    /// True when the schema text came from a memory buffer.
    pub(crate) mem: bool,
    /// Warnings and errors about the schema.
    notices: Vec<model::Notice>,
}

impl XsdParserCtxt {
    const fn empty() -> Self {
        Self {
            schema: None,
            fail: None,
            url: None,
            mem: false,
            notices: Vec::new(),
        }
    }
}

/// Create a new schema parser context from a URL.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlSchemaParserCtxtPtr xmlSchemaNewParserCtxt(const char *URL);
/// ```
///
/// # SAFETY
///
/// - `url` must be a valid null-terminated C string or NULL.
pub unsafe fn xmlSchemaNewParserCtxt(url: *const c_char) -> *mut c_void {
    if url.is_null() {
        // Empty context (no schema): xmlSchemaParse returns NULL.
        return Box::into_raw(Box::new(XsdParserCtxt::empty())) as *mut c_void;
    }

    // SAFETY: not NULL, and NUL-terminated per contract.
    let url_str = unsafe { std::ffi::CStr::from_ptr(url) }
        .to_string_lossy()
        .into_owned();

    // UPSTREAM-PARITY (schemas.c xmlSchemaNewParserCtxt + xmlSchemaParse):
    // the schema document is opened through the standard input machinery, so
    // an unreadable resource raises the upstream "I/O warning : failed to
    // load external entity ..." and the well-formedness diagnostics of a
    // malformed document carry the REAL resource name (php's
    // DOMDocument_schemaValidate_error1/error5 pin both). The failure stage
    // is remembered so xmlSchemaParse can report it through the parser error
    // callbacks (php registers those after this constructor returns).
    let mut notices = Vec::new();
    let (schema, fail) = if url_str.is_empty() {
        (None, Some(XsdParseFail::Resource))
    } else {
        let url_c = std::ffi::CString::new(url_str.clone()).ok();
        let mut parsed: Option<XsdSchema> = None;
        let mut failed = XsdParseFail::Document;
        if let Some(c) = url_c {
            // SAFETY: a NUL-terminated string.
            let doc = unsafe {
                crate::libxml2::abi::exports_xml2::xmlReadFile(
                    c.as_ptr(),
                    ptr::null(),
                    model::PARSE_OPTIONS,
                )
            };
            if doc.is_null() {
                // xmlReadFile returns NULL both when the resource cannot be
                // opened and when its content is not well-formed; the php
                // suite loads real files, so the filesystem decides which
                // upstream diagnostic applies.
                failed = if std::fs::metadata(&url_str).is_err() {
                    XsdParseFail::Resource
                } else {
                    XsdParseFail::Document
                };
            } else {
                // SAFETY: the document was just made, and nothing refers to it afterwards.
                let result = unsafe {
                    let result = model::Model::read(doc, Some(&url_str));
                    crate::libxml2::abi::exports_xml2::xmlFreeDoc(doc);
                    result
                };
                match result {
                    Some((model, told)) => {
                        parsed = Some(XsdSchema(Rc::new(model)));
                        notices = told;
                    }
                    None => failed = XsdParseFail::Document,
                }
            }
        } else {
            failed = XsdParseFail::Resource;
        }
        if parsed.is_some() {
            (parsed, None)
        } else {
            (None, Some(failed))
        }
    };
    Box::into_raw(Box::new(XsdParserCtxt {
        schema,
        fail,
        url: Some(url_str),
        mem: false,
        notices,
    })) as *mut c_void
}

/// Create a new schema parser context from a memory buffer.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlSchemaParserCtxtPtr xmlSchemaNewMemParserCtxt(const char *buffer, int size);
/// ```
///
/// # SAFETY
///
/// - `buffer` must be a valid pointer to a buffer of at least `size` bytes.
pub unsafe fn xmlSchemaNewMemParserCtxt(
    buffer: *const c_char,
    size: c_int,
) -> *mut c_void {
    if buffer.is_null() || size <= 0 {
        return ptr::null_mut();
    }

    // Parse the schema immediately and keep it in the parser context;
    // `xmlSchemaParse` hands out a fresh schema object (Phase 14: the
    // context and the schema must have separate lifetimes — lxml frees the
    // context right after xmlSchemaParse and the schema at dealloc). The
    // document is parsed WITHOUT a resource name so the diagnostics keep the
    // upstream "Entity: line N: parser error : ..." shape and the failure is
    // reported as "Failed to parse the XML resource 'in_memory_buffer'.".
    let buf_slice = unsafe { std::slice::from_raw_parts(buffer as *const u8, size as usize) };
    let doc = unsafe {
        crate::libxml2::abi::exports_xml2::xmlReadMemory(
            buf_slice.as_ptr() as *const c_char,
            buf_slice.len() as c_int,
            ptr::null(),
            ptr::null(),
            model::PARSE_OPTIONS,
        )
    };
    let mut notices = Vec::new();
    let (schema, fail) = if doc.is_null() {
        (None, Some(XsdParseFail::Document))
    } else {
        // SAFETY: the document was just made, and nothing refers to it afterwards.
        let result = unsafe {
            let result = model::Model::read(doc, None);
            crate::libxml2::abi::exports_xml2::xmlFreeDoc(doc);
            result
        };
        match result {
            Some((model, told)) => {
                notices = told;
                (Some(XsdSchema(Rc::new(model))), None)
            }
            None => (None, Some(XsdParseFail::Document)),
        }
    };
    Box::into_raw(Box::new(XsdParserCtxt {
        schema,
        fail,
        url: None,
        mem: true,
        notices,
    })) as *mut c_void
}

/// Parse a schema.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlSchemaPtr xmlSchemaParse(xmlSchemaParserCtxtPtr ctxt);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer to a parser context, or NULL.
pub unsafe fn xmlSchemaParse(ctxt: *mut c_void) -> *mut c_void {
    if ctxt.is_null() {
        return ptr::null_mut();
    }

    // UPSTREAM-PARITY (schemas.c xmlSchemaParse): the parser context owns
    // the parsed schema; this hands out a NEW schema object so the caller
    // can free the context independently (lxml frees the context right
    // after this call). The pre-fix implementation returned the context
    // itself, so xmlSchemaFreeParserCtxt freed the schema out from under
    // the consumer. When the eager parse failed, the stage diagnostic is
    // reported through the registered parser handlers (php registers them
    // after the context constructor) and NULL is returned so the caller
    // reports "Invalid Schema" (php DOMDocument_schemaValidate_error1/5 +
    // schemaValidateSource_error1).
    let pctxt = unsafe { &*ctxt.cast::<XsdParserCtxt>() };
    for notice in &pctxt.notices {
        crate::libxml2::abi::exports_schema::dispatch_parser_notice(
            ctxt as usize,
            notice.code,
            notice.fatal,
            notice.file.as_deref(),
            notice.line,
            &notice.message,
        );
    }
    if pctxt.notices.iter().any(|notice| notice.fatal) {
        return ptr::null_mut();
    }
    match &pctxt.schema {
        Some(schema) => Box::into_raw(Box::new(schema.clone())) as *mut c_void,
        None => {
            let msg = match pctxt.fail {
                Some(XsdParseFail::Resource) => pctxt
                    .url
                    .as_deref()
                    .map(|u| format!("Failed to locate the main schema resource at '{}'.\n", u)),
                Some(XsdParseFail::Document) => Some(format!(
                    "Failed to parse the XML resource '{}'.\n",
                    pctxt
                        .url
                        .as_deref()
                        .unwrap_or(if pctxt.mem { "in_memory_buffer" } else { "" })
                )),
                None => None,
            };
            if let Some(m) = msg {
                crate::libxml2::abi::exports_schema::dispatch_parser_error(ctxt as usize, &m);
            }
            ptr::null_mut()
        }
    }
}

/// Free a schema.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSchemaFree(xmlSchemaPtr schema);
/// ```
///
/// # SAFETY
///
/// - `schema` must be a valid pointer to a schema, or NULL.
pub unsafe fn xmlSchemaFree(schema: *mut c_void) {
    if schema.is_null() {
        return;
    }
    // SAFETY: Reconstruct the Box to drop it.
    unsafe {
        let _ = Box::from_raw(schema as *mut XsdSchema);
    }
}

/// Validate a document against a schema.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xmlSchemaValidateDoc(xmlSchemaValidCtxtPtr ctxt, xmlDocPtr doc);
/// ```
///
/// Returns 0 if valid, -1 on internal error, or the number of validation errors.
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer to a validation context, or NULL.
/// - `doc` must be a valid pointer to an _xmlDoc, or NULL.
pub unsafe fn xmlSchemaValidateDoc(ctxt: *mut c_void, doc: *mut _xmlDoc) -> c_int {
    if ctxt.is_null() || doc.is_null() {
        return -1;
    }

    unsafe {
        let valid_ctxt = &mut *(ctxt as *mut XsdValidCtxt);
        let schema = match &valid_ctxt.schema {
            Some(s) => s,
            None => return -1,
        };

        // LIBXML_SCHEMA_CREATE (xmlSchemaSetValidOptions with
        // XML_SCHEMA_VAL_VC_I_CREATE) makes the validator inject missing
        // default/fixed attributes into the instance (upstream
        // xmlSchemaValidateDoc honours the context option).
        let create =
            crate::libxml2::abi::exports_schema::valid_ctxt_options(ctxt as usize) & (1 << 0) != 0;
        valid_ctxt.errors = validate::validate(&schema.0, doc, create);
        // UPSTREAM-PARITY: forward each recorded error to the context's
        // registered handlers (xmlSchemaSetValidErrors /
        // xmlSchemaSetValidStructuredErrors) so consumers like lxml's
        // XMLSchema.validate (which installs serror = _receiveError)
        // populate their error_log.
        crate::libxml2::abi::exports_schema::dispatch_valid_errors(
            ctxt as usize,
            &valid_ctxt.errors,
        );
        c_int::try_from(valid_ctxt.errors.len()).unwrap_or(c_int::MAX)
    }
}

/// Free a schema parser context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSchemaFreeParserCtxt(xmlSchemaParserCtxtPtr ctxt);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer to a parser context, or NULL.
pub unsafe fn xmlSchemaFreeParserCtxt(ctxt: *mut c_void) {
    if ctxt.is_null() {
        return;
    }
    // SAFETY: Reconstruct the Box to drop it (the context is a separate
    // allocation from the schema handed out by xmlSchemaParse).
    unsafe {
        let _ = Box::from_raw(ctxt as *mut XsdParserCtxt);
    }
}

/// Free a schema validation context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xmlSchemaFreeValidCtxt(xmlSchemaValidCtxtPtr ctxt);
/// ```
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer to a validation context, or NULL.
pub unsafe fn xmlSchemaFreeValidCtxt(ctxt: *mut c_void) {
    if ctxt.is_null() {
        return;
    }
    crate::libxml2::abi::exports_schema::clear_valid_ctxt_options(ctxt as usize);
    // SAFETY: Reconstruct the Box to drop it.
    unsafe {
        let _ = Box::from_raw(ctxt as *mut XsdValidCtxt);
    }
}

/// Create a new schema validation context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlSchemaValidCtxtPtr xmlSchemaNewValidCtxt(xmlSchemaPtr schema);
/// ```
///
/// # SAFETY
///
/// - `schema` must be a valid pointer to a schema, or NULL.
pub unsafe fn xmlSchemaNewValidCtxt(schema: *mut c_void) -> *mut c_void {
    let mut ctxt = XsdValidCtxt::default();

    if !schema.is_null() {
        // SAFETY: The schema pointer is assumed to be a valid XsdSchema.
        unsafe {
            let schema_ref = &*(schema as *const XsdSchema);
            ctxt.schema = Some(schema_ref.clone());
        }
    }

    let boxed = Box::new(ctxt);
    Box::into_raw(boxed) as *mut c_void
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libxml2::abi::exports_xml2::{xmlFreeDoc, xmlReadMemory};

    fn validate_xsd(xsd: &str, xml: &str) -> (bool, Vec<String>) {
        // SAFETY: `xsd` and `xml` are valid byte slices passed with exact lengths
        // to the libxml2 schema/parser entry points; all returned handles are freed.
        unsafe {
            let pctxt = xmlSchemaNewMemParserCtxt(xsd.as_ptr().cast(), xsd.len() as c_int);
            assert!(!pctxt.is_null(), "schema parser context null");
            let schema = xmlSchemaParse(pctxt);
            xmlSchemaFreeParserCtxt(pctxt);
            assert!(!schema.is_null(), "schema failed to parse");

            let doc = xmlReadMemory(
                xml.as_ptr().cast(),
                xml.len() as c_int,
                ptr::null(),
                ptr::null(),
                0,
            );
            assert!(!doc.is_null(), "xml failed to parse");

            let res = xsd_validate_doc_compiled(schema, doc, false);
            xmlFreeDoc(doc);
            xmlSchemaFree(schema);
            res
        }
    }

    /// A type that adds to another one, and a number with an attribute; the messages are C's.
    #[test]
    fn derived_types_are_checked() {
        const XSD: &str = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">
  <xs:complexType name="person">
    <xs:sequence><xs:element name="name"/></xs:sequence>
    <xs:attribute name="id" type="xs:int" use="required"/>
  </xs:complexType>
  <xs:complexType name="salary"><xs:simpleContent><xs:extension base="xs:decimal">
    <xs:attribute name="currency" use="required"/>
  </xs:extension></xs:simpleContent></xs:complexType>
  <xs:complexType name="employee"><xs:complexContent><xs:extension base="person">
    <xs:sequence><xs:element name="salary" type="salary" minOccurs="0"/></xs:sequence>
  </xs:extension></xs:complexContent></xs:complexType>
  <xs:element name="employee" type="employee"/>
</xs:schema>"#;
        for (xml, message) in [
            (r#"<employee id="1"><name/></employee>"#, None),
            (
                r#"<employee id="1"><name/><salary currency="CHF">1.5</salary></employee>"#,
                None,
            ),
            (
                r#"<employee id="1"><salary currency="CHF">1.5</salary></employee>"#,
                Some("Element 'salary': This element is not expected. Expected is ( name )."),
            ),
            (
                "<employee><name/></employee>",
                Some("Element 'employee': The attribute 'id' is required but missing."),
            ),
            (
                r#"<employee id="1"><name/><salary>1.5</salary></employee>"#,
                Some("Element 'salary': The attribute 'currency' is required but missing."),
            ),
            (
                r#"<employee id="1"><name/><salary currency="CHF">much</salary></employee>"#,
                Some(
                    "Element 'salary': 'much' is not a valid value of the atomic type 'xs:decimal'.",
                ),
            ),
        ] {
            let (valid, errors) = validate_xsd(XSD, xml);
            let errors: Vec<_> = errors.iter().map(|e| e.trim_end()).collect();
            assert_eq!(
                (valid, errors),
                (message.is_none(), message.into_iter().collect()),
                "{xml}"
            );
        }
    }

    const XLIFF12_XSD: &str = r###"<?xml version="1.0" encoding="UTF-8"?>
<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema"
            xmlns:xlf="urn:oasis:names:tc:xliff:document:1.2"
            targetNamespace="urn:oasis:names:tc:xliff:document:1.2"
            elementFormDefault="qualified">
  <xsd:group name="TextContent">
    <xsd:choice>
      <xsd:element ref="xlf:g"/>
      <xsd:element ref="xlf:ph"/>
    </xsd:choice>
  </xsd:group>
  <xsd:element name="g" type="xsd:string"/>
  <xsd:element name="ph" type="xsd:string"/>
  <xsd:element name="xliff">
    <xsd:complexType>
      <xsd:sequence maxOccurs="unbounded">
        <xsd:any maxOccurs="unbounded" minOccurs="0" namespace="##other" processContents="skip"/>
        <xsd:element ref="xlf:file"/>
      </xsd:sequence>
      <xsd:attribute name="version" type="xsd:string" use="required"/>
    </xsd:complexType>
  </xsd:element>
  <xsd:element name="file">
    <xsd:complexType>
      <xsd:sequence>
        <xsd:element minOccurs="0" ref="xlf:header"/>
        <xsd:element ref="xlf:body"/>
      </xsd:sequence>
      <xsd:attribute name="original" type="xsd:string" use="required"/>
    </xsd:complexType>
  </xsd:element>
  <xsd:element name="header">
    <xsd:complexType>
      <xsd:sequence>
        <xsd:element minOccurs="0" name="skl" type="xsd:string"/>
        <xsd:choice maxOccurs="unbounded" minOccurs="0">
          <xsd:element ref="xlf:note"/>
          <xsd:element ref="xlf:tool"/>
        </xsd:choice>
        <xsd:any maxOccurs="unbounded" minOccurs="0" namespace="##other" processContents="skip"/>
      </xsd:sequence>
    </xsd:complexType>
  </xsd:element>
  <xsd:element name="note" type="xsd:string"/>
  <xsd:element name="tool" type="xsd:string"/>
  <xsd:element name="body">
    <xsd:complexType>
      <xsd:choice maxOccurs="unbounded" minOccurs="0">
        <xsd:element maxOccurs="unbounded" minOccurs="0" ref="xlf:group"/>
        <xsd:element maxOccurs="unbounded" minOccurs="0" ref="xlf:trans-unit"/>
      </xsd:choice>
    </xsd:complexType>
  </xsd:element>
  <xsd:element name="group">
    <xsd:complexType>
      <xsd:sequence>
        <xsd:sequence>
          <xsd:element maxOccurs="unbounded" minOccurs="0" ref="xlf:note"/>
          <xsd:any maxOccurs="unbounded" minOccurs="0" namespace="##other" processContents="skip"/>
        </xsd:sequence>
        <xsd:choice maxOccurs="unbounded">
          <xsd:element maxOccurs="unbounded" minOccurs="0" ref="xlf:group"/>
          <xsd:element maxOccurs="unbounded" minOccurs="0" ref="xlf:trans-unit"/>
        </xsd:choice>
      </xsd:sequence>
    </xsd:complexType>
  </xsd:element>
  <xsd:element name="trans-unit">
    <xsd:complexType>
      <xsd:sequence>
        <xsd:element ref="xlf:source"/>
        <xsd:element minOccurs="0" ref="xlf:target"/>
      </xsd:sequence>
      <xsd:attribute name="id" type="xsd:string" use="required"/>
    </xsd:complexType>
  </xsd:element>
  <xsd:element name="source">
    <xsd:complexType mixed="true">
      <xsd:group maxOccurs="unbounded" minOccurs="0" ref="xlf:TextContent"/>
    </xsd:complexType>
  </xsd:element>
  <xsd:element name="target">
    <xsd:complexType mixed="true">
      <xsd:group maxOccurs="unbounded" minOccurs="0" ref="xlf:TextContent"/>
    </xsd:complexType>
  </xsd:element>
</xsd:schema>"###;

    #[test]
    fn xsd_xliff12_any_other_and_element_refs() {
        // Case 1: valid default-ns XLIFF 1.2 (C PHP 8.5: PASS)
        let (ok, errs) = validate_xsd(
            XLIFF12_XSD,
            r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:1.2" version="1.2"><file original="a"><body><trans-unit id="1"><source>hi <g>world</g></source><target>hola</target></trans-unit></body></file></xliff>"#,
        );
        assert!(ok, "valid default-ns xliff should pass, got: {errs:?}");

        // Case 2: valid prefixed XLIFF 1.2 with ##other ext + header choice + nested group (C PHP 8.5: PASS)
        let (ok, errs) = validate_xsd(
            XLIFF12_XSD,
            r#"<x:xliff xmlns:x="urn:oasis:names:tc:xliff:document:1.2" xmlns:ext="urn:example:ext" version="1.2"><ext:meta/><x:file original="a"><x:header><x:skl>s</x:skl><x:tool>t</x:tool><x:note>n</x:note><ext:h/></x:header><x:body><x:group><x:trans-unit id="1"><x:source>a</x:source></x:trans-unit></x:group></x:body></x:file></x:xliff>"#,
        );
        assert!(ok, "valid prefixed xliff should pass, got: {errs:?}");

        // Case 3: empty xliff missing required file (C PHP 8.5: FAIL)
        let (ok, _) = validate_xsd(
            XLIFF12_XSD,
            r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:1.2" version="1.2"/>"#,
        );
        assert!(!ok, "empty xliff must fail");

        // Case 4: no-ns element rejected by ##other (C PHP 8.5: FAIL)
        let (ok, _) = validate_xsd(
            XLIFF12_XSD,
            r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:1.2" version="1.2"><unqualified xmlns=""/><file original="a"><body/></file></xliff>"#,
        );
        assert!(!ok, "no-ns child must not satisfy ##other");

        // Case 5: referenced global element missing required attribute (C PHP 8.5: FAIL)
        let (ok, _) = validate_xsd(
            XLIFF12_XSD,
            r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:1.2" version="1.2"><file><body/></file></xliff>"#,
        );
        assert!(!ok, "file missing required attr original must fail");

        // Case 6: referenced global element missing required child body (C PHP 8.5: FAIL)
        let (ok, _) = validate_xsd(
            XLIFF12_XSD,
            r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:1.2" version="1.2"><file original="a"><header/></file></xliff>"#,
        );
        assert!(!ok, "file missing required body must fail");

        // Case 7: unexpected child inside group ref (C PHP 8.5: FAIL)
        let (ok, _) = validate_xsd(
            XLIFF12_XSD,
            r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:1.2" version="1.2"><file original="a"><body><trans-unit id="1"><source><bogus/></source></trans-unit></body></file></xliff>"#,
        );
        assert!(!ok, "bogus child inside group ref must fail");

        // Case 8: unknown target-ns element before file must NOT be swallowed by ##other (C PHP 8.5: FAIL)
        let (ok, _) = validate_xsd(
            XLIFF12_XSD,
            r#"<xliff xmlns="urn:oasis:names:tc:xliff:document:1.2" version="1.2"><bogus/><file original="a"><body/></file></xliff>"#,
        );
        assert!(!ok, "unknown target-ns child must not satisfy ##other");
    }

    #[test]
    fn xsd_any_namespace_constraints() {
        let any_xsd = r###"<?xml version="1.0"?>
<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" targetNamespace="urn:t" elementFormDefault="qualified">
  <xs:element name="root">
    <xs:complexType>
      <xs:sequence>
        <xs:any namespace="##local" minOccurs="0" processContents="skip"/>
        <xs:any namespace="urn:a urn:b" minOccurs="0" processContents="skip"/>
        <xs:any namespace="##targetNamespace" minOccurs="0" processContents="skip"/>
      </xs:sequence>
    </xs:complexType>
  </xs:element>
</xs:schema>"###;

        // Case 9: valid ##local + uri-list + ##targetNamespace (C PHP 8.5: PASS)
        let (ok, errs) = validate_xsd(
            any_xsd,
            r#"<root xmlns="urn:t"><loc xmlns=""/><a xmlns="urn:a"/><t/></root>"#,
        );
        assert!(ok, "valid wildcard namespaces should pass, got: {errs:?}");

        // Case 10: invalid foreign uri not in list (C PHP 8.5: FAIL)
        let (ok, _) = validate_xsd(
            any_xsd,
            r#"<root xmlns="urn:t"><c xmlns="urn:c"/></root>"#,
        );
        assert!(!ok, "disallowed namespace urn:c must fail");
    }

    #[test]
    fn xsd_substitution_groups() {
        let schema = |elements: &str| {
            format!(
                r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema">{elements}
<xs:element name="r"><xs:complexType><xs:sequence><xs:element ref="h"/></xs:sequence></xs:complexType></xs:element>
</xs:schema>"#
            )
        };
        // The order of the declarations doesn't matter; heads come first in the message.
        let xsd = schema(
            r#"<xs:element name="s3" type="xs:string" substitutionGroup="h"/>
<xs:element name="s2" substitutionGroup="s1"/>
<xs:element name="s1" substitutionGroup="h"/>
<xs:element name="h" type="xs:int"/>"#,
        );
        for xml in ["<r><h>1</h></r>", "<r><s2>1</s2></r>", "<r><s3>x</s3></r>"] {
            assert_eq!(validate_xsd(&xsd, xml), (true, Vec::new()), "{xml}");
        }
        assert_eq!(
            validate_xsd(&xsd, "<r><q/></r>"),
            (
                false,
                vec![
                    "Element 'q': This element is not expected. Expected is one of ( h, s3, s1, s2 )."
                        .to_string()
                ]
            )
        );
        // Circles are no valid schema for libxml2. Ours must come to an end.
        for elements in [
            r#"<xs:element name="h" type="xs:int" substitutionGroup="h"/>"#,
            r#"<xs:element name="h" substitutionGroup="s1"/><xs:element name="s1" substitutionGroup="h"/>"#,
            r#"<xs:element name="s2" substitutionGroup="s1"/><xs:element name="h" substitutionGroup="s1"/>
<xs:element name="s1" substitutionGroup="h"/>"#,
            r#"<xs:complexType name="T"><xs:complexContent><xs:extension base="T"/></xs:complexContent></xs:complexType>
<xs:element name="h" type="xs:int"/><xs:element name="s1" type="T" substitutionGroup="h"/>"#,
        ] {
            let (valid, _) = validate_xsd(&schema(elements), "<r><h>1</h></r>");
            assert!(valid, "{elements}");
        }
    }
}

