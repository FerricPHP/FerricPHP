// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Raw types and minimal declarations for `php-xsl`: all libxml2 and
//! libxslt/libexslt operations go directly through `php_libxml` in Rust
//! (zero C glue and zero libxml2/libxslt `extern "C"` declarations).

#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    dead_code
)]

use std::ffi::{c_char, c_int};

pub use php_libxml::ffi::{
    xmlChar, xmlCopyDoc, xmlDoc, xmlDocCopyNode, xmlFree, xmlFreeDoc, xmlFreeNode, xmlFreeProp,
    xmlGetNodePath, xmlNode, xmlNodeGetContent, xmlNs, xmlXPathCastToString, xmlXPathFreeObject,
    xmlXPathNewBoolean, xmlXPathNewNodeSet, xmlXPathNewString, xmlXPathObject,
    xmlXPathParserContext,
};

/// Opaque `xsltStylesheet`.
#[repr(C)]
#[derive(Debug)]
pub struct xsltStylesheet {
    _opaque: [u8; 0],
}

/// Opaque `xsltTransformContext`.
#[repr(C)]
#[derive(Debug)]
pub struct xsltTransformContext {
    _opaque: [u8; 0],
}

/// Opaque `xsltSecurityPrefs`.
#[repr(C)]
#[derive(Debug)]
pub struct xsltSecurityPrefs {
    _opaque: [u8; 0],
}

/// Opaque C `FILE`.
#[repr(C)]
#[derive(Debug)]
pub struct FILE {
    _opaque: [u8; 0],
}

// xmlXPathObjectType
pub const XPATH_UNDEFINED: c_int = 0;
pub const XPATH_NODESET: c_int = 1;
pub const XPATH_BOOLEAN: c_int = 2;
pub const XPATH_NUMBER: c_int = 3;
pub const XPATH_STRING: c_int = 4;

// xsltSecurityOption
pub const XSLT_SECPREF_READ_FILE: c_int = 1;
pub const XSLT_SECPREF_WRITE_FILE: c_int = 2;
pub const XSLT_SECPREF_CREATE_DIRECTORY: c_int = 3;
pub const XSLT_SECPREF_READ_NETWORK: c_int = 4;
pub const XSLT_SECPREF_WRITE_NETWORK: c_int = 5;

extern "C" {
    pub fn fopen(path: *const c_char, mode: *const c_char) -> *mut FILE;
    pub fn fclose(file: *mut FILE) -> c_int;
}
