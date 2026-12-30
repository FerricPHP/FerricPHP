// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! [`XNode`]: a node reference that keeps its node alive through a
//! `php-libxml` handle, and [`RawNode`]: the bare `xmlNode *` that
//! `SimpleXML` walks the way the C code does (children, siblings,
//! properties, entity declarations behind entity references).
//!
//! Every `XNode` holds its [`Document`] (so the tree outlives it) and,
//! whenever the node can be reached through `php-libxml`'s navigation, a
//! [`Node`] handle that registers it as referenced: libxml2 operations
//! performed through `php-libxml` (and `SimpleXML`'s own unlink-and-free)
//! then keep it alive, exactly like `node->_private` in PHP.
//!
//! A `RawNode` holds nothing. It is made from an `XNode`, lives as long as
//! that one is borrowed, and is only used while nothing can change the
//! tree: a walk calls neither PHP code nor a libxml2 function that
//! modifies the document. What a walk finds and is to be kept goes through
//! [`XNode::hold`] first.

use std::ffi::{c_char, CStr};
use std::marker::PhantomData;
use std::ptr::NonNull;

use php_libxml::ffi as lx;
use php_libxml::tree::{Document, Node};
use php_runtime::ZStr;

use crate::ffi_extra as fx;

/// A C string from PHP bytes, truncated at the first NUL byte.
pub(crate) fn c_string(bytes: &[u8]) -> std::ffi::CString {
    std::ffi::CString::new(cstr(bytes)).unwrap_or_default()
}

/// Bytes up to the first NUL (what `xmlStrEqual` compares).
pub(crate) fn cstr(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

/// The bytes of a C string (`None` for NULL).
///
/// # Safety
/// `p` must be NULL or a NUL-terminated string valid for reads, and
/// unchanged, during `'a`.
pub(crate) unsafe fn c_bytes<'a>(p: *const u8) -> Option<&'a [u8]> {
    if p.is_null() {
        None
    } else {
        // SAFETY: guaranteed by the caller.
        Some(unsafe { CStr::from_ptr(p.cast::<c_char>()) }.to_bytes())
    }
}

/// `xmlStrEqual(p, s)` of a C string and bytes without a NUL.
///
/// # Safety
/// `p` must be NULL or a NUL-terminated string valid for reads.
unsafe fn c_equal(p: *const u8, s: &[u8]) -> bool {
    if p.is_null() {
        return false;
    }
    for (i, &b) in s.iter().enumerate() {
        // SAFETY: the bytes before are those of `s`, none of them the NUL
        // that ends the string.
        if unsafe { *p.add(i) } != b || b == 0 {
            return false;
        }
    }
    // SAFETY: as above.
    unsafe { *p.add(s.len()) == 0 }
}

/// A namespace as seen from a node (`node->ns`).
#[derive(Clone, Copy)]
pub(crate) struct RawNs<'a> {
    prefix: *const u8,
    href: *const u8,
    tree: PhantomData<&'a XNode>,
}

impl<'a> RawNs<'a> {
    /// `ns->prefix`.
    pub(crate) fn prefix(self) -> Option<&'a [u8]> {
        // SAFETY: a string of the namespace, which the tree keeps alive.
        unsafe { c_bytes(self.prefix) }
    }

    pub(crate) fn has_prefix(self) -> bool {
        !self.prefix.is_null()
    }

    /// `ns->href` (empty when NULL).
    pub(crate) fn href(self) -> &'a [u8] {
        // SAFETY: as in `prefix`.
        unsafe { c_bytes(self.href) }.unwrap_or_default()
    }

    /// `xmlStrEqual(isprefix ? ns->prefix : ns->href, name)` (`name`
    /// without a NUL; a NULL URI counts as the empty one).
    pub(crate) fn is(self, name: &[u8], isprefix: bool) -> bool {
        if !isprefix && self.href.is_null() {
            return name.is_empty();
        }
        let own = if isprefix { self.prefix } else { self.href };
        // SAFETY: as in `prefix`.
        unsafe { c_equal(own, name) }
    }
}

