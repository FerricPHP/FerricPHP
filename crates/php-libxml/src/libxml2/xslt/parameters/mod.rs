// Derived from libxslt 1.1.45 variables.c, through libxml-rs 0.1.0-alpha.60 src/xslt/parameters/mod.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT parameter management (§33, §85 Phase 8).
//!
//! # Upstream contract
//!
//! Parity target: upstream libxslt `params.c` + `variables.c` (1.1.45;
//! `SRC-LIBXSLT-1.1.42-PARAMS-C` / `SRC-LIBXSLT-1.1.42-VARIABLES-C` under
//! oracle/historical/src). The ABI surface is the `params` argument of
//! `xsltApplyStylesheet`/`xsltApplyStylesheetUser` and the internal
//! `xsltParseStylesheetParams` / `xsltParseStylesheetParam` pair, plus
//! `xsltEvalUserParams` semantics from variables.c.
//!
//! # Conceptual behavior
//!
//! The `params` argument is a NULL-terminated array of `(name, value)`
//! string pairs. The name may be a QName or `{uri}name`; the value is an
//! XPath expression that is evaluated later against the source document
//! (xsltEvalUserParams semantics). Each parameter becomes a global
//! variable flagged `XSLT_VAR_PARAM`, prepended to the stylesheet global
//! list so `xsltInitGlobalVariables` processes it in the same pass.
//!
//! # Ownership & safety invariants
//!
//! Parsed parameters are `_xsltStackElem` values owned by the stylesheet
//! variable list (freed by `xsltFreeStylesheet` via `xsltFreeGlobalVariables`
//! on the context). Caller-provided names/values are duplicated or carried
//! in the `select` slot; the `XSLT_VAR_INTERNAL` flag marks caller-created
//! elements whose strings the free path may release (see variables
//! module). Input pointers must be valid NUL-terminated strings for the
//! duration of the call.
//!
//! # Historical quirks & epochs
//!
//! R-000111 (Phase 9): the params array was wrongly parsed as single
//! `name=value` strings; the fix restored the upstream `(name, value)`
//! pair form with `{uri}name` namespace support. R-000117 covered local
//! variables/params visibility to XPath evaluation; R-000140 covered the
//! `_xslt*` ABI mirrors. E-008 (atlas/SEMANTIC_EPOCHS.md): the parameter
//! plumbing is part of the byte-identical xsltproc epoch (1.1.26, 2009,
//! through 1.1.45).
//!
//! # Deliberate oddities
//!
//! - Caller params are prepended to the global list (upstream
//!   `xsltParseStylesheetParam` insertion), an intentional storage choice
//!   that keeps evaluation order identical.
//! - A caller param without a value pair terminates the array (upstream
//!   contract).
//!
//! # Proving courts
//!
//! test_parse_params_array_pairs, xslt::parameters::tests, CLI-XSLTPROC
//! (params corpus stylesheet), XSLT-001, and the in-crate `cargo test`
//! suites.
//!
//! # Tempting simplifications that would break parity
//!
//! - Re-parsing the array as `name=value` single strings reintroduces
//!   R-000111: names would swallow the value text and values would never
//!   evaluate as XPath.
//! - Evaluating param values eagerly at parse time breaks expressions
//!   that depend on the document (evaluation happens against the source
//!   document at transform start).
//! - Dropping the `{uri}name` form breaks namespaced parameters.
//!
//! Parameters allow passing values from the caller into the stylesheet.
//! Global parameters are set via `xsltApplyStylesheet`'s params array.
//! Local parameters are passed via `<xsl:with-param>`.
//!
//! # UPSTREAM-PARITY
//!
//! Upstream libxslt parses the `params` argument of `xsltApplyStylesheet`
//! as a NULL-terminated array of strings of the form:
//!
//! - `name=value` (no namespace)
//! - `{namespace-uri}name=value` (with namespace)
//!
//! Each parameter is converted to a string value and bound as a global
//! variable with the `XSLT_VAR_PARAM` flag.

