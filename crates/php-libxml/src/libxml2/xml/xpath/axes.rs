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

use crate::libxml2::abi::structs::{_xmlDoc, _xmlNode, _xmlNs};
use crate::libxml2::abi::types::xmlElementType;
use crate::libxml2::xml::string::xmlstr_is;
use crate::libxml2::xml::xpath::ast::{Axis, NameTest, NodeTest, Step};
use crate::libxml2::xml::xpath::context::NsMap;
use crate::libxml2::xml::xpath::types::NodeSet;
use std::os::raw::c_int;
use std::os::raw::c_void;
use std::ptr;

const ELEMENT: c_int = xmlElementType::XML_ELEMENT_NODE as c_int;
const ATTRIBUTE: c_int = xmlElementType::XML_ATTRIBUTE_NODE as c_int;
const TEXT: c_int = xmlElementType::XML_TEXT_NODE as c_int;
const CDATA: c_int = xmlElementType::XML_CDATA_SECTION_NODE as c_int;
const PI: c_int = xmlElementType::XML_PI_NODE as c_int;
const COMMENT: c_int = xmlElementType::XML_COMMENT_NODE as c_int;
const DOCUMENT: c_int = xmlElementType::XML_DOCUMENT_NODE as c_int;
const FRAGMENT: c_int = xmlElementType::XML_DOCUMENT_FRAG_NODE as c_int;
const HTML_DOCUMENT: c_int = xmlElementType::XML_HTML_DOCUMENT_NODE as c_int;
const DTD: c_int = xmlElementType::XML_DTD_NODE as c_int;
const ENTITY_DECL: c_int = xmlElementType::XML_ENTITY_DECL as c_int;
const NAMESPACE: c_int = xmlElementType::XML_NAMESPACE_DECL as c_int;

/// The namespace the prefix `xml` is always bound to.
const XML_NAMESPACE: &str = "http://www.w3.org/XML/1998/namespace";

/// The node test of a step, with its prefix resolved: C's `test`, `type`,
/// `name` and `URI` in xpath.c `xmlXPathNodeCollectAndTest`. The names are
/// borrowed from the expression and the context, and compared as bytes.
#[derive(Debug, Clone, Copy)]
pub struct StepTest<'a> {
    kind: Kind<'a>,
    /// The node type a name or `*` is asked of: attributes on the attribute
    /// axis, namespaces on the namespace axis, else elements.
    principal: c_int,
}