/// A node by address (`xmlNodePtr`), of a tree that does not change while
/// this is used. See the module docs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct RawNode<'a> {
    ptr: NonNull<lx::xmlNode>,
    tree: PhantomData<&'a XNode>,
}

/// Reads one field of the libxml2 node behind a [`RawNode`] through the
/// raw pointer. The struct there may be an `xmlAttr`, `xmlDoc`, `xmlDtd`
/// or `xmlEntity`, smaller than `xmlNode` or laid out differently past
/// the fields they share, so no `&xmlNode` to it may be made; a field
/// past the shared ones is read only once the node's type is checked.
macro_rules! field {
    ($node:ident, $field:ident) => {{
        let node: NonNull<lx::xmlNode> = $node.ptr;
        // SAFETY: the node is kept alive by the `XNode` the walk started
        // from, or by that node's document (see the module docs), and has
        // this field at `xmlNode`'s offset.
        unsafe { (*node.as_ptr()).$field }
    }};
}

impl<'a> RawNode<'a> {
    #[inline]
    fn at(ptr: *mut lx::xmlNode) -> Option<Self> {
        NonNull::new(ptr).map(|ptr| RawNode {
            ptr,
            tree: PhantomData,
        })
    }

    /// `node->type`.
    #[inline]
    pub(crate) fn kind(self) -> i32 {
        field!(self, type_)
    }

    #[inline]
    pub(crate) fn is_element(self) -> bool {
        self.kind() == lx::XML_ELEMENT_NODE
    }

    #[inline]
    pub(crate) fn is_attribute(self) -> bool {
        self.kind() == lx::XML_ATTRIBUTE_NODE
    }

    #[inline]
    pub(crate) fn is_text(self) -> bool {
        self.kind() == lx::XML_TEXT_NODE
    }

