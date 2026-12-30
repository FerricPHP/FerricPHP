// Derived from libxml2 2.15.3 xpath.c, through libxml-rs 0.1.0-alpha.60 src/xml/xpath/eval.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XPath 1.0 Evaluation Engine (§25).
//!
//! Evaluates compiled XPath expressions against XML trees using the
//! internal Rust representation.
//!
//! # UPSTREAM-PARITY
//!
//! Full XPath 1.0 evaluation semantics: location paths, axes, node tests,
//! predicates, functions, operators, type conversions, comparison semantics.
//!
//! # Courts
//!
//! XPATH-EVAL-*
//!
//! # Upstream contract
//!
//! Mirrors the evaluation core of upstream `xpath.c`
//! (`SRC-LIBXML2-2.15.0-XPATH-C`, parity target libxml2 2.15.3 oracle):
//! xmlXPathEvalExpr semantics for location paths, predicates, operators,
//! type conversions and comparison rules.
//!
//! # Conceptual behavior
//!
//! Walks the AST with an explicit recursion guard (`push_recursion` /
//! `pop_recursion`). Absolute paths start at the document node (the
//! `_xmlDoc` cast to `_xmlNode`, type 9), NOT at the root element — the
//! R-000102 fix that aligns `/` with XPath 1.0. Predicates are evaluated
//! per-step with live context position/size, counted in the order of the
//! axis; node-sets are deduplicated in document order.
//!
//! An expression is evaluated as what its place asks for: `eval_bool`,
//! `eval_num` and `eval_str` beside `eval`, as xpath.c has
//! `xmlXPathCompOpEvalToBoolean`. A path without predicates needs no
//! node-set for it: it is walked, one step inside the other, until the
//! question is answered (see `Walk` in ast.rs for which paths can be walked
//! for what). A string is borrowed from the tree while no other code runs.
//!
//! # Ownership & safety invariants
//!
//! Evaluation borrows the tree and the context: node-sets hold borrowed
//! `_xmlNode` pointers that stay valid while the document lives; the
//! engine never frees tree nodes. Values returned to the C ABI are
//! converted in exports.rs and owned by the `_xmlXPathObject`. Context
//! mutation is confined to the evaluation call (no global state).
//!
//! # Historical quirks & epochs
//!
//! R-000102: absolute paths originally evaluated from the root element
//! (candidate bug) and were fixed to the document node. R-000159:
//! `//book[position() <= 2]` matched one extra node until the predicate
//! context-size semantics were aligned with the oracle. Both were sealed
//! during the 11.1 XPath closure against the 2.15.3 oracle.
//!
//! # Deliberate oddities
//!
//! The engine evaluates predicates eagerly per step (upstream
//! xmlXPathCompOpEval style) rather than collecting then filtering —
//! position()/last() depend on that order, so it is deliberate.
//!
//! # Proving courts
//!
//! XPATH-EVAL-* and the XPATH differential probes compare evaluation
//! results byte-identical against the oracle; the XSLT courts
//! (CLI-XSLTPROC-*) run compiled templates through this engine.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not defer predicate evaluation to a post-filter pass: position() /
//! last() are order-sensitive (R-000159). Do not drop the recursion
//! guard, and do not evaluate absolute paths from the root element
//! (R-000102) — both are observable through xmlXPathEval results.

use crate::libxml2::abi::structs::_xmlNode;
use crate::libxml2::xml::xpath::ast::{Axis, BinaryOp, Expr, Path, PathStart, Step, Walk};
use crate::libxml2::xml::xpath::axes::{self, StepTest};
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::exports::{node_local_name, node_namespace_uri, node_qname};
use crate::libxml2::xml::xpath::functions::{self, CoreFn};
use crate::libxml2::xml::xpath::parser_context::{
    free_parser_context, new_parser_context, value_pop, value_push,
};
use crate::libxml2::xml::xpath::types::{
    node_number, node_str, number_to_string, string_to_number, NodeSet, XPathNode, XPathValue,
};
use core::ffi::c_void;
use std::borrow::Cow;
use std::collections::HashSet;
use std::os::raw::c_int;

// ═══════════════════════════════════════════════════════════════════════════════
// Evaluation
// ═══════════════════════════════════════════════════════════════════════════════

/// Evaluate an XPath expression in the given context.
pub fn eval(ctx: &mut XPathContext, expr: &Expr) -> Result<XPathValue, String> {
    level(ctx, |ctx| value(ctx, expr))
}

/// [`eval`] as `boolean()` gives it.
pub fn eval_bool(ctx: &mut XPathContext, expr: &Expr) -> Result<bool, String> {
    level(ctx, |ctx| boolean(ctx, expr))
}

/// [`eval`] as `number()` gives it.
pub fn eval_num(ctx: &mut XPathContext, expr: &Expr) -> Result<f64, String> {
    level(ctx, |ctx| number(ctx, expr))
}

/// [`eval`] as `string()` gives it. The string may be borrowed from the
/// tree: the caller is done with it, or copies it, before anything runs
/// that can change the tree (another evaluation may call an extension
/// function).
pub fn eval_str<'e>(ctx: &mut XPathContext, expr: &'e Expr) -> Result<Cow<'e, str>, String> {
    level(ctx, |ctx| string(ctx, expr))
}

/// Run `f` one level of recursion further in.
#[inline]
fn level<T>(
    ctx: &mut XPathContext,
    f: impl FnOnce(&mut XPathContext) -> Result<T, String>,
) -> Result<T, String> {
    ctx.push_recursion()?;
    let result = f(ctx);
    ctx.pop_recursion();
    result
}

#[cold]
fn invalid_type() -> String {
    "Invalid type".to_owned()
}

/// The type an expression has whatever the context, if it is not a node-set
/// or unknown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Type {
    Boolean,
    Number,
    String,
}