use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;
use std::os::raw::{c_char, c_int};
use std::ptr;

use super::variables::*;

/// Parse the params array from xsltApplyStylesheet.
///
/// The params array is a NULL-terminated array of C strings.
/// Each string is in the format "name=value" or "{ns}name=value".
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`.
/// - `params` must be a NULL-terminated array of NUL-terminated C strings.
pub unsafe fn xsltParseStylesheetParams(
    style: *mut _xsltStylesheet,
    params: *mut *const c_char,
) -> c_int {
    if style.is_null() || params.is_null() {
        return -1;
    }
    let mut i = 0;
    let mut count = 0;
    // UPSTREAM-PARITY: the params array is a NULL-terminated sequence of
    // (name, value) pairs (xsltEvalUserParams, variables.c 1.1.45), where
    // the value is an XPath expression evaluated later against the document.
    while !(*params.offset(i)).is_null() {
        let name = *params.offset(i);
        let value = if !(*params.offset(i + 1)).is_null() {
            *params.offset(i + 1)
        } else {
            break;
        };
        let parsed = xsltParseStylesheetParam(style, name, value);
        if !parsed.is_null() {
            let p = &mut *parsed;
            // UPSTREAM-PARITY: caller params are prepended to the
            // stylesheet's global variable list, flagged XSLT_VAR_PARAM
            // (xsltInitGlobalVariables processes both in one pass).
            p.next = (*style).variables;
            (*style).variables = parsed;
            count += 1;
        }
        i += 2;
    }
    count
}

/// Evaluate the caller's `(name, value)` parameter pairs into the transform
/// context (upstream variables.c `xsltEvalUserParams`).
///
/// UPSTREAM-PARITY: the parameters belong to the TRANSFORM, not the
/// stylesheet. Prepending them to `style->variables` (as an earlier revision
/// did) mutated the compiled stylesheet: a reused stylesheet kept the first
/// call's parameters, so a later call without parameters still saw the stale
/// value, and the stylesheet's own `<xsl:param>` default could never win.
/// Upstream keeps them per-context (`ctxt->globalVars`), so a fresh call
/// starts clean — which is exactly what `xsltInitGlobalVariables` step 1
/// consumes.
///
/// # SAFETY
///
/// - `ctxt`/`style` must be valid; `params` NULL or a NULL-terminated
///   `(name, value, ...)` array of NUL-terminated strings.
pub unsafe fn xslt_eval_user_params(
    ctxt: *mut _xsltTransformContext,
    style: *mut _xsltStylesheet,
    params: *mut *const c_char,
) -> c_int {
    if ctxt.is_null() || style.is_null() || params.is_null() {
        return -1;
    }
    // A reused transform context must not carry the previous call's
    // parameters into this one: each parameter is registered straight into
    // the transform's variable map (upstream `xsltEvalOneUserParam` ->
    // `xmlXPathRegisterVariableNS`) and the temporary stack element is then
    // released, so nothing persists on the context or the stylesheet.
    let mut i = 0;
    let mut count = 0;
    while !unsafe { *params.offset(i) }.is_null() {
        let name = unsafe { *params.offset(i) };
        let value = unsafe { *params.offset(i + 1) };
        if value.is_null() {
            break;
        }
        let parsed = unsafe { xsltParseStylesheetParam(style, name, value) };
        if !parsed.is_null() {
            unsafe {
                crate::libxml2::xslt::variables::register_global_value(ctxt, parsed, false);
                xsltFreeStackElem(parsed);
            }
            count += 1;
        }
        i += 2;
    }
    count
}

/// Parse a single parameter (name + value) into a stack element.
///
/// The name may be a QName or of the form `{uri}name`.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xsltStackElemPtr xsltParseStylesheetParam(xsltStylesheetPtr style,
///                                           const xmlChar *name,
///                                           const xmlChar *value);
/// ```
///
/// # SAFETY
///
/// - `style` must be a valid `_xsltStylesheet`.
/// - `name` and `value` must be valid NUL-terminated C strings.
pub unsafe fn xsltParseStylesheetParam(
    style: *mut _xsltStylesheet,
    name: *const c_char,
    value: *const c_char,
) -> *mut _xsltStackElem {
    if style.is_null() || name.is_null() || value.is_null() {
        return ptr::null_mut();
    }
    let name_len = libc::strlen(name);
    let name_bytes = core::slice::from_raw_parts(name as *const u8, name_len);
    let value_len = libc::strlen(value);
    let value_bytes = core::slice::from_raw_parts(value as *const u8, value_len);

    // Parse {uri}name form.
    let (nm, ns_uri): (Vec<u8>, Option<Vec<u8>>) = {
        if name_bytes.starts_with(b"{") {
            if let Some(close) = name_bytes.iter().position(|b| *b == b'}') {
                if close > 0 && close < name_bytes.len() - 1 {
                    let uri = name_bytes[1..close].to_vec();
                    let n = name_bytes[close + 1..].to_vec();
                    (n, Some(uri))
                } else {
                    (name_bytes.to_vec(), None)
                }
            } else {
                (name_bytes.to_vec(), None)
            }
        } else {
            (name_bytes.to_vec(), None)
        }
    };
    if nm.is_empty() {
        return ptr::null_mut();
    }

    xmlFree_alloc_stack_elem(nm, ns_uri, value_bytes.to_vec()).unwrap_or(ptr::null_mut())
}

