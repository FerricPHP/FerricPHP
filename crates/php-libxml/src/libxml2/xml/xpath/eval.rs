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
//! per-step with live context position/size; node-sets are deduplicated
//! in document order.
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
use crate::libxml2::xml::xpath::ast::{Axis, BinaryOp, Expr, NameTest, NodeTest, Step};
use crate::libxml2::xml::xpath::axes;
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::parser_context::{
    free_parser_context, new_parser_context, value_pop, value_push,
};
use crate::libxml2::xml::xpath::types::{node_string_value, string_to_number, NodeSet, XPathValue};
use core::ffi::c_void;
use std::os::raw::c_int;

// ═══════════════════════════════════════════════════════════════════════════════
// Evaluation
// ═══════════════════════════════════════════════════════════════════════════════

/// Evaluate an XPath expression in the given context.
pub fn eval(ctx: &mut XPathContext, expr: &Expr) -> Result<XPathValue, String> {
    ctx.push_recursion()?;

    let result = match expr {
        Expr::Step(step) => eval_step(ctx, step),
        Expr::AbsolutePath(expr) => eval_absolute_path(ctx, expr),
        Expr::RelativePath(left, right) => eval_relative_path(ctx, left, right),
        Expr::Filter(expr, predicates) => eval_filter(ctx, expr, predicates),
        Expr::Variable(name) => eval_variable(ctx, name),
        Expr::StringLiteral(s) => Ok(XPathValue::String(s.clone())),
        Expr::NumberLiteral(n) => Ok(XPathValue::Number(*n)),
        Expr::BooleanLiteral(b) => Ok(XPathValue::Boolean(*b)),
        Expr::FunctionCall { name, args } => eval_function_call(ctx, name, args),
        Expr::BinaryOp { op, left, right } => eval_binary_op(ctx, op, left, right),
        Expr::UnaryMinus(expr) => {
            let val = eval(ctx, expr)?;
            Ok(XPathValue::Number(-val.as_number()))
        }
        Expr::Union(left, right) => eval_union(ctx, left, right),
    };

    ctx.pop_recursion();
    result
}

// ═══════════════════════════════════════════════════════════════════════════════
// Location Path Evaluation
// ═══════════════════════════════════════════════════════════════════════════════

/// Evaluate an absolute location path: `/foo/bar`.
fn eval_absolute_path(ctx: &mut XPathContext, expr: &Expr) -> Result<XPathValue, String> {
    // Start from the document root
    let doc = ctx.document;
    if doc.is_null() {
        return Ok(XPathValue::NodeSet(NodeSet::new()));
    }

    {
        // The document node is the _xmlDoc cast to _xmlNode (type 9).
        // Absolute paths like `/root/item` select relative to the
        // document node itself, NOT the root element. This matches
        // XPath 1.0: `/` selects the document root node.
        let doc_node = doc as *mut _xmlNode;

        // Set context to document node and evaluate the path
        let saved_node = ctx.context_node;
        ctx.context_node = doc_node;
        // UPSTREAM-PARITY (xpath.c xmlXPathCompOpEval): the document node is a
        // single-node context, so `last()` is 1 here. `context_list` is
        // write-only bookkeeping and is deliberately NOT rebuilt — see
        // `eval_relative_path`.
        // The path leaves the caller's context list as it was (2.9.14 only
        // changes it inside predicates and restores it there), so a later
        // top-level position() or last() still sees the caller's.
        let saved = (
            ctx.context_size,
            ctx.context_position,
            ctx.proximity_position,
        );
        ctx.context_size = 1;
        ctx.context_position = 1;
        ctx.proximity_position = 1;

        let result = eval(ctx, expr);

        ctx.context_node = saved_node;
        (
            ctx.context_size,
            ctx.context_position,
            ctx.proximity_position,
        ) = saved;

        result
    }
}