#[derive(Debug, Clone, Copy)]
enum Kind<'a> {
    /// `node()`
    Node,
    /// `text()`
    Text,
    /// `comment()`
    Comment,
    /// `processing-instruction()`, or with the name
    Pi(Option<&'a [u8]>),
    /// `*`
    Any,
    /// `prefix:*`, by URI
    AnyIn(&'a [u8]),
    /// `name`
    Name(&'a [u8]),
    /// `prefix:name`, by URI and name
    NameIn(&'a [u8], &'a [u8]),
}

impl<'a> StepTest<'a> {
    /// The test of `step`, its prefix looked up among `namespaces`
    /// (xmlXPathNsLookup: `xml` needs no binding). A prefix without a
    /// binding is XPATH_UNDEF_PREFIX_ERROR.
    pub fn new(step: &'a Step, namespaces: &'a NsMap) -> Result<Self, String> {
        let uri = |prefix: &str| -> Result<&'a [u8], String> {
            if prefix == "xml" {
                return Ok(XML_NAMESPACE.as_bytes());
            }
            namespaces
                .get(prefix)
                .map(str::as_bytes)
                .ok_or_else(|| undefined_prefix(prefix))
        };
        let kind = match &step.node_test {
            NodeTest::Node => Kind::Node,
            NodeTest::Text => Kind::Text,
            NodeTest::Comment => Kind::Comment,
            NodeTest::ProcessingInstruction(name) => {
                Kind::Pi(name.as_ref().map(|name| name.as_bytes()))
            }
            NodeTest::Wildcard | NodeTest::NameTest(NameTest::Any) => Kind::Any,
            NodeTest::NsWildcard(prefix) if prefix.is_empty() => Kind::Any,
            NodeTest::NsWildcard(prefix) => Kind::AnyIn(uri(prefix)?),
            NodeTest::NsWildcardUri(uri) => Kind::AnyIn(uri.as_bytes()),
            NodeTest::NameTest(NameTest::LocalName(name)) => Kind::Name(name.as_bytes()),
            NodeTest::NameTest(NameTest::QName { prefix, local }) if prefix.is_empty() => {
                Kind::Name(local.as_bytes())
            }
            NodeTest::NameTest(NameTest::QName { prefix, local }) => {
                Kind::NameIn(uri(prefix)?, local.as_bytes())
            }
            NodeTest::NameTest(NameTest::QNameUri { uri, local }) => {
                Kind::NameIn(uri.as_bytes(), local.as_bytes())
            }
        };
        Ok(Self {
            kind,
            principal: match step.axis {
                Axis::Attribute => ATTRIBUTE,
                Axis::Namespace => NAMESPACE,
                _ => ELEMENT,
            },
        })
    }

    /// Whether `node` passes (the switch in `xmlXPathNodeCollectAndTest`).
    ///
    /// # Safety
    ///
    /// `node` is a live node, or a live `_xmlNs` as a node-set holds one.
    #[inline]
    pub unsafe fn matches(&self, node: *mut _xmlNode) -> bool {
        // SAFETY: the caller's guarantee; a namespace has its type where a
        // node has it, and nothing else of one is read as a node's.
        unsafe {
            let t = (*node).type_;
            match self.kind {
                Kind::Node => matches!(
                    t,
                    ELEMENT
                        | ATTRIBUTE
                        | TEXT
                        | CDATA
                        | PI
                        | COMMENT
                        | DOCUMENT
                        | HTML_DOCUMENT
                        | NAMESPACE
                ),
                Kind::Text => t == TEXT || t == CDATA,
                Kind::Comment => t == COMMENT,
                Kind::Pi(name) => t == PI && name.is_none_or(|name| xmlstr_is((*node).name, name)),
                _ if t != self.principal => false,
                Kind::Any => true,
                _ if t == NAMESPACE => match self.kind {
                    Kind::Name(name) | Kind::NameIn(_, name) => {
                        xmlstr_is((*node.cast::<_xmlNs>()).prefix, name)
                    }
                    _ => true,
                },
                Kind::AnyIn(uri) => in_namespace(node, uri),
                Kind::Name(name) => {
                    let ns = (*node).ns;
                    (ns.is_null() || (t == ATTRIBUTE && (*ns).prefix.is_null()))
                        && xmlstr_is((*node).name, name)
                }
                Kind::NameIn(uri, name) => xmlstr_is((*node).name, name) && in_namespace(node, uri),
            }
        }
    }
}

/// The evaluator's text for XPATH_UNDEF_PREFIX_ERROR.
#[cold]
fn undefined_prefix(prefix: &str) -> String {
    format!("Undefined namespace prefix: {prefix}")
}

/// Whether the element or attribute is in the namespace `uri`.
unsafe fn in_namespace(node: *mut _xmlNode, uri: &[u8]) -> bool {
    // SAFETY: the caller has a live element or attribute.
    unsafe {
        let ns = (*node).ns;
        !ns.is_null() && xmlstr_is((*ns).href, uri)
    }
}

/// Whether the nodes of the axis come in reverse document order.
pub const fn is_reverse(axis: Axis) -> bool {
    matches!(
        axis,
        Axis::Ancestor | Axis::AncestorOrSelf | Axis::Preceding | Axis::PrecedingSibling
    )
}

/// Call `f` for each node of the axis of `node`, in the order of the axis
/// (from the node outwards), until one call returns true: the
/// `xmlXPathNext*` functions of xpath.c. `doc` is the document of the
/// context, the parent of a node that has none. The namespace axis makes its
/// nodes: see [`namespace_axis`].
///
/// No walk goes into an entity's declaration, which is what the children of
/// an entity reference are.
///
/// # Safety
///
/// `node` is a live node or `_xmlNs`, and `doc` NULL or live; `f` does not
/// change the tree.
#[inline]
pub unsafe fn visit<F: FnMut(*mut _xmlNode) -> bool>(
    node: *mut _xmlNode,
    doc: *mut _xmlDoc,
    axis: Axis,
    f: &mut F,
) -> bool {
    // SAFETY: only fields that the type of a node has are read, along the
    // links of a live tree.
    unsafe {
        let t = (*node).type_;
        let on_tree = t != ATTRIBUTE && t != NAMESPACE;
        match axis {
            Axis::Self_ => f(node),
            Axis::Child => {
                on_tree && !matches!(t, 15 | 16 | ENTITY_DECL) && chain((*node).children, f)
            }
            Axis::Attribute => {
                if t != ELEMENT {
                    return false;
                }
                let mut attr = (*node).properties;
                while !attr.is_null() {
                    if f(attr.cast()) {
                        return true;
                    }
                    attr = (*attr).next;
                }
                false
            }
            Axis::Descendant => on_tree && descendants(node, f),
            Axis::DescendantOrSelf => f(node) || (on_tree && descendants(node, f)),
            Axis::Parent => {
                let parent = parent_of(node, doc);
                !parent.is_null() && f(parent)
            }
            Axis::Ancestor | Axis::AncestorOrSelf => {
                let mut cur = if axis == Axis::AncestorOrSelf {
                    if f(node) {
                        return true;
                    }
                    owner_of(node)
                } else {
                    parent_of(node, doc)
                };
                while !cur.is_null() {
                    if f(cur) {
                        return true;
                    }
                    cur = (*cur).parent;
                }
                false
            }
            Axis::FollowingSibling => on_tree && chain((*node).next, f),
            Axis::PrecedingSibling => {
                if !on_tree {
                    return false;
                }
                let mut cur = (*node).prev;
                while !cur.is_null() {
                    if f(cur) {
                        return true;
                    }
                    cur = (*cur).prev;
                }
                false
            }
            Axis::Following => following(if on_tree { node } else { owner_of(node) }, f),
            Axis::Preceding => preceding(if on_tree { node } else { owner_of(node) }, f),
            Axis::Namespace => false,
        }
    }
}

/// `f` on a node and those after it.
unsafe fn chain<F: FnMut(*mut _xmlNode) -> bool>(first: *mut _xmlNode, f: &mut F) -> bool {
    let mut cur = first;
    while !cur.is_null() {
        if f(cur) {
            return true;
        }
        // SAFETY: a link of a live tree.
        cur = unsafe { (*cur).next };
    }
    false
}

/// The node a node hangs from: of a namespace in a node-set, the element it
/// was taken from.
unsafe fn owner_of(node: *mut _xmlNode) -> *mut _xmlNode {
    // SAFETY: the caller has a live node or namespace.
    unsafe {
        if (*node).type_ != NAMESPACE {
            return (*node).parent;
        }
        let owner = (*node.cast::<_xmlNs>()).next.cast::<_xmlNode>();
        if owner.is_null() || (*owner).type_ == NAMESPACE {
            ptr::null_mut()
        } else {
            owner
        }
    }
}

/// `xmlXPathNextParent`, whose node without a parent has the document of the
/// context as one.
unsafe fn parent_of(node: *mut _xmlNode, doc: *mut _xmlDoc) -> *mut _xmlNode {
    // SAFETY: the caller has a live node or namespace.
    unsafe {
        let parent = owner_of(node);
        if parent.is_null()
            && !matches!(
                (*node).type_,
                ATTRIBUTE | NAMESPACE | DOCUMENT | HTML_DOCUMENT | FRAGMENT | 10
            )
        {
            doc.cast()
        } else {
            parent
        }
    }
}

/// The first child of a node, unless its children are an entity's
/// declaration.
unsafe fn first_child(node: *mut _xmlNode) -> *mut _xmlNode {
    // SAFETY: the caller has a live node of the tree.
    unsafe {
        let child = (*node).children;
        if child.is_null() || (*child).type_ == ENTITY_DECL {
            ptr::null_mut()
        } else {
            child
        }
    }
}

/// `f` on the nodes below `top`, in document order (xmlXPathNextDescendant):
/// not on a DTD or what is in it.
unsafe fn descendants<F: FnMut(*mut _xmlNode) -> bool>(top: *mut _xmlNode, f: &mut F) -> bool {
    // SAFETY: links of a live tree.
    unsafe {
        let mut cur = first_child(top);
        while !cur.is_null() {
            let t = (*cur).type_;
            if t != DTD && t != ENTITY_DECL {
                if f(cur) {
                    return true;
                }
                let child = first_child(cur);
                if !child.is_null() {
                    cur = child;
                    continue;
                }
            }
            while (*cur).next.is_null() {
                cur = (*cur).parent;
                if cur.is_null() || cur == top {
                    return false;
                }
            }
            cur = (*cur).next;
        }
        false
    }
}

/// `f` on the nodes that start after `node` ends (xmlXPathNextFollowing).
unsafe fn following<F: FnMut(*mut _xmlNode) -> bool>(node: *mut _xmlNode, f: &mut F) -> bool {
    if node.is_null() {
        return false;
    }
    // SAFETY: links of a live tree.
    unsafe {
        let mut cur = node;
        let doc = (*cur).doc.cast::<_xmlNode>();
        loop {
            while (*cur).next.is_null() {
                cur = (*cur).parent;
                if cur.is_null() || cur == doc {
                    return false;
                }
            }
            cur = (*cur).next;
            if f(cur) || descendants(cur, f) {
                return true;
            }
        }
    }
}

/// `f` on the nodes that end before `node` starts, the last first
/// (xmlXPathNextPreceding).
unsafe fn preceding<F: FnMut(*mut _xmlNode) -> bool>(node: *mut _xmlNode, f: &mut F) -> bool {
    if node.is_null() {
        return false;
    }
    // SAFETY: links of a live tree.
    unsafe {
        let mut cur = node;
        let doc = (*cur).doc;
        let first = if doc.is_null() {
            ptr::null_mut()
        } else {
            (*doc).children
        };
        let mut ancestor = (*cur).parent;
        'next: loop {
            let prev = (*cur).prev;
            if !prev.is_null() && (*prev).type_ == DTD {
                cur = prev;
            }
            while (*cur).prev.is_null() {
                cur = (*cur).parent;
                if cur.is_null() || cur == first {
                    return false;
                }
                if cur != ancestor {
                    if f(cur) {
                        return true;
                    }
                    continue 'next;
                }
                ancestor = (*cur).parent;
            }
            cur = (*cur).prev;
            while !(*cur).last.is_null() && (*(*cur).last).type_ != ENTITY_DECL {
                cur = (*cur).last;
            }
            if f(cur) {
                return true;
            }
        }
    }
}

/// The namespace nodes of an element that pass `test`, appended to `result`
/// (xmlXPathNextNamespace): `xml`, then those in scope, the outermost
/// first. Each is a copy (xmlXPathNodeSetDupNs) with the element in `next`,
/// which is where C keeps it, and in `_private`.
///
/// # Safety
///
/// `node` is a live node or `_xmlNs`.
pub unsafe fn namespace_axis(node: *mut _xmlNode, test: &StepTest<'_>, result: &mut NodeSet) {
    if (*node).type_ != ELEMENT {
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
        if test.matches(ns_node) {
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
