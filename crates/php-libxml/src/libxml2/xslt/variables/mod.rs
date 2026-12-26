// Derived from libxslt 1.1.45 variables.c, through libxml-rs 0.1.0-alpha.60 src/xslt/variables/mod.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT variable and parameter binding (§33, §85 Phase 8).
//!
//! Variables in XSLT are declared with `<xsl:variable>` and `<xsl:param>`.
//! They can be global (top-level) or local (inside a template).
//!
//! Variables hold either:
//! - An XPath expression result (via the `select` attribute)
//! - A result tree fragment (via inline content)
//!
//! # UPSTREAM-PARITY
//!
//! Upstream libxslt stores variables on a stack (`varsTab`) in the transform
//! context. Each variable is an `_xsltStackElem` chained via `next`.
//! The stack is grown dynamically and supports saving/restoring the base
//! (for template-local scoping).
//!
//! # Courts
//!
//! XSLT-VARIABLES-*, XSLT-PARAMS-*
//!
//! # Historical quirks & epochs
//!
//! The libxslt variable-stack discipline has been stable across the whole
//! epoch (E-008: 1.1.26..1.1.45 byte-identical). R-000158 (11.1-X)
//! established the stack contract: push loops must snapshot the source
//! list, and pops must restore the pre-call stack depth — never a count
//! derived from the pushed items.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to use a Rust Vec and pop exactly as many
//! elements as were pushed. R-000158 proved that is wrong: the stack is
//! shared with caller frames, so restoring must happen by saved depth.
//! Another shortcut, deep-copying variable values on push, breaks RTF
//! identity (exsl:node-set on a variable must see the original result
//! tree fragment, not a copy).

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::exports_xml2::{xmlXPathFreeObject, xmlXPathObjectCopy};
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;
use std::os::raw::{c_char, c_int};
use std::ptr;

pub(crate) mod runtime;

/// Stack element flags
pub const XSLT_VAR_GLOBAL: c_int = 1 << 0;
/// The variable is a stylesheet or template parameter (`xsl:param`).
pub const XSLT_VAR_PARAM: c_int = 1 << 1;
/// The variable is created internally by the engine (not user-visible).
pub const XSLT_VAR_INTERNAL: c_int = 1 << 2;

thread_local! {
    /// The `xsl:variable` or `xsl:param` element of each stylesheet-level
    /// variable, keyed by the variable's address. libxslt evaluates a
    /// global with its element's in-scope namespaces (`comp->nsList`);
    /// here `comp` is the debug dump's type marker, so the element is kept
    /// aside. Globals have a NULL `comp`, and only they are in this table.
    static GLOBAL_ELEMS: core::cell::RefCell<std::collections::HashMap<usize, usize>> =
        core::cell::RefCell::new(std::collections::HashMap::new());
}

/// Record the element a stylesheet-level variable was compiled from.
pub(crate) fn note_global_elem(var: *mut _xsltStackElem, inst: *mut _xmlNode) {
    GLOBAL_ELEMS.with(|m| m.borrow_mut().insert(var as usize, inst as usize));
}

/// The element a stylesheet-level variable was compiled from, or NULL.
fn global_elem(var: *mut _xsltStackElem) -> *mut _xmlNode {
    GLOBAL_ELEMS.with(|m| {
        m.borrow()
            .get(&(var as usize))
            .map_or(ptr::null_mut(), |inst| *inst as *mut _xmlNode)
    })
}

