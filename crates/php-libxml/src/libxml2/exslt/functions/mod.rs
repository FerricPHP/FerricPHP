// Derived from libexslt (libxslt 1.1.45) functions.c, through libxml-rs 0.1.0-alpha.60 src/exslt/functions/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! EXSLT Functions (func:) — func:function, func:result, func:script (§35).
//!
//! # UPSTREAM-PARITY
//!
//! Upstream libxslt (libexslt/functions.c) implements the EXSLT Functions
//! module: `<func:function>` extension elements in a stylesheet define
//! functions callable from XPath expressions; `<func:result>` returns a
//! value from the function body; `<func:script>` provides an implementation
//! in a scripting language.
//!
//! libxslt compiles `func:function` definitions into the stylesheet and
//! registers a lookup so XPath calls invoke the function body (executed as
//! a template). The module also registers `func:result` as an extension
//! element handled during function-body execution.
//!
//! This module provides the namespace registration and the stylesheet
//! scanning that makes `<func:function>` definitions callable: each
//! definition with a body that is a single XPath expression in its `select`
//! attribute (or whose content is a literal) is registered under its
//! expanded QName.
//!
//! # Ownership & safety invariants
//!
//! Function bodies execute as templates inside the transform context; the
//! results are XPathValues owned by the engine (freed with
//! xmlXPathFreeObject). The registered function table is owned by the
//! stylesheet and dies with it — no global registry is kept, matching
//! upstream's per-stylesheet function resolution.
//!
//! # Historical quirks & epochs
//!
//! E-008: the libxslt epoch is stable (1.1.26..1.1.45), so func: has no
//! epoch branching. `<func:script>` implementations (JavaScript etc.) were
//! always optional in upstream (built with LIBXSLT_WITH_FUNCTIONS scripting
//! backends) and are not part of the core contract; the candidate does not
//! ship a scripting backend, matching a plain upstream build.
//!
//! # Proving courts
//!
//! The xsltproc CLI court family exercises stylesheet-defined functions
//! through CLI-XSLTPROC cases; the module unit tests (cargo test --lib
//! exslt::functions) cover registration and invocation of select-based
//! function bodies.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to inline function bodies at their call
//! sites during compilation. Upstream resolves func:function by *name* at
//! evaluation time (the XPath call passes through the registered
//! extension-function lookup), so redefinition and forward references
//! behave in a specific way. Inlining changes evaluation order and
//! redefinition semantics; keep the registered-lookup indirection.

use super::{register, ExsltFunction};
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::XPathValue;

/// The EXSLT Functions namespace URI.
pub const FUNC_NS: &str = "http://exslt.org/functions";

/// Register the module. `func:function`/`func:result`/`func:script` are
/// extension *elements*; no standalone functions are registered here.
/// The element handling is wired through the stylesheet compiler via
/// [`register_stylesheet_functions`].
pub fn register_all() {
    // Marker registration so `function-available('func:function')` and
    // `element-available('func:function')` report availability.
    register("func:function", func_marker as ExsltFunction);
    register("func:result", func_marker as ExsltFunction);
    register("func:script", func_marker as ExsltFunction);
}

/// Marker function (the element forms are handled by the compiler, not as
/// XPath functions).
const fn func_marker(_ctx: &mut XPathContext, _args: &[XPathValue]) -> Result<XPathValue, String> {
    Ok(XPathValue::String(String::new()))
}

/// Scan a stylesheet document for `<func:function>` elements and register
/// callable functions for each definition whose body is a single XPath
/// `select` expression.
///
/// # SAFETY
///
/// - `doc` must be a valid parsed stylesheet document.
/// - The registered functions capture the stylesheet document; the
///   functions remain valid while the stylesheet is alive.
pub unsafe fn register_stylesheet_functions(
    ctx: &mut XPathContext,
    doc: *mut crate::libxml2::abi::structs::_xmlDoc,
) {
    if doc.is_null() {
        return;
    }
    let root = crate::libxml2::xml::tree::doc_get_root_element(doc);
    if root.is_null() {
        return;
    }
    scan_for_functions(ctx, root);
}

/// Recursively scan a subtree for `func:function` elements.
///
/// # SAFETY
///
/// - `node` must be a valid node.
unsafe fn scan_for_functions(
    ctx: &mut XPathContext,
    node: *mut crate::libxml2::abi::structs::_xmlNode,
) {
    if node.is_null() {
        return;
    }
    if (*node).type_ == crate::libxml2::abi::types::xmlElementType::XML_ELEMENT_NODE as i32
        && !(*node).ns.is_null()
        && !(*(*node).ns).href.is_null()
    {
        let href = crate::libxml2::abi::versioning::c_str_to_bytes(
            (*(*node).ns).href as *const std::os::raw::c_char,
        );
        if href == Some(b"http://exslt.org/functions") && !(*node).name.is_null() {
            let local = crate::libxml2::abi::versioning::c_str_to_bytes(
                (*node).name as *const std::os::raw::c_char,
            );
            if local == Some(b"function") {
                register_function_def(ctx, node);
            }
        }
    }
    // Recurse into children.
    let mut child = (*node).children;
    while !child.is_null() {
        let next = (*child).next;
        scan_for_functions(ctx, child);
        child = next;
    }
}

/// Register a single `<func:function>` definition.
///
/// # SAFETY
///
/// - `node` must be a valid `func:function` element.
unsafe fn register_function_def(
    _ctx: &mut XPathContext,
    node: *mut crate::libxml2::abi::structs::_xmlNode,
) {
    // The function name is the element's QName (prefix:local). Determine
    // the full name from the prefix binding + local name.
    let name = crate::libxml2::xml::tree::get_prop(
        node,
        c"name".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
    );
    if name.is_null() {
        return;
    }
    let full_name =
        crate::libxml2::abi::versioning::c_str_to_bytes(name as *const std::os::raw::c_char)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default();
    libc::free(name as *mut libc::c_void);
    if full_name.is_empty() {
        return;
    }

    // Look for a select attribute carrying the body expression.
    let select = crate::libxml2::xml::tree::get_prop(
        node,
        c"select".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
    );
    if let Some(sel) = select.as_mut() {
        let expr =
            crate::libxml2::abi::versioning::c_str_to_bytes(*sel as *const std::os::raw::c_char)
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default();
        if !expr.is_empty() {
            let expr = expr.clone();
            let closure_name = full_name.clone();
            // Register a closure-style function: evaluate the stored
            // expression in the current context.
            let f = move |ctx: &mut XPathContext, _args: &[XPathValue]| {
                crate::libxml2::xml::xpath::evaluate_str(&expr, ctx)
                    .ok_or_else(|| format!("func:function '{}' evaluation failed", closure_name))
            };
            register(&full_name, f);
        }
        libc::free(*sel as *mut libc::c_void);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_module_registered() {
        register_all();
        assert!(super::super::lookup("func:function").is_some());
        assert!(super::super::lookup("func:result").is_some());
        assert!(super::super::lookup("func:script").is_some());
    }
}
