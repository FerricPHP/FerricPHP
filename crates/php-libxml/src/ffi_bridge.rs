// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct Rust bridge from [`crate::ffi`] to the in-tree [`crate::libxml2`]
//! implementation (no `extern "C"` linker round-trips or `#[no_mangle]` shims).

#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    dead_code,
    clippy::missing_safety_doc,
    clippy::too_many_arguments,
    clippy::not_unsafe_ptr_arg_deref,
    clippy::missing_transmute_annotations,
    clippy::undocumented_unsafe_blocks
)]

use std::ffi::{c_char, c_int, c_long, c_uint, c_void};

use crate::ffi::{
    xmlAttr, xmlAttribute, xmlBuffer, xmlChar, xmlCharEncodingHandler, xmlDOMWrapCtxt, xmlDict,
    xmlDoc, xmlDtd, xmlEntity, xmlError, xmlExternalEntityLoader, xmlGenericErrorFunc,
    xmlHashScanner, xmlHashTable, xmlInputCloseCallback, xmlInputReadCallback, xmlNode,
    xmlNodeSet, xmlNs, xmlOutputBuffer, xmlOutputBufferCreateFilenameFunc, xmlOutputCloseCallback,
    xmlOutputWriteCallback, xmlParserCtxt, xmlParserInput, xmlParserInputBuffer,
    xmlParserInputBufferCreateFilenameFunc, xmlRelaxNG, xmlRelaxNGParserCtxt,
    xmlRelaxNGValidCtxt, xmlSAXHandler, xmlSaveCtxt, xmlSchema, xmlSchemaParserCtxt,
    xmlSchemaValidCtxt, xmlStructuredErrorFunc, xmlURI, xmlValidCtxt, xmlXPathContext,
    xmlXPathFuncLookupFunc, xmlXPathFunction, xmlXPathObject, xmlXPathParserContext,
};

pub use crate::libxml2::abi::allocator::{xmlFree, xmlMalloc};
pub use crate::libxml2::abi::data_globals::{xmlParserVersion, xmlStringText};

#[inline]
pub unsafe fn __xmlGenericErrorContext() -> *mut *mut c_void {
    unsafe { crate::libxml2::abi::data_globals::__xmlGenericErrorContext() }
}

#[inline]
pub unsafe fn __xmlIndentTreeOutput() -> *mut c_int {
    unsafe { crate::libxml2::abi::data_globals::__xmlIndentTreeOutput() }
}

#[inline]
pub unsafe fn __xmlKeepBlanksDefaultValue() -> *mut c_int {
    unsafe { crate::libxml2::abi::data_globals::__xmlKeepBlanksDefaultValue() }
}

#[inline]
pub unsafe fn __xmlLastError() -> *mut xmlError {
    unsafe { crate::libxml2::abi::exports_misc::__xmlLastError().cast() }
}

#[inline]
pub unsafe fn __xmlOutputBufferCreateFilename(uri: *const c_char, encoder: *mut xmlCharEncodingHandler, compression: c_int,) -> *mut xmlOutputBuffer {
    unsafe { crate::libxml2::abi::exports_xml2::__xmlOutputBufferCreateFilename(uri, encoder.cast(), compression).cast() }
}

#[inline]
pub unsafe fn __xmlParserInputBufferCreateFilename(uri: *const c_char, enc: c_int,) -> *mut xmlParserInputBuffer {
    unsafe { crate::libxml2::abi::exports_misc::__xmlParserInputBufferCreateFilename(uri, enc).cast() }
}

#[inline]
pub unsafe fn __xmlSaveNoEmptyTags() -> *mut c_int {
    unsafe { crate::libxml2::abi::data_globals::__xmlSaveNoEmptyTags() }
}

#[inline]
pub unsafe fn __xmlStructuredError() -> *mut xmlStructuredErrorFunc {
    unsafe { crate::libxml2::abi::data_globals::__xmlStructuredError().cast() }
}

#[inline]
pub unsafe fn __xmlStructuredErrorContext() -> *mut *mut c_void {
    unsafe { crate::libxml2::abi::data_globals::__xmlStructuredErrorContext() }
}

#[inline]
pub unsafe fn __xmlTreeIndentString() -> *mut *const c_char {
    unsafe { crate::libxml2::abi::data_globals::__xmlTreeIndentString().cast() }
}

#[inline]
pub unsafe fn htmlCreateFileParserCtxt(filename: *const c_char, encoding: *const c_char,) -> *mut xmlParserCtxt {
    unsafe { crate::libxml2::abi::exports_html::htmlCreateFileParserCtxt(filename, encoding).cast() }
}

#[inline]
pub unsafe fn htmlCreateMemoryParserCtxt(buffer: *const c_char, size: c_int) -> *mut xmlParserCtxt {
    unsafe { crate::libxml2::abi::exports_html::htmlCreateMemoryParserCtxt(buffer, size).cast() }
}

#[inline]
pub unsafe fn htmlCtxtUseOptions(ctxt: *mut xmlParserCtxt, options: c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_html::htmlCtxtUseOptions(ctxt.cast(), options) }
}

#[inline]
pub unsafe fn htmlDocContentDumpFormatOutput(buf: *mut xmlOutputBuffer, cur: *mut xmlDoc, encoding: *const c_char, format: c_int,) {
    unsafe { crate::libxml2::abi::exports_html::htmlDocContentDumpFormatOutput(buf.cast(), cur.cast(), encoding, format) }
}

#[inline]
pub unsafe fn htmlDocDumpMemoryFormat(doc: *mut xmlDoc, mem: *mut *mut xmlChar, size: *mut c_int, format: c_int,) {
    unsafe { crate::libxml2::abi::exports_html::htmlDocDumpMemoryFormat(doc.cast(), mem, size, format) }
}

#[inline]
pub unsafe fn htmlFreeParserCtxt(ctxt: *mut xmlParserCtxt) {
    crate::libxml2::abi::exports_xml2::htmlFreeParserCtxt(ctxt.cast())
}

#[inline]
pub unsafe fn htmlGetMetaEncoding(doc: *mut xmlDoc) -> *const xmlChar {
    unsafe { crate::libxml2::abi::exports_html::htmlGetMetaEncoding(doc.cast()) }
}

#[inline]
pub unsafe fn htmlIsBooleanAttr(name: *const xmlChar) -> c_int {
    unsafe { crate::libxml2::abi::exports_html::htmlIsBooleanAttr(name) }
}

#[inline]
pub unsafe fn htmlNewDoc(uri: *const xmlChar, external_id: *const xmlChar) -> *mut xmlDoc {
    unsafe { crate::libxml2::abi::exports_html::htmlNewDoc(uri, external_id).cast() }
}

#[inline]
pub unsafe fn htmlNewDocNoDtD(uri: *const xmlChar, external_id: *const xmlChar) -> *mut xmlDoc {
    unsafe { crate::libxml2::abi::exports_html::htmlNewDocNoDtD(uri, external_id).cast() }
}

#[inline]
pub unsafe fn htmlNodeDumpFormatOutput(buf: *mut xmlOutputBuffer, doc: *mut xmlDoc, cur: *mut xmlNode, encoding: *const c_char, format: c_int,) {
    unsafe { crate::libxml2::abi::exports_html::htmlNodeDumpFormatOutput(buf.cast(), doc.cast(), cur.cast(), encoding, format) }
}

#[inline]
pub unsafe fn htmlParseDocument(ctxt: *mut xmlParserCtxt) -> c_int {
    unsafe { crate::libxml2::abi::exports_html::htmlParseDocument(ctxt.cast()) }
}

#[inline]
pub unsafe fn htmlSaveFileFormat(filename: *const c_char, cur: *mut xmlDoc, encoding: *const c_char, format: c_int,) -> c_int {
    unsafe { crate::libxml2::abi::exports_html::htmlSaveFileFormat(filename, cur.cast(), encoding, format) }
}