/// Push a variable onto the variable stack.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
/// - `var` must be a valid `_xsltStackElem` allocated by this library.
/// - The variable is owned by the context stack after this call.
pub unsafe fn xsltPushVariable(
    ctxt: *mut _xsltTransformContext,
    var: *mut _xsltStackElem,
) -> c_int {
    if ctxt.is_null() || var.is_null() {
        return -1;
    }
    // Phase 8: stack management — push onto varsTab
    let ctx = &mut *ctxt;
    let new_vars_nr = ctx.varsNr + 1;
    if new_vars_nr > ctx.varsMax {
        // Grow the variable table (2x or +16).
        let new_max = if ctx.varsMax == 0 {
            16
        } else {
            ctx.varsMax * 2
        };
        // Reallocate the table.
        let new_tab = libc::realloc(
            ctx.varsTab as *mut libc::c_void,
            (new_max as usize) * core::mem::size_of::<*mut _xsltStackElem>(),
        ) as *mut *mut _xsltStackElem;
        if new_tab.is_null() {
            return -1;
        }
        ctx.varsTab = new_tab;
        ctx.varsMax = new_max;
    }
    // Chain the new variable onto the existing stack head.
    (*var).next = if ctx.varsNr > 0 {
        *(ctx.varsTab.offset((ctx.varsNr - 1) as isize))
    } else {
        ptr::null_mut()
    };
    *(ctx.varsTab.offset(ctx.varsNr as isize)) = var;
    ctx.varsNr = new_vars_nr;

    0
}

/// Pop a variable from the variable stack.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
/// - The returned pointer is owned by the caller and must be freed
///   with `xsltFreeStackElem`.
pub unsafe fn xsltPopVariable(ctxt: *mut _xsltTransformContext) -> *mut _xsltStackElem {
    if ctxt.is_null() {
        return ptr::null_mut();
    }
    let ctx = &mut *ctxt;
    if ctx.varsNr == 0 {
        return ptr::null_mut();
    }
    ctx.varsNr -= 1;
    let var = *(ctx.varsTab.offset(ctx.varsNr as isize));
    // Unlink from the chain.
    if ctx.varsNr > 0 {
        let prev = *(ctx.varsTab.offset((ctx.varsNr - 1) as isize));
        (*prev).next = ptr::null_mut();
    }
    (*var).next = ptr::null_mut();

    var
}

/// Look up a variable by name in the current scope.
///
/// Walks the variable stack from the top (most recent) down to the base.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
/// - `name` must be a valid NUL-terminated string.
pub unsafe fn xsltLookupVariable(
    ctxt: *mut _xsltTransformContext,
    name: *const xmlChar,
    ns_uri: *const xmlChar,
) -> *mut _xsltStackElem {
    if ctxt.is_null() || name.is_null() {
        return ptr::null_mut();
    }
    let ctx = &mut *ctxt;
    let mut i = ctx.varsNr;
    while i > 0 {
        i -= 1;
        let var = *(ctx.varsTab.offset(i as isize));
        if var.is_null() {
            continue;
        }
        // Compare names (and namespace URIs when both present).
        let vname = (*var).name;
        if vname.is_null() {
            continue;
        }
        if libc::strcmp(vname as *const libc::c_char, name as *const libc::c_char) != 0 {
            continue;
        }
        if !ns_uri.is_null()
            && !(*var).nameURI.is_null()
            && libc::strcmp(
                (*var).nameURI as *const libc::c_char,
                ns_uri as *const libc::c_char,
            ) != 0
        {
            continue;
        }
        return var;
    }
    ptr::null_mut()
}

/// The report xsltXPathVariableLookup (variables.c, 1.1.39) makes when a
/// variable is not found: "Variable '{uri}name' has not been declared."
/// at the instruction being run, before XPath raises "Undefined variable".
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
pub(crate) unsafe fn report_undeclared_variable(
    ctxt: *mut _xsltTransformContext,
    uri: Option<&str>,
    name: &str,
) {
    let msg = match uri {
        Some(uri) => format!("Variable '{{{uri}}}{name}' has not been declared.\n"),
        None => format!("Variable '{name}' has not been declared.\n"),
    };
    let Ok(cmsg) = std::ffi::CString::new(msg) else {
        return;
    };
    crate::libxml2::xslt::errors::xsltTransformError(
        ctxt,
        ptr::null_mut(),
        (*ctxt).inst,
        cmsg.as_ptr(),
    );
}

