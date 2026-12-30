// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct Rust bridge between `php-xmlreader` and the in-tree `XmlTextReader`
//! implementation (zero `#[no_mangle]` / `extern "C"` reader symbols).

#![allow(non_camel_case_types, non_snake_case, missing_docs)]

use std::ffi::{c_char, c_int, c_void};

use crate::ffi::{
    xmlDoc, xmlInputCloseCallback, xmlInputReadCallback, xmlNode, xmlParserInputBuffer,
};
use crate::libxml2::c_heap;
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

/// The reader behind the handle.
///
/// # Safety
///
/// `reader` must be a live reader nothing else refers to while `'a` lasts.
unsafe fn reader_of<'a>(reader: *mut xmlTextReader) -> &'a mut imp::XmlTextReader {
    // SAFETY: the handle is the address of such a reader (the caller's
    // promise).
    unsafe { &mut *reader.cast::<imp::XmlTextReader>() }
}

/// Whether [`xmlTextReaderRead`] and [`xmlTextReaderNext`] only move the
/// cursor from now on: the document is parsed and nothing is validated on
/// the way, so neither reads input nor reports anything.
///
/// # Safety
///
/// `reader` must be a live reader.
pub unsafe fn only_moves(reader: *mut xmlTextReader) -> bool {
    // SAFETY: a live reader (the caller's promise).
    unsafe { reader_of(reader) }.only_moves()
}

/// A string the reader gives for the current node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Text {
    BaseUri,
    LocalName,
    Name,
    NamespaceUri,
    Prefix,
    Value,
    XmlLang,
}

/// `take` of the bytes of `what` of the current node, where they stand in
/// the document when they do; of None without any.
///
/// # Safety
///
/// `reader` must be a live reader, which `take` must not touch.
pub unsafe fn text<R>(
    reader: *mut xmlTextReader,
    what: Text,
    take: impl FnOnce(Option<&[u8]>) -> R,
) -> R {
    // SAFETY: a live reader (the caller's promise).
    let r = unsafe { reader_of(reader) };
    let text = c_heap(|| match what {
        Text::BaseUri => r.base_uri(),
        Text::LocalName => r.local_name(),
        Text::Name => r.name(),
        Text::NamespaceUri => r.namespace_uri(),
        Text::Prefix => r.prefix(),
        Text::Value => r.value(),
        Text::XmlLang => r.xml_lang(),
    });
    take(text.as_deref())
}

/// What [`lookup`] looks up; names and URIs hold no NUL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup<'a> {
    /// The value of the attribute with this qualified name.
    Attribute(&'a [u8]),
    /// The value of the attribute at this place.
    AttributeNo(c_int),
    /// The value of the attribute with this local name and namespace.
    AttributeNs(&'a [u8], &'a [u8]),
    /// The namespace bound to this prefix.
    Namespace(&'a [u8]),
}

/// `take` of what `what` finds at the current node; of None if nothing.
///
/// # Safety
///
/// `reader` must be a live reader, which `take` must not touch.
pub unsafe fn lookup<R>(
    reader: *mut xmlTextReader,
    what: Lookup<'_>,
    take: impl FnOnce(Option<&[u8]>) -> R,
) -> R {
    // SAFETY: a live reader (the caller's promise).
    let r = unsafe { reader_of(reader) };
    let found = c_heap(|| match what {
        Lookup::Attribute(name) => r.attribute(name),
        Lookup::AttributeNo(index) => r.attribute_no(index),
        Lookup::AttributeNs(local, uri) => r.attribute_ns(local, uri),
        Lookup::Namespace(prefix) => r.lookup_namespace(prefix),
    });
    take(found.as_deref())
}

/// What [`markup`] makes of the current node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Markup {
    /// `xmlTextReaderReadInnerXml`.
    Inner,
    /// `xmlTextReaderReadOuterXml`.
    Outer,
    /// `xmlTextReaderReadString`.
    String,
}