    /// `node->name` (`None` when NULL).
    pub(crate) fn name(self) -> Option<&'a [u8]> {
        let name = field!(self, name);
        // SAFETY: name is NULL or a C string owned by the node/dictionary.
        unsafe { c_bytes(name) }
    }

    /// The name as a PHP string, empty when there is none.
    pub(crate) fn name_str(self) -> ZStr {
        ZStr::new(self.name().unwrap_or_default())
    }

    /// `xmlStrEqual(node->name, name)` (`name` without a NUL).
    #[inline]
    pub(crate) fn name_is(self, name: &[u8]) -> bool {
        let own = field!(self, name);
        // SAFETY: as in `name`.
        unsafe { c_equal(own, name) }
    }

    /// `node->ns` of an element or attribute.
    pub(crate) fn ns(self) -> Option<RawNs<'a>> {
        let ns = self.ns_ptr();
        if ns.is_null() {
            return None;
        }
        // SAFETY: the namespace is kept alive by the tree (reconciled on
        // moves).
        let (prefix, href) = unsafe { ((*ns).prefix, (*ns).href) };
        Some(RawNs {
            prefix,
            href,
            tree: PhantomData,
        })
    }

    pub(crate) fn ns_ptr(self) -> *mut lx::xmlNs {
        // (Elements and attributes share the `ns` offset.)
        if self.is_element() || self.is_attribute() {
            field!(self, ns)
        } else {
            std::ptr::null_mut()
        }
    }

    /// `node->content` of a text-like node (text, CDATA, comment, PI).
    pub(crate) fn raw_content(self) -> Option<&'a [u8]> {
        if !self.is_text_like() {
            return None;
        }
        let content = field!(self, content);
        // SAFETY: content is NULL or a C string owned by the node.
        unsafe { c_bytes(content) }
    }

    /// `xmlIsBlankNode`.
    pub(crate) fn is_blank(self) -> bool {
        if !matches!(self.kind(), lx::XML_TEXT_NODE | lx::XML_CDATA_SECTION_NODE) {
            return false;
        }
        self.raw_content()
            .is_none_or(|c| c.iter().all(|&b| matches!(b, b' ' | b'\t' | b'\n' | b'\r')))
    }

    /// Whether `node->children` is non-NULL.
    pub(crate) fn has_children(self) -> bool {
        self.children().is_some()
    }

    fn is_text_like(self) -> bool {
        // These node types store content, not children (`children` is
        // never set for them).
        matches!(
            self.kind(),
            lx::XML_TEXT_NODE | lx::XML_CDATA_SECTION_NODE | lx::XML_COMMENT_NODE | lx::XML_PI_NODE
        )
    }

    pub(crate) fn has_next(self) -> bool {
        self.next().is_some()
    }

    pub(crate) fn has_prev(self) -> bool {
        !field!(self, prev).is_null()
    }

    pub(crate) fn has_parent(self) -> bool {
        self.parent().is_some()
    }

    /// `node->children`: of an entity reference, the entity's declaration
    /// (owned by the DTD), as in C. No walk here goes down into *that*
    /// node: they descend from elements only.
    #[inline]
    pub(crate) fn children(self) -> Option<Self> {
        if self.is_text_like() {
            return None;
        }
        Self::at(field!(self, children))
    }

    /// `node->next` (the next attribute for attributes).
    #[inline]
    pub(crate) fn next(self) -> Option<Self> {
        Self::at(field!(self, next))
    }

    /// `node->parent` (the document node for the root element).
    pub(crate) fn parent(self) -> Option<Self> {
        Self::at(field!(self, parent))
    }

    /// `node->properties` (first attribute of an element).
    pub(crate) fn properties(self) -> Option<Self> {
        if !self.is_element() {
            return None;
        }
        Self::at(field!(self, properties).cast())
    }

    /// The parent is an XML document node (`XML_DOCUMENT_NODE`, not an HTML
    /// one), the test simplexml.c's `asXML` and its writers make.
    pub(crate) fn parent_is_xml_document(self) -> bool {
        self.parent()
            .is_some_and(|p| p.kind() == lx::XML_DOCUMENT_NODE)
    }

    /// The parent is a document node, XML or HTML (`sxe_object_clone`).
    pub(crate) fn parent_is_document(self) -> bool {
        self.parent()
            .is_some_and(|p| matches!(p.kind(), lx::XML_DOCUMENT_NODE | lx::XML_HTML_DOCUMENT_NODE))
    }

    /// `parent->children == parent->last` for this node's parent.
    pub(crate) fn parent_has_single_child(self) -> bool {
        self.parent()
            .is_some_and(|p| field!(p, children) == field!(p, last))
    }

    /// `xmlNodeListGetString(doc, node, 1)` for the sibling list starting
    /// at this node.
    pub(crate) fn list_get_string(self) -> Option<ZStr> {
        if matches!(self.kind(), lx::XML_TEXT_NODE | lx::XML_CDATA_SECTION_NODE) && !self.has_next()
        {
            // One text node: its content is the string.
            return self.raw_content().map(ZStr::new);
        }
        // SAFETY: node and document are live; the result is a fresh string.
        unsafe { php_libxml::raw::tree::node_list_get_string(self.ptr.as_ptr()) }.map(ZStr::from)
    }

    /// The namespace declarations of this element (`nsDef`), in order.
    pub(crate) fn each_ns_def(self, mut f: impl FnMut(RawNs<'a>)) {
        if !self.is_element() {
            return;
        }
        let mut cur = field!(self, nsDef);
        while !cur.is_null() {
            // SAFETY: nsDef is a NULL-terminated list owned by the element.
            let (prefix, href, next) = unsafe { ((*cur).prefix, (*cur).href, (*cur).next) };
            f(RawNs {
                prefix,
                href,
                tree: PhantomData,
            });
            cur = next;
        }
    }
}

/// What keeps the node of an [`XNode`] alive.
#[derive(Clone)]
enum Hold {
    /// A handle of the node itself.
    Node(Node),
    /// The document whose DTD owns the node.
    Document(Document),
}

/// A reference to a node of a `SimpleXML` document. See the module docs.
#[derive(Clone)]
pub struct XNode {
    ptr: NonNull<lx::xmlNode>,
    hold: Hold,
}

impl std::fmt::Debug for XNode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let node = self.raw();
        f.debug_struct("XNode")
            .field("type", &node.kind())
            .field(
                "name",
                &node
                    .name()
                    .map(|n| php_runtime::message::text(n).into_owned()),
            )
            .finish_non_exhaustive()
    }
}

