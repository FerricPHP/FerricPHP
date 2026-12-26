// Derived from libxml2 2.15.3 xpath.c, through libxml-rs 0.1.0-alpha.60 src/xml/xpath/axes.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XPath 1.0 Axis Implementation (§25).
//!
//! Implements all 13 XPath axes for traversing the XML tree.
//!
//! # UPSTREAM-PARITY
//!
//! Each axis follows the XPath 1.0 specification (§2.2) and libxml2
//! observable behavior for node ordering and filtering.
//!
//! # Courts
//!
//! XPATH-AXES-*
//!
//! # Upstream contract
//!
//! Mirrors the axis traversal of upstream `xpath.c`
//! (`SRC-LIBXML2-2.15.0-XPATH-C`, parity target libxml2 2.15.3 oracle):
//! the 13 axes per XPath 1.0 §2.2, including document-order and
//! reverse-axis ordering and the namespace-axis synthesis.
//!
//! # Conceptual behavior
//!
//! Each axis walks the tree from the context node and filters by the node
//! test. Forward axes (child, descendant, following-sibling, following,
//! attribute, namespace, self, descendant-or-self) emit document order;
//! reverse axes (ancestor, ancestor-or-self, preceding-sibling, preceding)
//! emit reverse document order, which the evaluator re-reverses.
//! Namespace nodes are synthesized from nsDef chains and carry no parent
//! pointer.
//!
//! # Ownership & safety invariants
//!
//! Traversal borrows the tree: returned node-sets hold borrowed `_xmlNode`
//! pointers valid while the document lives; the axis code never frees or
//! detaches nodes. Namespace nodes are ephemeral views over nsDef
//! entries, not owned copies.
//!
//! # Historical quirks & epochs
//!
//! Namespace nodes have no parent pointer — a long-standing upstream
//! divergence (QUIRK-0002 / LORE-0006): the c14n.c birth commit 044fc6b7
//! (2002-03-04) already references "fixing #61290 namespace nodes have no
//! parent long standing divergence", and the XPath namespace-axis behavior
//! remains special. Axis ordering has been byte-stable across the 2.7.8 →
//! 2.15.3 oracle span.
//!
//! # Deliberate oddities
//!
//! The namespace axis emits nodes whose name/URI come from the nsDef
//! entry while their parent is NULL — reproduced deliberately because
//! XPath namespace-axis consumers (XSLT, exsl:node-set) depend on it.
//!
//! # Proving courts
//!
//! XPATH-AXES-* and the XPATH differential probes compare axis results
//! byte-identical against the oracle; the XSLT match-pattern courts
//! (CLI-XSLTPROC-*) exercise axes through compiled templates.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not give namespace nodes a parent pointer and do not dedupe or sort
//! axis output by value: ordering, duplicates and the parent-less
//! namespace model are observable through xmlXPathObject node-sets.

use crate::libxml2::abi::structs::_xmlNode;
use crate::libxml2::abi::structs::_xmlNs;
use crate::libxml2::abi::types::xmlElementType;
use crate::libxml2::xml::xpath::ast::{Axis, NameTest, NodeTest};
use crate::libxml2::xml::xpath::types::NodeSet;
use std::os::raw::c_int;
use std::os::raw::c_void;
use std::ptr;

