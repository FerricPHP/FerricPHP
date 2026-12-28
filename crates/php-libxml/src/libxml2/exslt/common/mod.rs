// Derived from libexslt (libxslt 1.1.45) common.c, through libxml-rs 0.1.0-alpha.60 src/exslt/common/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! `exsl:node-set`, `exsl:object-type` and the element `exsl:document`.

use super::stack::{arity, text_node_set};
use super::{register, ExsltFunction};
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::{NodeSet, XPathValue};

/// `exsltNodeSetFunction`: a result tree fragment becomes the node-set of
/// its root, a node-set stays, and the string of anything else becomes a
/// text node in a fragment of its own.
fn node_set_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    Ok(XPathValue::NodeSet(match &args[0] {
        XPathValue::NodeSet(set) if set.is_tree() => {
            set.first().map_or_else(NodeSet::new, NodeSet::singleton)
        }
        XPathValue::NodeSet(set) => set.clone(),
        other => text_node_set(ctx, other.as_string().as_bytes()),
    }))
}

/// `exsltObjectTypeFunction`.
fn object_type_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    arity(args, 1, 1)?;
    let name = match &args[0] {
        XPathValue::NodeSet(set) if set.is_tree() => "RTF",
        XPathValue::NodeSet(_) => "node-set",
        XPathValue::String(_) => "string",
        XPathValue::Number(_) => "number",
        XPathValue::Boolean(_) => "boolean",
        XPathValue::External(_) => "external",
    };
    Ok(XPathValue::String(name.to_string()))
}

/// Register the `exsl:` Common module, as exsltCommonRegister does: its
/// two functions and the `exsl:document` element, which runs through
/// libxslt's xsltDocumentComp and xsltDocumentElem.
pub fn register_all() {
    use crate::libxml2::abi::exports_xslt_compile::{
        xsltPreComputeFunction, xsltTransformFunction, xslt_document_comp_fn,
    };
    register("exsl:node-set", node_set_fn as ExsltFunction);
    register("exsl:object-type", object_type_fn as ExsltFunction);
    // SAFETY: both strings are NUL-terminated literals and the functions
    // have the C signatures the registry stores.
    unsafe {
        crate::libxml2::abi::exports_xslt_ext::xsltRegisterExtModuleElement(
            c"document".as_ptr().cast(),
            c"http://exslt.org/common".as_ptr().cast(),
            Some(xslt_document_comp_fn as xsltPreComputeFunction),
            Some(crate::libxml2::abi::exports_xslt_exec::xsltDocumentElem as xsltTransformFunction),
        );
    }
}
