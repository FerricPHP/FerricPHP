// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! libxml2 declarations used by `php-xmlreader`. All `xmlTextReader*` and
//! supporting libxml2 APIs go directly through `php_libxml` in Rust (zero
//! `extern "C"` linker shims).

#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::c_int;

pub use php_libxml::ffi::{
    xmlAddChild, xmlParserInputBufferCreateMem, xmlRelaxNG, xmlRelaxNGFree,
    xmlRelaxNGFreeParserCtxt, xmlRelaxNGNewMemParserCtxt, xmlRelaxNGNewParserCtxt, xmlRelaxNGParse,
};
pub use php_libxml::reader::{
    expand_copy, lookup, markup, move_to, only_moves, text, xmlFreeTextReader, xmlNewTextReader,
    xmlReaderForFile, xmlReaderForIO, xmlTextReader, xmlTextReaderAttributeCount,
    xmlTextReaderDepth, xmlTextReaderGetParserProp, xmlTextReaderHasAttributes,
    xmlTextReaderHasValue, xmlTextReaderIsEmptyElement, xmlTextReaderIsValid, xmlTextReaderNext,
    xmlTextReaderNodeType, xmlTextReaderRead, xmlTextReaderSchemaValidate,
    xmlTextReaderSetParserProp, xmlTextReaderSetup, Lookup, Markup, Target, Text,
};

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