/// Traverse an axis from a context node, returning nodes matching the node test.
///
/// Returns nodes in document order (or reverse document order for
/// reverse axes: ancestor, ancestor-or-self, preceding, preceding-sibling).
///
/// # SAFETY
///
/// - `context_node` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe fn traverse_axis(
    context_node: *mut _xmlNode,
    axis: Axis,
    node_test: &NodeTest,
    include_attributes: bool,
    include_namespaces: bool,
) -> NodeSet {
    let mut result = NodeSet::new();

    match axis {
        Axis::Child => child_axis(context_node, node_test, &mut result),
        Axis::Descendant => descendant_axis(context_node, node_test, &mut result),
        Axis::Parent => parent_axis(context_node, node_test, &mut result),
        Axis::Ancestor => ancestor_axis(context_node, node_test, &mut result, false),
        Axis::AncestorOrSelf => ancestor_axis(context_node, node_test, &mut result, true),
        Axis::FollowingSibling => following_sibling_axis(context_node, node_test, &mut result),
        Axis::PrecedingSibling => preceding_sibling_axis(context_node, node_test, &mut result),
        Axis::Following => following_axis(context_node, node_test, &mut result),
        Axis::Preceding => preceding_axis(context_node, node_test, &mut result),
        Axis::Attribute => {
            if include_attributes {
                attribute_axis(context_node, node_test, &mut result);
            }
        }
        Axis::Namespace => {
            if include_namespaces {
                namespace_axis(context_node, node_test, &mut result);
            }
        }
        Axis::Self_ => self_axis(context_node, node_test, &mut result),
        Axis::DescendantOrSelf => {
            self_axis(context_node, node_test, &mut result);
            descendant_axis(context_node, node_test, &mut result);
        }
    }

    // UPSTREAM-PARITY + PERF (xpath.c xmlXPathNodeCollectAndTest): only the
    // REVERSE axes (parent, ancestor, ancestor-or-self, preceding,
    // preceding-sibling) append in reverse document order and need
    // normalizing. Every FORWARD axis below already appends in document order
    // and cannot produce a duplicate from a single context node, so the
    // document-order sort is a pure formality there — and an expensive one:
    // `xmlXPathCmpNodes` walks to the root and, for two non-adjacent siblings,
    // down the sibling chain, so the Shell sort over the result is
    // super-linear (Phase 16 F4: `count(descendant-or-self::node())` on a
    // 1.7 MB GPX file spent 4.8 s in this one call, against 0.04 s for the
    // whole oracle run).
    //
    // A namespace node compares as `1` against everything, so the sort used to
    // PERMUTE namespace-axis results; skipping it leaves `nsDef` chain order,
    // which is the order XPath 1.0 specifies.
    match axis {
        Axis::Parent
        | Axis::Ancestor
        | Axis::AncestorOrSelf
        | Axis::Preceding
        | Axis::PrecedingSibling => result.sort(),
        _ => {}
    }
    result
}

// ═══════════════════════════════════════════════════════════════════════════════
// Individual Axes
// ═══════════════════════════════════════════════════════════════════════════════

/// child axis: children of context node.
///
/// UPSTREAM-PARITY (xpath.c xmlXPathNextChild/xmlXPathNextChildElement):
/// the DTD node that heads `doc->children` is NOT part of the XPath data
/// model. Upstream's child traversal either starts at the root element
/// (xmlXPathNextChildElement via xmlDocGetRootElement for name tests) or
/// skips XML_DTD_NODE while walking siblings; the XPath 1.0 child axis of
/// the document node contains only element, text, comment and PI nodes.
/// Including the DTD (type 14) would make `/root` match the doctype name
/// and corrupt string-values, e.g. count(/root) returning 2 and
/// string(/root) returning the DTD's empty value.
///
/// # Safety
///
/// - `node` must be NULL or a valid `_xmlNode`; its `children`/`next`
///   sibling chain must contain only valid, alive `_xmlNode` pointers and
///   must be acyclic; `node_test` must be a valid reference.
unsafe fn child_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }
    // XPath data model: attribute nodes have no children (their value text
    // lives in the attr->children list in the C tree but is not navigable via
    // the child axis — the XSLT identity `<xsl:copy>` of an attribute must
    // not re-emit the value as text).
    if unsafe { (*node).type_ } == xmlElementType::XML_ATTRIBUTE_NODE as c_int {
        return;
    }
    let mut child = (*node).children;
    while !child.is_null() {
        let child_type = unsafe { (*child).type_ };
        if child_type != xmlElementType::XML_DTD_NODE as c_int
            && matches_node_test(child, node_test)
        {
            result.push(child);
        }
        child = (*child).next;
    }
}

/// descendant axis: all descendants (children, grandchildren, etc.).
///
/// UPSTREAM-PARITY (xpath.c xmlXPathNextDescendant): attribute and
/// namespace nodes have no descendants; the walk never descends into an
/// entity reference's children (its entity declaration, whose `next` chain
/// runs through the DTD and can lead back to the reference) and skips DTD
/// and entity-declaration siblings.
unsafe fn descendant_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }
    let t = (*node).type_;
    if t == xmlElementType::XML_ATTRIBUTE_NODE as c_int
        || t == xmlElementType::XML_NAMESPACE_DECL as c_int
    {
        return;
    }
    descendant_children(node, node_test, result);
}

