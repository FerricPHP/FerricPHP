// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! libxml2 declarations used by `SimpleXML`, routed directly through
//! `php_libxml::ffi` in Rust (zero `extern "C"` linker shims).

#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::c_int;

pub use php_libxml::ffi::{
    xmlCopyDoc, xmlNewChild, xmlNewNsProp, xmlNewTextChild, xmlOutputBufferCreateFilename,
    xmlReadFile, xmlReadMemory, xmlSaveFormatFileEnc, xmlXPathContext, xmlXPathEval,
    xmlXPathFreeContext, xmlXPathFreeObject, xmlXPathNewContext, xmlXPathRegisterNs,
};

/// `XPATH_NODESET`.
pub const XPATH_NODESET: c_int = 1;
/// `XPATH_BOOLEAN`.
pub const XPATH_BOOLEAN: c_int = 2;
/// `XPATH_NUMBER`.
pub const XPATH_NUMBER: c_int = 3;
/// `XPATH_STRING`.
pub const XPATH_STRING: c_int = 4;
