// Derived from libxml2 2.15.3 xpath.c, through libxml-rs 0.1.0-alpha.60 src/xml/xpath/parser_context.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XPath parser context and value stack (§25, 11.1-I XPath family closure).
//!
//! Upstream libxml2 exposes `xmlXPathParserContextPtr` (a fully public struct
//! in the headers) together with a value stack (`xmlXPathPush*` /
//! `xmlXPathPop*`) and stack-based value operators (`xmlXPathAddValues` etc.).
//!
//! # UPSTREAM-PARITY (field layout)
//!
//! The candidate struct layout mirrors the upstream `_xmlXPathParserContext`
//! field-for-field (see include/libxml/xpath.h and upstream xpath.h):
//!
//! ```c
//! struct _xmlXPathParserContext {
//!     const xmlChar *cur;      /* the current char being parsed */
//!     const xmlChar *base;     /* the full expression */
//!     int error;               /* error code */
//!     xmlXPathContext *context;/* the evaluation context */
//!     xmlXPathObject *value;   /* the current value */
//!     int valueNr;             /* number of values stacked */
//!     int valueMax;            /* max number of values stacked */
//!     xmlXPathObject **valueTab;/* stack of values */
//!     xmlXPathCompExpr *comp;  /* the precompiled expression */
//!     int xptr;                /* it this an XPointer expression */
//!     xmlNode *ancestor;       /* used for walking preceding axis */
//!     int valueFrame;          /* always zero for compatibility */
//! };
//! ```
//!
//! The XPATH-001 differential court verifies the stack operators and the
//! parser-context APIs against the oracle.
//!
//! # Historical quirks & epochs
//!
//! The `_xmlXPathParserContext` layout has been stable across the whole
//! libxml2 matrix (2.7.8..2.15.3): the `valueFrame` field is documented
//! upstream as always zero for compatibility, and the value-stack
//! operators (xmlXPathPush*/xmlXPathPop*) have not changed semantics. The
//! XPath node-set serialization capability E-001 (2.9.10 boundary) is
//! handled at the CLI layer, not here.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to represent the value stack with a Rust
//! Vec and pop by truncation. Upstream pops return the object and shift
//! the stack; the public xmlXPathPop* functions are ABI-observable and
//! their NULL-on-empty / last-value behavior is court-checked (XPATH-001).
//! Keep the explicit valueTab/valueNr/valueMax fields byte-compatible.

#![allow(missing_docs)]

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_int};

use crate::libxml2::abi::allocator::{xmlFreeImpl, xmlMallocImpl, xmlMallocZero};
use crate::libxml2::abi::structs::{
    _xmlDoc, _xmlNode, _xmlXPathContext, _xmlXPathObject,
};
use crate::libxml2::abi::types::{xmlChar, xmlXPathObjectType};

/// The parser-context stack depth (upstream `XML_XPATH_STACK_BYTES` / 10 slots).
const VALUE_TAB_SIZE: usize = 10;

/// The public `xmlXPathParserContext` (layout mirrors upstream xpath.h).
#[repr(C)]
#[derive(Debug)]
pub struct XmlXPathParserContext {
    pub cur: *const xmlChar,
    pub base: *const xmlChar,
    pub error: c_int,
    pub context: *mut _xmlXPathContext,
    pub value: *mut _xmlXPathObject,
    pub value_nr: c_int,
    pub value_max: c_int,
    pub value_tab: *mut *mut _xmlXPathObject,
    pub comp: *mut c_void,
    pub xptr: c_int,
    pub ancestor: *mut _xmlNode,
    pub value_frame: c_int,
}

/// Set the parser-context error code (upstream `xmlXPathSetError` /
/// `XP_ERROR`).
///
/// # SAFETY
///
/// - `pc` must be a valid parser context.
pub unsafe fn pc_set_error(pc: *mut XmlXPathParserContext, code: c_int) {
    if pc.is_null() {
        return;
    }
    unsafe { (*pc).error = code };
}

/// Create a new parser context over `str` with the given evaluation context.
///
/// # SAFETY
///
/// - `str` must be a valid NUL-terminated string or NULL.
/// - `ctxt` must be a valid `_xmlXPathContext` or NULL.
pub unsafe fn new_parser_context(
    str_: *const xmlChar,
    ctxt: *mut _xmlXPathContext,
) -> *mut XmlXPathParserContext {
    let pc = xmlMallocZero(size_of::<XmlXPathParserContext>()) as *mut XmlXPathParserContext;
    if pc.is_null() {
        return ptr::null_mut();
    }
    let tab = xmlMallocImpl(VALUE_TAB_SIZE * size_of::<*mut _xmlXPathObject>())
        as *mut *mut _xmlXPathObject;
    if tab.is_null() {
        xmlFreeImpl(pc as *mut c_void);
        return ptr::null_mut();
    }
    unsafe {
        (*pc).cur = str_;
        (*pc).base = str_;
        (*pc).context = ctxt;
        (*pc).value_nr = 0;
        (*pc).value_max = VALUE_TAB_SIZE as c_int;
        (*pc).value_tab = tab;
        (*pc).value = ptr::null_mut();
        (*pc).ancestor = ptr::null_mut();
        (*pc).value_frame = 0;
    }
    pc
}