/// Allocate a stack element with owned (heap) name/select/value strings.
///
/// # SAFETY
///
/// Returns a heap-allocated `_xsltStackElem` with `XSLT_VAR_INTERNAL` set so
/// that `xsltFreeStackElem` will free the owned strings.
unsafe fn xmlFree_alloc_stack_elem(
    name: Vec<u8>,
    ns_uri: Option<Vec<u8>>,
    value: Vec<u8>,
) -> Option<*mut _xsltStackElem> {
    let sz = core::mem::size_of::<_xsltStackElem>();
    let v = libc::calloc(1, sz) as *mut _xsltStackElem;
    if v.is_null() {
        return None;
    }
    let cname = alloc_c_string(&name);
    if cname.is_null() {
        libc::free(v as *mut libc::c_void);
        return None;
    }
    let cselect = alloc_c_string(&value);
    if cselect.is_null() {
        libc::free(cname as *mut libc::c_void);
        libc::free(v as *mut libc::c_void);
        return None;
    }
    (*v).name = cname;
    (*v).select = cselect;
    (*v).nameURI = match ns_uri {
        Some(uri) => alloc_c_string(&uri),
        None => ptr::null(),
    };
    (*v).flags = XSLT_VAR_PARAM | XSLT_VAR_INTERNAL;
    Some(v)
}

/// Allocate a NUL-terminated C string from bytes.
unsafe fn alloc_c_string(bytes: &[u8]) -> *mut xmlChar {
    let p = libc::malloc(bytes.len() + 1) as *mut xmlChar;
    if p.is_null() {
        return ptr::null_mut();
    }
    libc::memcpy(
        p as *mut libc::c_void,
        bytes.as_ptr() as *const libc::c_void,
        bytes.len(),
    );
    *p.add(bytes.len()) = 0;
    p
}

/// Free parsed parameters.
///
/// # SAFETY
///
/// - `params` must be a valid linked list of `_xsltStackElem`.
pub unsafe fn xsltFreeParams(params: *mut _xsltStackElem) {
    let mut cur = params;
    while !cur.is_null() {
        let next = (*cur).next;
        xsltFreeStackElem(cur);
        cur = next;
    }
}

