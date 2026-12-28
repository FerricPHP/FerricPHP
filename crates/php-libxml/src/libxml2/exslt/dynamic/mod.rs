// Derived from libexslt (libxslt 1.1.45) dynamic.c, through libxml-rs 0.1.0-alpha.60 src/exslt/dynamic/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved. Authors: Mark Vakoc <mark_vakoc@jdedwards.com>, Thomas Broyer <tbroyer@ltgt.net>
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! `dyn:evaluate` and `dyn:map`: XPath expressions made at run time.

use core::ffi::CStr;
use core::ptr;

use super::stack::{
    arity, c_string, generic_error, new_fragment, node_set, raise_failure, silent,
    transform_context, transform_error, with_state,
};
use super::{register, ExsltFunction};
use crate::libxml2::abi::structs::{_xmlDoc, _xmlNode, _xmlNs};
use crate::libxml2::abi::types::xmlElementType::XML_NAMESPACE_DECL;
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::{number_to_string, NodeSet, XPathValue};

/// What `dyn:evaluate` adds to the recursion depth of its context: an
/// expression that evaluates itself ends with "Recursion limit exceeded".
const EVALUATE_DEPTH: u32 = 5;

/// `exsltDynEvaluateFunction`: an expression that fails is reported, and
/// the result is an empty node-set.
fn evaluate_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    if args.len() != 1 {
        transform_error(
            transform_context(ctx),
            ptr::null_mut(),
            &format!("dyn:evalute() : invalid number of args {}\n", args.len()),
        );
        return Err(silent());
    }
    let expr = args[0].as_string();
    if expr.is_empty() {
        return Ok(XPathValue::NodeSet(NodeSet::new()));
    }
    ctx.clear_error();
    let result = with_state(ctx, |ctx| {
        ctx.recursion_depth += EVALUATE_DEPTH;
        crate::libxml2::xml::xpath::evaluate_str(&expr, ctx)
    });
    Ok(match result {
        Some(mut value) => {
            crate::libxml2::xml::xpath::sort_result(&mut value);
            value
        }
        None => {
            raise_failure(ctx, &expr);
            generic_error(&format!(
                "dyn:evaluate() : unable to evaluate expression '{expr}'\n"
            ));
            XPathValue::NodeSet(NodeSet::new())
        }
    })
}

/// An `exsl:NAME` element holding `content`, for a value of `dyn:map` that
/// is no node-set.
///
/// # Safety
///
/// `container` is a live document.
unsafe fn value_element(container: *mut _xmlDoc, name: &CStr, content: &str) -> *mut _xmlNode {
    let content = c_string(content.as_bytes());
    // SAFETY: per the contract; the strings end in a NUL.
    unsafe {
        let node = crate::libxml2::abi::exports_tree::xmlNewTextChild(
            container.cast(),
            ptr::null_mut(),
            name.as_ptr().cast(),
            content.as_ptr(),
        );
        if !node.is_null() {
            (*node).ns = crate::libxml2::abi::exports_xml2::xmlNewNs(
                node,
                c"http://exslt.org/common".as_ptr().cast(),
                c"exsl".as_ptr().cast(),
            );
        }
        node
    }
}

/// The document of a node; of a namespace node, that of its element.
fn document_of(node: *mut _xmlNode) -> Option<*mut _xmlDoc> {
    // SAFETY: the nodes of a node-set are live; a namespace node's `next`
    // is the element it was taken from.
    unsafe {
        if (*node).type_ != XML_NAMESPACE_DECL as i32 {
            return Some((*node).doc);
        }
        let owner = (*node.cast::<_xmlNs>()).next.cast::<_xmlNode>();
        (!owner.is_null()).then(|| (*owner).doc)
    }
}

/// `exsltDynMapFunction`: the expression for each node of the node-set,
/// the node-sets joined, any other value as an `exsl:boolean`,
/// `exsl:number` or `exsl:string` element.
fn map_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 2, 2)?;
    let expr = args[1].as_string();
    let mut nodes = node_set(&args[0])?.clone();
    let mut out = NodeSet::new();
    let tctxt = transform_context(ctx);
    if tctxt.is_null() {
        transform_error(
            tctxt,
            ptr::null_mut(),
            "dyn:map : internal error tctxt == NULL\n",
        );
        return Ok(XPathValue::NodeSet(out));
    }
    if expr.is_empty() {
        return Ok(XPathValue::NodeSet(out));
    }
    let Ok(compiled) = crate::libxml2::xml::xpath::compile_result(&expr) else {
        ctx.clear_error();
        raise_failure(ctx, &expr);
        return Ok(XPathValue::NodeSet(out));
    };
    // SAFETY: the transformation is live.
    let container = unsafe { new_fragment(tctxt) };
    if container.is_null() {
        return Ok(XPathValue::NodeSet(out));
    }
    nodes.sort();
    let size = i32::try_from(nodes.len()).unwrap_or(i32::MAX);
    for (position, node) in (1..).zip(nodes.iter()) {
        let Some(doc) = document_of(node) else {
            generic_error(
                "Internal error in exsltDynMapFunction: Cannot retrieve the doc of a namespace \
                 node.\n",
            );
            continue;
        };
        ctx.clear_error();
        let value = with_state(ctx, |ctx| {
            ctx.context_size = size;
            ctx.context_position = position;
            ctx.proximity_position = position;
            ctx.context_node = node;
            ctx.document = doc;
            crate::libxml2::xml::xpath::evaluate(&compiled, ctx)
        });
        // SAFETY: the container is live.
        let node = unsafe {
            match value {
                None => {
                    raise_failure(ctx, &expr);
                    continue;
                }
                Some(XPathValue::NodeSet(set)) => {
                    out.extend(&set);
                    continue;
                }
                Some(XPathValue::External(_)) => continue,
                Some(XPathValue::Boolean(b)) => {
                    value_element(container, c"boolean", if b { "true" } else { "" })
                }
                Some(XPathValue::Number(n)) => {
                    value_element(container, c"number", &number_to_string(n))
                }
                Some(XPathValue::String(s)) => value_element(container, c"string", &s),
            }
        };
        if !node.is_null() {
            out.push(node);
        }
    }
    // xmlXPathNodeSetAdd takes a node once.
    out.sort();
    Ok(XPathValue::NodeSet(out))
}

/// `exsltDynRegister`.
pub fn register_all() {
    register("dyn:evaluate", evaluate_fn as ExsltFunction);
    register("dyn:map", map_fn as ExsltFunction);
}