/// Evaluate a variable and return its value.
///
/// If the variable already has a value, returns a copy.
/// Otherwise evaluates the select expression or the inline content.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
/// - `var` must be a valid `_xsltStackElem`.
pub unsafe fn xsltEvalVariable(
    ctxt: *mut _xsltTransformContext,
    var: *mut _xsltStackElem,
) -> *mut _xmlXPathObject {
    if ctxt.is_null() || var.is_null() {
        return ptr::null_mut();
    }
    let v = &mut *var;
    if !v.value.is_null() {
        return xmlXPathObjectCopy(v.value);
    }
    // Phase 8: evaluate select expression or inline content.
    ptr::null_mut()
}

/// Free a variable stack element.
///
/// # SAFETY
///
/// - `var` must be a valid `_xsltStackElem` allocated by this library
///   and not already freed.
pub unsafe fn xsltFreeStackElem(var: *mut _xsltStackElem) {
    if var.is_null() {
        return;
    }
    let v = &mut *var;
    // UPSTREAM-PARITY: comp is xsltStylePreComp (opaque); the candidate does
    // not allocate it, so nothing to free here. A stylesheet-level variable
    // (NULL comp) leaves the table of elements.
    if v.comp.is_null() {
        GLOBAL_ELEMS.with(|m| m.borrow_mut().remove(&(var as usize)));
    }
    if !v.value.is_null() {
        xmlXPathFreeObject(v.value);
        v.value = ptr::null_mut();
    }
    // NOTE: `tree` points at the stylesheet's inline content nodes
    // (compiler sets var->tree = inst->children); those nodes belong to the
    // stylesheet document and are freed by xsltFreeStylesheet. They must NOT
    // be freed here (would double-free). Runtime result-tree fragments are
    // separate RVT documents owned by the transform context's docCache.
    // The name/select/nameURI strings are dictionary-owned or stylesheet-owned;
    // only free them if this is a caller-created variable (from params parsing).
    if (v.flags & XSLT_VAR_INTERNAL) != 0 {
        if !v.name.is_null() {
            libc::free(v.name as *mut libc::c_void);
        }
        if !v.nameURI.is_null() {
            libc::free(v.nameURI as *mut libc::c_void);
        }
        if !v.select.is_null() {
            libc::free(v.select as *mut libc::c_void);
        }
    }
    v.next = ptr::null_mut();
    xmlFreeImpl(var as *mut libc::c_void);
}

/// Free all global variables in a transform context.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
pub unsafe fn xsltFreeGlobalVariables(ctxt: *mut _xsltTransformContext) {
    if ctxt.is_null() {
        return;
    }
    runtime::free_global_pool(ctxt);
    let ctx = &mut *ctxt;
    let mut i = 0;
    while i < ctx.varsNr {
        let var = *(ctx.varsTab.offset(i as isize));
        if !var.is_null() {
            xsltFreeStackElem(var);
            *(ctx.varsTab.offset(i as isize)) = ptr::null_mut();
        }
        i += 1;
    }
    ctx.varsNr = 0;
    if !ctx.varsTab.is_null() {
        libc::free(ctx.varsTab as *mut libc::c_void);
        ctx.varsTab = ptr::null_mut();
        ctx.varsMax = 0;
    }
}

/// The globals of a transformation (variables.c xsltEvalGlobalVariables):
/// the stylesheets' declarations join the pool the caller's parameters are
/// already in, and every global is computed.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext`.
pub unsafe fn xsltInitGlobalVariables(ctxt: *mut _xsltTransformContext) {
    if ctxt.is_null() || (*ctxt).style.is_null() {
        return;
    }
    runtime::eval_global_variables(ctxt);
}

/// The bytes of a C string, or None for NULL.
///
/// # SAFETY
///
/// - `s` is NULL or a NUL-terminated string outliving the result.
unsafe fn c_bytes<'a>(s: *const xmlChar) -> Option<&'a [u8]> {
    (!s.is_null()).then(|| std::ffi::CStr::from_ptr(s.cast::<c_char>()).to_bytes())
}