#[inline]
pub unsafe fn htmlSetMetaEncoding(doc: *mut xmlDoc, encoding: *const xmlChar) -> c_int {
    unsafe { crate::libxml2::abi::exports_html::htmlSetMetaEncoding(doc.cast(), encoding) }
}

#[inline]
pub unsafe fn valuePop(ctxt: *mut xmlXPathParserContext) -> *mut xmlXPathObject {
    unsafe { crate::libxml2::abi::exports_parser::valuePop(ctxt.cast()).cast() }
}

#[inline]
pub unsafe fn valuePush(ctxt: *mut xmlXPathParserContext, value: *mut xmlXPathObject) -> c_int {
    unsafe { crate::libxml2::abi::exports_parser::valuePush(ctxt.cast(), value.cast()) }
}

#[inline]
pub unsafe fn xmlAddChild(parent: *mut xmlNode, cur: *mut xmlNode) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_xml2::xmlAddChild(parent.cast(), cur.cast()).cast() }
}

#[inline]
pub unsafe fn xmlAddChildList(parent: *mut xmlNode, cur: *mut xmlNode) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlAddChildList(parent.cast(), cur.cast()).cast() }
}

#[inline]
pub unsafe fn xmlAddID(ctxt: *mut xmlValidCtxt, doc: *mut xmlDoc, value: *const xmlChar, attr: *mut xmlAttr,) -> *mut c_void {
    unsafe { crate::libxml2::abi::exports_xml2::xmlAddID(ctxt.cast(), doc.cast(), value, attr.cast()).cast() }
}

#[inline]
pub unsafe fn xmlAddNextSibling(cur: *mut xmlNode, elem: *mut xmlNode) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlAddNextSibling(cur.cast(), elem.cast()).cast() }
}

#[inline]
pub unsafe fn xmlAddPrevSibling(cur: *mut xmlNode, elem: *mut xmlNode) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlAddPrevSibling(cur.cast(), elem.cast()).cast() }
}

#[inline]
pub unsafe fn xmlAllocOutputBuffer(encoder: *mut xmlCharEncodingHandler) -> *mut xmlOutputBuffer {
    unsafe { crate::libxml2::abi::exports_xml2::xmlAllocOutputBuffer(encoder.cast()).cast() }
}

#[inline]
pub unsafe fn xmlBufferContent(buf: *const xmlBuffer) -> *const xmlChar {
    crate::libxml2::abi::exports_xml2::xmlBufferContent(buf.cast()).cast_const().cast()
}

#[inline]
pub fn xmlBufferCreate() -> *mut xmlBuffer {
    crate::libxml2::abi::exports_xml2::xmlBufferCreate().cast()
}

#[inline]
pub unsafe fn xmlBufferFree(buf: *mut xmlBuffer) {
    crate::libxml2::abi::exports_xml2::xmlBufferFree(buf.cast())
}

#[inline]
pub unsafe fn xmlBufferLength(buf: *const xmlBuffer) -> c_int {
    crate::libxml2::abi::exports_xml2::xmlBufferLength(buf.cast())
}

#[inline]
pub unsafe fn xmlBuildURI(uri: *const xmlChar, base: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_uri::xmlBuildURI(uri.cast(), base.cast()) }
}

#[inline]
pub unsafe fn xmlC14NDocSaveTo(doc: *mut xmlDoc, nodes: *mut xmlNodeSet, mode: c_int, inclusive_ns_prefixes: *mut *mut xmlChar, with_comments: c_int, buf: *mut xmlOutputBuffer,) -> c_int {
    unsafe { crate::libxml2::xml::c14n::xmlC14NDocSaveTo(doc.cast(), nodes.cast(), mode, inclusive_ns_prefixes, with_comments, buf.cast()) }
}

#[inline]
pub unsafe fn xmlC14NExecute(doc: *mut xmlDoc, cb: Option<unsafe extern "C" fn(*mut c_void, *mut xmlNode, *mut xmlNode) -> c_int>, user_data: *mut c_void, mode: c_int, inclusive_ns_prefixes: *mut *mut xmlChar, with_comments: c_int, buf: *mut xmlOutputBuffer,) -> c_int {
    unsafe { crate::libxml2::xml::c14n::xmlC14NExecute(doc.cast(), core::mem::transmute(cb), user_data, mode, inclusive_ns_prefixes, with_comments, buf.cast()) }
}

#[inline]
pub unsafe fn xmlCanonicPath(path: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_uri::xmlCanonicPath(path.cast()) }
}

#[inline]
pub unsafe fn xmlCharEncCloseFunc(handler: *mut xmlCharEncodingHandler) -> c_int {
    crate::libxml2::abi::exports_xml2::xmlCharEncCloseFunc(handler.cast())
}

#[inline]
pub unsafe fn xmlCheckUTF8(utf: *const u8) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlCheckUTF8(utf.cast()) }
}

#[inline]
pub unsafe fn xmlCopyDoc(doc: *mut xmlDoc, recursive: c_int) -> *mut xmlDoc {
    unsafe { crate::libxml2::abi::exports_xml2::xmlCopyDoc(doc.cast_const().cast(), recursive).cast() }
}

#[inline]
pub unsafe fn xmlCopyDtd(dtd: *mut xmlDtd) -> *mut xmlDtd {
    unsafe { crate::libxml2::abi::exports_treedump::xmlCopyDtd(dtd.cast()).cast() }
}

#[inline]
pub unsafe fn xmlCopyError(from: *mut xmlError, to: *mut xmlError) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlCopyError(from.cast_const().cast(), to.cast()) }
}

#[inline]
pub unsafe fn xmlCopyProp(target: *mut xmlNode, cur: *mut xmlAttr) -> *mut xmlAttr {
    unsafe { crate::libxml2::abi::exports_treedump::xmlCopyProp(target.cast(), cur.cast()).cast() }
}

#[inline]
pub unsafe fn xmlCreateFileParserCtxt(filename: *const c_char) -> *mut xmlParserCtxt {
    unsafe { crate::libxml2::abi::exports_xml2::xmlCreateFileParserCtxt(filename).cast() }
}

#[inline]
pub unsafe fn xmlCreateIntSubset(doc: *mut xmlDoc, name: *const xmlChar, external_id: *const xmlChar, system_id: *const xmlChar,) -> *mut xmlDtd {
    unsafe { crate::libxml2::abi::exports_xml2::xmlCreateIntSubset(doc.cast(), name, external_id, system_id).cast() }
}

#[inline]
pub unsafe fn xmlCreateMemoryParserCtxt(buffer: *const c_char, size: c_int) -> *mut xmlParserCtxt {
    unsafe { crate::libxml2::abi::exports_parser::xmlCreateMemoryParserCtxt(buffer, size).cast() }
}

#[inline]
pub unsafe fn xmlCreatePushParserCtxt(sax: *mut xmlSAXHandler, user_data: *mut c_void, chunk: *const c_char, size: c_int, filename: *const c_char,) -> *mut xmlParserCtxt {
    unsafe { crate::libxml2::abi::exports_parser::xmlCreatePushParserCtxt(sax.cast(), user_data, chunk, size, filename).cast() }
}

#[inline]
pub fn xmlCreateURI() -> *mut xmlURI {
    crate::libxml2::abi::exports_xml2::xmlCreateURI().cast()
}

#[inline]
pub unsafe fn xmlCreateURLParserCtxt(filename: *const c_char, options: c_int) -> *mut xmlParserCtxt {
    unsafe { crate::libxml2::abi::exports_parser::xmlCreateURLParserCtxt(filename, options).cast() }
}

#[inline]
pub unsafe fn xmlCtxtGetLastError(ctx: *mut c_void) -> *mut xmlError {
    unsafe { crate::libxml2::abi::exports_parser::xmlCtxtGetLastError(ctx).cast_mut().cast() }
}

