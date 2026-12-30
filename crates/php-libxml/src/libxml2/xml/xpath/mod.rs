// Derived from libxml2 2.15.3 xpath.c, through libxml-rs 0.1.0-alpha.60 src/xml/xpath/mod.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XPath 1.0 implementation (§25, §85 Phase 5).
//!
//! Complete XPath 1.0 engine: location paths, axes, node tests, predicates,
//! functions, variables, namespaces, node sets, boolean/number/string
//! conversion, comparison semantics, NaN/infinity/negative zero, document
//! order, context position/size, extension functions, compiled expressions.
//!
//! # Modules
//!
//! - `ast` — expression AST types (axes, node tests, steps, operators)
//! - `lexer` — tokenizer
//! - `parser` — recursive descent parser
//! - `types` — XPath value types (node sets, numbers, strings, booleans)
//! - `context` — evaluation context (variables, namespaces, functions)
//! - `axes` — axis traversal
//! - `functions` — core function library (25 XPath 1.0 functions)
//! - `lower` — the parser's tree made into the evaluator's
//! - `eval` — evaluation engine
//!
//! # Upstream contract
//!
//! Mirrors upstream `xpath.c` / `xpathInternals.h`
//! (`SRC-LIBXML2-2.15.0-XPATH-C`, parity target libxml2 2.15.3 oracle):
//! expression compilation, the 13 axes, node tests, predicates, the core
//! function library, value stack semantics and the `xmlXPathObject` /
//! `xmlXPathCompExpr` / `xmlXPathContext` C types (R-000126 restored the
//! full xpathInternals.h header surface; R-000128 fixed the opLimit/
//! opCount field types).
//!
//! # Conceptual behavior
//!
//! The engine implements XPath 1.0 (W3C-XPATH-1.0): the lexer/parser build
//! an AST, `eval` walks it with document-order node-set semantics,
//! IEEE 754 number handling (NaN/infinity/negative zero), boolean/string
//! conversion per §4, context position/size, and the extension-function
//! registry bridged to C callbacks (R-000162).
//!
//! # Ownership & safety invariants
//!
//! `xmlXPathCompile` results are freed with `xmlXPathFreeCompExpr`; XPath
//! objects with `xmlXPathFreeObject` (object owns its node-set/string/
//! number storage). Node-set entries are borrowed tree pointers — the tree
//! outlives evaluation (types.rs `XPathNode` SAFETY note). The parser
//! context bridge owns the value stack and the popped-string copy
//! (R-000169 fixed xml_strdup on a non-NUL-terminated Rust String).
//!
//! # Historical quirks & epochs
//!
//! R-000102 (absolute paths evaluate from the document root node),
//! R-000159 (predicate position() semantics) and R-000166 (number
//! formatting, 1e9/1e-5 threshold, DBL_DIG=15) are upstream behaviors
//! locked by residuals. The node-set dump became newline-separated in the
//! 2.9.10 epoch (E-001, commit da35eeae, an upstream-documented breaking
//! change); the empty-node-set exit-code epochs (E-003) sit at the
//! xmllint layer this engine feeds.
//!
//! # Deliberate oddities
//!
//! `xmlXPathCastNumberToString` trailing-zero trimming, the integer
//! shortcut and the `e+NN`/`e-NN` exponent form are reproduced exactly
//! (R-000166) rather than delegating to Rust float formatting, which
//! differs on exponent width and trimming.
//!
//! # Proving courts
//!
//! XPATH / XPOINTER / XINCLUDE court families, XPATH-001 differential
//! probes (courts/suites/data-abi/*), the 967/967 number() corpus and
//! CLI-XSLTPROC-0014/0015/0017 (format-number) require byte-identical
//! output vs the oracle; cargo test runs the engine suites.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not swap number formatting to `format!("{}")`: the 1e9/1e-5
//! scientific threshold, 15-digit fraction computation and exponent
//! padding are oracle-observable (R-000166). Do not deduplicate node-sets
//! by value instead of pointer, and do not drop the borrowed-node
//! invariant — the C ABI hands out raw node pointers.

