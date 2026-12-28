// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! libxml2 declarations used by `php-xmlreader`. All `xmlTextReader*` APIs
//! now go directly through [`php_libxml::reader`] in Rust (no C-ABI shims).

#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::{c_char, c_int};

use php_libxml::ffi::{xmlNode, xmlParserInputBuffer};

pub use php_libxml::reader::{
    xmlFreeTextReader, xmlNewTextReader, xmlReaderForFile, xmlReaderForIO,
    xmlTextReaderAttributeCount, xmlTextReaderConstBaseUri, xmlTextReaderConstLocalName,
    xmlTextReaderConstName, xmlTextReaderConstNamespaceUri, xmlTextReaderConstPrefix,
    xmlTextReaderConstValue, xmlTextReaderConstXmlLang, xmlTextReaderDepth, xmlTextReaderExpand,
    xmlTextReaderGetAttribute, xmlTextReaderGetAttributeNo, xmlTextReaderGetAttributeNs,
    xmlTextReaderGetParserProp, xmlTextReaderHasAttributes, xmlTextReaderHasValue,
    xmlTextReaderIsDefault, xmlTextReaderIsEmptyElement, xmlTextReaderIsValid,
    xmlTextReaderLookupNamespace, xmlTextReaderMoveToAttribute, xmlTextReaderMoveToAttributeNo,
    xmlTextReaderMoveToAttributeNs, xmlTextReaderMoveToElement, xmlTextReaderMoveToFirstAttribute,
    xmlTextReaderMoveToNextAttribute, xmlTextReaderNext, xmlTextReaderNodeType, xmlTextReaderRead,
    xmlTextReaderReadInnerXml, xmlTextReaderReadOuterXml, xmlTextReaderReadString,
    xmlTextReaderSchemaValidate, xmlTextReaderSetParserProp, xmlTextReaderSetup, xmlTextReader,
};

/// Opaque `xmlRelaxNG` (a compiled schema).
#[repr(C)]
#[derive(Debug)]
pub struct xmlRelaxNG {
    _opaque: [u8; 0],
}

/// Opaque `xmlRelaxNGParserCtxt`.
#[repr(C)]
#[derive(Debug)]
pub struct xmlRelaxNGParserCtxt {
    _opaque: [u8; 0],
}

/// Direct Rust bridge for `xmlTextReaderRelaxNGSetSchema`.
///
/// # Safety
/// `reader` and `schema` must be valid pointers or NULL.
pub unsafe fn xmlTextReaderRelaxNGSetSchema(
    reader: *mut xmlTextReader,
    schema: *mut xmlRelaxNG,
) -> c_int {
    // SAFETY: forwarded to in-tree reader.
    unsafe { php_libxml::reader::xmlTextReaderRelaxNGSetSchema(reader, schema.cast()) }
}

unsafe extern "C" {
    pub fn xmlParserInputBufferCreateMem(
        mem: *const c_char,
        size: c_int,
        enc: c_int,
    ) -> *mut xmlParserInputBuffer;

    pub fn xmlRelaxNGNewParserCtxt(url: *const c_char) -> *mut xmlRelaxNGParserCtxt;
    pub fn xmlRelaxNGNewMemParserCtxt(
        buffer: *const c_char,
        size: c_int,
    ) -> *mut xmlRelaxNGParserCtxt;
    pub fn xmlRelaxNGParse(ctxt: *mut xmlRelaxNGParserCtxt) -> *mut xmlRelaxNG;
    pub fn xmlRelaxNGFreeParserCtxt(ctxt: *mut xmlRelaxNGParserCtxt);
    pub fn xmlRelaxNGFree(schema: *mut xmlRelaxNG);

    // Tree helpers used by expand().
    pub fn xmlAddChild(parent: *mut xmlNode, cur: *mut xmlNode) -> *mut xmlNode;
}