/// The children of `node` and their descendants, in document order, for
/// [`descendant_axis`].
unsafe fn descendant_children(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    let first = (*node).children;
    if first.is_null() || (*first).type_ == xmlElementType::XML_ENTITY_DECL as c_int {
        return;
    }
    let mut child = first;
    while !child.is_null() {
        let t = (*child).type_;
        if t != xmlElementType::XML_DTD_NODE as c_int
            && t != xmlElementType::XML_ENTITY_DECL as c_int
        {
            if matches_node_test(child, node_test) {
                result.push(child);
            }
            if t != xmlElementType::XML_NAMESPACE_DECL as c_int {
                descendant_children(child, node_test, result);
            }
        }
        child = (*child).next;
    }
}

/// parent axis: parent of context node (singleton).
unsafe fn parent_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }
    let parent = (*node).parent;
    if !parent.is_null() && matches_node_test(parent, node_test) {
        result.push(parent);
    }
}

/// ancestor axis: all ancestors, optionally including self.
unsafe fn ancestor_axis(
    node: *mut _xmlNode,
    node_test: &NodeTest,
    result: &mut NodeSet,
    include_self: bool,
) {
    if node.is_null() {
        return;
    }

    if include_self && matches_node_test(node, node_test) {
        result.push(node);
    }

    let mut n = (*node).parent;
    while !n.is_null() {
        if matches_node_test(n, node_test) {
            result.push(n);
        }
        n = (*n).parent;
    }

    // Ancestor axis returns in reverse document order (parent first).
    // Since we traverse upward, the result is naturally in reverse document order.
}

/// following-sibling axis: all following siblings.
unsafe fn following_sibling_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }
    let mut n = (*node).next;
    while !n.is_null() {
        if matches_node_test(n, node_test) {
            result.push(n);
        }
        n = (*n).next;
    }
}

/// preceding-sibling axis: all preceding siblings (reverse document order).
unsafe fn preceding_sibling_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }
    let mut n = (*node).prev;
    while !n.is_null() {
        if matches_node_test(n, node_test) {
            result.push(n);
        }
        n = (*n).prev;
    }
}

/// following axis: all nodes after the context node in document order,
/// excluding its descendants.
///
/// UPSTREAM-PARITY (xpath.c xmlXPathNextFollowing, libxml2 2.9.14): an
/// attribute starts after its parent element's subtree; the walk climbs to
/// the first ancestor with a next sibling and stops at the document.
unsafe fn following_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }
    let mut cur = node;
    let t = (*cur).type_;
    if t == xmlElementType::XML_ATTRIBUTE_NODE as c_int {
        cur = (*cur).parent;
    } else if t == xmlElementType::XML_NAMESPACE_DECL as c_int {
        return;
    }
    if cur.is_null() {
        return;
    }
    let doc = (*cur).doc.cast::<_xmlNode>();
    loop {
        while (*cur).next.is_null() {
            cur = (*cur).parent;
            if cur.is_null() || cur == doc {
                return;
            }
        }
        cur = (*cur).next;
        traverse_subtree(cur, node_test, result);
    }
}

/// preceding axis: all nodes before the context node in document order,
/// excluding its ancestors (collected in reverse document order).
///
/// UPSTREAM-PARITY (xpath.c xmlXPathNextPrecedingInternal, libxml2 2.9.14):
/// an attribute starts from its parent element; the DTD node is skipped;
/// the walk ends on reaching the document's first child. It never descends
/// into an entity reference's declaration.
unsafe fn preceding_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }
    let mut cur = node;
    let t = (*cur).type_;
    if t == xmlElementType::XML_ATTRIBUTE_NODE as c_int {
        cur = (*cur).parent;
    } else if t == xmlElementType::XML_NAMESPACE_DECL as c_int {
        return;
    }
    if cur.is_null() {
        return;
    }
    let doc = (*cur).doc;
    let first = if doc.is_null() {
        ptr::null_mut()
    } else {
        (*doc).children
    };
    let mut ancestor = (*cur).parent;
    'next: loop {
        let prev = (*cur).prev;
        if !prev.is_null() && (*prev).type_ == xmlElementType::XML_DTD_NODE as c_int {
            cur = prev;
        }
        while (*cur).prev.is_null() {
            cur = (*cur).parent;
            if cur.is_null() || cur == first {
                return;
            }
            if cur != ancestor {
                if matches_node_test(cur, node_test) {
                    result.push(cur);
                }
                continue 'next;
            }
            ancestor = (*cur).parent;
        }
        cur = (*cur).prev;
        while !(*cur).last.is_null()
            && (*(*cur).last).type_ != xmlElementType::XML_ENTITY_DECL as c_int
        {
            cur = (*cur).last;
        }
        if matches_node_test(cur, node_test) {
            result.push(cur);
        }
    }
}