/// Evaluate a relative location path: `foo/bar`.
fn eval_relative_path(
    ctx: &mut XPathContext,
    left: &Expr,
    right: &Expr,
) -> Result<XPathValue, String> {
    // Evaluate left side to get a node-set. UPSTREAM-PARITY (xpath.c
    // xmlXPathCompOpEval, FilterExpr '/' RelativeLocationPath): a non-node-set
    // left operand (e.g. `1/b`) is XPATH_INVALID_TYPE — "XPath error : Invalid
    // type" — NOT a panic (Phase 16 ASan fuzz finding: `1/b` aborted the
    // process).
    let left_val = eval(ctx, left)?;
    let left_ns = match left_val {
        XPathValue::NodeSet(ns) if !ns.is_tree() => ns,
        _ => return Err("Invalid type".to_string()),
    };
    let left_ns = left_ns.clone();

    let mut result = NodeSet::new();

    // PERF (Phase 16): the previous revision rebuilt the whole context list
    // (`ctx.set_context_list(left_ns.iter().collect())`) AND cloned it for
    // save/restore for EVERY context node. `context_list` is never read during
    // evaluation — `position()` reads `proximity_position` and `last()` reads
    // `context_size` — so that was pure O(N²) allocation: `count(//*)` on a
    // 1.7 MB document (a 12.5 MB one never finished) spent 15 s and
    // `count(//node())` 31 s, against 0.2 s for the oracle. Only the size is
    // observable, and upstream sets exactly `ctxt->contextSize = left->nodeNr`.
    let left_size = left_ns.len() as i32;
    // Put the caller's size back afterwards, as `eval_absolute_path` does.
    let saved_size = ctx.context_size;
    for node in left_ns.iter() {
        // For each node in the left result, evaluate the right step
        let saved_node = ctx.context_node;
        ctx.context_node = node;
        ctx.context_size = left_size;

        match eval(ctx, right) {
            Ok(val) => {
                if let XPathValue::NodeSet(ns) = val {
                    for n in ns.iter() {
                        result.push(n);
                    }
                }
            }
            Err(e) => {
                ctx.context_node = saved_node;
                ctx.context_size = saved_size;
                return Err(e);
            }
        }

        ctx.context_node = saved_node;
    }
    ctx.context_size = saved_size;

    // The per-context-node concatenation is append-only and may overlap across
    // context nodes; restore document order + uniqueness once (NodeSet::push
    // no longer sorts/dedups per insert).
    result.sort();
    Ok(XPathValue::NodeSet(result))
}

/// Evaluate a single step.
/// Evaluate one axis step, applying predicates to the traversed node-set.
///
/// # Safety
///
/// - `ctx.context_node` must be NULL or a valid `_xmlNode` that stays
///   alive for the call; `traverse_axis` reads the node's subtree, so the
///   whole reachable tree must be valid and stable while it runs; the
///   predicate evaluation temporarily mutates the context fields, which
///   must not be observed by other threads during the call.
fn eval_step(ctx: &mut XPathContext, step: &Step) -> Result<XPathValue, String> {
    let context_node = ctx.context_node;
    if context_node.is_null() {
        return Ok(XPathValue::NodeSet(NodeSet::new()));
    }

    // UPSTREAM-PARITY (xpath.c xmlXPathCompQName): a QName / prefix:* node
    // test resolves its prefix through the context's REGISTERED namespaces
    // (ctxt->nsHash) — never the document's in-scope declarations. An
    // unregistered prefix raises XPATH_UNDEF_PREFIX_ERROR
    // ("Undefined namespace prefix: prefix").
    let node_test = resolve_step_prefix(&step.node_test, &ctx.namespaces)?;

    // Traverse the axis. Attribute nodes are included for every axis step;
    // namespace nodes only when the step is explicitly the namespace axis
    // (upstream collects namespace nodes only on AXIS_NAMESPACE).
    let include_namespaces = step.axis == Axis::Namespace;
    let mut result = unsafe {
        axes::traverse_axis(
            context_node,
            step.axis,
            &node_test,
            true, // include attributes
            include_namespaces,
        )
    };

    // Apply predicates
    for predicate in &step.predicates {
        let mut filtered = NodeSet::new();

        for (i, node) in result.iter().enumerate() {
            // Set context position and size for this node
            let saved_node = ctx.context_node;
            let saved_pos = ctx.context_position;
            let saved_prox = ctx.proximity_position;
            let saved_size = ctx.context_size;

            ctx.context_node = node;
            ctx.context_position = (i + 1) as i32;
            // UPSTREAM-PARITY: position() reads proximityPosition — both
            // must track the predicate position (R-000159).
            ctx.proximity_position = (i + 1) as i32;
            ctx.context_size = result.len() as i32;

            // Evaluate predicate
            let pred_val = eval(ctx, predicate)?;

            // Predicate is true if:
            // - It's a number and equals the context position
            // - It's a boolean and is true
            // - It converts to true
            let matches = match pred_val {
                XPathValue::Number(n) => {
                    // Number predicate: match if n == context_position
                    (n - (i as f64 + 1.0)).abs() < f64::EPSILON
                        || (n.round() as i32) == (i + 1) as i32
                }
                _ => pred_val.as_boolean(),
            };

            if matches {
                filtered.push(node);
            }

            ctx.context_node = saved_node;
            ctx.context_position = saved_pos;
            ctx.proximity_position = saved_prox;
            ctx.context_size = saved_size;
        }

        result = filtered;
    }

    Ok(XPathValue::NodeSet(result))
}