impl PartialEq for XNode {
    fn eq(&self, other: &Self) -> bool {
        self.ptr == other.ptr
    }
}

/// The topmost ancestor of `node`, itself if it has no parent.
///
/// # Safety
/// `node` must be a live node.
unsafe fn top_of(mut node: NonNull<lx::xmlNode>) -> NonNull<lx::xmlNode> {
    // SAFETY: walking parent links of live nodes.
    while let Some(parent) = NonNull::new(unsafe { (*node.as_ptr()).parent }) {
        node = parent;
    }
    node
}

impl XNode {
    /// Wraps a `php-libxml` node handle.
    pub fn from_node(node: Node) -> Self {
        Self {
            ptr: NonNull::new(node.as_ptr()).unwrap_or(NonNull::dangling()),
            hold: Hold::Node(node),
        }
    }

    /// The `php-libxml` handle of this node (for DOM interop:
    /// `dom_import_simplexml`), when it has one.
    pub fn node(&self) -> Option<&Node> {
        match &self.hold {
            Hold::Node(n) => Some(n),
            Hold::Document(_) => None,
        }
    }

    /// The owning document.
    pub fn document(&self) -> Document {
        match &self.hold {
            Hold::Node(n) => n.document(),
            Hold::Document(d) => d.clone(),
        }
    }

    pub(crate) fn doc_ptr(&self) -> *mut lx::xmlDoc {
        match &self.hold {
            Hold::Node(n) => n.doc_ptr(),
            Hold::Document(d) => d.as_ptr(),
        }
    }

    pub(crate) fn ptr(&self) -> *mut lx::xmlNode {
        self.ptr.as_ptr()
    }