/// Apply the with-param elements for a template invocation.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
/// - `inst` must be a valid instruction node.
pub const unsafe fn xsltApplyParams(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
    params: *mut _xsltStackElem,
) -> c_int {
    if ctxt.is_null() || inst.is_null() {
        return -1;
    }
    // Phase 8: iterate xsl:with-param children of inst, evaluate each
    // select expression, and push onto the parameter stack.
    let _ = params;
    0
}

/// Push a parameter onto the parameter stack.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
/// - `param` must be a valid `_xsltStackElem`.
pub unsafe fn xsltPushParam(ctxt: *mut _xsltTransformContext, param: *mut _xsltStackElem) -> c_int {
    if ctxt.is_null() || param.is_null() {
        return -1;
    }
    // UPSTREAM-PARITY: local with-param bindings live on the same variable
    // stack as xsl:variable bindings (xsltVariableLookup walks varsTab);
    // there is no separate parameter stack in the transform context.
    xsltPushVariable(ctxt, param)
}

/// Pop a parameter from the parameter stack.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
pub unsafe fn xsltPopParam(ctxt: *mut _xsltTransformContext) -> *mut _xsltStackElem {
    if ctxt.is_null() {
        return ptr::null_mut();
    }
    xsltPopVariable(ctxt)
}

#[cfg(test)]
mod tests {
    use super::*;

    use core::ptr;
    use std::os::raw::c_char;

    fn make_style() -> *mut _xsltStylesheet {
        unsafe { libc::calloc(1, core::mem::size_of::<_xsltStylesheet>()) as *mut _xsltStylesheet }
    }

    fn c(s: &[u8]) -> *const c_char {
        s.as_ptr() as *const c_char
    }

    /// Parse a simple `name=value` param into a stack element and verify
    /// the copied fields.
    ///
    /// # Safety
    ///
    /// - `style` is a zeroed `_xsltStylesheet` from `libc::calloc` and is
    ///   freed with `libc::free`; the `c(...)` byte literals are static
    ///   NUL-terminated buffers that stay valid for the call.
    /// - `xsltParseStylesheetParam` heap-copies `name`/`value` into the
    ///   returned `_xsltStackElem`, which is released with
    ///   `xsltFreeStackElem`; the `strcmp` reads are bounded by the NUL
    ///   terminators.
    #[test]
    fn test_parse_simple_param() {
        unsafe {
            let style = make_style();
            let elem = xsltParseStylesheetParam(style, c(b"name\0"), c(b"value\0"));
            assert!(!elem.is_null());
            assert_eq!(libc::strcmp((*elem).name as *const c_char, c(b"name\0")), 0);
            assert_eq!(
                libc::strcmp((*elem).select as *const c_char, c(b"value\0")),
                0
            );
            assert!((*elem).nameURI.is_null());
            xsltFreeStackElem(elem);
            libc::free(style as *mut libc::c_void);
        }
    }

    /// Parse a namespaced `{uri}name` param and check the `nameURI`
    /// splitting.
    ///
    /// # Safety
    ///
    /// - `style` is a zeroed `_xsltStylesheet` from `libc::calloc` freed
    ///   with `libc::free`; the `c(...)` byte literals are static
    ///   NUL-terminated buffers valid for the call.
    /// - The returned element's `name`, `nameURI`, and `select` fields are
    ///   heap copies released by `xsltFreeStackElem`; the `strcmp` reads
    ///   are bounded by the NUL terminators.
    #[test]
    fn test_parse_ns_param() {
        unsafe {
            let style = make_style();
            let elem = xsltParseStylesheetParam(
                style,
                c(b"{http://example.com/ns}pname\0"),
                c(b"pvalue\0"),
            );
            assert!(!elem.is_null());
            assert_eq!(
                libc::strcmp((*elem).name as *const c_char, c(b"pname\0")),
                0
            );
            assert!(!(*elem).nameURI.is_null());
            assert_eq!(
                libc::strcmp(
                    (*elem).nameURI as *const c_char,
                    c(b"http://example.com/ns\0")
                ),
                0
            );
            assert_eq!(
                libc::strcmp((*elem).select as *const c_char, c(b"pvalue\0")),
                0
            );
            xsltFreeStackElem(elem);
            libc::free(style as *mut libc::c_void);
        }
    }