/// Resolve a step's node-test prefix through the registered namespaces,
/// replacing prefix-based tests with URI-based ones (upstream
/// `xmlXPathCompQName`/`xmlXPathCompNodeTest` do this at compile time; the
/// candidate's AST is built without the context, so the resolution happens
/// here at the start of each step evaluation).
///
/// An unregistered prefix is an error (XPATH_UNDEF_PREFIX_ERROR).
/// The XML namespace URI (upstream `XML_XML_NAMESPACE`).
const XML_NS_URI: &str = "http://www.w3.org/XML/1998/namespace";

/// Resolve a namespace prefix against the context's in-scope namespaces.
///
/// UPSTREAM-PARITY (xpath.c xmlXPathNsLookup): the `xml` prefix is ALWAYS
/// bound to the XML namespace, whether or not the document declares it. A
/// stylesheet referencing `@xml:space` (iso_schematron_skeleton_for_xslt1.xsl)
/// must resolve without an explicit `xmlns:xml` declaration.
fn resolve_prefix_uri(
    namespaces: &std::collections::HashMap<String, String>,
    prefix: &str,
) -> Option<String> {
    if prefix == "xml" {
        return Some(XML_NS_URI.to_string());
    }
    namespaces.get(prefix).cloned()
}

fn resolve_step_prefix(
    node_test: &NodeTest,
    namespaces: &std::collections::HashMap<String, String>,
) -> Result<NodeTest, String> {
    match node_test {
        NodeTest::NameTest(NameTest::QName { prefix, local }) if !prefix.is_empty() => {
            let uri = resolve_prefix_uri(namespaces, prefix)
                .ok_or_else(|| format!("Undefined namespace prefix: {}", prefix))?;
            Ok(NodeTest::NameTest(NameTest::QNameUri {
                uri,
                local: local.clone(),
            }))
        }
        NodeTest::NsWildcard(prefix) if !prefix.is_empty() => {
            let uri = resolve_prefix_uri(namespaces, prefix)
                .ok_or_else(|| format!("Undefined namespace prefix: {}", prefix))?;
            Ok(NodeTest::NsWildcardUri(uri))
        }
        _ => Ok(node_test.clone()),
    }
}