/// `take` of the markup or text of the current node; of None if there is
/// none to give.
///
/// # Safety
///
/// `reader` must be a live reader, which `take` must not touch.
pub unsafe fn markup<R>(
    reader: *mut xmlTextReader,
    what: Markup,
    take: impl FnOnce(Option<&[u8]>) -> R,
) -> R {
    // SAFETY: a live reader (the caller's promise).
    let r = unsafe { reader_of(reader) };
    let markup = c_heap(|| match what {
        Markup::Inner => r.inner_xml(),
        Markup::Outer => r.outer_xml(),
        Markup::String => r.read_string(),
    });
    take(markup.as_deref())
}

/// Where [`move_to`] moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    /// `xmlTextReaderMoveToElement`.
    Element,
    /// `xmlTextReaderMoveToFirstAttribute`.
    First,
    /// `xmlTextReaderMoveToNextAttribute`.
    Next,
    /// `xmlTextReaderMoveToAttribute`.
    Attribute(&'a [u8]),
    /// `xmlTextReaderMoveToAttributeNo`.
    AttributeNo(c_int),
    /// `xmlTextReaderMoveToAttributeNs`: local name and namespace.
    AttributeNs(&'a [u8], &'a [u8]),
}

/// Moves among the attributes of the current element: 1 if it did, 0 or -1
/// if not.
///
/// # Safety
///
/// `reader` must be a live reader.
pub unsafe fn move_to(reader: *mut xmlTextReader, target: Target<'_>) -> c_int {
    // SAFETY: a live reader (the caller's promise).
    let r = unsafe { reader_of(reader) };
    match target {
        Target::Element => r.MoveToElement(),
        Target::First => r.MoveToFirstAttribute(),
        Target::Next => r.MoveToNextAttribute(),
        Target::Attribute(name) => r.MoveToAttribute(name),
        Target::AttributeNo(index) => r.MoveToAttributeNo(index),
        Target::AttributeNs(local, uri) => r.MoveToAttributeNs(local, uri),
    }
}

/// A copy of the current node in `doc`, NULL if it cannot be copied; None
/// without a node (`xmlTextReaderExpand`, `xmlDocCopyNode`).
///
/// # Safety
///
/// `reader` must be a live reader, `doc` NULL or a live document.
pub unsafe fn expand_copy(reader: *mut xmlTextReader, doc: *mut xmlDoc) -> Option<*mut xmlNode> {
    // SAFETY: the caller's promises.
    let copy = unsafe { reader_of(reader).expand_copy(doc.cast()) };
    copy.map(<*mut _>::cast)
}

/// # Safety
///
/// `reader` must be a live reader.
pub unsafe fn xmlTextReaderAttributeCount(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: a live reader (the caller's promise).
    unsafe { reader_of(reader) }.AttributeCount()
}

/// # Safety
///
/// `reader` must be a live reader.
pub unsafe fn xmlTextReaderDepth(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: a live reader (the caller's promise).
    unsafe { reader_of(reader) }.Depth()
}

/// # Safety
///
/// `reader` must be a live reader.
pub unsafe fn xmlTextReaderHasAttributes(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: a live reader (the caller's promise).
    unsafe { reader_of(reader) }.HasAttributes()
}

/// # Safety
///
/// `reader` must be a live reader.
pub unsafe fn xmlTextReaderHasValue(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: a live reader (the caller's promise).
    unsafe { reader_of(reader) }.HasValue()
}

/// # Safety
///
/// `reader` must be a live reader.
pub unsafe fn xmlTextReaderIsEmptyElement(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: a live reader (the caller's promise).
    unsafe { reader_of(reader) }.IsEmptyElement()
}

/// # Safety
///
/// `reader` must be a live reader.
pub unsafe fn xmlTextReaderNodeType(reader: *mut xmlTextReader) -> c_int {
    // SAFETY: a live reader (the caller's promise).
    unsafe { reader_of(reader) }.NodeType() as c_int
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

pub unsafe fn xmlTextReaderSchemaValidate(reader: *mut xmlTextReader, xsd: *const c_char) -> c_int {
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
