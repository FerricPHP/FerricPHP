// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! libxml2 declarations for `php-dom`, routed directly to `php_libxml::ffi`
//! in Rust (zero cross-crate `extern "C"` linker shims).

#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    dead_code,
    clippy::upper_case_acronyms,
    clippy::pub_underscore_fields
)]

use std::ffi::{c_int, c_uint};

pub use php_libxml::ffi::*;

// xmlXPathObjectType
pub const XPATH_UNDEFINED: c_int = 0;
pub const XPATH_NODESET: c_int = 1;
pub const XPATH_BOOLEAN: c_int = 2;
pub const XPATH_NUMBER: c_int = 3;
pub const XPATH_STRING: c_int = 4;
pub const XPATH_POINT: c_int = 5;
pub const XPATH_RANGE: c_int = 6;
pub const XPATH_LOCATIONSET: c_int = 7;
pub const XPATH_USERS: c_int = 8;
pub const XPATH_XSLT_TREE: c_int = 9;

// xmlXPathError
pub const XPATH_INVALID_TYPE: c_int = 11;
pub const XPATH_UNKNOWN_FUNC_ERROR: c_int = 13;
pub const XPATH_INVALID_ARITY: c_int = 12;

// xmlAttributeType
pub const XML_ATTRIBUTE_CDATA: c_int = 1;
pub const XML_ATTRIBUTE_ID: c_int = 2;
pub const XML_ATTRIBUTE_IDREF: c_int = 3;
pub const XML_ATTRIBUTE_IDREFS: c_int = 4;
pub const XML_ATTRIBUTE_ENTITY: c_int = 5;
pub const XML_ATTRIBUTE_ENTITIES: c_int = 6;
pub const XML_ATTRIBUTE_NMTOKEN: c_int = 7;
pub const XML_ATTRIBUTE_NMTOKENS: c_int = 8;
pub const XML_ATTRIBUTE_ENUMERATION: c_int = 9;
pub const XML_ATTRIBUTE_NOTATION: c_int = 10;

// Extra parser/HTML/save options not defined in php_libxml::ffi
pub const XML_PARSE_OLD10: c_int = 1 << 17;
pub const XML_PARSE_NOBASEFIX: c_int = 1 << 18;

pub const HTML_PARSE_RECOVER: c_int = 1 << 0;
pub const HTML_PARSE_NOERROR: c_int = 1 << 5;
pub const HTML_PARSE_NOWARNING: c_int = 1 << 6;

pub const XML_SAVE_NO_XHTML: c_int = 1 << 3;
pub const XML_SAVE_XHTML: c_int = 1 << 4;
pub const XML_SAVE_AS_HTML: c_int = 1 << 6;

pub const XML_XML_NAMESPACE: &[u8] = b"http://www.w3.org/XML/1998/namespace";

// c14n modes
pub const XML_C14N_1_0: c_int = 0;
pub const XML_C14N_EXCLUSIVE_1_0: c_int = 1;

/// Unused marker to keep `c_uint` imported for future declarations.
pub type Unused = c_uint;