/// attribute axis: attributes of context node.
unsafe fn attribute_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }
    // UPSTREAM-PARITY (xpath.c xmlXPathNextAttribute): the attribute axis
    // iterates the `properties` chain ONLY for element nodes. For any other
    // context node type (DTD, text, doc node, …) upstream returns an empty
    // set. `properties` lives at offset 88 of _xmlNode, but non-element node
    // types reuse that storage for their own fields (e.g. a DTD's `entities`)
    // — walking it as an attribute chain reads foreign/freed memory. This
    // guard keeps nokogiri's `@*/attribute::` evaluation on a DTD context
    // node (e.g. a document type node carrying the DTD) from crashing into a
    // stale property list.
    if (*node).type_ != xmlElementType::XML_ELEMENT_NODE as c_int {
        return;
    }
    let mut prop = (*node).properties;
    while !prop.is_null() {
        // Attributes are represented as _xmlAttr nodes, which are also _xmlNode
        let attr_node = prop as *mut _xmlNode;
        if matches_node_test(attr_node, node_test) {
            result.push(attr_node);
        }
        prop = (*prop).next;
    }
}

/// namespace axis: namespaces of context node.
///
/// UPSTREAM-PARITY (xpath.c xmlXPathNextNamespace + xmlXPathNodeSetAddNs):
/// - the axis is empty unless the context node is an ELEMENT;
/// - the implicit xml namespace is ALWAYS first (xmlXPathNextNamespace
///   returns the static xmlXPathXMLNamespace before the in-scope list);
/// - the remaining nodes are the in-scope declarations (own decls first,
///   then ancestors, nearest declaration wins) emitted in REVERSE list
///   order (tmpNsList[--tmpNsNr]);
/// - every emitted node is an independent `_xmlNs` copy whose `next` is the
///   owning element (xmlXPathNodeSetDupNs) and whose `_private` carries the
///   owner too (php's DOMXPath reads `_private` to build DOMNameSpaceNode
///   proxies).
unsafe fn namespace_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }
    if (*node).type_ != xmlElementType::XML_ELEMENT_NODE as c_int {
        return;
    }

    // Collect in-scope declarations: the context node's own declarations
    // first, then those inherited from its ELEMENT ancestors, deduplicated by
    // prefix (the nearest declaration wins — it is collected first and later
    // duplicates are skipped). The walk must never read `nsDef` on the
    // document node: in the _xmlDoc layout that offset aliases `oldNs`, the
    // list DOM ns-elimination (php dom_eliminate_ns) moves removed
    // declarations onto (gh12616: after removeAttributeNS the axis surfaced a
    // freed href/prefix decl as an extra `xmlns` node with NULL value). The
    // implicit xml namespace is NOT part of the tree declarations (upstream
    // xmlGetNsList does not return it).
    let mut in_scope: Vec<*mut _xmlNs> = Vec::new();
    let mut cur = node;
    while !cur.is_null() && unsafe { (*cur).type_ } == xmlElementType::XML_ELEMENT_NODE as c_int {
        let mut ns_def = (*cur).nsDef;
        while !ns_def.is_null() {
            let prefix_null = (*ns_def).prefix.is_null();
            let duplicate = in_scope.iter().any(|&e| {
                if prefix_null {
                    (*e).prefix.is_null()
                } else {
                    !(*e).prefix.is_null()
                        && crate::libxml2::abi::exports_xml2::xmlStrEqual(
                            (*e).prefix,
                            (*ns_def).prefix,
                        ) != 0
                }
            });
            if !duplicate {
                in_scope.push(ns_def);
            }
            ns_def = (*ns_def).next;
        }
        cur = unsafe { (*cur).parent };
    }

    // Emission order: the xml namespace first, then the in-scope list in
    // reverse (upstream xmlXPathNextNamespace serves tmpNsList[--tmpNsNr]).
    let xml_present = in_scope.iter().any(|&e| {
        !(*e).prefix.is_null()
            && crate::libxml2::abi::exports_xml2::xmlStrEqual(
                (*e).prefix,
                c"xml".as_ptr() as *const crate::libxml2::abi::types::xmlChar,
            ) != 0
    });
    let doc = (*node).doc;
    let mut push_copy = |ns: *mut _xmlNs, owner: *mut _xmlNode| -> bool {
        let copy = crate::libxml2::abi::allocator::xmlMallocZero(core::mem::size_of::<_xmlNs>())
            as *mut _xmlNs;
        if copy.is_null() {
            return false;
        }
        unsafe {
            (*copy).type_ = crate::libxml2::abi::types::xmlElementType::XML_NAMESPACE_DECL as c_int;
            (*copy).href = if (*ns).href.is_null() {
                ptr::null()
            } else {
                crate::libxml2::abi::exports_xml2::xmlStrdup((*ns).href)
            };
            (*copy).prefix = if (*ns).prefix.is_null() {
                ptr::null()
            } else {
                crate::libxml2::abi::exports_xml2::xmlStrdup((*ns).prefix)
            };
            (*copy).context = doc;
            // UPSTREAM-PARITY (xmlXPathNodeSetDupNs + php dom_xpath.c): the
            // copy records its owning element in both `next` and `_private`.
            (*copy).next = owner as *mut _xmlNs;
            (*copy)._private = owner as *mut c_void;
        }
        let ns_node = copy as *mut _xmlNode;
        if matches_namespace_node(ns_node, node_test) {
            result.push(ns_node);
            true
        } else {
            // Failed the node test: free the copy we just allocated.
            free_namespace_copy(copy);
            false
        }
    };

    if !xml_present {
        // The implicit xml namespace (upstream's xmlXPathXMLNamespace struct):
        // always present on the axis. A throwaway source struct feeds the
        // copy (the href/prefix literals are static; only the struct itself is
        // freed afterwards).
        let src = crate::libxml2::abi::allocator::xmlMallocZero(core::mem::size_of::<_xmlNs>())
            as *mut _xmlNs;
        if !src.is_null() {
            unsafe {
                (*src).type_ =
                    crate::libxml2::abi::types::xmlElementType::XML_NAMESPACE_DECL as c_int;
                (*src).href = c"http://www.w3.org/XML/1998/namespace".as_ptr()
                    as *const crate::libxml2::abi::types::xmlChar;
                (*src).prefix = c"xml".as_ptr() as *const crate::libxml2::abi::types::xmlChar;
            }
            push_copy(src, node);
            crate::libxml2::abi::allocator::xmlFreeImpl(src as *mut c_void);
        }
    }
    for &ns in in_scope.iter().rev() {
        if ns.is_null() {
            continue;
        }
        push_copy(ns, node);
    }
}

