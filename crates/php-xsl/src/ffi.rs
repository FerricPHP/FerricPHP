// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Raw declarations for the in-tree libxslt / libexslt and libxml2 XPath
//! functions the crate calls, plus libc `fopen`/`fclose` for profiling.
//!
//! All struct field access, error handlers, parser-global guards, and XPath
//! value-stack operations go directly through [`php_libxml::xslt`] in pure Rust
//! (zero C glue).
//!
//! Everything in here is a raw declaration; the safe surface is built in
//! the private `raw` module.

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

/// Opaque `xmlNodeSet`.
#[repr(C)]
#[derive(Debug)]
pub struct xmlNodeSet {
    _opaque: [u8; 0],
}

/// Opaque C `FILE`.
#[repr(C)]
#[derive(Debug)]
pub struct FILE {
    _opaque: [u8; 0],
}

/// `xmlXPathFunction`.
pub type xmlXPathFunction = Option<unsafe extern "C" fn(*mut xmlXPathParserContext, c_int)>;

/// `xsltSecurityCheck`.
pub type xsltSecurityCheck = Option<
    unsafe extern "C" fn(*mut xsltSecurityPrefs, *mut xsltTransformContext, *const c_char) -> c_int,
>;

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
    pub fn xsltParseStylesheetDoc(doc: *mut xmlDoc) -> *mut xsltStylesheet;
    pub fn xsltFreeStylesheet(style: *mut xsltStylesheet);
    pub fn xsltNewTransformContext(
        style: *mut xsltStylesheet,
        doc: *mut xmlDoc,
    ) -> *mut xsltTransformContext;
    pub fn xsltFreeTransformContext(ctxt: *mut xsltTransformContext);
    pub fn xsltApplyStylesheetUser(
        style: *mut xsltStylesheet,
        doc: *mut xmlDoc,
        params: *mut *const c_char,
        output: *const c_char,
        profile: *mut FILE,
        userCtxt: *mut xsltTransformContext,
    ) -> *mut xmlDoc;
    pub fn xsltQuoteOneUserParam(
        ctxt: *mut xsltTransformContext,
        name: *const xmlChar,
        value: *const xmlChar,
    ) -> c_int;

    pub safe fn xsltNewSecurityPrefs() -> *mut xsltSecurityPrefs;
    pub fn xsltFreeSecurityPrefs(sec: *mut xsltSecurityPrefs);
    pub fn xsltSetSecurityPrefs(
        sec: *mut xsltSecurityPrefs,
        option: c_int,
        func: xsltSecurityCheck,
    ) -> c_int;
    pub fn xsltSetCtxtSecurityPrefs(
        sec: *mut xsltSecurityPrefs,
        ctxt: *mut xsltTransformContext,
    ) -> c_int;
    pub fn xsltSecurityForbid(
        sec: *mut xsltSecurityPrefs,
        ctxt: *mut xsltTransformContext,
        value: *const c_char,
    ) -> c_int;

    pub fn xsltSaveResultToString(
        doc_txt_ptr: *mut *mut xmlChar,
        doc_txt_len: *mut c_int,
        result: *mut xmlDoc,
        style: *mut xsltStylesheet,
    ) -> c_int;
    pub fn xsltSaveResultToFilename(
        uri: *const c_char,
        result: *mut xmlDoc,
        style: *mut xsltStylesheet,
        compression: c_int,
    ) -> c_int;

    pub fn xsltRegisterExtModuleFunction(
        name: *const xmlChar,
        uri: *const xmlChar,
        function: xmlXPathFunction,
    ) -> c_int;
    pub fn xsltRegisterExtFunction(
        ctxt: *mut xsltTransformContext,
        name: *const xmlChar,
        uri: *const xmlChar,
        function: xmlXPathFunction,
    ) -> c_int;
    pub fn xsltXPathGetTransformContext(
        ctxt: *mut xmlXPathParserContext,
    ) -> *mut xsltTransformContext;
}

extern "C" {
    pub fn exsltRegisterAll();
}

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