const fn type_of(expr: &Expr) -> Option<Type> {
    match expr {
        Expr::BooleanLiteral(_) => Some(Type::Boolean),
        Expr::NumberLiteral(_) | Expr::UnaryMinus(_) => Some(Type::Number),
        Expr::StringLiteral(_) => Some(Type::String),
        Expr::BinaryOp { op, .. } => Some(match op {
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => {
                Type::Number
            }
            _ => Type::Boolean,
        }),
        Expr::CoreCall(CoreFn::Id, _) => None,
        Expr::CoreCall(func, _) => Some(if func.gives_boolean() {
            Type::Boolean
        } else if func.gives_number() {
            Type::Number
        } else {
            Type::String
        }),
        _ => None,
    }
}

fn value(ctx: &mut XPathContext, expr: &Expr) -> Result<XPathValue, String> {
    match type_of(expr) {
        Some(Type::Boolean) => return boolean(ctx, expr).map(XPathValue::Boolean),
        Some(Type::Number) => return number(ctx, expr).map(XPathValue::Number),
        Some(Type::String) => {
            return string(ctx, expr).map(|s| XPathValue::String(s.into_owned()));
        }
        None => {}
    }
    match expr {
        Expr::Path(path) => eval_path(ctx, path).map(XPathValue::NodeSet),
        Expr::Filter(primary, predicates) => {
            eval_filter(ctx, primary, predicates).map(XPathValue::NodeSet)
        }
        Expr::Union(left, right) => eval_union(ctx, left, right).map(XPathValue::NodeSet),
        Expr::Variable(name) => eval_variable(ctx, name),
        Expr::FunctionCall { name, args } => eval_function_call(ctx, name, args),
        Expr::CoreCall(_, args) => eval_id(ctx, args),
        // Every compiled expression is lowered, which leaves none of the
        // parser's path nodes, and the others have a type.
        _ => Err("Invalid expression".to_owned()),
    }
}

/// The arguments of a function called with the wrong number of them: they
/// are evaluated before the function looks at how many there are.
#[cold]
#[inline(never)]
fn wrong_arity(ctx: &mut XPathContext, args: &[Expr]) -> String {
    for arg in args {
        if let Err(message) = eval(ctx, arg) {
            return message;
        }
    }
    "Invalid number of arguments".to_owned()
}

/// `id(object)` (xmlXPathIdFunction): the names are those in the string
/// value of each node of a node-set, or in the string of anything else.
fn eval_id(ctx: &mut XPathContext, args: &[Expr]) -> Result<XPathValue, String> {
    let [arg] = args else {
        return Err(wrong_arity(ctx, args));
    };
    let arg = eval(ctx, arg)?;
    let mut found = NodeSet::new();
    let doc = ctx.document;
    if !doc.is_null() {
        // SAFETY: the document and the nodes of the argument are live, and
        // nothing runs that changes them.
        unsafe {
            match &arg {
                XPathValue::NodeSet(set) => {
                    for node in set.iter() {
                        functions::elements_by_ids(doc, &node_str(node), &mut found);
                    }
                }
                other => functions::elements_by_ids(doc, &other.as_string(), &mut found),
            }
        }
    }
    found.sort();
    Ok(XPathValue::NodeSet(found))
}

// ═══════════════════════════════════════════════════════════════════════════════
// Values of a given type
// ═══════════════════════════════════════════════════════════════════════════════

fn boolean(ctx: &mut XPathContext, expr: &Expr) -> Result<bool, String> {
    match expr {
        Expr::BooleanLiteral(b) => Ok(*b),
        // The right side is not evaluated when the left one settles it.
        Expr::BinaryOp {
            op: BinaryOp::Or,
            left,
            right,
        } => Ok(eval_bool(ctx, left)? || eval_bool(ctx, right)?),
        Expr::BinaryOp {
            op: BinaryOp::And,
            left,
            right,
        } => Ok(eval_bool(ctx, left)? && eval_bool(ctx, right)?),
        Expr::BinaryOp { op, left, right } if type_of(expr) == Some(Type::Boolean) => {
            compare(ctx, *op, left, right)
        }
        Expr::Path(path) if path.walk != Walk::No => walk_path(ctx, path, &mut |_| true),
        Expr::Path(path) => Ok(!eval_path(ctx, path)?.is_empty()),
        Expr::CoreCall(func, args) if func.gives_boolean() => core_boolean(ctx, *func, args),
        _ => match type_of(expr) {
            Some(Type::Number) => {
                let n = number(ctx, expr)?;
                Ok(n != 0.0 && !n.is_nan())
            }
            Some(Type::String) => Ok(!string(ctx, expr)?.is_empty()),
            _ => Ok(value(ctx, expr)?.as_boolean()),
        },
    }
}

fn core_boolean(ctx: &mut XPathContext, func: CoreFn, args: &[Expr]) -> Result<bool, String> {
    if !func.takes(args.len()) {
        return Err(wrong_arity(ctx, args));
    }
    match func {
        CoreFn::True => Ok(true),
        CoreFn::Not => Ok(!eval_bool(ctx, &args[0])?),
        CoreFn::Boolean => eval_bool(ctx, &args[0]),
        CoreFn::Contains => {
            let (text, part) = two_strings(ctx, args)?;
            Ok(text.contains(&*part))
        }
        CoreFn::StartsWith => {
            let (text, part) = two_strings(ctx, args)?;
            Ok(text.starts_with(&*part))
        }
        CoreFn::Lang => {
            let lang = eval_str(ctx, &args[0])?;
            // SAFETY: the context node is NULL or live.
            Ok(unsafe { functions::lang(ctx.context_node, &lang) })
        }
        _ => Ok(false),
    }
}

fn number(ctx: &mut XPathContext, expr: &Expr) -> Result<f64, String> {
    match expr {
        Expr::NumberLiteral(n) => Ok(*n),
        Expr::UnaryMinus(e) => Ok(-eval_num(ctx, e)?),
        Expr::BinaryOp { op, left, right } if type_of(expr) == Some(Type::Number) => {
            let left = eval_num(ctx, left)?;
            let right = eval_num(ctx, right)?;
            Ok(match op {
                BinaryOp::Add => left + right,
                BinaryOp::Sub => left - right,
                BinaryOp::Mul => left * right,
                BinaryOp::Div => left / right,
                _ => left % right,
            })
        }
        Expr::Path(path) => Ok(first_node(ctx, path)?.map_or(f64::NAN, node_number)),
        Expr::CoreCall(func, args) if func.gives_number() => core_number(ctx, *func, args),
        _ => match type_of(expr) {
            Some(Type::Boolean) => Ok(f64::from(u8::from(boolean(ctx, expr)?))),
            Some(Type::String) => Ok(string_to_number(&string(ctx, expr)?)),
            _ => match value(ctx, expr)? {
                XPathValue::NodeSet(mut set) => {
                    set.sort();
                    Ok(set.first().map_or(f64::NAN, node_number))
                }
                other => Ok(other.as_number()),
            },
        },
    }
}

