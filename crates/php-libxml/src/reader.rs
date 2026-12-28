// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct Rust bridge between `php-xmlreader` and the in-tree `XmlTextReader`
//! implementation (zero `#[no_mangle]` / `extern "C"` reader symbols).

#![allow(non_camel_case_types, non_snake_case, missing_docs)]

use std::ffi::{c_char, c_int, c_void};

use crate::ffi::{
    xmlChar, xmlInputCloseCallback, xmlInputReadCallback, xmlNode, xmlParserInputBuffer,
};
use crate::libxml2::xml::reader as imp;

/// Opaque `xmlTextReader` handle.
#[repr(C)]
#[derive(Debug)]
pub struct xmlTextReader {
    _opaque: [u8; 0],
}

pub unsafe fn xmlNewTextReader(
    input: *mut xmlParserInputBuffer,
    uri: *const c_char,
) -> *mut xmlTextReader {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlNewTextReader(input.cast(), uri) }.cast()
}

pub unsafe fn xmlTextReaderSetup(
    reader: *mut xmlTextReader,
    input: *mut xmlParserInputBuffer,
    url: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderSetup(reader.cast(), input.cast(), url, encoding, options) }
}

pub unsafe fn xmlReaderForFile(
    filename: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut xmlTextReader {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlReaderForFile(filename, encoding, options) }.cast()
}

pub unsafe fn xmlReaderForIO(
    ioread: xmlInputReadCallback,
    ioclose: xmlInputCloseCallback,
    ioctx: *mut c_void,
    url: *const c_char,
    encoding: *const c_char,
    options: c_int,
) -> *mut xmlTextReader {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlReaderForIO(ioread, ioclose, ioctx, url, encoding, options) }.cast()
}

pub unsafe fn xmlFreeTextReader(reader: *mut xmlTextReader) {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlFreeTextReader(reader.cast()) };
}

pub unsafe fn xmlTextReaderRead(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderRead(reader.cast()) }
}

pub unsafe fn xmlTextReaderNext(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderNext(reader.cast()) }
}

pub unsafe fn xmlTextReaderMoveToAttribute(
    reader: *mut xmlTextReader,
    name: *const xmlChar,
) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderMoveToAttribute(reader.cast(), name) }
}

pub unsafe fn xmlTextReaderMoveToAttributeNo(reader: *mut xmlTextReader, no: c_int) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderMoveToAttributeNo(reader.cast(), no) }
}

pub unsafe fn xmlTextReaderMoveToAttributeNs(
    reader: *mut xmlTextReader,
    local: *const xmlChar,
    ns: *const xmlChar,
) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderMoveToAttributeNs(reader.cast(), local, ns) }
}

pub unsafe fn xmlTextReaderMoveToElement(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderMoveToElement(reader.cast()) }
}

pub unsafe fn xmlTextReaderMoveToFirstAttribute(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderMoveToFirstAttribute(reader.cast()) }
}

pub unsafe fn xmlTextReaderMoveToNextAttribute(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderMoveToNextAttribute(reader.cast()) }
}

pub unsafe fn xmlTextReaderReadInnerXml(reader: *mut xmlTextReader) -> *mut xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderReadInnerXml(reader.cast()) }
}

pub unsafe fn xmlTextReaderReadOuterXml(reader: *mut xmlTextReader) -> *mut xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderReadOuterXml(reader.cast()) }
}

pub unsafe fn xmlTextReaderReadString(reader: *mut xmlTextReader) -> *mut xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderReadString(reader.cast()) }
}

pub unsafe fn xmlTextReaderGetAttribute(
    reader: *mut xmlTextReader,
    name: *const xmlChar,
) -> *mut xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderGetAttribute(reader.cast(), name) }
}

pub unsafe fn xmlTextReaderGetAttributeNo(reader: *mut xmlTextReader, no: c_int) -> *mut xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderGetAttributeNo(reader.cast(), no) }
}

pub unsafe fn xmlTextReaderGetAttributeNs(
    reader: *mut xmlTextReader,
    local: *const xmlChar,
    ns: *const xmlChar,
) -> *mut xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderGetAttributeNs(reader.cast(), local, ns) }
}

pub unsafe fn xmlTextReaderLookupNamespace(
    reader: *mut xmlTextReader,
    prefix: *const xmlChar,
) -> *mut xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderLookupNamespace(reader.cast(), prefix) }
}

pub unsafe fn xmlTextReaderExpand(reader: *mut xmlTextReader) -> *mut xmlNode {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderExpand(reader.cast()) }.cast()
}

pub unsafe fn xmlTextReaderAttributeCount(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderAttributeCount(reader.cast()) }
}

pub unsafe fn xmlTextReaderDepth(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderDepth(reader.cast()) }
}

pub unsafe fn xmlTextReaderHasAttributes(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderHasAttributes(reader.cast()) }
}

pub unsafe fn xmlTextReaderHasValue(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderHasValue(reader.cast()) }
}

pub unsafe fn xmlTextReaderIsDefault(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderIsDefault(reader.cast()) }
}

pub unsafe fn xmlTextReaderIsEmptyElement(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderIsEmptyElement(reader.cast()) }
}

pub unsafe fn xmlTextReaderNodeType(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderNodeType(reader.cast()) }
}

pub unsafe fn xmlTextReaderConstBaseUri(reader: *mut xmlTextReader) -> *const xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderConstBaseUri(reader.cast()) }
}

pub unsafe fn xmlTextReaderConstLocalName(reader: *mut xmlTextReader) -> *const xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderConstLocalName(reader.cast()) }
}

pub unsafe fn xmlTextReaderConstName(reader: *mut xmlTextReader) -> *const xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderConstName(reader.cast()) }
}

pub unsafe fn xmlTextReaderConstNamespaceUri(reader: *mut xmlTextReader) -> *const xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderConstNamespaceUri(reader.cast()) }
}

pub unsafe fn xmlTextReaderConstPrefix(reader: *mut xmlTextReader) -> *const xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderConstPrefix(reader.cast()) }
}

pub unsafe fn xmlTextReaderConstValue(reader: *mut xmlTextReader) -> *const xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderConstValue(reader.cast()) }
}

pub unsafe fn xmlTextReaderConstXmlLang(reader: *mut xmlTextReader) -> *const xmlChar {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderConstXmlLang(reader.cast()) }
}

pub unsafe fn xmlTextReaderSetParserProp(
    reader: *mut xmlTextReader,
    prop: c_int,
    value: c_int,
) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderSetParserProp(reader.cast(), prop, value) }
}

pub unsafe fn xmlTextReaderGetParserProp(reader: *mut xmlTextReader, prop: c_int) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderGetParserProp(reader.cast(), prop) }
}

pub unsafe fn xmlTextReaderIsValid(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderIsValid(reader.cast()) }
}

pub unsafe fn xmlTextReaderSchemaValidate(
    reader: *mut xmlTextReader,
    xsd: *const c_char,
) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderSchemaValidate(reader.cast(), xsd) }
}

pub unsafe fn xmlTextReaderRelaxNGSetSchema(
    reader: *mut xmlTextReader,
    schema: *mut c_void,
) -> c_int {
    // SAFETY: the caller's promises are the callee's; only pointer types change.
    unsafe { imp::xmlTextReaderRelaxNGSetSchema(reader.cast(), schema) }
}
