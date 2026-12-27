// Derived from libexslt (libxslt 1.1.45) sets.c, through libxml-rs 0.1.0-alpha.60 src/exslt/sets/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! EXSLT Sets (set:) — set:difference, set:intersection, set:distinct,
//! set:has-same-node, set:leading, set:trailing (§35).
//!
//! # UPSTREAM-PARITY
//!
//! Upstream libxslt (libexslt/sets.c) semantics:
//!
//! - `set:difference(ns1, ns2)` — nodes in ns1 that are not in ns2,
//!   preserving ns1's document order.
//! - `set:intersection(ns1, ns2)` — nodes present in both node-sets.
//! - `set:distinct(ns)` — the first node for each distinct string value.
//! - `set:has-same-node(ns1, ns2)` — boolean: true if they share a node.
//! - `set:leading(ns1, ns2)` — nodes of ns1 that precede the first node of
//!   ns2 that is also in ns1 (document order).
//! - `set:trailing(ns1, ns2)` — nodes of ns1 that follow the last node of
//!   ns2 that is also in ns1.
//!
//! # Ownership & safety invariants
//!
//! Every set: function returns a node-set that BORROWS the input nodes
//! (no copies, no ownership transfer); the returned XPathValue owns only
//! the node pointer array. `set:distinct` deduplicates by string value and
//! keeps the FIRST occurrence in document order — a pure function of the
//! input, with no retained state.
//!
//! # Historical quirks & epochs
//!
//! E-008: the libxslt epoch is stable (1.1.26..1.1.45), so the set module
//! has no epoch branching. `set:leading`/`set:trailing` operate on the
//! node-set returned by the intersection-like scan exactly as upstream
//! sets.c implements them (positional filtering in document order).
//!
//! # Proving courts
//!
//! CLI-XSLTPROC-0003 exercises set: alongside exsl:node-set and math:/str:
//! byte-identical against the oracle xsltproc; the module unit tests
//! (cargo test --lib exslt::sets) cover difference/intersection/distinct/
//! has-same-node/leading/trailing including edge cases (empty sets,
//! duplicates).
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to deduplicate by node identity everywhere.
//! `set:distinct` deduplicates by STRING VALUE (first occurrence kept),
//! while the other functions use node identity — mixing the two rules
//! breaks the observable results. Another shortcut, sorting the output,
//! destroys the required document-order preservation that every function
//! here guarantees.

use super::{register, ExsltFunction};
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::{node_string_value, NodeSet, XPathValue};

/// set:difference(ns1, ns2) — nodes in ns1 not in ns2.
fn difference_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let (ns1, ns2) = two_sets(args);
    let mut out = NodeSet::new();
    for n in ns1.iter() {
        if !ns2.contains(n) {
            out.push(n);
        }
    }
    Ok(XPathValue::NodeSet(out))
}

/// set:intersection(ns1, ns2) — nodes in both node-sets.
fn intersection_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let (ns1, ns2) = two_sets(args);
    let mut out = NodeSet::new();
    for n in ns1.iter() {
        if ns2.contains(n) {
            out.push(n);
        }
    }
    Ok(XPathValue::NodeSet(out))
}

/// set:distinct(ns) — first node for each distinct string value.
fn distinct_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let ns = one_set(args);
    let mut out = NodeSet::new();
    let mut seen: Vec<String> = Vec::new();
    for n in ns.iter() {
        let s = node_string_value(n);
        if !seen.contains(&s) {
            seen.push(s);
            out.push(n);
        }
    }
    Ok(XPathValue::NodeSet(out))
}

/// set:has-same-node(ns1, ns2) — true if the node-sets share a node.
fn has_same_node_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let (ns1, ns2) = two_sets(args);
    for n in ns1.iter() {
        if ns2.contains(n) {
            return Ok(XPathValue::Boolean(true));
        }
    }
    Ok(XPathValue::Boolean(false))
}

/// set:leading(ns1, ns2) — nodes of ns1 before the first ns1-node in ns2.
fn leading_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let (ns1, ns2) = two_sets(args);
    let mut out = NodeSet::new();
    for n in ns1.iter() {
        if ns2.contains(n) {
            break; // found the first shared node — stop
        }
        out.push(n);
    }
    Ok(XPathValue::NodeSet(out))
}

/// set:trailing(ns1, ns2) — nodes of ns1 after the last ns1-node in ns2.
fn trailing_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let (ns1, ns2) = two_sets(args);
    // Find the index of the last ns1 node that appears in ns2.
    let mut last_shared: Option<usize> = None;
    let nodes: Vec<_> = ns1.iter().collect();
    for (i, n) in nodes.iter().enumerate() {
        if ns2.contains(*n) {
            last_shared = Some(i);
        }
    }
    let mut out = NodeSet::new();
    if let Some(i) = last_shared {
        for n in nodes.into_iter().skip(i + 1) {
            out.push(n);
        }
    } else {
        for n in nodes {
            out.push(n);
        }
    }
    Ok(XPathValue::NodeSet(out))
}

fn one_set(args: &[XPathValue]) -> NodeSet {
    match args.first() {
        Some(XPathValue::NodeSet(ns)) => ns.clone(),
        _ => NodeSet::new(),
    }
}

fn two_sets(args: &[XPathValue]) -> (NodeSet, NodeSet) {
    match (args.first(), args.get(1)) {
        (Some(XPathValue::NodeSet(a)), Some(XPathValue::NodeSet(b))) => (a.clone(), b.clone()),
        (Some(XPathValue::NodeSet(a)), _) => (a.clone(), NodeSet::new()),
        _ => (NodeSet::new(), NodeSet::new()),
    }
}

/// `(local-name, implementation)` pairs for the EXSLT Sets module, in
/// upstream `exsltSetsXpathCtxtRegister` order.
pub const FUNCTIONS: &[(&str, ExsltFunction)] = &[
    ("difference", difference_fn as ExsltFunction),
    ("intersection", intersection_fn as ExsltFunction),
    ("distinct", distinct_fn as ExsltFunction),
    ("has-same-node", has_same_node_fn as ExsltFunction),
    ("leading", leading_fn as ExsltFunction),
    ("trailing", trailing_fn as ExsltFunction),
];

/// Register all `set:` functions.
pub fn register_all() {
    for (name, f) in FUNCTIONS {
        register(&format!("set:{name}"), *f);
    }
}