fn core_number(ctx: &mut XPathContext, func: CoreFn, args: &[Expr]) -> Result<f64, String> {
    if !func.takes(args.len()) {
        return Err(wrong_arity(ctx, args));
    }
    match func {
        // 2.9.14 xmlXPathLastFunction, xmlXPathPositionFunction: a context
        // without a list (below 0, as xmlXPathNewContext leaves it) is
        // XPATH_INVALID_CTXT_SIZE and XPATH_INVALID_CTXT_POSITION.
        CoreFn::Last if ctx.last() < 0 => Err("Invalid context size".to_owned()),
        CoreFn::Last => Ok(f64::from(ctx.last())),
        CoreFn::Position if ctx.position() < 0 => Err("Invalid context position".to_owned()),
        CoreFn::Position => Ok(f64::from(ctx.position())),
        CoreFn::Count => match &args[0] {
            Expr::Path(path) if matches!(path.walk, Walk::Document | Walk::Reverse) => {
                let mut count = 0_u32;
                walk_path(ctx, path, &mut |_| {
                    count += 1;
                    false
                })?;
                Ok(f64::from(count))
            }
            arg => Ok(node_set(ctx, arg)?.len() as f64),
        },
        CoreFn::Sum => {
            let mut sum = 0.0;
            for node in node_set(ctx, &args[0])?.iter() {
                sum += node_number(node);
            }
            Ok(sum)
        }
        CoreFn::StringLength => Ok(functions::string_length(&optional_string(ctx, args)?)),
        CoreFn::Number => match args {
            [] => Ok(node_number(ctx.context_node)),
            _ => eval_num(ctx, &args[0]),
        },
        CoreFn::Floor => Ok(eval_num(ctx, &args[0])?.floor()),
        CoreFn::Ceiling => Ok(eval_num(ctx, &args[0])?.ceil()),
        _ => Ok(functions::round(eval_num(ctx, &args[0])?)),
    }
}

fn string<'e>(ctx: &mut XPathContext, expr: &'e Expr) -> Result<Cow<'e, str>, String> {
    match expr {
        Expr::StringLiteral(s) => Ok(Cow::Borrowed(s.as_str())),
        // SAFETY: a live node; eval_str's caller keeps the string only
        // while the tree stays as it is.
        Expr::Path(path) => {
            Ok(first_node(ctx, path)?.map_or(Cow::Borrowed(""), |node| unsafe { node_str(node) }))
        }
        Expr::CoreCall(func, args) if type_of(expr) == Some(Type::String) => {
            core_string(ctx, *func, args)
        }
        _ => match type_of(expr) {
            Some(Type::Boolean) => Ok(Cow::Borrowed(if boolean(ctx, expr)? {
                "true"
            } else {
                "false"
            })),
            Some(Type::Number) => Ok(Cow::Owned(number_to_string(number(ctx, expr)?))),
            _ => Ok(match value(ctx, expr)? {
                XPathValue::String(s) => Cow::Owned(s),
                XPathValue::NodeSet(mut set) => {
                    set.sort();
                    // SAFETY: as above.
                    set.first()
                        .map_or(Cow::Borrowed(""), |node| unsafe { node_str(node) })
                }
                other => Cow::Owned(other.as_string()),
            }),
        },
    }
}

fn core_string<'e>(
    ctx: &mut XPathContext,
    func: CoreFn,
    args: &'e [Expr],
) -> Result<Cow<'e, str>, String> {
    if !func.takes(args.len()) {
        return Err(wrong_arity(ctx, args));
    }
    match func {
        CoreFn::Concat => {
            let mut all = String::new();
            for arg in args {
                all.push_str(&eval_str(ctx, arg)?);
            }
            Ok(Cow::Owned(all))
        }
        CoreFn::SubstringBefore => {
            let (text, part) = two_strings(ctx, args)?;
            let end = text.find(&*part).unwrap_or(0);
            Ok(slice(text, 0, end))
        }
        CoreFn::SubstringAfter => {
            let (text, part) = two_strings(ctx, args)?;
            let start = text.find(&*part).map_or(text.len(), |at| at + part.len());
            let end = text.len();
            Ok(slice(text, start, end))
        }
        CoreFn::Substring => {
            let text = string_before(ctx, &args[0], &args[1..])?;
            let start = eval_num(ctx, &args[1])?;
            let length = match args.get(2) {
                Some(length) => Some(eval_num(ctx, length)?),
                None => None,
            };
            Ok(match text {
                Cow::Borrowed(text) => Cow::Borrowed(functions::substring(text, start, length)),
                Cow::Owned(text) => {
                    Cow::Owned(functions::substring(&text, start, length).to_owned())
                }
            })
        }
        CoreFn::NormalizeSpace => Ok(match optional_string(ctx, args)? {
            Cow::Borrowed(text) => functions::normalize_space(text),
            Cow::Owned(text) => Cow::Owned(functions::normalize_space(&text).into_owned()),
        }),
        CoreFn::Translate => {
            let text = string_before(ctx, &args[0], &args[1..])?;
            let from = string_before(ctx, &args[1], &args[2..])?;
            let to = eval_str(ctx, &args[2])?;
            Ok(Cow::Owned(functions::translate(&text, &from, &to)))
        }
        CoreFn::LocalName | CoreFn::NamespaceUri | CoreFn::Name => {
            let node = match args.first() {
                None => ctx.context_node,
                Some(Expr::Path(path)) => first_node(ctx, path)?.unwrap_or(std::ptr::null_mut()),
                Some(arg) => node_set(ctx, arg)?.first().unwrap_or(std::ptr::null_mut()),
            };
            // SAFETY: NULL or a live node, whose name stays as eval_str's
            // caller is told.
            Ok(unsafe {
                match func {
                    CoreFn::LocalName => node_local_name(node),
                    CoreFn::NamespaceUri => node_namespace_uri(node),
                    _ => node_qname(node),
                }
            })
        }
        _ => optional_string(ctx, args),
    }
}

