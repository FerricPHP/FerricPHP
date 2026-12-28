// Derived from libexslt (libxslt 1.1.45) common.c, math.c, sets.c and strings.c; libxslt 1.1.45 variables.c.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! What every libexslt function does first and last: count its arguments,
//! pop them from the XPath value stack and push its result. The arguments
//! come as a slice here; a conversion that fails in C fails with the same
//! XPath error.

use core::ffi::{c_char, c_int};
use core::ptr;

use crate::libxml2::abi::exports_xml2::XPATH_FAILED_SILENTLY;
use crate::libxml2::abi::structs::{_xmlDoc, _xmlNode, _xsltTransformContext};
use crate::libxml2::abi::types::xmlChar;
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::{NodeSet, XPathValue};

/// `XPATH_INVALID_ARITY`, as `xmlXPathSetArityError` raises it.
pub(super) const INVALID_ARITY: &str = "Invalid number of arguments";
/// `XPATH_INVALID_TYPE`, as `xmlXPathSetTypeError` raises it.
pub(super) const INVALID_TYPE: &str = "Invalid type";
/// `XPATH_EXPR_ERROR`.
pub(super) const INVALID_EXPRESSION: &str = "Invalid expression";
/// `XPATH_STACK_ERROR`: a function that left none or more than one value.
pub(super) const STACK_USAGE: &str = "Stack usage error";

/// The error of a function that set `ctxt->error` itself, having reported
/// the reason another way: nothing more is said.
pub(super) fn silent() -> String {
    XPATH_FAILED_SILENTLY.to_string()
}

/// `nargs` is between `min` and `max`, or `xmlXPathSetArityError`.
pub(super) fn arity(args: &[XPathValue], min: usize, max: usize) -> Result<(), String> {
    if (min..=max).contains(&args.len()) {
        Ok(())
    } else {
        Err(INVALID_ARITY.to_string())
    }
}

/// `xmlXPathPopNodeSet`.
pub(super) fn node_set(value: &XPathValue) -> Result<&NodeSet, String> {
    match value {
        XPathValue::NodeSet(set) => Ok(set),
        _ => Err(INVALID_TYPE.to_string()),
    }
}

/// `xsltXPathGetTransformContext`: NULL outside a transformation.
pub(super) fn transform_context(ctx: &XPathContext) -> *mut _xsltTransformContext {
    ctx.func_lookup_data.cast()
}

/// `xsltGenericError(xsltGenericErrorContext, msg)`.
pub(super) fn generic_error(msg: &str) {
    crate::libxml2::xslt::errors::generic_error_msg(msg.as_bytes());
}

/// `xsltTransformError(tctxt, NULL, inst, msg)`.
pub(super) fn transform_error(tctxt: *mut _xsltTransformContext, inst: *mut _xmlNode, msg: &str) {
    crate::libxml2::xslt::errors::transform_error_msg(tctxt, ptr::null_mut(), inst, msg.as_bytes());
}

/// `bytes` as a C string: up to the first NUL, with one behind.
pub(super) fn c_string(bytes: &[u8]) -> Vec<u8> {
    let len = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    let mut out = Vec::with_capacity(len + 1);
    out.extend_from_slice(&bytes[..len]);
    out.push(0);
    out
}

/// A C string the callee allocated, copied and freed; `None` for NULL.
///
/// # Safety
///
/// `s` is NULL or a NUL-terminated string of the libxml2 allocator that
/// nobody else frees.
pub(super) unsafe fn take_c_string(s: *mut c_char) -> Option<Vec<u8>> {
    if s.is_null() {
        return None;
    }
    // SAFETY: per the contract.
    unsafe {
        let bytes = core::ffi::CStr::from_ptr(s).to_bytes().to_vec();
        crate::libxml2::abi::allocator::xmlFreeImpl(s.cast());
        Some(bytes)
    }
}