#[inline]
pub unsafe fn xmlCtxtReadFile(ctxt: *mut xmlParserCtxt, filename: *const c_char, encoding: *const c_char, options: c_int,) -> *mut xmlDoc {
    unsafe { crate::libxml2::abi::exports_parser::xmlCtxtReadFile(ctxt.cast(), filename, encoding, options).cast() }
}

#[inline]
pub unsafe fn xmlCtxtReadMemory(ctxt: *mut xmlParserCtxt, buffer: *const c_char, size: c_int, url: *const c_char, encoding: *const c_char, options: c_int,) -> *mut xmlDoc {
    unsafe { crate::libxml2::abi::exports_parser::xmlCtxtReadMemory(ctxt.cast(), buffer, size, url, encoding, options).cast() }
}

#[inline]
pub unsafe fn xmlCtxtUseOptions(ctxt: *mut xmlParserCtxt, options: c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlCtxtUseOptions(ctxt.cast(), options) }
}

#[inline]
pub unsafe fn xmlDOMWrapAdoptNode(ctxt: *mut xmlDOMWrapCtxt, source_doc: *mut xmlDoc, node: *mut xmlNode, dest_doc: *mut xmlDoc, dest_parent: *mut xmlNode, options: c_int,) -> c_int {
    unsafe { crate::libxml2::abi::exports_tree::xmlDOMWrapAdoptNode(ctxt.cast(), source_doc.cast(), node.cast(), dest_doc.cast(), dest_parent.cast(), options) }
}

#[inline]
pub unsafe fn xmlDOMWrapFreeCtxt(ctxt: *mut xmlDOMWrapCtxt) {
    unsafe { crate::libxml2::abi::exports_tree::xmlDOMWrapFreeCtxt(ctxt.cast()) }
}

#[inline]
pub fn xmlDOMWrapNewCtxt() -> *mut xmlDOMWrapCtxt {
    unsafe { crate::libxml2::abi::exports_tree::xmlDOMWrapNewCtxt().cast() }
}

#[inline]
pub fn xmlDictCreate() -> *mut xmlDict {
    crate::libxml2::abi::exports_xml2::xmlDictCreate().cast()
}

#[inline]
pub unsafe fn xmlDictFree(dict: *mut xmlDict) {
    crate::libxml2::abi::exports_xml2::xmlDictFree(dict.cast())
}

#[inline]
pub unsafe fn xmlDictLookup(dict: *mut xmlDict, name: *const xmlChar, len: c_int) -> *const xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlDictLookup(dict.cast(), name, len) }
}

#[inline]
pub unsafe fn xmlDictOwns(dict: *mut xmlDict, s: *const xmlChar) -> c_int {
    unsafe { crate::libxml2::abi::exports_hash::xmlDictOwns(dict.cast(), s) }
}

#[inline]
pub unsafe fn xmlDictReference(dict: *mut xmlDict) -> c_int {
    unsafe { crate::libxml2::abi::exports_hash::xmlDictReference(dict.cast()) }
}

#[inline]
pub unsafe fn xmlDictSetLimit(dict: *mut c_void, limit: usize) -> usize {
    crate::libxml2::abi::exports_xml2::xmlDictSetLimit(dict, limit)
}

#[inline]
pub unsafe fn xmlDocCopyNode(node: *mut xmlNode, doc: *mut xmlDoc, extended: c_int) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_treedump::xmlDocCopyNode(node.cast(), doc.cast(), extended).cast() }
}

#[inline]
pub unsafe fn xmlDocCopyNodeList(doc: *mut xmlDoc, node: *mut xmlNode) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_treedump::xmlDocCopyNodeList(doc.cast(), node.cast()).cast() }
}

#[inline]
pub unsafe fn xmlDocDumpFormatMemoryEnc(doc: *mut xmlDoc, mem: *mut *mut xmlChar, size: *mut c_int, encoding: *const c_char, format: c_int,) {
    unsafe { crate::libxml2::abi::exports_treedump::xmlDocDumpFormatMemoryEnc(doc.cast(), mem, size, encoding, format) }
}

#[inline]
pub unsafe fn xmlDocGetRootElement(doc: *const xmlDoc) -> *mut xmlNode {
    crate::libxml2::abi::exports_xml2::xmlDocGetRootElement(doc.cast()).cast()
}

#[inline]
pub unsafe fn xmlDocSetRootElement(doc: *mut xmlDoc, root: *mut xmlNode) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_xml2::xmlDocSetRootElement(doc.cast(), root.cast()).cast() }
}

#[inline]
pub unsafe fn xmlEncodeEntitiesReentrant(doc: *mut xmlDoc, input: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlEncodeEntitiesReentrant(doc.cast(), input) }
}

#[inline]
pub unsafe fn xmlEncodeSpecialChars(doc: *const xmlDoc, input: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlEncodeSpecialChars(doc.cast(), input) }
}

#[inline]
pub unsafe fn xmlFindCharEncodingHandler(name: *const c_char) -> *mut xmlCharEncodingHandler {
    crate::libxml2::abi::exports_xml2::xmlFindCharEncodingHandler(name).cast()
}

#[inline]
pub unsafe fn xmlFreeDoc(doc: *mut xmlDoc) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlFreeDoc(doc.cast()) }
}

#[inline]
pub unsafe fn xmlFreeDtd(dtd: *mut xmlDtd) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlFreeDtd(dtd.cast()) }
}

#[inline]
pub unsafe fn xmlFreeNode(node: *mut xmlNode) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlFreeNode(node.cast()) }
}

#[inline]
pub unsafe fn xmlFreeNodeList(node: *mut xmlNode) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlFreeNodeList(node.cast()) }
}

#[inline]
pub unsafe fn xmlFreeNs(ns: *mut xmlNs) {
    unsafe { crate::libxml2::abi::exports_tree::xmlFreeNs(ns.cast()) }
}

#[inline]
pub unsafe fn xmlFreeNsList(ns: *mut xmlNs) {
    unsafe { crate::libxml2::abi::exports_tree::xmlFreeNsList(ns.cast()) }
}

#[inline]
pub unsafe fn xmlFreeParserCtxt(ctxt: *mut xmlParserCtxt) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlFreeParserCtxt(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlFreeParserInputBuffer(buf: *mut xmlParserInputBuffer) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlFreeParserInputBuffer(buf.cast()) }
}

#[inline]
pub unsafe fn xmlFreeProp(attr: *mut xmlAttr) {
    unsafe { crate::libxml2::abi::exports_tree::xmlFreeProp(attr.cast()) }
}

#[inline]
pub unsafe fn xmlFreeURI(uri: *mut xmlURI) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlFreeURI(uri.cast()) }
}

#[inline]
pub unsafe fn xmlFreeValidCtxt(ctxt: *mut xmlValidCtxt) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlFreeValidCtxt(ctxt.cast()) }
}

#[inline]
pub fn xmlGetCharEncodingName(enc: c_int) -> *const c_char {
    crate::libxml2::abi::exports_xml2::xmlGetCharEncodingName(enc)
}

#[inline]
pub unsafe fn xmlGetDocEntity(doc: *const xmlDoc, name: *const xmlChar) -> *mut xmlEntity {
    unsafe { crate::libxml2::abi::exports_xml2::xmlGetDocEntity(doc.cast(), name).cast() }
}

#[inline]
pub unsafe fn xmlGetDtdAttrDesc(dtd: *mut xmlDtd, elem: *const xmlChar, name: *const xmlChar,) -> *mut xmlAttribute {
    unsafe { crate::libxml2::abi::exports_xml2::xmlGetDtdAttrDesc(dtd.cast(), elem, name).cast() }
}

#[inline]
pub unsafe fn xmlGetDtdEntity(doc: *mut xmlDoc, name: *const xmlChar) -> *mut xmlEntity {
    unsafe { crate::libxml2::abi::exports_xml2::xmlGetDtdEntity(doc.cast(), name).cast() }
}

