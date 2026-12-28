// Derived from libexslt (libxslt 1.1.45) sets.c; libxml2 2.15.3 xpath.c, through libxml-rs 0.1.0-alpha.60 src/exslt/sets/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! The `set:` functions of libexslt, with the node-set functions of
//! xpath.c they call. A node-set argument is in document order.

use std::collections::HashSet;

use super::stack::{arity, node_key, node_set};
use super::{register, ExsltFunction};
use crate::libxml2::abi::structs::_xmlNode;
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::{node_string_value, NodeSet, XPathValue};

/// The nodes of `nodes` that `keep` keeps.
fn select(nodes: &NodeSet, mut keep: impl FnMut(*mut _xmlNode) -> bool) -> XPathValue {
    let mut out = NodeSet::new();
    for node in nodes.iter() {
        if keep(node) {
            out.push(node);
        }
    }
    XPathValue::NodeSet(out)
}

/// What `xmlXPathNodeSetContains` finds a node of the set by.
fn keys(nodes: &NodeSet) -> HashSet<(usize, Option<Vec<u8>>)> {
    nodes.iter().map(node_key).collect()
}

/// The two node-sets; the second is popped, and so checked, first.
fn two_sets(args: &[XPathValue]) -> Result<(&NodeSet, &NodeSet), String> {
    arity(args, 2, 2)?;
    let second = node_set(&args[1])?;
    Ok((node_set(&args[0])?, second))
}

/// `xmlXPathDifference`.
fn difference_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let (first, second) = two_sets(args)?;
    let second = keys(second);
    Ok(select(first, |n| !second.contains(&node_key(n))))
}

/// `xmlXPathIntersection`.
fn intersection_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let (first, second) = two_sets(args)?;
    let second = keys(second);
    Ok(select(first, |n| second.contains(&node_key(n))))
}

/// `xmlXPathDistinctSorted`: the first node of each string value.
fn distinct_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    let mut seen = HashSet::new();
    Ok(select(node_set(&args[0])?, |n| {
        seen.insert(node_string_value(n))
    }))
}

/// `xmlXPathHasSameNodes`.
fn has_same_node_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let (first, second) = two_sets(args)?;
    let second = keys(second);
    let found = first.iter().any(|n| second.contains(&node_key(n)));
    Ok(XPathValue::Boolean(found))
}

/// The part of the first set before (`xmlXPathNodeLeadingSorted`) or
/// behind (`xmlXPathNodeTrailingSorted`) the first node of the second: all
/// of it when the second is empty, none when the node isn't in it. A
/// namespace node is found but, being a copy, never equal: nothing ends
/// the part then.
fn part(args: &[XPathValue], leading: bool) -> Result<XPathValue, String> {
    let (first, second) = two_sets(args)?;
    let Some(node) = second.first() else {
        return Ok(XPathValue::NodeSet(first.clone()));
    };
    if !keys(first).contains(&node_key(node)) {
        return Ok(XPathValue::NodeSet(NodeSet::new()));
    }
    let end = first.iter().position(|n| n == node);
    let mut i = 0;
    Ok(select(first, |_| {
        i += 1;
        match end {
            None => true,
            Some(end) if leading => i - 1 < end,
            Some(end) => i - 1 > end,
        }
    }))
}

fn leading_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    part(args, true)
}

fn trailing_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    part(args, false)
}

/// `exsltSetsRegister`.
pub fn register_all() {
    for (name, f) in [
        ("difference", difference_fn as ExsltFunction),
        ("intersection", intersection_fn),
        ("distinct", distinct_fn),
        ("has-same-node", has_same_node_fn),
        ("leading", leading_fn),
        ("trailing", trailing_fn),
    ] {
        register(&format!("set:{name}"), f);
    }
}