/// `xsltCreateRVT` and `xsltRegisterLocalRVT`: a document for the nodes a
/// function makes. It lives as long as the transformation (libxslt frees
/// it with the instruction or template that made it).
///
/// # Safety
///
/// `tctxt` is a live transformation.
pub(super) unsafe fn new_fragment(tctxt: *mut _xsltTransformContext) -> *mut _xmlDoc {
    // SAFETY: a new document, handed to the transformation, which frees it.
    unsafe {
        let doc = crate::libxml2::xml::tree::new_doc(ptr::null());
        crate::libxml2::xslt::documents::register_local_fragment(tctxt, doc);
        doc
    }
}

/// A text node of `content` in a fragment of its own, as the node-set a
/// function returns: `exsltStrReturnString`, and `exsltNodeSetFunction` of
/// a value that is none.
pub(super) fn text_node_set(ctx: &XPathContext, content: &[u8]) -> NodeSet {
    let tctxt = transform_context(ctx);
    let mut set = NodeSet::new();
    if tctxt.is_null() {
        return set;
    }
    let content = c_string(content);
    // SAFETY: `tctxt` is live while its XPath context evaluates; the text
    // node belongs to the fragment.
    unsafe {
        let doc = new_fragment(tctxt);
        if doc.is_null() {
            return set;
        }
        let text = crate::libxml2::abi::exports_tree::xmlNewTextLen(
            content.as_ptr(),
            c_int::try_from(content.len() - 1).unwrap_or(c_int::MAX),
        );
        if !text.is_null() {
            crate::libxml2::abi::exports_xml2::xmlAddChild(doc.cast(), text);
            set.push(text);
        }
    }
    set
}

/// Whether the node is a namespace node, which every evaluation copies:
/// `xmlXPathNodeSetContains` compares its element and its prefix.
pub(super) fn node_key(node: *mut _xmlNode) -> (usize, Option<Vec<u8>>) {
    use crate::libxml2::abi::structs::_xmlNs;
    use crate::libxml2::abi::types::xmlElementType::XML_NAMESPACE_DECL;
    // SAFETY: the nodes of a node-set are live; one of this type is an
    // xmlNs, whose `next` is the element it was taken from.
    unsafe {
        if !node.is_null() && (*node).type_ == XML_NAMESPACE_DECL as c_int {
            let ns = node.cast::<_xmlNs>();
            if !(*ns).next.is_null() {
                let prefix: *const xmlChar = (*ns).prefix;
                let prefix = if prefix.is_null() {
                    Vec::new()
                } else {
                    core::ffi::CStr::from_ptr(prefix.cast()).to_bytes().to_vec()
                };
                return ((*ns).next as usize, Some(prefix));
            }
        }
    }
    (node as usize, None)
}

/// Runs `eval` and gives the XPath context its state back, which an
/// evaluation that fails half way leaves where it was.
pub(super) fn with_state<R>(
    ctx: &mut XPathContext,
    eval: impl FnOnce(&mut XPathContext) -> R,
) -> R {
    let state = (
        ctx.document,
        ctx.context_node,
        ctx.context_position,
        ctx.context_size,
        ctx.proximity_position,
        ctx.recursion_depth,
    );
    let list = ctx.context_list.clone();
    let result = eval(ctx);
    (
        ctx.document,
        ctx.context_node,
        ctx.context_position,
        ctx.context_size,
        ctx.proximity_position,
        ctx.recursion_depth,
    ) = state;
    ctx.context_list = list;
    result
}

/// Raises the error of the evaluation of `expr` that just failed, as the
/// nested evaluation of a libexslt function does before the function goes
/// on.
pub(super) fn raise_failure(ctx: &mut XPathContext, expr: &str) {
    let tctxt = transform_context(ctx);
    if tctxt.is_null() {
        return;
    }
    // SAFETY: a live transformation and its XPath context.
    unsafe {
        let xpath = (*tctxt).xpathCtxt;
        if !xpath.is_null() {
            crate::libxml2::abi::exports_xml2::raise_internal_xpath_error(xpath, ctx, expr);
        }
    }
}