    /// An empty `value` parses to an element whose `select` is an empty
    /// NUL-terminated string.
    ///
    /// # Safety
    ///
    /// - `style` is a zeroed `_xsltStylesheet` from `libc::calloc` freed
    ///   with `libc::free`; the `c(...)` byte literals are static
    ///   NUL-terminated buffers valid for the call; `xsltFreeStackElem`
    ///   releases the parsed element.
    #[test]
    fn test_parse_empty_value() {
        unsafe {
            let style = make_style();
            let elem = xsltParseStylesheetParam(style, c(b"name\0"), c(b"\0"));
            assert!(!elem.is_null());
            assert_eq!(libc::strcmp((*elem).select as *const c_char, c(b"\0")), 0);
            xsltFreeStackElem(elem);
            libc::free(style as *mut libc::c_void);
        }
    }

    /// Empty names, NULL pointers, and NULL stylesheets are rejected with
    /// NULL.
    ///
    /// # Safety
    ///
    /// - `xsltParseStylesheetParam` rejects NULL `style`/`name`/`value`
    ///   and empty names before dereferencing them, so passing
    ///   `ptr::null()` is safe and reads no memory; `style` is a live
    ///   zeroed stylesheet from `libc::calloc` freed with `libc::free`.
    #[test]
    fn test_parse_invalid_param() {
        unsafe {
            let style = make_style();
            // Empty name.
            assert!(xsltParseStylesheetParam(style, c(b"\0"), c(b"v\0")).is_null());
            // Null pointers.
            assert!(xsltParseStylesheetParam(style, ptr::null(), c(b"v\0")).is_null());
            assert!(xsltParseStylesheetParam(style, c(b"n\0"), ptr::null()).is_null());
            assert!(xsltParseStylesheetParam(ptr::null_mut(), c(b"n\0"), c(b"v\0")).is_null());
            libc::free(style as *mut libc::c_void);
        }
    }

    /// The params array is a NULL-terminated sequence of `(name, value)`
    /// pairs.
    ///
    /// # Safety
    ///
    /// - `p1n`/`p1v`/`p2n`/`p2v` are NUL-terminated `libc::malloc` buffers
    ///   that stay alive through `xsltParseStylesheetParams` and are freed
    ///   with `libc::free`; the trailing `ptr::null()` terminates the
    ///   array.
    /// - `arr` is a live Vec whose backing array stays valid for the call;
    ///   `style` is a zeroed `_xsltStylesheet` from `libc::calloc` freed
    ///   with `libc::free`.
    #[test]
    fn test_parse_params_array_pairs() {
        // UPSTREAM-PARITY: the params array is (name, value) pairs.
        unsafe {
            let style = make_style();
            let p1n = alloc_c_string(b"a");
            let p1v = alloc_c_string(b"'1'");
            let p2n = alloc_c_string(b"b");
            let p2v = alloc_c_string(b"'2'");
            let arr: Vec<*const c_char> = vec![
                p1n as *const c_char,
                p1v as *const c_char,
                p2n as *const c_char,
                p2v as *const c_char,
                ptr::null(),
            ];
            let count = xsltParseStylesheetParams(style, arr.as_ptr() as *mut *const c_char);
            assert_eq!(count, 2);
            libc::free(p1n as *mut libc::c_void);
            libc::free(p1v as *mut libc::c_void);
            libc::free(p2n as *mut libc::c_void);
            libc::free(p2v as *mut libc::c_void);
            libc::free(style as *mut libc::c_void);
        }
    }
}