#[inline]
pub unsafe fn xmlGetDtdQAttrDesc(dtd: *mut xmlDtd, elem: *const xmlChar, name: *const xmlChar, prefix: *const xmlChar,) -> *mut xmlAttribute {
    unsafe { crate::libxml2::abi::exports_xml2::xmlGetDtdQAttrDesc(dtd.cast(), elem, name, prefix).cast() }
}

#[inline]
pub unsafe fn xmlGetExternalEntityLoader() -> xmlExternalEntityLoader {
    unsafe { core::mem::transmute(crate::libxml2::abi::exports_parser::xmlGetExternalEntityLoader()) }
}

#[inline]
pub unsafe fn xmlGetID(doc: *mut xmlDoc, id: *const xmlChar) -> *mut xmlAttr {
    unsafe { crate::libxml2::abi::exports_xml2::xmlGetID(doc.cast(), id).cast() }
}

#[inline]
pub unsafe fn xmlGetIntSubset(doc: *const xmlDoc) -> *mut xmlDtd {
    crate::libxml2::abi::exports_xml2::xmlGetIntSubset(doc.cast()).cast()
}

#[inline]
pub unsafe fn xmlGetLastError() -> *mut xmlError {
    crate::libxml2::abi::exports_xml2::xmlGetLastError().cast()
}

#[inline]
pub unsafe fn xmlGetLineNo(node: *const xmlNode) -> c_long {
    crate::libxml2::abi::exports_xml2::xmlGetLineNo(node.cast())
}

#[inline]
pub unsafe fn xmlGetNoNsProp(node: *const xmlNode, name: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_misc::xmlGetNoNsProp(node.cast(), name) }
}

#[inline]
pub unsafe fn xmlGetNodePath(node: *const xmlNode) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_misc::xmlGetNodePath(node.cast()) }
}

#[inline]
pub unsafe fn xmlGetNsList(doc: *const xmlDoc, node: *const xmlNode) -> *mut *mut xmlNs {
    unsafe { crate::libxml2::abi::exports_xml2::xmlGetNsList(doc.cast_mut().cast(), node.cast()).cast() }
}

#[inline]
pub unsafe fn xmlGetNsProp(node: *const xmlNode, name: *const xmlChar, ns: *const xmlChar,) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlGetNsProp(node.cast(), name, ns) }
}

#[inline]
pub unsafe fn xmlGetPredefinedEntity(name: *const xmlChar) -> *mut xmlEntity {
    unsafe { crate::libxml2::abi::exports_misc::xmlGetPredefinedEntity(name).cast() }
}

#[inline]
pub unsafe fn xmlGetProp(node: *const xmlNode, name: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlGetProp(node.cast(), name) }
}

#[inline]
pub unsafe fn xmlGetUTF8Char(utf: *const u8, len: *mut c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_misc::xmlGetUTF8Char(utf, len) }
}

#[inline]
pub unsafe fn xmlHasNsProp(node: *const xmlNode, name: *const xmlChar, ns: *const xmlChar,) -> *mut xmlAttr {
    unsafe { crate::libxml2::abi::exports_xml2::xmlHasNsProp(node.cast(), name, ns).cast() }
}

#[inline]
pub unsafe fn xmlHasProp(node: *const xmlNode, name: *const xmlChar) -> *mut xmlAttr {
    unsafe { crate::libxml2::abi::exports_xml2::xmlHasProp(node.cast(), name).cast() }
}

#[inline]
pub unsafe fn xmlHashLookup(table: *mut xmlHashTable, name: *const xmlChar) -> *mut c_void {
    unsafe { crate::libxml2::abi::exports_xml2::xmlHashLookup(table.cast(), name) }
}

#[inline]
pub unsafe fn xmlHashRemoveEntry(table: *mut xmlHashTable, name: *const xmlChar, f: Option<unsafe extern "C" fn(*mut c_void, *const xmlChar)>,) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlHashRemoveEntry(table.cast(), name, core::mem::transmute(f)) }
}

#[inline]
pub unsafe fn xmlHashScan(table: *mut xmlHashTable, f: xmlHashScanner, data: *mut c_void) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlHashScan(table.cast(), core::mem::transmute(f), data) }
}

#[inline]
pub unsafe fn xmlHashSize(table: *mut xmlHashTable) -> c_int {
    crate::libxml2::abi::exports_xml2::xmlHashSize(table.cast())
}

#[inline]
pub unsafe fn xmlInitParser() {
    crate::libxml2::abi::exports_xml2::xmlInitParser()
}

#[inline]
pub unsafe fn xmlIsBaseChar(ch: c_uint) -> c_int {
    crate::libxml2::xml::chvalid::xmlIsBaseChar(ch)
}

#[inline]
pub unsafe fn xmlIsBlank(ch: c_uint) -> c_int {
    crate::libxml2::xml::chvalid::xmlIsBlank(ch)
}

#[inline]
pub unsafe fn xmlIsBlankNode(node: *const xmlNode) -> c_int {
    unsafe { crate::libxml2::xml::chvalid::xmlIsBlankNode(node.cast()) }
}

#[inline]
pub unsafe fn xmlIsChar(ch: c_uint) -> c_int {
    crate::libxml2::xml::chvalid::xmlIsChar(ch)
}

#[inline]
pub unsafe fn xmlIsCombining(ch: c_uint) -> c_int {
    crate::libxml2::xml::chvalid::xmlIsCombining(ch)
}

#[inline]
pub unsafe fn xmlIsDigit(ch: c_uint) -> c_int {
    crate::libxml2::xml::chvalid::xmlIsDigit(ch)
}

#[inline]
pub unsafe fn xmlIsExtender(ch: c_uint) -> c_int {
    crate::libxml2::xml::chvalid::xmlIsExtender(ch)
}

#[inline]
pub unsafe fn xmlIsID(doc: *mut xmlDoc, elem: *mut xmlNode, attr: *mut xmlAttr) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlIsID(doc.cast(), elem.cast(), attr.cast()) }
}

#[inline]
pub unsafe fn xmlIsIdeographic(ch: c_uint) -> c_int {
    crate::libxml2::xml::chvalid::xmlIsIdeographic(ch)
}

#[inline]
pub unsafe fn xmlNewCDataBlock(doc: *mut xmlDoc, content: *const xmlChar, len: c_int) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewCDataBlock(doc.cast(), content, len).cast() }
}

#[inline]
pub unsafe fn xmlNewCharRef(doc: *mut xmlDoc, name: *const xmlChar) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_misc::xmlNewCharRef(doc.cast(), name).cast() }
}

#[inline]
pub unsafe fn xmlNewChild(parent: *mut xmlNode, ns: *mut xmlNs, name: *const xmlChar, content: *const xmlChar,) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewChild(parent.cast(), ns.cast(), name, content).cast() }
}

#[inline]
pub unsafe fn xmlNewComment(content: *const xmlChar) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewComment(content).cast() }
}

#[inline]
pub unsafe fn xmlNewDoc(version: *const xmlChar) -> *mut xmlDoc {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewDoc(version).cast() }
}

#[inline]
pub unsafe fn xmlNewDocComment(doc: *mut xmlDoc, content: *const xmlChar) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_misc::xmlNewDocComment(doc.cast(), content).cast() }
}

#[inline]
pub unsafe fn xmlNewDocFragment(doc: *mut xmlDoc) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlNewDocFragment(doc.cast()).cast() }
}

#[inline]
pub unsafe fn xmlNewDocNode(doc: *mut xmlDoc, ns: *mut xmlNs, name: *const xmlChar, content: *const xmlChar,) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlNewDocNode(doc.cast(), ns.cast(), name, content).cast() }
}

#[inline]
pub unsafe fn xmlNewDocPI(doc: *mut xmlDoc, name: *const xmlChar, content: *const xmlChar,) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_misc::xmlNewDocPI(doc.cast(), name, content).cast() }
}

#[inline]
pub unsafe fn xmlNewDocProp(doc: *mut xmlDoc, name: *const xmlChar, value: *const xmlChar,) -> *mut xmlAttr {
    unsafe { crate::libxml2::abi::exports_tree::xmlNewDocProp(doc.cast(), name, value).cast() }
}