/// The argument of `string()`, `string-length()` or `normalize-space()`:
/// the string value of the context node when there is none.
fn optional_string<'e>(ctx: &mut XPathContext, args: &'e [Expr]) -> Result<Cow<'e, str>, String> {
    match args.first() {
        // SAFETY: the context node is NULL or live; see eval_str for how
        // long the string is kept.
        None => Ok(unsafe { node_str(ctx.context_node) }),
        Some(arg) => eval_str(ctx, arg),
    }
}

/// The string of an argument that is needed after `rest` are evaluated: a
/// copy, unless evaluating those runs no code but the evaluator's.
fn string_before<'e>(
    ctx: &mut XPathContext,
    arg: &'e Expr,
    rest: &[Expr],
) -> Result<Cow<'e, str>, String> {
    let quiet = rest.iter().all(|e| match e {
        Expr::StringLiteral(_) | Expr::NumberLiteral(_) => true,
        Expr::Path(path) => path.walk != Walk::No,
        _ => false,
    });
    let text = eval_str(ctx, arg)?;
    Ok(if quiet {
        text
    } else {
        Cow::Owned(text.into_owned())
    })
}

/// The strings of the two arguments of a function.
fn two_strings<'e>(
    ctx: &mut XPathContext,
    args: &'e [Expr],
) -> Result<(Cow<'e, str>, Cow<'e, str>), String> {
    let first = string_before(ctx, &args[0], &args[1..])?;
    let second = eval_str(ctx, &args[1])?;
    Ok((first, second))
}