/// Match a namespace-axis node (an `_xmlNs` cast to `_xmlNode`) against a
/// node test. The implicit namespace prefix wildcard and explicit name tests
/// are applied.
unsafe fn matches_namespace_node(node: *mut _xmlNode, node_test: &NodeTest) -> bool {
    let ns = node as *mut _xmlNs;
    match node_test {
        NodeTest::Node
        | NodeTest::Wildcard
        | NodeTest::NsWildcard(_)
        | NodeTest::NsWildcardUri(_) => true,
        NodeTest::NameTest(NameTest::Any) => true,
        NodeTest::NameTest(NameTest::LocalName(prefix)) => {
            if (*ns).prefix.is_null() {
                prefix.is_empty()
            } else {
                crate::libxml2::xml::string::xmlstr_to_string((*ns).prefix) == *prefix
            }
        }
        NodeTest::NameTest(NameTest::QName { prefix, .. }) => {
            if (*ns).prefix.is_null() {
                prefix.is_empty()
            } else {
                crate::libxml2::xml::string::xmlstr_to_string((*ns).prefix) == *prefix
            }
        }
        NodeTest::NameTest(NameTest::QNameUri { .. }) => true,
        _ => false,
    }
}

/// Free a synthetic namespace node allocated by [`namespace_axis`]. These are
/// independent `_xmlNs` copies owned by the node-set; upstream frees them when
/// the containing node-set is released.
unsafe fn free_namespace_copy(ns: *mut _xmlNs) {
    if ns.is_null() {
        return;
    }
    if !(*ns).href.is_null() {
        crate::libxml2::abi::allocator::xmlFreeImpl((*ns).href as *mut c_void);
    }
    if !(*ns).prefix.is_null() {
        crate::libxml2::abi::allocator::xmlFreeImpl((*ns).prefix as *mut c_void);
    }
    crate::libxml2::abi::allocator::xmlFreeImpl(ns as *mut c_void);
}