#[inline]
pub unsafe fn xmlNewDocRawNode(doc: *mut xmlDoc, ns: *mut xmlNs, name: *const xmlChar, content: *const xmlChar,) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlNewDocRawNode(doc.cast(), ns.cast(), name, content).cast() }
}

#[inline]
pub unsafe fn xmlNewDocText(doc: *const xmlDoc, content: *const xmlChar) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_misc::xmlNewDocText(doc.cast(), content).cast() }
}

#[inline]
pub unsafe fn xmlNewDocTextLen(doc: *mut xmlDoc, content: *const xmlChar, len: c_int) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_misc::xmlNewDocTextLen(doc.cast(), content, len).cast() }
}

#[inline]
pub unsafe fn xmlNewDtd(doc: *mut xmlDoc, name: *const xmlChar, external_id: *const xmlChar, system_id: *const xmlChar,) -> *mut xmlDtd {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewDtd(doc.cast(), name, external_id, system_id).cast() }
}

#[inline]
pub unsafe fn xmlNewIOInputStream(ctxt: *mut xmlParserCtxt, input: *mut xmlParserInputBuffer, enc: c_int,) -> *mut xmlParserInput {
    unsafe { crate::libxml2::abi::exports_parser::xmlNewIOInputStream(ctxt.cast(), input.cast(), enc).cast() }
}

#[inline]
pub unsafe fn xmlNewInputFromFile(ctxt: *mut xmlParserCtxt, filename: *const c_char,) -> *mut xmlParserInput {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewInputFromFile(ctxt.cast(), filename).cast() }
}

#[inline]
pub unsafe fn xmlNewNode(ns: *mut xmlNs, name: *const xmlChar) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewNode(ns.cast(), name).cast() }
}

#[inline]
pub unsafe fn xmlNewNs(node: *mut xmlNode, href: *const xmlChar, prefix: *const xmlChar) -> *mut xmlNs {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewNs(node.cast(), href, prefix).cast() }
}

#[inline]
pub unsafe fn xmlNewNsProp(node: *mut xmlNode, ns: *mut xmlNs, name: *const xmlChar, value: *const xmlChar,) -> *mut xmlAttr {
    unsafe { crate::libxml2::abi::exports_tree::xmlNewNsProp(node.cast(), ns.cast(), name, value).cast() }
}

#[inline]
pub unsafe fn xmlNewPI(name: *const xmlChar, content: *const xmlChar) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewPI(name, content).cast() }
}

#[inline]
pub fn xmlNewParserCtxt() -> *mut xmlParserCtxt {
    unsafe { crate::libxml2::abi::exports_parser::xmlNewParserCtxt().cast() }
}

#[inline]
pub unsafe fn xmlNewProp(node: *mut xmlNode, name: *const xmlChar, value: *const xmlChar,) -> *mut xmlAttr {
    unsafe { crate::libxml2::abi::exports_tree::xmlNewProp(node.cast(), name, value).cast() }
}

#[inline]
pub unsafe fn xmlNewReference(doc: *const xmlDoc, name: *const xmlChar) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlNewReference(doc.cast(), name).cast() }
}

#[inline]
pub unsafe fn xmlNewText(content: *const xmlChar) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewText(content).cast() }
}

#[inline]
pub unsafe fn xmlNewTextChild(parent: *mut xmlNode, ns: *mut xmlNs, name: *const xmlChar, content: *const xmlChar,) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlNewTextChild(parent.cast(), ns.cast(), name, content).cast() }
}

#[inline]
pub unsafe fn xmlNewTextLen(content: *const xmlChar, len: c_int) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlNewTextLen(content, len).cast() }
}

#[inline]
pub fn xmlNewValidCtxt() -> *mut xmlValidCtxt {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNewValidCtxt().cast() }
}

#[inline]
pub unsafe fn xmlNodeAddContent(node: *mut xmlNode, content: *const xmlChar) {
    unsafe { let _ = crate::libxml2::abi::exports_tree::xmlNodeAddContent(node.cast(), content); }
}

#[inline]
pub unsafe fn xmlNodeAddContentLen(node: *mut xmlNode, content: *const xmlChar, len: c_int) {
    unsafe { let _ = crate::libxml2::abi::exports_tree::xmlNodeAddContentLen(node.cast(), content, len); }
}

#[inline]
pub unsafe fn xmlNodeDump(buf: *mut xmlBuffer, doc: *mut xmlDoc, cur: *mut xmlNode, level: c_int, format: c_int,) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNodeDump(buf.cast(), doc.cast(), cur.cast(), level, format) }
}

#[inline]
pub unsafe fn xmlNodeDumpOutput(buf: *mut xmlOutputBuffer, doc: *mut xmlDoc, cur: *mut xmlNode, level: c_int, format: c_int, encoding: *const c_char,) {
    unsafe { crate::libxml2::abi::exports_treedump::xmlNodeDumpOutput(buf.cast(), doc.cast(), cur.cast(), level, format, encoding) }
}

#[inline]
pub unsafe fn xmlNodeGetBase(doc: *const xmlDoc, node: *const xmlNode) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_tree::xmlNodeGetBase(doc.cast(), node.cast()) }
}

#[inline]
pub unsafe fn xmlNodeGetContent(node: *const xmlNode) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_tree::xmlNodeGetContent(node.cast()) }
}

#[inline]
pub unsafe fn xmlNodeListGetString(doc: *mut xmlDoc, list: *const xmlNode, in_line: c_int,) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_treedump::xmlNodeListGetString(doc.cast(), list.cast(), in_line) }
}

#[inline]
pub unsafe fn xmlNodeSetContent(node: *mut xmlNode, content: *const xmlChar) {
    unsafe { let _ = crate::libxml2::abi::exports_tree::xmlNodeSetContent(node.cast(), content); }
}

#[inline]
pub unsafe fn xmlNodeSetContentLen(node: *mut xmlNode, content: *const xmlChar, len: c_int) {
    unsafe { let _ = crate::libxml2::abi::exports_tree::xmlNodeSetContentLen(node.cast(), content, len); }
}

#[inline]
pub unsafe fn xmlNodeSetName(node: *mut xmlNode, name: *const xmlChar) {
    unsafe { crate::libxml2::abi::exports_tree::xmlNodeSetName(node.cast(), name) }
}

#[inline]
pub unsafe fn xmlNormalizeURIPath(path: *mut c_char) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlNormalizeURIPath(path) }
}

#[inline]
pub unsafe fn xmlOutputBufferClose(out: *mut xmlOutputBuffer) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlOutputBufferClose(out.cast()) }
}

#[inline]
pub unsafe fn xmlOutputBufferCreateFilename(uri: *const c_char, encoder: *mut xmlCharEncodingHandler, compression: c_int,) -> *mut xmlOutputBuffer {
    unsafe { crate::libxml2::abi::exports_xml2::xmlOutputBufferCreateFilename(uri, encoder.cast(), compression).cast() }
}

#[inline]
pub unsafe fn xmlOutputBufferCreateFilenameDefault(f: xmlOutputBufferCreateFilenameFunc,) -> xmlOutputBufferCreateFilenameFunc {
    unsafe { core::mem::transmute(crate::libxml2::abi::exports_xml2::xmlOutputBufferCreateFilenameDefault(core::mem::transmute(f))) }
}

#[inline]
pub unsafe fn xmlOutputBufferCreateIO(iowrite: xmlOutputWriteCallback, ioclose: xmlOutputCloseCallback, ioctx: *mut c_void, encoder: *mut xmlCharEncodingHandler,) -> *mut xmlOutputBuffer {
    unsafe { crate::libxml2::abi::exports_xml2::xmlOutputBufferCreateIO(core::mem::transmute(iowrite), core::mem::transmute(ioclose), ioctx, encoder.cast()).cast() }
}

