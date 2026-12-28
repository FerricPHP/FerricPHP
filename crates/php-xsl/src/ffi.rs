// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Raw types and minimal declarations for `php-xsl`: all libxslt/libexslt
//! operations go directly through [`php_libxml::xslt`] in Rust (zero C glue
//! and zero XSLT `extern "C"` declarations).

#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    dead_code
)]

use std::ffi::{c_char, c_int};

pub use php_libxml::ffi::{
    xmlChar, xmlDoc, xmlDocCopyNode, xmlFree, xmlFreeDoc, xmlFreeNode, xmlFreeProp, xmlGetNodePath,
    xmlNode, xmlNodeGetContent, xmlNs,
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

/// Opaque `xmlXPathParserContext`.
#[repr(C)]
#[derive(Debug)]
pub struct xmlXPathParserContext {
    _opaque: [u8; 0],
}

/// Opaque `xmlXPathObject`.
#[repr(C)]
#[derive(Debug)]
pub struct xmlXPathObject {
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

unsafe extern "C" {
    pub fn xmlXPathFreeObject(obj: *mut xmlXPathObject);
    pub fn xmlXPathNewNodeSet(val: *mut xmlNode) -> *mut xmlXPathObject;
    pub fn xmlXPathNewString(val: *const xmlChar) -> *mut xmlXPathObject;
    pub safe fn xmlXPathNewBoolean(val: c_int) -> *mut xmlXPathObject;
    pub fn xmlXPathCastToString(val: *mut xmlXPathObject) -> *mut xmlChar;
    pub fn xmlCopyDoc(doc: *mut xmlDoc, recursive: c_int) -> *mut xmlDoc;
}

extern "C" {
    pub fn fopen(path: *const c_char, mode: *const c_char) -> *mut FILE;
    pub fn fclose(file: *mut FILE) -> c_int;
}