    /// The node to walk from.
    #[inline]
    pub(crate) fn raw(&self) -> RawNode<'_> {
        RawNode {
            ptr: self.ptr,
            tree: PhantomData,
        }
    }

    fn loose(&self, ptr: NonNull<lx::xmlNode>) -> XNode {
        XNode {
            ptr,
            hold: Hold::Document(self.document()),
        }
    }

    /// A reference that keeps `found` alive: this node itself, or one a
    /// walk just reached from it by `children`, `next`, `properties` and
    /// `parent`.
    pub(crate) fn hold(&self, found: RawNode<'_>) -> XNode {
        if found.ptr == self.ptr {
            return self.clone();
        }
        if self.raw().kind() == lx::XML_ENTITY_REF_NODE {
            // Its child is the entity's declaration.
            return self
                .locate(found.ptr.as_ptr())
                .unwrap_or_else(|| self.loose(found.ptr));
        }
        // SAFETY: `found` is a live node, and one of this node's document:
        // only an entity reference has links that leave the tree.
        unsafe { self.adopt(found.ptr) }
    }

    /// A reference to `ptr`.
    ///
    /// # Safety
    /// `ptr` must be a live node of this node's document, attached to it
    /// or in a detached tree with a node that has handles; if this node
    /// has no handle of its own, one the document's DTD owns.
    pub(crate) unsafe fn adopt(&self, ptr: NonNull<lx::xmlNode>) -> XNode {
        let handle = match &self.hold {
            // SAFETY: the caller's.
            Hold::Node(n) => unsafe { n.reached(ptr.as_ptr()) },
            Hold::Document(_) => None,
        };
        match handle {
            Some(node) => XNode {
                ptr,
                hold: Hold::Node(node),
            },
            None => self.loose(ptr),
        }
    }

    /// A reference to `target`, a node reachable from this node or from
    /// the document node through parent links (descendants, newly created
    /// children, entity declarations); one that is not (the declaration of
    /// a predefined entity) gets no handle of its own.
    pub(crate) fn locate(&self, target: *mut lx::xmlNode) -> Option<XNode> {
        let target = NonNull::new(target)?;
        if target == self.ptr {
            return Some(self.clone());
        }
        // SAFETY: both are live nodes.
        let (top, own_top) = unsafe { (top_of(target), top_of(self.ptr)) };
        let attached = top.as_ptr() == self.doc_ptr().cast();
        // SAFETY: `target` hangs from the document node, or from the
        // detached root this node keeps alive: it is a node of this
        // document's trees.
        let handle = unsafe {
            match &self.hold {
                Hold::Node(n) if attached || top == own_top => n.reached(target.as_ptr()),
                Hold::Document(d) if attached => d.node_handle(target.as_ptr()),
                _ => None,
            }
        };
        Some(handle.map_or_else(|| self.loose(target), XNode::from_node))
    }

    /// Whether the node belongs to the document tree proper (not to the
    /// DTD: entity declarations and their content are shared with every
    /// entity reference and are never modified by `SimpleXML` here).
    pub(crate) fn is_mutable(&self) -> bool {
        let mut cur = self.ptr.as_ptr();
        while !cur.is_null() {
            // SAFETY: walking parent links of live nodes.
            let t = unsafe { (*cur).type_ };
            if matches!(
                t,
                lx::XML_DTD_NODE | lx::XML_ENTITY_DECL | lx::XML_ENTITY_NODE
            ) {
                return false;
            }
            // SAFETY: as above.
            cur = unsafe { (*cur).parent };
        }
        true
    }

    /// `sxe_unlink_node`: unlinks the node; it is freed once nothing
    /// references it any more.
    pub(crate) fn unlink(self) {
        if !self.is_mutable() {
            return;
        }
        if let Some(node) = self.node() {
            node.unlink_as_is();
        }
    }

    /// `change_node_zval`: replaces the content with `value`, escaped with
    /// `xmlEncodeEntitiesReentrant` and re-parsed by `xmlNodeSetContent`.
    pub(crate) fn set_value(&self, value: &[u8]) {
        let Some(node) = self.node() else { return };
        // An entity reference's "children" are its declaration, which
        // xmlNodeSetContent would free.
        if !self.is_mutable() || self.raw().kind() == lx::XML_ENTITY_REF_NODE {
            return;
        }
        node.set_content(&node.document().encode_entities(value));
    }

    /// `xmlNewTextChild(self, ns, name, content)` (content is raw text).
    pub(crate) fn new_text_child(
        &self,
        ns: *mut lx::xmlNs,
        name: &[u8],
        content: Option<&[u8]>,
    ) -> Option<XNode> {
        let n = c_string(name);
        // SAFETY: a C string, live during the call.
        unsafe { self.new_text_child_named(ns, n.as_ptr().cast(), content) }
    }

    /// `xmlNewTextChild(self->parent, self->ns, self->name, content)`: one
    /// more element like this one.
    pub(crate) fn new_text_sibling(&self, content: Option<&[u8]>) -> Option<XNode> {
        let node = self.raw();
        let parent = self.hold(node.parent()?);
        let name = field!(node, name);
        let name = if name.is_null() {
            c"".as_ptr().cast()
        } else {
            name
        };
        // SAFETY: a C string that this node keeps.
        unsafe { parent.new_text_child_named(node.ns_ptr(), name, content) }
    }

    /// `xmlNewTextChild(self, ns, name, content)`.
    ///
    /// # Safety
    /// `name` must be a C string, valid during the call.
    unsafe fn new_text_child_named(
        &self,
        ns: *mut lx::xmlNs,
        name: *const u8,
        content: Option<&[u8]>,
    ) -> Option<XNode> {
        if !self.is_mutable() {
            return None;
        }
        let c = content.map(c_string);
        // SAFETY: self is a live node; the new child is attached to it,
        // with a copy of the name.
        let p = unsafe {
            fx::xmlNewTextChild(
                self.ptr.as_ptr(),
                ns,
                name,
                c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr().cast()),
            )
        };
        self.locate(p)
    }

    /// `xmlNewChild(self, ns, name, content)` (content may contain entity
    /// references).
    pub(crate) fn new_child(
        &self,
        ns: *mut lx::xmlNs,
        name: &[u8],
        content: Option<&[u8]>,
    ) -> Option<XNode> {
        if !self.is_mutable() {
            return None;
        }
        let n = c_string(name);
        let c = content.map(c_string);
        // SAFETY: self is a live node; the new child is attached to it.
        let p = unsafe {
            fx::xmlNewChild(
                self.ptr.as_ptr(),
                ns,
                n.as_ptr().cast(),
                c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr().cast()),
            )
        };
        self.locate(p)
    }

    /// `xmlNewNsProp(self, ns, name, value)` (`xmlNewProp` when `ns` is NULL).
    pub(crate) fn new_prop(
        &self,
        ns: *mut lx::xmlNs,
        name: &[u8],
        value: Option<&[u8]>,
    ) -> Option<XNode> {
        if !self.raw().is_element() || !self.is_mutable() {
            return None;
        }
        let n = c_string(name);
        let v = value.map(c_string);
        // SAFETY: self is a live element; the attribute is attached to it.
        let p = unsafe {
            fx::xmlNewNsProp(
                self.ptr.as_ptr(),
                ns,
                n.as_ptr().cast(),
                v.as_ref().map_or(std::ptr::null(), |v| v.as_ptr().cast()),
            )
        };
        self.locate(p.cast())
    }

    /// `xmlSearchNsByHref(doc, self, href)`.
    pub(crate) fn search_ns_by_href(&self, href: &[u8]) -> *mut lx::xmlNs {
        let h = c_string(href);
        // SAFETY: live node and document.
        unsafe {
            php_libxml::raw::tree::search_ns_by_href(
                self.doc_ptr(),
                self.ptr.as_ptr(),
                h.as_ptr().cast(),
            )
        }
    }

    /// `xmlNewNs(self, href, prefix)` (declared on this element).
    pub(crate) fn new_ns(&self, href: &[u8], prefix: Option<&[u8]>) -> *mut lx::xmlNs {
        if !self.raw().is_element() || !self.is_mutable() {
            return std::ptr::null_mut();
        }
        let h = c_string(href);
        let p = prefix.map(c_string);
        // SAFETY: live element; the namespace is owned by its nsDef list.
        unsafe {
            lx::xmlNewNs(
                self.ptr.as_ptr(),
                h.as_ptr().cast(),
                p.as_ref().map_or(std::ptr::null(), |p| p.as_ptr().cast()),
            )
        }
    }

    /// `node->ns = ns` for an element.
    pub(crate) fn set_ns(&self, ns: *mut lx::xmlNs) {
        if self.raw().is_element() {
            // SAFETY: live element; `ns` is NULL or a namespace declared in
            // scope (or on the element itself).
            unsafe { (*self.ptr.as_ptr()).ns = ns };
        }
    }

    /// `xmlHasNsProp(self, name, uri)` is an attribute (not a DTD default).
    pub(crate) fn has_ns_prop(&self, name: &[u8], uri: Option<&[u8]>) -> bool {
        // SAFETY: live node; the result is only inspected.
        unsafe {
            let a = php_libxml::raw::tree::has_ns_prop(self.ptr.as_ptr(), name, uri);
            !a.is_null() && (*a).type_ != lx::XML_ATTRIBUTE_DECL
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{c_bytes, c_equal, cstr};

    #[test]
    fn c_strings_end_at_the_first_nul() {
        assert_eq!(cstr(b"ab\0c"), b"ab");
        assert_eq!(cstr(b"ab"), b"ab");
        assert_eq!(cstr(b""), b"");
        // SAFETY: NULL and a NUL-terminated string.
        let (none, some) = unsafe { (c_bytes(std::ptr::null()), c_bytes(c"ab".as_ptr().cast())) };
        assert_eq!((none, some), (None, Some(&b"ab"[..])));
    }

    #[test]
    fn c_equal_compares_whole_strings() {
        // SAFETY: a NUL-terminated string.
        let equal = |s: &[u8]| unsafe { c_equal(c"ab".as_ptr().cast(), s) };
        assert!(equal(b"ab"));
        assert!(!equal(b"a"));
        assert!(!equal(b"abc"));
        assert!(!equal(b"b"));
        assert!(!equal(b"ab\0"));
        assert!(!equal(b""));
        // SAFETY: NULL is allowed.
        assert!(!unsafe { c_equal(std::ptr::null(), b"") });
    }
}