#[inline]
pub unsafe fn xmlOutputBufferFlush(out: *mut xmlOutputBuffer) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlOutputBufferFlush(out.cast()) }
}

#[inline]
pub unsafe fn xmlOutputBufferGetContent(out: *mut xmlOutputBuffer) -> *const xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlOutputBufferGetContent(out.cast()).cast() }
}

#[inline]
pub unsafe fn xmlOutputBufferGetSize(out: *mut xmlOutputBuffer) -> usize {
    unsafe { crate::libxml2::abi::exports_xml2::xmlOutputBufferGetSize(out.cast()) }
}

#[inline]
pub unsafe fn xmlOutputBufferWrite(out: *mut xmlOutputBuffer, len: c_int, buf: *const c_char) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlOutputBufferWrite(out.cast(), len, buf) }
}

#[inline]
pub unsafe fn xmlParseBalancedChunkMemory(doc: *mut xmlDoc, sax: *mut xmlSAXHandler, user_data: *mut c_void, depth: c_int, string: *const xmlChar, lst: *mut *mut xmlNode,) -> c_int {
    unsafe { crate::libxml2::abi::exports_parserint::xmlParseBalancedChunkMemory(doc.cast(), sax.cast(), user_data, depth, string, lst.cast()) }
}

#[inline]
pub unsafe fn xmlParseCharEncoding(name: *const c_char) -> c_int {
    crate::libxml2::abi::exports_xml2::xmlParseCharEncoding(name)
}

#[inline]
pub unsafe fn xmlParseChunk(ctxt: *mut xmlParserCtxt, chunk: *const c_char, size: c_int, terminate: c_int,) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlParseChunk(ctxt.cast(), chunk, size, terminate) }
}

#[inline]
pub unsafe fn xmlParseDocument(ctxt: *mut xmlParserCtxt) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlParseDocument(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlParseInNodeContext(node: *mut xmlNode, data: *const c_char, datalen: c_int, options: c_int, lst: *mut *mut xmlNode,) -> c_int {
    unsafe { crate::libxml2::abi::exports_parserint::xmlParseInNodeContext(node.cast(), data, datalen, options, lst.cast()) }
}

#[inline]
pub unsafe fn xmlParseURI(s: *const c_char) -> *mut xmlURI {
    unsafe { crate::libxml2::abi::exports_xml2::xmlParseURI(s).cast() }
}

#[inline]
pub unsafe fn xmlParseURIRaw(s: *const c_char, raw: c_int) -> *mut xmlURI {
    unsafe { crate::libxml2::abi::exports_xml2::xmlParseURIRaw(s, raw).cast() }
}

#[inline]
pub unsafe fn xmlParseURIReference(uri: *mut xmlURI, s: *const c_char) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlParseURIReference(uri.cast(), s) }
}

#[inline]
pub unsafe fn xmlParserInputBufferCreateFilenameDefault(f: xmlParserInputBufferCreateFilenameFunc,) -> xmlParserInputBufferCreateFilenameFunc {
    unsafe { core::mem::transmute(crate::libxml2::abi::exports_parserint::xmlParserInputBufferCreateFilenameDefault(core::mem::transmute(f))) }
}

#[inline]
pub unsafe fn xmlParserInputBufferCreateIO(ioread: xmlInputReadCallback, ioclose: xmlInputCloseCallback, ioctx: *mut c_void, enc: c_int,) -> *mut xmlParserInputBuffer {
    unsafe { crate::libxml2::abi::exports_xml2::xmlParserInputBufferCreateIO(core::mem::transmute(ioread), core::mem::transmute(ioclose), ioctx, enc).cast() }
}

#[inline]
pub unsafe fn xmlParserInputBufferCreateMem(mem: *const c_char, size: c_int, enc: c_int,) -> *mut xmlParserInputBuffer {
    unsafe { crate::libxml2::abi::exports_xml2::xmlParserInputBufferCreateMem(mem, size, enc).cast() }
}

#[inline]
pub unsafe fn xmlPathToURI(path: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_uri::xmlPathToURI(path.cast()) }
}

#[inline]
pub unsafe fn xmlReadFile(filename: *const c_char, encoding: *const c_char, options: c_int,) -> *mut xmlDoc {
    unsafe { crate::libxml2::abi::exports_xml2::xmlReadFile(filename, encoding, options).cast() }
}

#[inline]
pub unsafe fn xmlReadMemory(buffer: *const c_char, size: c_int, url: *const c_char, encoding: *const c_char, options: c_int,) -> *mut xmlDoc {
    unsafe { crate::libxml2::abi::exports_xml2::xmlReadMemory(buffer, size, url, encoding, options).cast() }
}

#[inline]
pub unsafe fn xmlReconciliateNs(doc: *mut xmlDoc, tree: *mut xmlNode) -> c_int {
    unsafe { crate::libxml2::abi::exports_tree::xmlReconciliateNs(doc.cast(), tree.cast()) }
}

#[inline]
pub unsafe fn xmlRelaxNGFree(schema: *mut xmlRelaxNG) {
    unsafe { crate::libxml2::xml::relaxng::xmlRelaxNGFree(schema.cast()) }
}

#[inline]
pub unsafe fn xmlRelaxNGFreeParserCtxt(ctxt: *mut xmlRelaxNGParserCtxt) {
    unsafe { crate::libxml2::xml::relaxng::xmlRelaxNGFreeParserCtxt(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlRelaxNGFreeValidCtxt(ctxt: *mut xmlRelaxNGValidCtxt) {
    unsafe { crate::libxml2::xml::relaxng::xmlRelaxNGFreeValidCtxt(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlRelaxNGNewMemParserCtxt(buffer: *const c_char, size: c_int,) -> *mut xmlRelaxNGParserCtxt {
    unsafe { crate::libxml2::xml::relaxng::xmlRelaxNGNewMemParserCtxt(buffer, size).cast() }
}

#[inline]
pub unsafe fn xmlRelaxNGNewParserCtxt(url: *const c_char) -> *mut xmlRelaxNGParserCtxt {
    unsafe { crate::libxml2::xml::relaxng::xmlRelaxNGNewParserCtxt(url).cast() }
}

#[inline]
pub unsafe fn xmlRelaxNGNewValidCtxt(schema: *mut xmlRelaxNG) -> *mut xmlRelaxNGValidCtxt {
    unsafe { crate::libxml2::xml::relaxng::xmlRelaxNGNewValidCtxt(schema.cast()).cast() }
}

#[inline]
pub unsafe fn xmlRelaxNGParse(ctxt: *mut xmlRelaxNGParserCtxt) -> *mut xmlRelaxNG {
    unsafe { crate::libxml2::xml::relaxng::xmlRelaxNGParse(ctxt.cast()).cast() }
}

#[inline]
pub unsafe fn xmlRelaxNGValidateDoc(ctxt: *mut xmlRelaxNGValidCtxt, doc: *mut xmlDoc) -> c_int {
    unsafe { crate::libxml2::xml::relaxng::xmlRelaxNGValidateDoc(ctxt.cast(), doc.cast()) }
}

#[inline]
pub unsafe fn xmlRemoveID(doc: *mut xmlDoc, attr: *mut xmlAttr) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlRemoveID(doc.cast(), attr.cast()) }
}

#[inline]
pub unsafe fn xmlRemoveProp(attr: *mut xmlAttr) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlRemoveProp(attr.cast()) }
}

#[inline]
pub unsafe fn xmlReplaceNode(old: *mut xmlNode, cur: *mut xmlNode) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_tree::xmlReplaceNode(old.cast(), cur.cast()).cast() }
}

#[inline]
pub unsafe fn xmlResetLastError() {
    crate::libxml2::abi::exports_xml2::xmlResetLastError()
}