pub mod ast;
pub mod axes;
pub mod context;
pub mod eval;
pub mod exports;
pub mod functions;
pub mod lexer;
pub mod lower;
pub mod parser;
pub mod parser_context;
pub mod stream;
pub mod types;

use ast::CompiledExpr;
use context::XPathContext;
use types::XPathValue;

/// Parse and compile an XPath expression string.
///
/// Returns `None` on parse error.
pub fn compile(expr_str: &str) -> Option<CompiledExpr> {
    compile_result(expr_str).ok()
}

/// Parse and compile an XPath expression string, exposing the parse error
/// (message + byte offset) for upstream-faithful diagnostics
/// (HOSTILE-FAILURE F3).
pub fn compile_result(
    expr_str: &str,
) -> Result<CompiledExpr, crate::libxml2::xml::xpath::parser::ParseError> {
    compile_result_flags(expr_str, false)
}

/// [`compile_result`] with the context's `XML_XPATH_NOVAR` flag: `novar`
/// makes a variable reference the "Forbidden variable" error.
pub fn compile_result_flags(
    expr_str: &str,
    novar: bool,
) -> Result<CompiledExpr, crate::libxml2::xml::xpath::parser::ParseError> {
    crate::libxml2::xml::xpath::parser::parse_xpath_flags(expr_str, novar)
        .map(|expr| CompiledExpr::new(expr_str.to_string(), lower::lower(expr)))
}

/// Evaluate a compiled XPath expression.
///
/// Returns `None` on evaluation error; the error message is recorded on the
/// context (`XPathContext::error`) so callers can surface it exactly as
/// upstream does ("XPath error : ...").
pub fn evaluate(compiled: &CompiledExpr, context: &mut XPathContext) -> Option<XPathValue> {
    match eval::eval(context, &compiled.expr) {
        Ok(value) => Some(value),
        Err(msg) => {
            context.set_error(&msg);
            None
        }
    }
}

/// Apply upstream's top-level `XPATH_OP_SORT` (xpath.c `xmlXPathCompileExpr`
/// with `sort != 0` / `XPATH_OP_SORT` evaluation): a node-set produced by a
/// complete XPath expression is delivered in document order (XPath 1.0 §3.3).
///
/// The compiler emits the SORT step only for the outermost expression (it is
/// skipped for literals), so this belongs at the whole-expression evaluation
/// boundary, not in the shared sub-expression evaluator.
pub fn sort_result(value: &mut XPathValue) {
    if let XPathValue::NodeSet(ns) = value {
        ns.sort();
    }
}

/// Parse and evaluate in one step.
pub fn evaluate_str(expr_str: &str, context: &mut XPathContext) -> Option<XPathValue> {
    match compile_result(expr_str) {
        Ok(compiled) => evaluate(&compiled, context),
        Err(e) => {
            record_parse_error(context, &e);
            None
        }
    }
}

/// Record on the context why an expression did not parse.
///
/// UPSTREAM-PARITY (xpath.c): only the errors whose upstream message is NOT
/// the generic "Invalid expression" are recorded — the recursion budget
/// (XPATH_RECURSION_LIMIT_EXCEEDED) and a predicate grammar failure
/// (XPATH_INVALID_PREDICATE_ERROR, "Invalid predicate"). Every other parse
/// error keeps the generic message of the XPATH_EXPR_ERROR channel.
pub(crate) fn record_parse_error(context: &mut XPathContext, error: &parser::ParseError) {
    match error.error_code {
        c if c == crate::libxml2::abi::types::XPATH_RECURSION_LIMIT_EXCEEDED => {
            context.set_error("Recursion limit exceeded");
        }
        c if c == crate::libxml2::abi::types::XPATH_INVALID_PREDICATE_ERROR => {
            context.set_error("Invalid predicate");
        }
        _ => {}
    }
}