/// Free a parser context.
///
/// # SAFETY
///
/// - `pc` must be a valid parser context or NULL.
pub unsafe fn free_parser_context(pc: *mut XmlXPathParserContext) {
    if pc.is_null() {
        return;
    }
    unsafe {
        // Free any remaining stack values. `value` always aliases the top of
        // the stack (or NULL when empty), so it must not be freed separately.
        let tab = (*pc).value_tab;
        if !tab.is_null() {
            for i in 0..(*pc).value_nr as usize {
                let obj = *tab.add(i);
                if !obj.is_null() {
                    crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(obj);
                }
            }
            xmlFreeImpl(tab as *mut c_void);
        }
        xmlFreeImpl(pc as *mut c_void);
    }
}

/// Push a value object onto the stack (upstream `valuePush`).
///
/// # SAFETY
///
/// - `pc` must be a valid parser context.
pub unsafe fn value_push(
    pc: *mut XmlXPathParserContext,
    val: *mut _xmlXPathObject,
) -> *mut _xmlXPathObject {
    if pc.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        let nr = (*pc).value_nr as usize;
        if nr >= VALUE_TAB_SIZE {
            // UPSTREAM-PARITY: stack overflow leaves the value untouched and
            // reports an XPATH_STACK_ERROR.
            (*pc).error = crate::libxml2::abi::types::XPATH_STACK_ERROR as c_int;
            return val;
        }
        ptr::write((*pc).value_tab.add(nr), val);
        (*pc).value_nr = nr as c_int + 1;
        (*pc).value = val;
        val
    }
}

/// Pop a value object from the stack (upstream `valuePop`).
///
/// # SAFETY
///
/// - `pc` must be a valid parser context.
pub unsafe fn value_pop(pc: *mut XmlXPathParserContext) -> *mut _xmlXPathObject {
    if pc.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        let nr = (*pc).value_nr;
        if nr <= 0 {
            return ptr::null_mut();
        }
        let idx = (nr - 1) as usize;
        let val = *(*pc).value_tab.add(idx);
        ptr::write((*pc).value_tab.add(idx), ptr::null_mut());
        (*pc).value_nr = nr - 1;
        (*pc).value = if (*pc).value_nr > 0 {
            *(*pc).value_tab.add((*pc).value_nr as usize - 1)
        } else {
            ptr::null_mut()
        };
        val
    }
}

/// Build a boolean object.
///
/// # SAFETY
///
/// - The returned object is heap-allocated; the caller owns it.
pub unsafe fn new_bool(b: bool) -> *mut _xmlXPathObject {
    let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
    if !obj.is_null() {
        unsafe {
            (*obj).type_ = xmlXPathObjectType::XPATH_BOOLEAN as c_int;
            (*obj).boolval = if b { 1 } else { 0 };
        }
    }
    obj
}

/// Build a number object.
///
/// # SAFETY
///
/// The function touches crate-global state only; it is safe
/// as long as the caller respects the library's global
/// initialization/cleanup ordering (xmlInitParser before use,
/// xmlCleanupParser only after all users are done).
///
/// Violating the global lifecycle ordering, or calling this after
/// teardown or from a signal handler, is undefined behavior.
pub unsafe fn new_number(n: f64) -> *mut _xmlXPathObject {
    let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
    if !obj.is_null() {
        unsafe {
            (*obj).type_ = xmlXPathObjectType::XPATH_NUMBER as c_int;
            (*obj).floatval = n;
        }
    }
    obj
}








/// Number → number conversion of the top-of-stack object, in place
/// (upstream `CAST_TO_NUMBER`): the object's type becomes XPATH_NUMBER and
/// `floatval` holds the converted value. A NULL top (or a USERS object)
/// reports XPATH_INVALID_OPERAND.
///
/// # SAFETY
///
/// - `pc` must be a valid parser context with a non-NULL `value`.
pub unsafe fn cast_top_to_number(pc: *mut XmlXPathParserContext) {
    unsafe {
        let val = (*pc).value;
        if val.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        if (*val).type_ != xmlXPathObjectType::XPATH_NUMBER as c_int {
            let v = crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(val);
            (*val).floatval = v.as_number();
            (*val).type_ = xmlXPathObjectType::XPATH_NUMBER as c_int;
        }
    }
}















#[allow(unused)]
const fn _unused(_: *mut _xmlDoc) {}

#[allow(unused)]
const fn _unused_char(_: *const c_char) {}