/// Resolve the EXPANDED name of a stylesheet global's raw `name` string
/// (the value of a top-level xsl:param/xsl:variable `name` attribute): a
/// `prefix:local` QName resolves against the stylesheet root's in-scope
/// namespaces (upstream xsltParseStylesheetVariable resolves the prefix the
/// same way); a plain name has no namespace.
///
/// # SAFETY
///
/// - `style` must be a valid compiled stylesheet.
pub(crate) unsafe fn expanded_global_name(
    style: *mut _xsltStylesheet,
    raw: &[u8],
) -> (Vec<u8>, Option<Vec<u8>>) {
    if let Some(colon) = raw.iter().position(|&b| b == b':') {
        if colon == 0 {
            return (raw.to_vec(), None);
        }
        let prefix = &raw[..colon];
        let mut pfx = prefix.to_vec();
        pfx.push(0);
        unsafe {
            let style_doc = (*style).doc;
            let root = if style_doc.is_null() {
                ptr::null_mut()
            } else {
                (*style_doc).children
            };
            let ns = crate::libxml2::xml::tree::search_ns(
                style_doc,
                root,
                pfx.as_ptr() as *const xmlChar,
            );
            if !ns.is_null() && !(*ns).href.is_null() {
                let href =
                    crate::libxml2::abi::versioning::c_str_to_bytes((*ns).href as *const c_char)
                        .unwrap_or_default();
                return (raw[colon + 1..].to_vec(), Some(href.to_vec()));
            }
            // Unresolvable prefix: keep the raw name (it cannot match a
            // Clark-notation caller parameter).
            (raw.to_vec(), None)
        }
    } else {
        (raw.to_vec(), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libxml2::abi::allocator::xmlFreeImpl;

    use core::ptr;

    /// Allocate a zeroed stack element whose `name` is a NUL-terminated
    /// heap copy of `name` flagged `XSLT_VAR_INTERNAL`.
    ///
    /// # Safety
    ///
    /// - Returns NULL if the element allocation fails, otherwise a valid
    ///   zero-initialized `_xsltStackElem`; the caller must check for NULL
    ///   before dereferencing.
    /// - The returned element must be released with `xsltFreeStackElem`,
    ///   which frees the heap-copied `name`; `name` itself is a valid
    ///   byte slice, so the `memcpy` source and the NUL terminator write
    ///   into the freshly `malloc`-ed buffer are in-bounds.
    fn make_stack_elem(name: &[u8]) -> *mut _xsltStackElem {
        unsafe {
            // Zeroed stack element; the name is heap-copied with
            // XSLT_VAR_INTERNAL so xsltFreeStackElem frees it.
            let v = libc::calloc(1, core::mem::size_of::<_xsltStackElem>()) as *mut _xsltStackElem;
            if v.is_null() {
                return ptr::null_mut();
            }
            let cname = libc::malloc(name.len() + 1) as *mut xmlChar;
            if !cname.is_null() {
                libc::memcpy(
                    cname as *mut libc::c_void,
                    name.as_ptr() as *const libc::c_void,
                    name.len(),
                );
                *cname.add(name.len()) = 0;
                (*v).name = cname;
                (*v).flags = XSLT_VAR_INTERNAL;
            }
            v
        }
    }

    /// Allocate a zero-initialized `_xsltTransformContext`.
    ///
    /// # Safety
    ///
    /// - `libc::calloc` returns a zeroed block of the struct size or NULL;
    ///   the caller must check for NULL before dereferencing and must
    ///   release the block with `xmlFreeImpl` when done.
    fn make_ctxt() -> *mut _xsltTransformContext {
        unsafe {
            // Zeroed context: every field NULL/0, matching calloc in
            // xsltNewTransformContext.
            libc::calloc(1, core::mem::size_of::<_xsltTransformContext>())
                as *mut _xsltTransformContext
        }
    }

    /// Push two variables, pop them back in LIFO order, and verify the
    /// stack returns NULL when empty.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a live zeroed context from `make_ctxt` (asserted
    ///   non-NULL); `v1`/`v2` are valid elements from `make_stack_elem`
    ///   (NULL propagates as `-1` from `xsltPushVariable` without being
    ///   dereferenced).
    /// - Elements are released with `xsltFreeStackElem` and the context
    ///   with `xmlFreeImpl`; `xsltPopVariable` returns elements owned by
    ///   the stack, which are not freed separately.
    #[test]
    fn test_push_pop_variable() {
        unsafe {
            let ctxt = make_ctxt();
            assert!(!ctxt.is_null());
            let v1 = make_stack_elem(b"var1\0");
            let v2 = make_stack_elem(b"var2\0");
            assert_eq!(xsltPushVariable(ctxt, v1), 0);
            assert_eq!(xsltPushVariable(ctxt, v2), 0);
            assert_eq!((*ctxt).varsNr, 2);
            let popped = xsltPopVariable(ctxt);
            assert_eq!(popped, v2);
            let popped2 = xsltPopVariable(ctxt);
            assert_eq!(popped2, v1);
            assert!(xsltPopVariable(ctxt).is_null());
            xsltFreeStackElem(v1);
            xsltFreeStackElem(v2);
            xmlFreeImpl(ctxt as *mut libc::c_void);
        }
    }

    /// Push two named variables and look one up by name.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a live zeroed context from `make_ctxt`; the elements
    ///   are valid `_xsltStackElem` values whose `name` fields are valid
    ///   NUL-terminated strings, so `xsltLookupVariable` may compare them.
    /// - The `c"bar"`/`c"baz"` string literals are valid NUL-terminated
    ///   `xmlChar` buffers; elements and the context are freed with
    ///   `xsltFreeStackElem` and `xmlFreeImpl`.
    #[test]
    fn test_lookup_variable() {
        unsafe {
            let ctxt = make_ctxt();
            let v1 = make_stack_elem(b"foo\0");
            let v2 = make_stack_elem(b"bar\0");
            xsltPushVariable(ctxt, v1);
            xsltPushVariable(ctxt, v2);
            let found = xsltLookupVariable(ctxt, c"bar".as_ptr() as *const xmlChar, ptr::null());
            assert_eq!(found, v2);
            let not_found =
                xsltLookupVariable(ctxt, c"baz".as_ptr() as *const xmlChar, ptr::null());
            assert!(not_found.is_null());
            xsltFreeStackElem(v1);
            xsltFreeStackElem(v2);
            xmlFreeImpl(ctxt as *mut libc::c_void);
        }
    }

    /// A lookup on an empty stack returns NULL.
    ///
    /// # Safety
    ///
    /// - `ctxt` is a live zeroed context from `make_ctxt` with `varsNr`
    ///   zero, so `xsltLookupVariable` walks no entries; the name literal
    ///   is a valid NUL-terminated string. The context is released with
    ///   `xmlFreeImpl`.
    #[test]
    fn test_lookup_empty_stack() {
        unsafe {
            let ctxt = make_ctxt();
            let found = xsltLookupVariable(ctxt, c"foo".as_ptr() as *const xmlChar, ptr::null());
            assert!(found.is_null());
            xmlFreeImpl(ctxt as *mut libc::c_void);
        }
    }

    /// Pushing NULL contexts/elements returns `-1` instead of crashing.
    ///
    /// # Safety
    ///
    /// - `xsltPushVariable` rejects NULL arguments before any dereference,
    ///   so passing `ptr::null_mut()` is safe; `ctxt` is a live zeroed
    ///   context from `make_ctxt` and is released with `xmlFreeImpl`.
    #[test]
    fn test_push_null_returns_error() {
        unsafe {
            let ctxt = make_ctxt();
            assert_eq!(xsltPushVariable(ptr::null_mut(), ptr::null_mut()), -1);
            assert_eq!(xsltPushVariable(ctxt, ptr::null_mut()), -1);
            xmlFreeImpl(ctxt as *mut libc::c_void);
        }
    }
}