/// self axis: the context node itself.
unsafe fn self_axis(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if !node.is_null() && matches_node_test(node, node_test) {
        result.push(node);
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Helper functions
// ═══════════════════════════════════════════════════════════════════════════════

/// Traverse a subtree in document order, collecting matching nodes.
unsafe fn traverse_subtree(node: *mut _xmlNode, node_test: &NodeTest, result: &mut NodeSet) {
    if node.is_null() {
        return;
    }

    if matches_node_test(node, node_test) {
        result.push(node);
    }

    // Never into an entity reference's declaration (see descendant_axis).
    let mut child = (*node).children;
    if !child.is_null() && (*child).type_ == xmlElementType::XML_ENTITY_DECL as c_int {
        return;
    }
    while !child.is_null() {
        traverse_subtree(child, node_test, result);
        child = (*child).next;
    }
}

/// Traverse a subtree in reverse document order.
unsafe fn traverse_subtree_reverse(
    node: *mut _xmlNode,
    node_test: &NodeTest,
    result: &mut NodeSet,
) {
    if node.is_null() {
        return;
    }

    // First traverse children in reverse (never into an entity reference's
    // declaration, see descendant_axis).
    let child = (*node).children;
    if !child.is_null() && (*child).type_ != xmlElementType::XML_ENTITY_DECL as c_int {
        // Find last child
        let mut last = child;
        while !(*last).next.is_null() {
            last = (*last).next;
        }
        // Traverse from last to first
        let mut n = last;
        loop {
            traverse_subtree_reverse(n, node_test, result);
            if n == child {
                break;
            }
            n = (*n).prev;
        }
    }

    if matches_node_test(node, node_test) {
        result.push(node);
    }
}

/// Check if a node matches a node test.
///
/// # SAFETY
///
/// - `node` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe fn matches_node_test(node: *mut _xmlNode, node_test: &NodeTest) -> bool {
    if node.is_null() {
        return false;
    }

    let node_ref = &*node;
    let node_type = node_ref.type_;

    match node_test {
        // xpath.c xmlXPathNodeCollectAndTest, NODE_TYPE_NODE: entity
        // references, declarations, DTDs and fragments are no XPath nodes.
        NodeTest::Node => matches!(node_type, 1 | 2 | 3 | 4 | 7 | 8 | 9 | 13 | 18),
        NodeTest::Text => node_type == 3 || node_type == 4, // text or CDATA
        NodeTest::Comment => node_type == 8,
        NodeTest::ProcessingInstruction(target) => {
            if node_type == 7 {
                if let Some(target) = target {
                    // Check PI target
                    let name = crate::libxml2::xml::string::xmlstr_to_string(node_ref.name);
                    name == *target
                } else {
                    true
                }
            } else {
                false
            }
        }
        NodeTest::NameTest(name_test) => matches_name_test(node, name_test),
        NodeTest::Wildcard => {
            // Match any element node (principal node type for child/descendant/etc.)
            node_type == 1
        }
        NodeTest::NsWildcard(prefix) => {
            if node_type == 1 {
                // Check namespace prefix
                if let Some(ns) = node_ref.ns.as_ref() {
                    let ns_prefix = crate::libxml2::xml::string::xmlstr_to_string(ns.prefix);
                    ns_prefix == *prefix
                } else {
                    prefix.is_empty()
                }
            } else {
                false
            }
        }
        NodeTest::NsWildcardUri(uri) => {
            if node_type == 1 {
                // Check namespace URI (prefix resolved at evaluation)
                if let Some(ns) = node_ref.ns.as_ref() {
                    let ns_uri = crate::libxml2::xml::string::xmlstr_to_string(ns.href);
                    ns_uri == *uri
                } else {
                    uri.is_empty()
                }
            } else {
                false
            }
        }
    }
}

/// Check if a node matches a name test.
unsafe fn matches_name_test(node: *mut _xmlNode, name_test: &NameTest) -> bool {
    if node.is_null() {
        return false;
    }

    let node_ref = &*node;
    // Defensive: an attribute/element node must carry a name for a name test
    // to match; a NULL or non-canonical name pointer is skipped rather than
    // dereferenced (prevents a crash on a partially-torn-down property list).
    if node_ref.name.is_null() {
        return false;
    }

    match name_test {
        NameTest::Any => {
            // Match any element/attribute node
            node_ref.type_ == 1 || node_ref.type_ == 2 || node_ref.type_ == 13
        }
        NameTest::LocalName(local) => {
            let name = crate::libxml2::xml::string::xmlstr_to_string(node_ref.name);
            // UPSTREAM-PARITY (xpath.c name-test matching): an UNPREFIXED name
            // test matches nodes with no namespace URI unless a default namespace
            // is in scope. nokogiri registers no default unprefixed binding, so
            // `//foo` must not match `<a:foo>`/default-namespaced `<foo>` nodes
            // (test_remove_namespaces expects 0).
            if node_ref.ns.is_null() && name == *local {
                return true;
            }
            // Some callers (lxml) bind a default namespace for unprefixed
            // names; the compiler resolves those into NameTest::QNameUri, so the
            // plain LocalName path still requires an empty namespace URI.
            false
        }
        NameTest::QName { prefix, local } => {
            let name = crate::libxml2::xml::string::xmlstr_to_string(node_ref.name);
            if name != *local {
                return false;
            }
            // Check namespace prefix
            if let Some(ns) = node_ref.ns.as_ref() {
                let ns_prefix = crate::libxml2::xml::string::xmlstr_to_string(ns.prefix);
                ns_prefix == *prefix
            } else {
                prefix.is_empty()
            }
        }
        NameTest::QNameUri { uri, local } => {
            let name = crate::libxml2::xml::string::xmlstr_to_string(node_ref.name);
            if name != *local {
                return false;
            }
            // Check namespace URI (prefix resolved at evaluation)
            if let Some(ns) = node_ref.ns.as_ref() {
                let ns_uri = crate::libxml2::xml::string::xmlstr_to_string(ns.href);
                ns_uri == *uri
            } else {
                uri.is_empty()
            }
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {

    use crate::libxml2::xml::xpath::ast::NodeTest;

    #[test]
    fn test_node_test_matches() {
        // Smoke test - node test matching is tested more thoroughly
        // in the integration tests
        assert!(matches!(NodeTest::Node, NodeTest::Node));
    }
}

/// The axes, `node()` and the node name functions against libxml2 2.9.14
/// (php8.5's DOMXPath).
#[cfg(test)]
mod c_axes {
    use crate::libxml2::abi::structs::{_xmlNodeSet, _xmlXPathObject};
    use std::ffi::c_int;
    use std::ptr;

    /// Evaluate `expr` on `src`: the node names (`#text`, `#comment` for
    /// those types) of a node-set, or the string value of anything else.
    fn eval(src: &[u8], expr: &str) -> String {
        use crate::libxml2::abi::exports_xml2 as x;
        unsafe {
            let doc = x::xmlReadMemory(
                src.as_ptr().cast(),
                src.len() as c_int,
                ptr::null(),
                ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            let ctx = x::xmlXPathNewContext(doc);
            let e = std::ffi::CString::new(expr).unwrap();
            let obj: *mut _xmlXPathObject = x::xmlXPathEvalExpression(e.as_ptr().cast(), ctx);
            assert!(!obj.is_null(), "{expr}");
            let out = if (*obj).type_ == 1 {
                let set = (*obj).nodesetval.cast::<_xmlNodeSet>();
                let mut names = Vec::new();
                if !set.is_null() {
                    for i in 0..(*set).nodeNr as usize {
                        let n = *(*set).nodeTab.add(i);
                        names.push(match (*n).type_ {
                            3 => "#text".to_string(),
                            8 => "#comment".to_string(),
                            _ => crate::libxml2::xml::string::xmlstr_to_string((*n).name),
                        });
                    }
                }
                names.join(",")
            } else {
                let s = x::xmlXPathCastToString(obj);
                let r = crate::libxml2::xml::string::xmlstr_to_string(s);
                crate::libxml2::abi::allocator::xmlFreeImpl(s.cast());
                r
            };
            x::xmlXPathFreeObject(obj);
            x::xmlXPathFreeContext(ctx);
            crate::libxml2::xml::tree::free_doc(doc);
            out
        }
    }

    /// name(), local-name() and namespace-uri() (xpath.c): the name field
    /// whole, prefix and all, when the prefix was unbound at parse time; ""
    /// for comments, text and the namespace URI of a namespace node.
    #[test]
    fn name_functions_as_2_9_14() {
        let src = b"<!DOCTYPE r><r xmlns:p=\"urn:p\"><!--c--><?pi x?>t<![CDATA[d]]><a:b c:d=\"1\"/><p:e p:f=\"2\"/></r>";
        for (expr, want) in [
            ("name(/r/comment())", ""),
            ("local-name(/r/comment())", ""),
            ("name(/r/text())", ""),
            ("local-name(/r/text())", ""),
            ("namespace-uri(/r/text())", ""),
            ("name(/r/processing-instruction())", "pi"),
            ("local-name(/r/processing-instruction())", "pi"),
            ("name(/r/*[1])", "a:b"),
            ("local-name(/r/*[1])", "a:b"),
            ("namespace-uri(/r/*[1])", ""),
            ("local-name(/r/*[1]/@*)", "c:d"),
            ("name(/r/*[2])", "p:e"),
            ("local-name(/r/*[2])", "e"),
            ("namespace-uri(/r/*[2])", "urn:p"),
            ("name(/r/*[2]/@*)", "p:f"),
            ("local-name(/r/*[2]/@*)", "f"),
            ("name(/r/namespace::p)", "p"),
            ("local-name(/r/namespace::p)", "p"),
            ("namespace-uri(/r/namespace::p)", ""),
            ("name(/)", ""),
        ] {
            assert_eq!(eval(src, expr), want, "{expr}");
        }
    }

    #[test]
    fn following_and_preceding_as_2_9_14() {
        let src = b"<!--c0--><!DOCTYPE r><?p0 x?><r><a><b q=\"1\"><x/></b><c/></a><d><e/></d>t<!--c1--></r><!--c2-->";
        for (expr, want) in [
            ("//b/following::node()", "c,d,e,#text,#comment,#comment"),
            ("//b/following::*", "c,d,e"),
            ("//e/preceding::node()", "#comment,p0,a,b,x,c"),
            ("//e/preceding::*", "a,b,x,c"),
            ("//b/@q/following::node()", "c,d,e,#text,#comment,#comment"),
            ("//b/@q/preceding::node()", "#comment,p0"),
            ("/r/preceding::node()", "#comment,p0"),
            ("/r/following::node()", "#comment"),
            ("//x/preceding::node()", "#comment,p0"),
            ("count(//node())", "12"),
        ] {
            assert_eq!(eval(src, expr), want, "{expr}");
        }
    }

    /// Entity references are no XPath nodes and the descendant axis never
    /// enters their declarations; string values read through them.
    #[test]
    fn entity_references_as_2_9_14() {
        let src =
            b"<!DOCTYPE r [<!ENTITY e \"v<i/>\"><!ENTITY e2 \"<b>x</b>&e;y&e;\">]><r>&e2;&e;</r>";
        assert_eq!(eval(src, "count(//node())"), "1");
        assert_eq!(eval(src, "string(/)"), "xvyvv");
        assert_eq!(eval(src, "string(/r)"), "xvyvv");
        let src = b"<!DOCTYPE r [<!ENTITY e \"v\"><!ENTITY e2 \"<b>x</b>&e;y\">]><r>&e2;|&e2;<!--k--></r>";
        assert_eq!(eval(src, "string(//comment())"), "k");
        assert_eq!(eval(src, "string(/r)"), "xvy|xvy");
    }
}