#[inline]
pub unsafe fn xmlSaveClose(ctxt: *mut xmlSaveCtxt) -> c_int {
    unsafe { crate::libxml2::xml::save::xmlSaveClose(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlSaveDoc(ctxt: *mut xmlSaveCtxt, doc: *mut xmlDoc) -> c_long {
    unsafe { crate::libxml2::xml::save::xmlSaveDoc(ctxt.cast(), doc.cast()) }
}

#[inline]
pub unsafe fn xmlSaveFlush(ctxt: *mut xmlSaveCtxt) -> c_int {
    unsafe { crate::libxml2::xml::save::xmlSaveFlush(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlSaveFormatFileEnc(filename: *const c_char, cur: *mut xmlDoc, encoding: *const c_char, format: c_int,) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSaveFormatFileEnc(filename, cur.cast(), encoding, format) }
}

#[inline]
pub unsafe fn xmlSaveFormatFileTo(buf: *mut xmlOutputBuffer, cur: *mut xmlDoc, encoding: *const c_char, format: c_int,) -> c_int {
    unsafe { crate::libxml2::xml::save::xmlSaveFormatFileTo(buf.cast(), cur.cast(), encoding, format) }
}

#[inline]
pub unsafe fn xmlSaveToIO(iowrite: xmlOutputWriteCallback, ioclose: xmlOutputCloseCallback, ioctx: *mut c_void, encoding: *const c_char, options: c_int,) -> *mut xmlSaveCtxt {
    unsafe { crate::libxml2::xml::save::xmlSaveToIO(core::mem::transmute(iowrite), core::mem::transmute(ioclose), ioctx, encoding, options).cast() }
}

#[inline]
pub unsafe fn xmlSaveTree(ctxt: *mut xmlSaveCtxt, node: *mut xmlNode) -> c_long {
    unsafe { crate::libxml2::xml::save::xmlSaveTree(ctxt.cast(), node.cast()) }
}

#[inline]
pub unsafe fn xmlSaveUri(uri: *mut xmlURI) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSaveUri(uri.cast()) }
}

#[inline]
pub unsafe fn xmlSchemaFree(schema: *mut xmlSchema) {
    unsafe { crate::libxml2::xml::schemas::xmlSchemaFree(schema.cast()) }
}

#[inline]
pub unsafe fn xmlSchemaFreeParserCtxt(ctxt: *mut xmlSchemaParserCtxt) {
    unsafe { crate::libxml2::xml::schemas::xmlSchemaFreeParserCtxt(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlSchemaFreeValidCtxt(ctxt: *mut xmlSchemaValidCtxt) {
    unsafe { crate::libxml2::xml::schemas::xmlSchemaFreeValidCtxt(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlSchemaNewMemParserCtxt(buffer: *const c_char, size: c_int,) -> *mut xmlSchemaParserCtxt {
    unsafe { crate::libxml2::xml::schemas::xmlSchemaNewMemParserCtxt(buffer, size).cast() }
}

#[inline]
pub unsafe fn xmlSchemaNewParserCtxt(url: *const c_char) -> *mut xmlSchemaParserCtxt {
    unsafe { crate::libxml2::xml::schemas::xmlSchemaNewParserCtxt(url).cast() }
}

#[inline]
pub unsafe fn xmlSchemaNewValidCtxt(schema: *mut xmlSchema) -> *mut xmlSchemaValidCtxt {
    unsafe { crate::libxml2::xml::schemas::xmlSchemaNewValidCtxt(schema.cast()).cast() }
}

#[inline]
pub unsafe fn xmlSchemaParse(ctxt: *mut xmlSchemaParserCtxt) -> *mut xmlSchema {
    unsafe { crate::libxml2::xml::schemas::xmlSchemaParse(ctxt.cast()).cast() }
}

#[inline]
pub unsafe fn xmlSchemaSetValidOptions(ctxt: *mut xmlSchemaValidCtxt, options: c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_schema::xmlSchemaSetValidOptions(ctxt.cast(), options) }
}

#[inline]
pub unsafe fn xmlSchemaValidateDoc(ctxt: *mut xmlSchemaValidCtxt, doc: *mut xmlDoc) -> c_int {
    unsafe { crate::libxml2::xml::schemas::xmlSchemaValidateDoc(ctxt.cast(), doc.cast()) }
}

#[inline]
pub unsafe fn xmlSearchNs(doc: *mut xmlDoc, node: *mut xmlNode, prefix: *const xmlChar) -> *mut xmlNs {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSearchNs(doc.cast(), node.cast(), prefix).cast() }
}

#[inline]
pub unsafe fn xmlSearchNsByHref(doc: *mut xmlDoc, node: *mut xmlNode, href: *const xmlChar,) -> *mut xmlNs {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSearchNsByHref(doc.cast(), node.cast(), href).cast() }
}

#[inline]
pub unsafe fn xmlSetExternalEntityLoader(f: xmlExternalEntityLoader) {
    unsafe { crate::libxml2::abi::exports_parser::xmlSetExternalEntityLoader(core::mem::transmute(f)) }
}

#[inline]
pub unsafe fn xmlSetGenericErrorFunc(ctx: *mut c_void, handler: xmlGenericErrorFunc) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSetGenericErrorFunc(ctx, core::mem::transmute(handler)) }
}

#[inline]
pub unsafe fn xmlSetListDoc(list: *mut xmlNode, doc: *mut xmlDoc) {
    unsafe { let _ = crate::libxml2::abi::exports_misc::xmlSetListDoc(list.cast(), doc.cast()); }
}

#[inline]
pub unsafe fn xmlSetNs(node: *mut xmlNode, ns: *mut xmlNs) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSetNs(node.cast(), ns.cast()) }
}

#[inline]
pub unsafe fn xmlSetNsProp(node: *mut xmlNode, ns: *mut xmlNs, name: *const xmlChar, value: *const xmlChar,) -> *mut xmlAttr {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSetNsProp(node.cast(), ns.cast(), name, value).cast() }
}

#[inline]
pub unsafe fn xmlSetProp(node: *mut xmlNode, name: *const xmlChar, value: *const xmlChar,) -> *mut xmlAttr {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSetProp(node.cast(), name, value).cast() }
}

#[inline]
pub unsafe fn xmlSetStructuredErrorFunc(ctx: *mut c_void, handler: xmlStructuredErrorFunc) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc(ctx, core::mem::transmute(handler)) }
}

#[inline]
pub unsafe fn xmlSetTreeDoc(tree: *mut xmlNode, doc: *mut xmlDoc) {
    unsafe { let _ = crate::libxml2::abi::exports_tree::xmlSetTreeDoc(tree.cast(), doc.cast()); }
}

#[inline]
pub unsafe fn xmlSplitQName2(name: *const xmlChar, prefix: *mut *mut xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSplitQName2(name, prefix) }
}

#[inline]
pub unsafe fn xmlSplitQName3(name: *const xmlChar, len: *mut c_int) -> *const xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlSplitQName3(name, len).cast_const().cast() }
}

#[inline]
pub unsafe fn xmlStopParser(ctxt: *mut xmlParserCtxt) {
    unsafe { crate::libxml2::abi::exports_parser::xmlStopParser(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlStrEqual(a: *const xmlChar, b: *const xmlChar) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlStrEqual(a, b) }
}

#[inline]
pub unsafe fn xmlStrcat(a: *mut xmlChar, b: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlStrcat(a, b) }
}

#[inline]
pub unsafe fn xmlStrdup(cur: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlStrdup(cur) }
}

#[inline]
pub unsafe fn xmlStringGetNodeList(doc: *const xmlDoc, value: *const xmlChar) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_treedump::xmlStringGetNodeList(doc.cast(), value).cast() }
}

#[inline]
pub unsafe fn xmlStrlen(s: *const xmlChar) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlStrlen(s) }
}

#[inline]
pub unsafe fn xmlStrndup(s: *const xmlChar, len: c_int) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlStrndup(s, len) }
}

#[inline]
pub unsafe fn xmlSwitchToEncoding(ctxt: *mut xmlParserCtxt, handler: *mut xmlCharEncodingHandler,) -> c_int {
    unsafe { crate::libxml2::abi::exports_parser::xmlSwitchToEncoding(ctxt.cast(), handler.cast()) }
}