/// Evaluate a filter expression: `primary[pred1][pred2]`.
fn eval_filter(
    ctx: &mut XPathContext,
    expr: &Expr,
    predicates: &[Expr],
) -> Result<XPathValue, String> {
    // Evaluate the primary expression
    let mut result = eval(ctx, expr)?;

    // Apply predicates
    if predicates.is_empty() {
        return Ok(result);
    }
    // XPATH_OP_FILTER: CHECK_TYPE0(XPATH_NODESET).
    let ns = match &mut result {
        XPathValue::NodeSet(ns) if !ns.is_tree() => ns,
        _ => return Err("Invalid type".to_string()),
    };

    for predicate in predicates {
        let mut filtered = NodeSet::new();
        let nodes: Vec<_> = ns.iter().collect();

        for (i, node) in nodes.iter().enumerate() {
            let saved_node = ctx.context_node;
            let saved_pos = ctx.context_position;
            let saved_prox = ctx.proximity_position;
            let saved_size = ctx.context_size;

            ctx.context_node = *node;
            ctx.context_position = (i + 1) as i32;
            // UPSTREAM-PARITY: position() reads proximityPosition (R-000159).
            ctx.proximity_position = (i + 1) as i32;
            ctx.context_size = nodes.len() as i32;

            let pred_val = eval(ctx, predicate)?;

            let matches = match pred_val {
                XPathValue::Number(n) => {
                    (n - (i as f64 + 1.0)).abs() < f64::EPSILON
                        || (n.round() as i32) == (i + 1) as i32
                }
                _ => pred_val.as_boolean(),
            };

            if matches {
                filtered.push(*node);
            }

            ctx.context_node = saved_node;
            ctx.context_position = saved_pos;
            ctx.proximity_position = saved_prox;
            ctx.context_size = saved_size;
        }

        *ns = filtered;
    }

    Ok(result)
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
    let mut evaluated_args = Vec::new();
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
// Operators
// ═══════════════════════════════════════════════════════════════════════════════

/// Evaluate a binary operation.
fn eval_binary_op(
    ctx: &mut XPathContext,
    op: &BinaryOp,
    left: &Expr,
    right: &Expr,
) -> Result<XPathValue, String> {
    match op {
        BinaryOp::Or => {
            // Short-circuit: evaluate left, if true return true
            let left_val = eval(ctx, left)?;
            if left_val.as_boolean() {
                return Ok(XPathValue::Boolean(true));
            }
            let right_val = eval(ctx, right)?;
            Ok(XPathValue::Boolean(right_val.as_boolean()))
        }
        BinaryOp::And => {
            // Short-circuit: evaluate left, if false return false
            let left_val = eval(ctx, left)?;
            if !left_val.as_boolean() {
                return Ok(XPathValue::Boolean(false));
            }
            let right_val = eval(ctx, right)?;
            Ok(XPathValue::Boolean(right_val.as_boolean()))
        }
        BinaryOp::Eq | BinaryOp::Ne => {
            let left_val = eval(ctx, left)?;
            let right_val = eval(ctx, right)?;
            Ok(XPathValue::Boolean(compare_equal(
                &left_val,
                &right_val,
                matches!(op, BinaryOp::Ne),
            )))
        }
        BinaryOp::Lt | BinaryOp::Gt | BinaryOp::Le | BinaryOp::Ge => {
            let left_val = eval(ctx, left)?;
            let right_val = eval(ctx, right)?;
            let holds = match op {
                BinaryOp::Lt => f64::lt,
                BinaryOp::Gt => f64::gt,
                BinaryOp::Le => f64::le,
                _ => f64::ge,
            };
            Ok(XPathValue::Boolean(compare_ordered(
                &left_val, &right_val, holds,
            )))
        }
        BinaryOp::Add => {
            let left_val = eval(ctx, left)?;
            let right_val = eval(ctx, right)?;
            Ok(XPathValue::Number(
                left_val.as_number() + right_val.as_number(),
            ))
        }
        BinaryOp::Sub => {
            let left_val = eval(ctx, left)?;
            let right_val = eval(ctx, right)?;
            Ok(XPathValue::Number(
                left_val.as_number() - right_val.as_number(),
            ))
        }
        BinaryOp::Mul => {
            let left_val = eval(ctx, left)?;
            let right_val = eval(ctx, right)?;
            Ok(XPathValue::Number(
                left_val.as_number() * right_val.as_number(),
            ))
        }
        BinaryOp::Div => {
            let left_val = eval(ctx, left)?;
            let right_val = eval(ctx, right)?;
            Ok(XPathValue::Number(
                left_val.as_number() / right_val.as_number(),
            ))
        }
        BinaryOp::Mod => {
            let left_val = eval(ctx, left)?;
            let right_val = eval(ctx, right)?;
            Ok(XPathValue::Number(
                left_val.as_number() % right_val.as_number(),
            ))
        }
        BinaryOp::Union => {
            // Union is handled at the Expr level, not BinaryOp level
            unreachable!("Union operator should be handled by Expr::Union")
        }
    }
}

/// Evaluate a union expression: `left | right`.
fn eval_union(ctx: &mut XPathContext, left: &Expr, right: &Expr) -> Result<XPathValue, String> {
    // UPSTREAM-PARITY (xpath.c xmlXPathUnionExpr): a union of non-node-sets
    // (e.g. `1 | 2`) is XPATH_INVALID_TYPE — "XPath error : Invalid type" —
    // not a panic (Phase 16 ASan fuzz finding).
    let left_val = eval(ctx, left)?;
    let right_val = eval(ctx, right)?;
    let mut result = match left_val {
        XPathValue::NodeSet(ns) if !ns.is_tree() => ns,
        _ => return Err("Invalid type".to_string()),
    };
    match right_val {
        XPathValue::NodeSet(ns) if !ns.is_tree() => {
            result.extend(&ns);
        }
        _ => return Err("Invalid type".to_string()),
    }
    result.sort();

    Ok(XPathValue::NodeSet(result))
}

// ═══════════════════════════════════════════════════════════════════════════════
// Comparison Semantics
// ═══════════════════════════════════════════════════════════════════════════════

/// `=`, or `!=` when `neq` holds (xmlXPathEqualValues and
/// xmlXPathNotEqualValues). With node-sets the two aren't opposites: each
/// asks for one node, or one pair of them, that fits.
fn compare_equal(a: &XPathValue, b: &XPathValue, neq: bool) -> bool {
    match (a, b) {
        (XPathValue::NodeSet(a), XPathValue::NodeSet(b)) => equal_node_sets(a, b, neq),
        (XPathValue::NodeSet(set), other) | (other, XPathValue::NodeSet(set)) => match other {
            XPathValue::Boolean(b) => (set.is_empty() == *b) == neq,
            // "NaN is unequal to any value"
            XPathValue::Number(n) => set
                .iter()
                .any(|node| (string_to_number(&node_string_value(node)) == *n) != neq),
            XPathValue::String(s) => set
                .iter()
                .any(|node| (node_string_value(node) == *s) != neq),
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
    if !neq && a.iter().any(|node| b.contains(node)) {
        return true;
    }
    let values: Vec<String> = b.iter().map(node_string_value).collect();
    a.iter().any(|node| {
        let value = node_string_value(node);
        values.iter().any(|other| (value == *other) != neq)
    })
}

/// xmlXPathEqualValuesCommon: two values of which none is a node-set.
fn equal_values(a: &XPathValue, b: &XPathValue) -> bool {
    match (a, b) {
        (XPathValue::External(_), _) | (_, XPathValue::External(_)) => false,
        (XPathValue::Boolean(_), _) | (_, XPathValue::Boolean(_)) => {
            a.as_boolean() == b.as_boolean()
        }
        (XPathValue::Number(_), _) | (_, XPathValue::Number(_)) => a.as_number() == b.as_number(),
        _ => a.as_string() == b.as_string(),
    }
}

/// `<`, `<=`, `>` or `>=` as `holds` has it, which says no to a NaN
/// (xmlXPathCompareValues): of two node-sets one pair has to fit, of a
/// node-set and another value one node. A boolean is compared with whether
/// the set has nodes.
fn compare_ordered(a: &XPathValue, b: &XPathValue, holds: fn(&f64, &f64) -> bool) -> bool {
    let numbers = |value: &XPathValue, other: &XPathValue| match (value, other) {
        (XPathValue::NodeSet(_), XPathValue::Boolean(_)) => {
            vec![f64::from(u8::from(value.as_boolean()))]
        }
        (XPathValue::NodeSet(set), _) => set
            .iter()
            .map(|node| string_to_number(&node_string_value(node)))
            .collect(),
        _ => vec![value.as_number()],
    };
    if !matches!(a, XPathValue::NodeSet(_)) && !matches!(b, XPathValue::NodeSet(_)) {
        return holds(&a.as_number(), &b.as_number());
    }
    let right = numbers(b, a);
    numbers(a, b)
        .iter()
        .any(|left| right.iter().any(|right| holds(left, right)))
}

// ═══════════════════════════════════════════════════════════════════════════════
// Top-level evaluation API
// ═══════════════════════════════════════════════════════════════════════════════


// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