/// The part of a string from `start` to `end`.
fn slice(text: Cow<'_, str>, start: usize, end: usize) -> Cow<'_, str> {
    match text {
        Cow::Borrowed(text) => Cow::Borrowed(&text[start..end]),
        Cow::Owned(text) => Cow::Owned(text[start..end].to_owned()),
    }
}

/// An argument that has to be a node-set, of which a result tree fragment
/// is one here (`count()`, `sum()`, `name()`): anything else is
/// XPATH_INVALID_TYPE.
fn node_set(ctx: &mut XPathContext, expr: &Expr) -> Result<NodeSet, String> {
    match eval(ctx, expr)? {
        XPathValue::NodeSet(mut set) => {
            set.sort();
            Ok(set)
        }
        _ => Err(invalid_type()),
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Location Path Evaluation
// ═══════════════════════════════════════════════════════════════════════════════

/// Whether the steps of a path fit under the recursion limit: C goes one
/// level further in for each.
fn check_depth(ctx: &XPathContext, path: &Path) -> Result<(), String> {
    if ctx.recursion_depth.saturating_add(path.depth) > 1000 {
        return Err("Recursion limit exceeded".to_owned());
    }
    Ok(())
}

/// Call `f` for each node a path without predicates leads to, until one
/// call returns true, and give whether one did.
fn walk_path<F: FnMut(*mut _xmlNode) -> bool>(
    ctx: &XPathContext,
    path: &Path,
    f: &mut F,
) -> Result<bool, String> {
    check_depth(ctx, path)?;
    // A prefix without a binding is an error also in a step that no node
    // comes to.
    for step in &path.steps {
        StepTest::new(step, &ctx.namespaces)?;
    }
    let start = match path.start {
        PathStart::Root => ctx.document.cast::<_xmlNode>(),
        _ => ctx.context_node,
    };
    if start.is_null() {
        return Ok(false);
    }
    // SAFETY: the context node and document are live, and `f` is a closure
    // of this file, none of which changes the tree.
    Ok(unsafe { walk_steps(ctx, start, &path.steps, f) })
}

unsafe fn walk_steps<F: FnMut(*mut _xmlNode) -> bool>(
    ctx: &XPathContext,
    node: *mut _xmlNode,
    steps: &[Step],
    f: &mut F,
) -> bool {
    let Some((step, rest)) = steps.split_first() else {
        return f(node);
    };
    // walk_path has seen every prefix bound.
    let Ok(test) = StepTest::new(step, &ctx.namespaces) else {
        return false;
    };
    // SAFETY: the caller has a live node.
    unsafe {
        if rest.is_empty() {
            axes::visit(node, ctx.document, step.axis, &mut |n| {
                test.matches(n) && f(n)
            })
        } else {
            axes::visit(node, ctx.document, step.axis, &mut |n| {
                test.matches(n) && walk_steps(ctx, n, rest, f)
            })
        }
    }
}

/// The first node of a path in document order.
fn first_node(ctx: &mut XPathContext, path: &Path) -> Result<Option<*mut _xmlNode>, String> {
    if path.walk == Walk::Document {
        let mut first = None;
        walk_path(ctx, path, &mut |node| {
            first = Some(node);
            true
        })?;
        return Ok(first);
    }
    let mut set = eval_path(ctx, path)?;
    set.sort();
    Ok(set.first())
}

/// Evaluate a location path.
fn eval_path(ctx: &mut XPathContext, path: &Path) -> Result<NodeSet, String> {
    if matches!(path.walk, Walk::Document | Walk::Reverse) {
        let mut set = NodeSet::new();
        let nodes = set.nodes_mut();
        walk_path(ctx, path, &mut |node| {
            nodes.push(XPathNode(node));
            false
        })?;
        if path.walk == Walk::Reverse {
            nodes.reverse();
        }
        set.set_ordered(true);
        return Ok(set);
    }
    check_depth(ctx, path)?;
    let start = match &path.start {
        PathStart::Context => ctx.context_node,
        // The document node is the _xmlDoc cast to _xmlNode (type 9). It is
        // what `/` selects, not the root element.
        PathStart::Root => ctx.document.cast::<_xmlNode>(),
        PathStart::Value(_) => std::ptr::null_mut(),
    };
    let mut set = match &path.start {
        // UPSTREAM-PARITY (xpath.c xmlXPathCompOpEval, FilterExpr '/'
        // RelativeLocationPath): a left operand that is no node-set
        // (`1/b`) is XPATH_INVALID_TYPE.
        PathStart::Value(expr) => match eval(ctx, expr)? {
            XPathValue::NodeSet(set) if !set.is_tree() => set,
            _ => return Err(invalid_type()),
        },
        _ if start.is_null() => NodeSet::new(),
        _ => NodeSet::singleton(start),
    };
    for step in &path.steps {
        set = eval_step(ctx, &set, step)?;
    }
    Ok(set)
}

/// Evaluate one step from each node of `from`: the nodes of the axis that
/// pass the test, less those a predicate rejects. The predicates count
/// positions in the order of the axis, for each node of `from` anew.
fn eval_step(ctx: &mut XPathContext, from: &NodeSet, step: &Step) -> Result<NodeSet, String> {
    let mut result = NodeSet::new();
    if step.predicates.is_empty() {
        let test = StepTest::new(step, &ctx.namespaces)?;
        for node in from.iter() {
            collect(ctx, node, step.axis, &test, usize::MAX, &mut result);
        }
        put_in_order(&mut result, from.len(), step.axis);
        return Ok(result);
    }
    // Looked up once more for each node: a predicate may call code that
    // registers namespaces.
    StepTest::new(step, &ctx.namespaces)?;
    // `[2]` needs no more than two nodes.
    let limit = match &step.predicates[0] {
        Expr::NumberLiteral(n) => position(*n).unwrap_or(0),
        _ => usize::MAX,
    };
    let mut found = NodeSet::new();
    for node in from.iter() {
        found.nodes_mut().clear();
        let test = StepTest::new(step, &ctx.namespaces)?;
        collect(ctx, node, step.axis, &test, limit, &mut found);
        for predicate in &step.predicates {
            filter(ctx, &mut found, predicate)?;
        }
        if from.len() == 1 {
            result = found;
            break;
        }
        result.nodes_mut().extend_from_slice(found.nodes_mut());
    }
    put_in_order(&mut result, from.len(), step.axis);
    Ok(result)
}

/// Append at most `limit` nodes of the axis of `node` that pass `test`, in
/// the order of the axis.
fn collect(
    ctx: &XPathContext,
    node: *mut _xmlNode,
    axis: Axis,
    test: &StepTest<'_>,
    limit: usize,
    result: &mut NodeSet,
) {
    if node.is_null() || limit == 0 {
        return;
    }
    // SAFETY: the node is live, and nothing here changes the tree.
    unsafe {
        if axis == Axis::Namespace {
            axes::namespace_axis(node, test, result);
            return;
        }
        let nodes = result.nodes_mut();
        let full = nodes.len().saturating_add(limit);
        axes::visit(node, ctx.document, axis, &mut |n| {
            if test.matches(n) {
                nodes.push(XPathNode(n));
            }
            nodes.len() >= full
        });
    }
}

/// Put what a step gave for `contexts` nodes in document order, each node
/// once.
fn put_in_order(result: &mut NodeSet, contexts: usize, axis: Axis) {
    if contexts <= 1 && axis != Axis::Namespace {
        if axes::is_reverse(axis) {
            result.nodes_mut().reverse();
        }
        result.set_ordered(true);
    } else {
        result.set_ordered(false);
        result.sort();
    }
}

/// The position a number stands for as a predicate, if it can be one.
fn position(n: f64) -> Option<usize> {
    (n >= 1.0 && n <= f64::from(i32::MAX) && n.fract() == 0.0).then_some(n as usize)
}

/// Keep the nodes for which `predicate` holds (xpath.c
/// `xmlXPathNodeSetFilter`), each being the context node at its position in
/// the set, with its document as the document.
fn filter(ctx: &mut XPathContext, set: &mut NodeSet, predicate: &Expr) -> Result<(), String> {
    let len = set.len();
    let only = match predicate {
        Expr::NumberLiteral(n) => Some(position(*n).filter(|&p| p <= len)),
        Expr::CoreCall(CoreFn::Last, args) if args.is_empty() => Some((len > 0).then_some(len)),
        _ => None,
    };
    if let Some(only) = only {
        let nodes = set.nodes_mut();
        match only {
            Some(position) => {
                nodes.swap(0, position - 1);
                nodes.truncate(1);
            }
            None => nodes.clear(),
        }
        return Ok(());
    }
    let saved = (
        ctx.context_node,
        ctx.document,
        ctx.context_position,
        ctx.proximity_position,
        ctx.context_size,
    );
    let size = i32::try_from(len).unwrap_or(i32::MAX);
    let mut kept = 0;
    let mut result = Ok(());
    for index in 0..len {
        let Some(node) = set.get(index) else {
            break;
        };
        let position = i32::try_from(index + 1).unwrap_or(i32::MAX);
        ctx.context_node = node;
        ctx.context_position = position;
        ctx.proximity_position = position;
        ctx.context_size = size;
        // SAFETY: a live node, or a namespace, which has no document.
        unsafe {
            if !node.is_null() && (*node).type_ != 18 && !(*node).doc.is_null() {
                ctx.document = (*node).doc;
            }
        }
        match level(ctx, |ctx| holds_at(ctx, predicate, position)) {
            Ok(true) => {
                set.nodes_mut().swap(kept, index);
                kept += 1;
            }
            Ok(false) => {}
            Err(message) => {
                result = Err(message);
                break;
            }
        }
    }
    (
        ctx.context_node,
        ctx.document,
        ctx.context_position,
        ctx.proximity_position,
        ctx.context_size,
    ) = saved;
    set.nodes_mut().truncate(kept);
    result
}

/// `xmlXPathEvaluatePredicateResult`: a number is compared with the
/// position, anything else is taken as a boolean.
pub fn holds_at(ctx: &mut XPathContext, predicate: &Expr, position: i32) -> Result<bool, String> {
    if type_of(predicate) == Some(Type::Number) {
        return Ok(number(ctx, predicate)? == f64::from(position));
    }
    match predicate {
        Expr::Variable(_) | Expr::FunctionCall { .. } => Ok(match value(ctx, predicate)? {
            XPathValue::Number(n) => n == f64::from(position),
            other => other.as_boolean(),
        }),
        _ => boolean(ctx, predicate),
    }
}

/// Evaluate a filter expression: `primary[pred1][pred2]`.
fn eval_filter(
    ctx: &mut XPathContext,
    primary: &Expr,
    predicates: &[Expr],
) -> Result<NodeSet, String> {
    // XPATH_OP_FILTER: CHECK_TYPE0(XPATH_NODESET).
    let mut set = match eval(ctx, primary)? {
        XPathValue::NodeSet(set) if !set.is_tree() => set,
        _ => return Err(invalid_type()),
    };
    set.sort();
    for predicate in predicates {
        filter(ctx, &mut set, predicate)?;
    }
    Ok(set)
}

/// Evaluate a union expression: `left | right`.
fn eval_union(ctx: &mut XPathContext, left: &Expr, right: &Expr) -> Result<NodeSet, String> {
    // UPSTREAM-PARITY (xpath.c xmlXPathUnionExpr): a union of what are no
    // node-sets (`1 | 2`) is XPATH_INVALID_TYPE.
    let left = eval(ctx, left)?;
    let right = eval(ctx, right)?;
    match (left, right) {
        (XPathValue::NodeSet(mut left), XPathValue::NodeSet(right))
            if !left.is_tree() && !right.is_tree() =>
        {
            left.extend(&right);
            left.sort();
            Ok(left)
        }
        _ => Err(invalid_type()),
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Variable / Function Call Evaluation
// ═══════════════════════════════════════════════════════════════════════════════

/// Evaluate a variable reference, as 2.9.14's XPATH_OP_VARIABLE: a
/// prefix bound to nothing fails first, then the variable is looked up by
/// its expanded name: in a transformation through libxslt's lookup
/// (xsltXPathVariableLookup, which reports an undeclared one), elsewhere
/// among the registered variables; one not found is "Undefined variable".
fn eval_variable(ctx: &mut XPathContext, name: &str) -> Result<XPathValue, String> {
    let (prefix, local) = match name.split_once(':') {
        Some((p, l)) => (Some(p), l),
        None => (None, name),
    };
    let uri = match prefix {
        Some("xml") => Some("http://www.w3.org/XML/1998/namespace".to_owned()),
        Some(p) => match ctx.resolve_namespace(p) {
            Some(uri) => Some(uri),
            None => return Err(format!("variable {local} bound to undefined prefix {p}")),
        },
        None => None,
    };
    if !ctx.xslt_ctxt.is_null() {
        // SAFETY: xslt_ctxt is the live transformation that owns ctx.
        let found = unsafe {
            crate::libxml2::xslt::variables::runtime::xpath_variable_lookup(
                ctx.xslt_ctxt.cast(),
                local.as_bytes(),
                uri.as_deref().map(str::as_bytes),
            )
        };
        return found.ok_or_else(|| "Undefined variable".to_owned());
    }
    let key = match &uri {
        Some(uri) => format!("{{{uri}}}{local}"),
        None => local.to_owned(),
    };
    ctx.resolve_variable_ns(&key, local, uri.as_deref())
        .ok_or_else(|| "Undefined variable".to_owned())
}

/// Resolve a function-call name to the qualified `{URI}local` key used by
/// `xmlXPathRegisterFuncNS`. Unprefixed names stay as-is; a `prefix:local`
/// name is expanded using the context's registered namespace map. Returns
/// `None` when the prefix is undeclared or the name is unprefixed.
fn resolve_function_qualified_name(ctx: &XPathContext, name: &str) -> Option<String> {
    let (prefix, local) = name.split_once(':')?;
    let uri = ctx.namespaces.get(prefix)?;
    Some(format!("{{{}}}{}", uri, local))
}

/// Evaluate a function call.
fn eval_function_call(
    ctx: &mut XPathContext,
    name: &str,
    args: &[Expr],
) -> Result<XPathValue, String> {
    // Evaluate arguments first
    let mut evaluated_args = Vec::with_capacity(args.len());
    for arg in args {
        evaluated_args.push(eval(ctx, arg)?);
    }

    // Look up the function. Namespaced function calls (nokogiri's
    // `nokogiri-builtin:css-class` registered via xmlXPathRegisterFuncNS with
    // URI `https://www.nokogiri.org/default_ns/ruby/builtins`) are stored under
    // the `{URI}local` qualified key. The raw name (e.g. `exsl:node-set`) is
    // tried first so the XSLT function_lookup closure (which splits on ':') and
    // prefix-string-registered functions resolve; the qualified key falls back.
    //
    // UPSTREAM-PARITY (functions.c xsltXPathFunctionLookup): for a PREFIXED
    // call whose prefix is declared, the per-context extension registry is
    // consulted BEFORE the builtin/native tables — xslt gives "priority to
    // context-level functions" (xmlHashLookup2 on the funcHash, which
    // xsltRegisterExtFunction fills) over the module registry and the XSLT
    // builtins. PHP exploits this to OVERRIDE EXSLT builtins
    // (registerPHPFunctionNS on the EXSLT namespace); native Rust registrations
    // (e.g. the candidate's EXSLT library) must therefore yield to a
    // per-context C registration for the same prefix:local name.
    let namespaced_c_first: Option<crate::libxml2::xml::xpath::context::BoxedXPathFunction> = {
        let prefixed = name
            .split_once(':')
            .is_some_and(|(p, _)| !p.is_empty() && ctx.namespaces.contains_key(p));
        if prefixed {
            ctx.function_lookup.as_ref().and_then(|lk| lk(ctx, name))
        } else {
            None
        }
    };
    if let Some(f) = namespaced_c_first {
        return f(ctx, &evaluated_args);
    }
    let mut func_ptr: Option<*const crate::libxml2::xml::xpath::context::BoxedXPathFunction> = None;
    if let Some(f) = ctx.lookup_function(name) {
        func_ptr = Some(f as *const _);
    } else if let Some(qname) = resolve_function_qualified_name(ctx, name) {
        if let Some(f) = ctx.lookup_function(&qname) {
            func_ptr = Some(f as *const _);
        }
    }
    match func_ptr {
        Some(p) => {
            // SAFETY: `p` points into `ctx.functions`, which is alive for the
            // duration of this call and is not mutated during evaluation.
            let f: &crate::libxml2::xml::xpath::context::BoxedXPathFunction = unsafe { &*p };
            f(ctx, &evaluated_args)
        }
        None => {
            // C-registered extension function (xmlXPathRegisterFuncLookup):
            // consumers like nokogiri register a lookup callback that returns
            // an xmlXPathFunction; the candidate must invoke it with the
            // upstream parser-context protocol (name on ctxt->function, args
            // on the value stack, result popped off the stack).
            if ctx.func_lookup_func.is_some() {
                if let Some(result) = invoke_c_extension_function(ctx, name, &evaluated_args) {
                    return Ok(result);
                }
            }
            // UPSTREAM-PARITY (libxml2 2.9.14 xpath.c xmlXPathCompOpEval,
            // XPATH_OP_FUNCTION): a prefix with no namespace only sets
            // XPATH_UNDEF_PREFIX_ERROR after the generic message "function
            // NAME bound to undefined prefix PREFIX"; an unknown function is
            // the generic "function NAME not found" and then
            // XPATH_UNKNOWN_FUNC_ERROR. raise_internal_xpath_error turns
            // these into the two deliveries.
            let msg = match name.split_once(':') {
                Some((prefix, local)) if !ctx.namespaces.contains_key(prefix) => {
                    format!("function {local} bound to undefined prefix {prefix}")
                }
                _ => format!("Unregistered function: {}", name),
            };
            Err(msg)
        }
    }
}

/// Invoke a C-registered XPath extension function through the upstream
/// parser-context protocol.
///
/// UPSTREAM-PARITY (xpath.c `xmlXPathFunctionCall` / `xmlXPathCompFunction`):
/// the function-lookup callback (`xmlXPathFuncLookupFunc`) is called with a
/// NUL-terminated name; when it returns a function pointer, the candidate
/// builds a fresh `xmlXPathParserContext`, sets `ctxt->function` to the
/// function name (the invoker reads it), pushes the evaluated arguments in
/// REVERSE order (so the first argument is on top — the function pops them in
/// order), calls `func(pc, argc)`, and pops the result. Returns `None` when
/// the callback is absent, returns NULL, or the C context is unavailable.
///
/// # Safety
///
/// - `ctx.func_lookup_func` / `ctx.func_lookup_data` come from
///   `xmlXPathRegisterFuncLookup`; `ctx.c_context` must be the owning
///   `_xmlXPathContext`.
fn invoke_c_extension_function(
    ctx: &mut XPathContext,
    name: &str,
    args: &[XPathValue],
) -> Option<XPathValue> {
    let lookup = ctx.func_lookup_func?;
    let c_ctxt = ctx.c_context;
    if c_ctxt.is_null() {
        return None;
    }

    // UPSTREAM-PARITY (xpath.c xmlXPathCompFunction): the lookup callback
    // receives the LOCAL name and the prefix's RESOLVED namespace URI, not
    // the raw `prefix:local` token — xslt's xsltXPathFunctionLookup and
    // php's php:function registration (module table keyed by
    // {http://php.net/xsl}function) match on that. When the prefix is not
    // declared the raw name + NULL URI are passed (consumers that key on
    // the raw token, e.g. nokogiri's per-context lookup, keep working).
    let (lookup_name, lookup_uri): (Vec<u8>, Option<Vec<u8>>) = match name.split_once(':') {
        Some((prefix, local)) => match ctx.namespaces.get(prefix) {
            Some(uri) => (local.as_bytes().to_vec(), Some(uri.as_bytes().to_vec())),
            None => (name.as_bytes().to_vec(), None),
        },
        None => (name.as_bytes().to_vec(), None),
    };
    let mut lookup_name_nul: Vec<crate::libxml2::abi::types::xmlChar> = lookup_name.clone();
    lookup_name_nul.push(0);
    let lookup_uri_nul: Option<Vec<crate::libxml2::abi::types::xmlChar>> =
        lookup_uri.as_ref().map(|u| {
            let mut v = u.clone();
            v.push(0);
            v
        });
    // SAFETY: the callback contract returns an xmlXPathFunction (fn pointer)
    // stored as void*, or NULL when the handler does not provide the name.
    let fp = unsafe {
        lookup(
            ctx.func_lookup_data,
            lookup_name_nul.as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            lookup_uri_nul.as_ref().map_or(std::ptr::null(), |v| {
                v.as_ptr() as *const crate::libxml2::abi::types::xmlChar
            }),
        )
    };
    if fp.is_null() {
        return None;
    }
    let func: unsafe fn(*mut c_void, c_int) = unsafe { std::mem::transmute(fp) };

    unsafe {
        let saved_function = (*c_ctxt).function;
        // UPSTREAM-PARITY (xpath.c xmlXPathCompOpEval): `ctxt->node` is the
        // node the current step is testing. lxml's extension-function context
        // reads it back (`_XPathContext.context_node` asserts
        // `node->doc == ctxt->doc`), so mirror the evaluator's live context
        // node and document into the C context before the call. Without this
        // an extension function always observed whatever node the consumer
        // last set on the context.
        (*c_ctxt).node = ctx.context_node;
        if !ctx.document.is_null() {
            (*c_ctxt).doc = ctx.document;
        }
        (*c_ctxt).function = lookup_name_nul.as_ptr() as *const crate::libxml2::abi::types::xmlChar;
        let pc = new_parser_context(std::ptr::null(), c_ctxt);
        if pc.is_null() {
            (*c_ctxt).function = saved_function;
            return None;
        }

        // Push the evaluated arguments in reverse order (upstream
        // xmlXPathFunctionCall evaluates and pushes args from the last to the
        // first, so the first argument sits on top of the stack).
        let mut ok = true;
        for val in args.iter().rev() {
            let obj = crate::libxml2::abi::exports_xml2::xpath_arg_to_object(val.clone());
            if obj.is_null() {
                ok = false;
                break;
            }
            value_push(pc, obj);
        }

        let result = if ok {
            func(pc as *mut c_void, args.len() as c_int);
            let res = value_pop(pc);
            if res.is_null() {
                None
            } else {
                let val = crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(res);
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(res);
                Some(val)
            }
        } else {
            None
        };

        // free_parser_context frees any remaining stack values and the
        // context itself; the popped result was already freed above.
        free_parser_context(pc);
        (*c_ctxt).function = saved_function;
        result
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Comparison Semantics
// ═══════════════════════════════════════════════════════════════════════════════

/// Evaluate `=`, `!=`, `<`, `<=`, `>` or `>=`.
fn compare(
    ctx: &mut XPathContext,
    op: BinaryOp,
    left: &Expr,
    right: &Expr,
) -> Result<bool, String> {
    let holds: fn(&f64, &f64) -> bool = match op {
        BinaryOp::Eq | BinaryOp::Ne => {
            let neq = op == BinaryOp::Ne;
            // One node of the path has to fit: the walk stops at it.
            return match (left, right) {
                (Expr::Path(path), Expr::StringLiteral(text))
                | (Expr::StringLiteral(text), Expr::Path(path))
                    if path.walk != Walk::No =>
                {
                    walk_path(ctx, path, &mut |node| {
                        // SAFETY: a live node, whose string is compared at once.
                        (*unsafe { node_str(node) } == **text) != neq
                    })
                }
                (Expr::Path(path), Expr::NumberLiteral(n))
                | (Expr::NumberLiteral(n), Expr::Path(path))
                    if path.walk != Walk::No =>
                {
                    walk_path(ctx, path, &mut |node| (node_number(node) == *n) != neq)
                }
                _ if type_of(left) == Some(Type::String)
                    && type_of(right) == Some(Type::String) =>
                {
                    let first = string_before(ctx, left, std::slice::from_ref(right))?;
                    Ok((first == eval_str(ctx, right)?) != neq)
                }
                _ => {
                    let left = eval(ctx, left)?;
                    let right = eval(ctx, right)?;
                    Ok(compare_equal(&left, &right, neq))
                }
            };
        }
        BinaryOp::Lt => f64::lt,
        BinaryOp::Gt => f64::gt,
        BinaryOp::Le => f64::le,
        _ => f64::ge,
    };
    let left = eval(ctx, left)?;
    let right = eval(ctx, right)?;
    Ok(compare_ordered(&left, &right, holds))
}

/// `=`, or `!=` when `neq` holds (xmlXPathEqualValues and
/// xmlXPathNotEqualValues). With node-sets the two aren't opposites: each
/// asks for one node, or one pair of them, that fits.
fn compare_equal(a: &XPathValue, b: &XPathValue, neq: bool) -> bool {
    match (a, b) {
        (XPathValue::NodeSet(a), XPathValue::NodeSet(b)) => equal_node_sets(a, b, neq),
        (XPathValue::NodeSet(set), other) | (other, XPathValue::NodeSet(set)) => match other {
            XPathValue::Boolean(b) => (set.is_empty() == *b) == neq,
            // "NaN is unequal to any value"
            XPathValue::Number(n) => set.iter().any(|node| (node_number(node) == *n) != neq),
            // SAFETY: live nodes, whose strings are compared at once.
            XPathValue::String(s) => set
                .iter()
                .any(|node| (*unsafe { node_str(node) } == **s) != neq),
            _ => false,
        },
        _ => equal_values(a, b) != neq,
    }
}

/// xmlXPathEqualNodeSets: whether a node of `a` and one of `b` have equal,
/// or different, string values.
fn equal_node_sets(a: &NodeSet, b: &NodeSet, neq: bool) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if !neq && a.first() == b.first() {
        return true;
    }
    // SAFETY: live nodes; no other code runs while the strings are in use.
    let text = |node: *mut _xmlNode| unsafe { node_str(node) };
    if neq {
        // They all have the value of the first one unless a pair differs.
        let first = text(b.iter().next().unwrap_or(std::ptr::null_mut()));
        return a.iter().chain(b.iter()).any(|node| text(node) != first);
    }
    let (few, many) = if a.len() < b.len() { (a, b) } else { (b, a) };
    let values: HashSet<Cow<'_, str>> = few.iter().map(text).collect();
    many.iter().any(|node| values.contains(&text(node)))
}

/// xmlXPathEqualValuesCommon: two values of which none is a node-set.
fn equal_values(a: &XPathValue, b: &XPathValue) -> bool {
    match (a, b) {
        (XPathValue::External(_), _) | (_, XPathValue::External(_)) => false,
        (XPathValue::Boolean(_), _) | (_, XPathValue::Boolean(_)) => {
            a.as_boolean() == b.as_boolean()
        }
        (XPathValue::Number(_), _) | (_, XPathValue::Number(_)) => a.as_number() == b.as_number(),
        (XPathValue::String(a), XPathValue::String(b)) => a == b,
        _ => a.as_string() == b.as_string(),
    }
}

/// `<`, `<=`, `>` or `>=` as `holds` has it, which says no to a NaN
/// (xmlXPathCompareValues): of two node-sets one pair has to fit, of a
/// node-set and another value one node. A boolean is compared with whether
/// the set has nodes.
fn compare_ordered(a: &XPathValue, b: &XPathValue, holds: fn(&f64, &f64) -> bool) -> bool {
    match (a, b) {
        (XPathValue::NodeSet(_), XPathValue::Boolean(_))
        | (XPathValue::Boolean(_), XPathValue::NodeSet(_)) => holds(
            &f64::from(u8::from(a.as_boolean())),
            &f64::from(u8::from(b.as_boolean())),
        ),
        (XPathValue::NodeSet(a), XPathValue::NodeSet(b)) => {
            let right: Vec<f64> = b.iter().map(node_number).collect();
            a.iter()
                .map(node_number)
                .any(|left| right.iter().any(|right| holds(&left, right)))
        }
        (XPathValue::NodeSet(set), other) => {
            let right = other.as_number();
            set.iter().any(|node| holds(&node_number(node), &right))
        }
        (other, XPathValue::NodeSet(set)) => {
            let left = other.as_number();
            set.iter().any(|node| holds(&left, &node_number(node)))
        }
        _ => holds(&a.as_number(), &b.as_number()),
    }
}