#[inline]
pub unsafe fn xmlTextConcat(node: *mut xmlNode, content: *const xmlChar, len: c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlTextConcat(node.cast(), content, len) }
}

#[inline]
pub unsafe fn xmlTextMerge(first: *mut xmlNode, second: *mut xmlNode) -> *mut xmlNode {
    unsafe { crate::libxml2::abi::exports_xml2::xmlTextMerge(first.cast(), second.cast()).cast() }
}

#[inline]
pub unsafe fn xmlURIEscapeStr(s: *const xmlChar, list: *const xmlChar) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlURIEscapeStr(s, list) }
}

#[inline]
pub unsafe fn xmlURIUnescapeString(s: *const c_char, len: c_int, target: *mut c_char) -> *mut c_char {
    unsafe { crate::libxml2::abi::exports_xml2::xmlURIUnescapeString(s, len, target) }
}

#[inline]
pub unsafe fn xmlUTF8Strlen(utf: *const xmlChar) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlUTF8Strlen(utf) }
}

#[inline]
pub unsafe fn xmlUTF8Strndup(utf: *const xmlChar, len: c_int) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_string::xmlUTF8Strndup(utf, len) }
}

#[inline]
pub unsafe fn xmlUTF8Strpos(utf: *const xmlChar, pos: c_int) -> *const xmlChar {
    unsafe { crate::libxml2::abi::exports_string::xmlUTF8Strpos(utf, pos) }
}

#[inline]
pub unsafe fn xmlUTF8Strsize(utf: *const xmlChar, len: c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_string::xmlUTF8Strsize(utf, len) }
}

#[inline]
pub unsafe fn xmlUTF8Strsub(utf: *const xmlChar, start: c_int, len: c_int) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_string::xmlUTF8Strsub(utf, start, len) }
}

#[inline]
pub unsafe fn xmlUnlinkNode(node: *mut xmlNode) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlUnlinkNode(node.cast()) }
}

#[inline]
pub unsafe fn xmlUnsetNsProp(node: *mut xmlNode, ns: *mut xmlNs, name: *const xmlChar) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlUnsetNsProp(node.cast(), ns.cast_const().cast(), name) }
}

#[inline]
pub unsafe fn xmlValidateDocument(ctxt: *mut xmlValidCtxt, doc: *mut xmlDoc) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlValidateDocument(ctxt.cast(), doc.cast()) }
}

#[inline]
pub unsafe fn xmlValidateNCName(value: *const xmlChar, space: c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlValidateNCName(value, space) }
}

#[inline]
pub unsafe fn xmlValidateName(value: *const xmlChar, space: c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlValidateName(value, space) }
}

#[inline]
pub unsafe fn xmlValidateQName(value: *const xmlChar, space: c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlValidateQName(value, space) }
}

#[inline]
pub unsafe fn xmlXIncludeProcessFlags(doc: *mut xmlDoc, flags: c_int) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXIncludeProcessFlags(doc.cast(), flags) }
}

#[inline]
pub unsafe fn xmlXPathCastNodeToString(node: *mut xmlNode) -> *mut xmlChar {
    unsafe { crate::libxml2::xml::xpath::exports::xmlXPathCastNodeToString(node.cast()) }
}

#[inline]
pub unsafe fn xmlXPathCastToString(val: *mut xmlXPathObject) -> *mut xmlChar {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathCastToString(val.cast()) }
}

#[inline]
pub unsafe fn xmlXPathErr(ctxt: *mut xmlXPathParserContext, error: c_int) {
    unsafe { crate::libxml2::xml::xpath::exports::xmlXPathErr(ctxt.cast(), error) }
}

#[inline]
pub unsafe fn xmlXPathEval(expr: *const xmlChar, ctxt: *mut xmlXPathContext) -> *mut xmlXPathObject {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathEval(expr, ctxt.cast()).cast() }
}

#[inline]
pub unsafe fn xmlXPathEvalExpression(expr: *const xmlChar, ctxt: *mut xmlXPathContext,) -> *mut xmlXPathObject {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathEvalExpression(expr, ctxt.cast()).cast() }
}

#[inline]
pub unsafe fn xmlXPathFreeContext(ctxt: *mut xmlXPathContext) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathFreeContext(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlXPathFreeNodeSet(obj: *mut xmlNodeSet) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathFreeNodeSet(obj.cast()) }
}

#[inline]
pub unsafe fn xmlXPathFreeObject(obj: *mut xmlXPathObject) {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(obj.cast()) }
}

#[inline]
pub fn xmlXPathNewBoolean(val: c_int) -> *mut xmlXPathObject {
    crate::libxml2::abi::exports_xml2::xmlXPathNewBoolean(val).cast()
}

#[inline]
pub unsafe fn xmlXPathNewContext(doc: *mut xmlDoc) -> *mut xmlXPathContext {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathNewContext(doc.cast()).cast() }
}

#[inline]
pub fn xmlXPathNewFloat(val: f64) -> *mut xmlXPathObject {
    crate::libxml2::abi::exports_xml2::xmlXPathNewFloat(val).cast()
}

#[inline]
pub unsafe fn xmlXPathNewNodeSet(val: *mut xmlNode) -> *mut xmlXPathObject {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathNewNodeSet(val.cast()).cast() }
}

#[inline]
pub unsafe fn xmlXPathNewString(val: *const xmlChar) -> *mut xmlXPathObject {
    unsafe { crate::libxml2::xml::xpath::exports::xmlXPathNewString(val).cast() }
}

#[inline]
pub unsafe fn xmlXPathNodeSetAdd(cur: *mut xmlNodeSet, val: *mut xmlNode) -> c_int {
    unsafe { crate::libxml2::xml::xpath::exports::xmlXPathNodeSetAdd(cur.cast(), val.cast()) }
}

#[inline]
pub unsafe fn xmlXPathNodeSetAddUnique(cur: *mut xmlNodeSet, val: *mut xmlNode) -> c_int {
    unsafe { crate::libxml2::xml::xpath::exports::xmlXPathNodeSetAddUnique(cur.cast(), val.cast()) }
}

#[inline]
pub unsafe fn xmlXPathNodeSetCreate(val: *mut xmlNode) -> *mut xmlNodeSet {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathNodeSetCreate(val.cast()).cast() }
}

#[inline]
pub unsafe fn xmlXPathRegisterFuncLookup(ctxt: *mut xmlXPathContext, f: xmlXPathFuncLookupFunc, data: *mut c_void,) {
    unsafe { crate::libxml2::xml::xpath::exports::xmlXPathRegisterFuncLookup(ctxt.cast(), core::mem::transmute(f), data) }
}

#[inline]
pub unsafe fn xmlXPathRegisterFuncNS(ctxt: *mut xmlXPathContext, name: *const xmlChar, uri: *const xmlChar, f: xmlXPathFunction,) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathRegisterFuncNS(ctxt.cast(), name, uri, core::mem::transmute(f)) }
}

#[inline]
pub unsafe fn xmlXPathRegisterNs(ctxt: *mut xmlXPathContext, prefix: *const xmlChar, uri: *const xmlChar,) -> c_int {
    unsafe { crate::libxml2::abi::exports_xml2::xmlXPathRegisterNs(ctxt.cast(), prefix, uri) }
}

#[inline]
pub unsafe fn xmlXPathRegisteredNsCleanup(ctxt: *mut xmlXPathContext) {
    unsafe { crate::libxml2::xml::xpath::exports::xmlXPathRegisteredNsCleanup(ctxt.cast()) }
}

#[inline]
pub unsafe fn xmlXPathWrapNodeSet(val: *mut xmlNodeSet) -> *mut xmlXPathObject {
    unsafe { crate::libxml2::xml::xpath::exports::xmlXPathWrapNodeSet(val.cast()).cast() }
}
