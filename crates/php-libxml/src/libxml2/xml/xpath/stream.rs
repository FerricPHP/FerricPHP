// Derived from libxml2 2.9.14 xpath.c. Similarity metric to original: 11%
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! Streamed XPath, as libxml2 2.9.14 builds it (`XPATH_STREAMING`, which
//! 2.15.3 leaves out and the libxml2 C PHP links still has).
//!
//! An expression with no `[`, `(` or `@` is first compiled as a pattern
//! (pattern.c, `XML_PATTERN_XPATH`); if every branch of it streams, the
//! expression is evaluated by walking the context node's subtree through
//! the pattern's stream contexts instead of by the XPath evaluator
//! (`xmlXPathTryStreamCompile`, `xmlXPathRunStreamEval`). Users see the
//! difference: the pattern grammar accepts some strings XPath rejects
//! (`a|`, `/ /a`), and `.//.` leaves out the context node.

use core::ffi::c_int;
use core::ptr;
use std::ffi::CString;

use crate::libxml2::abi::exports_automata::{
    xmlFreePattern, xmlPatternFromRoot, xmlPatternMaxDepth, xmlPatternMinDepth, xmlPatternPtr,
    xmlPatternStreamable, xmlPatterncompile, PatternStream,
};
use crate::libxml2::abi::structs::{_xmlNode, _xmlXPathContext};
use crate::libxml2::abi::types::xmlChar;
use crate::libxml2::abi::types::xmlElementType::{
    XML_CDATA_SECTION_NODE, XML_COMMENT_NODE, XML_DOCUMENT_FRAG_NODE, XML_DOCUMENT_NODE,
    XML_DTD_NODE, XML_ELEMENT_NODE, XML_ENTITY_DECL, XML_HTML_DOCUMENT_NODE, XML_NAMESPACE_DECL,
    XML_PI_NODE, XML_TEXT_NODE,
};

use super::types::NodeSet;

/// pattern.h `XML_PATTERN_XPATH`.
const XML_PATTERN_XPATH: c_int = 1;

/// An expression compiled to a streamable pattern (`comp->stream`).
pub(crate) struct StreamExpr {
    pattern: xmlPatternPtr,
}

// SAFETY: the pattern is immutable once compiled; it is read (to make
// stream contexts) and freed only through the registry that owns this
// value, as a C `xmlXPathCompExpr` is shared by the threads using it.
unsafe impl Send for StreamExpr {}

impl Drop for StreamExpr {
    fn drop(&mut self) {
        // SAFETY: the pattern came from xmlPatterncompile and is freed once.
        unsafe { xmlFreePattern(self.pattern) };
    }
}

impl StreamExpr {
    /// The compiled pattern.
    pub(crate) const fn pattern(&self) -> xmlPatternPtr {
        self.pattern
    }
}

/// `xmlXPathTryStreamCompile`: the expression as a streamable pattern, or
/// None for the XPath compiler to take it. A NULL `ctxt`, or one with no
/// namespaces, keeps a prefixed name from streaming.
///
/// # Safety
///
/// `ctxt` must be NULL or a valid context whose `namespaces` holds `nsNr`
/// namespaces.
pub(crate) unsafe fn try_stream_compile(
    ctxt: *const _xmlXPathContext,
    expr: &str,
) -> Option<StreamExpr> {
    let bytes = expr.as_bytes();
    if bytes.iter().any(|&b| b == b'[' || b == b'(' || b == b'@') {
        return None;
    }
    // Expressions using the verbose axis specifiers ("::") are left to the
    // XPath compiler, and so is a prefixed name without namespaces to
    // resolve it with: xmlPatterncompile takes them at compile time.
    if let Some(colon) = bytes.iter().position(|&b| b == b':') {
        if ctxt.is_null() || (*ctxt).nsNr == 0 || bytes.get(colon + 1) == Some(&b':') {
            return None;
        }
    }
    let mut namespaces: Vec<*const xmlChar> = Vec::new();
    if !ctxt.is_null() && (*ctxt).nsNr > 0 && !(*ctxt).namespaces.is_null() {
        let count = usize::try_from((*ctxt).nsNr).unwrap_or(0);
        for j in 0..count {
            let ns = *(*ctxt).namespaces.add(j);
            if ns.is_null() {
                continue;
            }
            namespaces.push((*ns).href);
            namespaces.push((*ns).prefix);
        }
        namespaces.push(ptr::null());
        namespaces.push(ptr::null());
    }
    let source = CString::new(bytes).ok()?;
    let pattern = xmlPatterncompile(
        source.as_ptr().cast(),
        ptr::null_mut(),
        XML_PATTERN_XPATH,
        if namespaces.is_empty() {
            ptr::null()
        } else {
            namespaces.as_ptr()
        },
    );
    if pattern.is_null() {
        return None;
    }
    if xmlPatternStreamable(pattern) == 1 {
        Some(StreamExpr { pattern })
    } else {
        xmlFreePattern(pattern);
        None
    }
}

/// What `xmlXPathRunStreamEval` gives back.
pub(crate) enum StreamOutcome {
    /// It returned -1: xmlXPathRunEval goes on to evaluate the (empty)
    /// step program and fails.
    Failed,
    /// With `to_bool`: whether a node matched.
    Boolean(bool),
    /// The nodes selected, in document order.
    Nodes(NodeSet),
}

/// Whether a node of this type is one the walk pushes through the streams
/// (elements always, the others when the pattern wants any node).
const fn is_pushed_type(node_type: c_int) -> bool {
    node_type == XML_ELEMENT_NODE as c_int
        || node_type == XML_TEXT_NODE as c_int
        || node_type == XML_CDATA_SECTION_NODE as c_int
        || node_type == XML_COMMENT_NODE as c_int
        || node_type == XML_PI_NODE as c_int
}

/// A sibling the walk skips: entity declarations and DTDs.
unsafe fn skipped(node: *mut _xmlNode) -> bool {
    let t = (*node).type_;
    t == XML_ENTITY_DECL as c_int || t == XML_DTD_NODE as c_int
}

/// The next sibling of `cur` the walk visits, past any skipped ones; when
/// there is none, `cur` is left at the last sibling.
unsafe fn next_visited_sibling(cur: &mut *mut _xmlNode) -> bool {
    while !(**cur).next.is_null() {
        *cur = (**cur).next;
        if !skipped(*cur) {
            return true;
        }
    }
    false
}

/// `xmlGenericError` with the XPath evaluator's messages.
unsafe fn generic_error(msg: &str) {
    crate::libxml2::abi::exports_xml2::xpath_generic_error(msg);
}

/// `xmlXPathRunStreamEval`, then `xmlXPathRunEval`'s fallback when it
/// fails: the messages C prints on the way to returning no result.
///
/// # Safety
///
/// `ctxt` must be a valid context whose `doc` and `node` are NULL or live.
pub(crate) unsafe fn run_stream_eval(
    ctxt: *mut _xmlXPathContext,
    comp: &StreamExpr,
    to_bool: bool,
) -> StreamOutcome {
    run_stream_pattern(ctxt, comp.pattern, to_bool)
}

/// [`run_stream_eval`] for the pattern of a registered [`StreamExpr`].
///
/// # Safety
///
/// As for [`run_stream_eval`]; `comp` must be a live streamable pattern.
pub(crate) unsafe fn run_stream_pattern(
    ctxt: *mut _xmlXPathContext,
    comp: xmlPatternPtr,
    to_bool: bool,
) -> StreamOutcome {
    let outcome = stream_eval(ctxt, comp, to_bool);
    if matches!(outcome, StreamOutcome::Failed) {
        generic_error("xmlXPathRunEval: last is less than zero\n");
    }
    outcome
}

/// The walk of `xmlXPathRunStreamEval`.
unsafe fn stream_eval(
    ctxt: *mut _xmlXPathContext,
    comp: xmlPatternPtr,
    to_bool: bool,
) -> StreamOutcome {
    if ctxt.is_null() || comp.is_null() {
        return StreamOutcome::Failed;
    }
    let mut max_depth = xmlPatternMaxDepth(comp);
    if max_depth == -1 {
        return StreamOutcome::Failed;
    }
    if max_depth == -2 {
        max_depth = 10000;
    }
    let min_depth = xmlPatternMinDepth(comp);
    if min_depth == -1 {
        return StreamOutcome::Failed;
    }
    let from_root = xmlPatternFromRoot(comp);
    if from_root < 0 {
        return StreamOutcome::Failed;
    }
    let from_root = from_root != 0;
    let doc = (*ctxt).doc.cast::<_xmlNode>();
    let mut seq = NodeSet::new();

    // The special cases of "/" and "." being matched.
    if min_depth == 0 {
        if to_bool {
            return StreamOutcome::Boolean(true);
        }
        // Select "/", or "self::node()".
        let node = if from_root { doc } else { (*ctxt).node };
        if !node.is_null() {
            seq.push(node);
        }
    }
    let done = |seq: NodeSet| {
        if to_bool {
            StreamOutcome::Boolean(false)
        } else {
            StreamOutcome::Nodes(seq)
        }
    };
    if max_depth == 0 {
        return done(seq);
    }

    let mut cur: *mut _xmlNode = ptr::null_mut();
    let mut limit: *mut _xmlNode = ptr::null_mut();
    if from_root {
        cur = doc;
    } else if !(*ctxt).node.is_null() {
        let node = (*ctxt).node;
        let t = (*node).type_;
        if t == XML_ELEMENT_NODE as c_int
            || t == XML_DOCUMENT_NODE as c_int
            || t == XML_DOCUMENT_FRAG_NODE as c_int
            || t == XML_HTML_DOCUMENT_NODE as c_int
        {
            cur = node;
        }
        limit = cur;
    }
    if cur.is_null() {
        return done(seq);
    }

    let Some(mut patstream) = PatternStream::new(comp) else {
        return done(seq);
    };
    let eval_all_nodes = patstream.wants_any_node();

    if from_root && patstream.push_node(ptr::null(), ptr::null(), XML_ELEMENT_NODE as c_int) == 1 {
        if to_bool {
            return StreamOutcome::Boolean(true);
        }
        seq.push(cur);
    }
    let mut depth = 0;
    // The walk starts at scan_children: the start node itself is not pushed.
    let mut visit = false;
    'walk: loop {
        if visit {
            // next_node:
            if (*ctxt).opLimit != 0 {
                if (*ctxt).opCount >= (*ctxt).opLimit {
                    generic_error("XPath operation limit exceeded\n");
                    return StreamOutcome::Failed;
                }
                (*ctxt).opCount += 1;
            }
            let t = (*cur).type_;
            if is_pushed_type(t) {
                let ret = if t == XML_ELEMENT_NODE as c_int {
                    let ns = (*cur).ns;
                    patstream.push_node(
                        (*cur).name,
                        if ns.is_null() {
                            ptr::null()
                        } else {
                            (*ns).href
                        },
                        XML_ELEMENT_NODE as c_int,
                    )
                } else if eval_all_nodes {
                    patstream.push_node(ptr::null(), ptr::null(), t)
                } else {
                    // Not pushed: on to scan_children.
                    -2
                };
                if ret != -2 {
                    if ret == 1 {
                        if to_bool {
                            return StreamOutcome::Boolean(true);
                        }
                        seq.push(cur);
                    }
                    if (*cur).children.is_null() || depth >= max_depth {
                        patstream.pop();
                        if next_visited_sibling(&mut cur) {
                            continue 'walk;
                        }
                    }
                }
            }
        }
        visit = true;

        // scan_children:
        if (*cur).type_ == XML_NAMESPACE_DECL as c_int {
            break;
        }
        if !(*cur).children.is_null() && depth < max_depth {
            // Do not descend on entity declarations.
            if (*(*cur).children).type_ != XML_ENTITY_DECL as c_int {
                cur = (*cur).children;
                depth += 1;
                // Skip DTDs.
                if (*cur).type_ != XML_DTD_NODE as c_int {
                    continue;
                }
            }
        }

        if cur == limit {
            break;
        }

        if next_visited_sibling(&mut cur) {
            continue;
        }

        loop {
            cur = (*cur).parent;
            depth -= 1;
            if cur.is_null() || cur == limit || (*cur).type_ == XML_DOCUMENT_NODE as c_int {
                break 'walk;
            }
            let t = (*cur).type_;
            if t == XML_ELEMENT_NODE as c_int || (eval_all_nodes && is_pushed_type(t)) {
                patstream.pop();
            }
            if !(*cur).next.is_null() {
                cur = (*cur).next;
                break;
            }
        }
        if depth < 0 {
            break;
        }
    }
    done(seq)
}

#[cfg(test)]
mod tests;
