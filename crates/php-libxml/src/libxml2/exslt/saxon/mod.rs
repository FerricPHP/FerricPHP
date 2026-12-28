// Derived from libexslt (libxslt 1.1.45) saxon.c, through libxml-rs 0.1.0-alpha.60 src/exslt/saxon/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! The `saxon:` functions of libexslt: `expression`, `eval`, `evaluate`,
//! `line-number` and `systemId`.

use core::cell::RefCell;
use core::ffi::c_void;
use core::ptr;
use std::collections::HashMap;

use super::stack::{
    arity, raise_failure, silent, transform_context, transform_error, with_state,
    INVALID_EXPRESSION, INVALID_TYPE,
};
use super::{register, ExsltFunction};
use crate::libxml2::abi::structs::{_xmlNode, _xmlNs, _xsltTransformContext};
use crate::libxml2::abi::types::xmlElementType::{XML_ELEMENT_NODE, XML_NAMESPACE_DECL};
use crate::libxml2::xml::xpath::ast::CompiledExpr;
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::XPathValue;

thread_local! {
    /// The expressions `saxon:expression` compiled for each running
    /// transformation, by their text (the module's data, `exsltSaxonInit`).
    /// A value of type `external` points at one of them.
    static EXPRESSIONS: RefCell<HashMap<usize, HashMap<String, Box<CompiledExpr>>>> =
        RefCell::new(HashMap::new());
}

/// `exsltSaxonShutdown`: the transformation ends.
pub(crate) fn forget(tctxt: *const _xsltTransformContext) {
    // The thread's data may be gone when a process ends.
    let _ = EXPRESSIONS.try_with(|e| e.borrow_mut().remove(&(tctxt as usize)));
}

/// The compiled `text`, one for each text and transformation.
fn compiled(ctx: &mut XPathContext, text: &str) -> Result<*const CompiledExpr, String> {
    let key = transform_context(ctx) as usize;
    let known = EXPRESSIONS.with(|e| {
        e.borrow()
            .get(&key)
            .and_then(|m| m.get(text))
            .map(|c| ptr::from_ref::<CompiledExpr>(c))
    });
    if let Some(known) = known {
        return Ok(known);
    }
    let Ok(expr) = crate::libxml2::xml::xpath::compile_result(text) else {
        // xmlXPathCtxtCompile reports the error, then the function its own.
        ctx.clear_error();
        raise_failure(ctx, text);
        return Err(INVALID_EXPRESSION.to_string());
    };
    let expr = Box::new(expr);
    let found = ptr::from_ref::<CompiledExpr>(&expr);
    EXPRESSIONS.with(|e| {
        e.borrow_mut()
            .entry(key)
            .or_default()
            .insert(text.to_string(), expr);
    });
    Ok(found)
}

/// `saxon:expression(string)`.
fn expression_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    let expr = compiled(ctx, &args[0].as_string())?;
    Ok(XPathValue::External(expr.cast::<c_void>().cast_mut()))
}

/// Evaluates an expression of this transformation where the function was
/// called.
fn evaluate(ctx: &mut XPathContext, expr: *const c_void) -> Result<XPathValue, String> {
    let key = transform_context(ctx) as usize;
    // Only what expression_fn made is an expression of ours.
    let known = EXPRESSIONS.with(|e| {
        e.borrow().get(&key).is_some_and(|m| {
            m.values()
                .any(|c| ptr::eq(ptr::from_ref(&**c).cast(), expr))
        })
    });
    if !known {
        return Err(INVALID_TYPE.to_string());
    }
    // SAFETY: the box found above; it stays until the transformation ends.
    let expr = unsafe { &*expr.cast::<CompiledExpr>() };
    ctx.clear_error();
    let value = with_state(ctx, |ctx| crate::libxml2::xml::xpath::evaluate(expr, ctx));
    match value {
        Some(mut value) => {
            crate::libxml2::xml::xpath::sort_result(&mut value);
            Ok(value)
        }
        None => {
            raise_failure(ctx, "");
            Err(INVALID_EXPRESSION.to_string())
        }
    }
}

/// `saxon:eval(expression)`.
fn eval_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    match &args[0] {
        XPathValue::External(expr) => evaluate(ctx, *expr),
        _ => Err(INVALID_TYPE.to_string()),
    }
}

/// `saxon:evaluate(string)`: both in one.
fn evaluate_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    let expr = compiled(ctx, &args[0].as_string())?;
    evaluate(ctx, expr.cast())
}

/// `saxon:systemId()`: the URL of the context document.
fn system_id_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 0, 0)?;
    // SAFETY: the context's document is live, its URL NULL or a C string.
    let url = unsafe {
        if ctx.document.is_null() || (*ctx.document).URL.is_null() {
            String::new()
        } else {
            core::ffi::CStr::from_ptr((*ctx.document).URL.cast())
                .to_string_lossy()
                .into_owned()
        }
    };
    Ok(XPathValue::String(url))
}

/// `saxon:line-number(node-set?)`: the line of the first node.
fn line_number_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let mut cur: *mut _xmlNode = match args {
        [] => ctx.context_node,
        [XPathValue::NodeSet(set)] if !set.is_tree() => {
            let mut set = set.clone();
            set.sort();
            set.first().unwrap_or(ptr::null_mut())
        }
        [_] => {
            transform_error(
                transform_context(ctx),
                ptr::null_mut(),
                "saxon:line-number() : invalid arg expecting a node-set\n",
            );
            return Err(silent());
        }
        _ => {
            transform_error(
                transform_context(ctx),
                ptr::null_mut(),
                &format!(
                    "saxon:line-number() : invalid number of args {}\n",
                    args.len()
                ),
            );
            return Err(silent());
        }
    };
    // SAFETY: a node of the evaluation; a namespace node's `next` is the
    // element it was taken from.
    unsafe {
        if !cur.is_null() && (*cur).type_ == XML_NAMESPACE_DECL as i32 {
            cur = (*cur.cast::<_xmlNs>()).next.cast();
            if cur.is_null() || (*cur).type_ != XML_ELEMENT_NODE as i32 {
                super::stack::generic_error(
                    "Internal error in exsltSaxonLineNumberFunction: Cannot retrieve the doc of \
                     a namespace node.\n",
                );
                cur = ptr::null_mut();
            }
        }
    }
    if cur.is_null() {
        return Ok(XPathValue::Number(-1.0));
    }
    // SAFETY: a live node.
    #[allow(unused_unsafe)]
    let line = unsafe { crate::libxml2::abi::exports_xml2::xmlGetLineNo(cur) };
    #[allow(clippy::cast_precision_loss)]
    Ok(XPathValue::Number(line as f64))
}

/// `exsltSaxonRegister`.
pub fn register_all() {
    register("saxon:expression", expression_fn as ExsltFunction);
    register("saxon:eval", eval_fn as ExsltFunction);
    register("saxon:evaluate", evaluate_fn as ExsltFunction);
    register("saxon:line-number", line_number_fn as ExsltFunction);
    register("saxon:systemId", system_id_fn as ExsltFunction);
}
