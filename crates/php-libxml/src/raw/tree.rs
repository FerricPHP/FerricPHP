// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Reference-counted documents and node handles over libxml2 trees.
//!
//! # Ownership model
//!
//! This mirrors `php_libxml_ref_obj` / `php_libxml_node_ptr` from
//! `ext/libxml` while making every operation memory safe:
//!
//! * A [`Document`] is a cheap, cloneable reference to a shared
//!   `xmlDoc` (the `php_libxml_ref_obj` refcount). The `xmlDoc` and
//!   everything still attached to it is freed when the last `Document`
//!   *and* the last [`Node`] of that document are dropped (every `Node`
//!   keeps its document alive).
//! * A [`Node`] is a handle to one node of a document. The document keeps
//!   a registry `node address -> number of live handles` (the role of
//!   `node->_private` in PHP). Clones share the count.
//! * Attached nodes are only ever freed together with their document.
//! * A *detached* node (unlinked, or created and never inserted) is owned
//!   by its handles: when the last handle goes away the subtree is freed —
//!   except for descendants that still have handles of their own, which are
//!   first unlinked and become detached roots themselves
//!   (`php_libxml_node_free_list`).
//! * libxml2 operations that free nodes internally (setting content,
//!   replacing an attribute value, replacing the root) first rescue
//!   descendants that have handles, the same way.
//! * Insertion never uses libxml2's text-merging `xmlAddChild` family (it
//!   frees the inserted node); links are spliced by hand.
//! * The namespace declarations of a freed element go to the document's
//!   `oldNs` list (`php_libxml_set_old_ns_list`), so a node unlinked from
//!   below it stays valid. [`Node::unlink`] and the insertions also declare
//!   an element's namespaces in it again (`xmlReconciliateNs`);
//!   [`Node::unlink_as_is`] and the rescue of a referenced descendant do
//!   not, as in ext/simplexml.
//! * Nodes never move between documents: [`Document::import`] copies.
//!
//! `Document` and `Node` are `!Send`/`!Sync` (they contain `Rc`), which
//! also matches libxml2's per-thread error/dictionary state.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_int;
use std::hash::{BuildHasherDefault, Hasher};
use std::io::Write;
use std::ptr::NonNull;
use std::rc::Rc;

use super::errors::{CtxtRegistration, ParserChannels};
use super::io::output_buffer_from_writer;
use super::{c_string, ensure_init, guard, opt_slice};
use crate::ffi;
use crate::port::entities::{encode_entities_reentrant, DocState};
use crate::port::htmltree::{get_meta_encoding, MetaNode};
use crate::port::tree::{
    get_no_ns_prop as port_get_no_ns_prop, get_node_path, get_ns_list,
    get_ns_prop as port_get_ns_prop, get_prop as port_get_prop, has_ns_prop as port_has_ns_prop,
    has_prop as port_has_prop, node_get_base as port_node_get_base,
    node_get_content as port_node_get_content, node_list_get_string as port_node_list_get_string,
    search_ns as port_search_ns, search_ns_by_href as port_search_ns_by_href, BaseNode,
    ContentNode, NsListNode, NsLookup, NsRef, NsSearchNode, NsView, PathNode, Prop, PropNode,
};

/// Reads one field of the libxml2 node behind a `NonNull<xmlNode>`
/// through the raw pointer. The struct there may be an `xmlAttr`,
/// `xmlDoc`, `xmlDtd`, `xmlEntity`, `xmlAttribute` or `xmlNs`: smaller
/// than `xmlNode`, or laid out differently past the fields they share, so
/// no `&xmlNode` to it may be made. [`Node`] and the ports' adapters read
/// a field only for node types that have it at `xmlNode`'s offset: the
/// first nine fields for every type but `xmlNs`, the type alone for
/// `xmlNs`, `ns` for elements and attributes, and the rest only for the
/// `xmlNode` types.
macro_rules! field {
    ($node:expr, $field:ident) => {{
        let node: NonNull<ffi::xmlNode> = $node;
        // SAFETY: a live node that has this field at `xmlNode`'s offset
        // (see above).
        unsafe { (*node.as_ptr()).$field }
    }};
}

/// Node types (`xmlElementType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeType {
    /// `XML_ELEMENT_NODE`.
    Element,
    /// `XML_ATTRIBUTE_NODE`.
    Attribute,
    /// `XML_TEXT_NODE`.
    Text,
    /// `XML_CDATA_SECTION_NODE`.
    CData,
    /// `XML_ENTITY_REF_NODE`.
    EntityRef,
    /// `XML_ENTITY_NODE`.
    Entity,
    /// `XML_PI_NODE`.
    ProcessingInstruction,
    /// `XML_COMMENT_NODE`.
    Comment,
    /// `XML_DOCUMENT_NODE`.
    Document,
    /// `XML_DOCUMENT_TYPE_NODE`.
    DocumentType,
    /// `XML_DOCUMENT_FRAG_NODE`.
    DocumentFragment,
    /// `XML_NOTATION_NODE`.
    Notation,
    /// `XML_HTML_DOCUMENT_NODE`.
    HtmlDocument,
    /// `XML_DTD_NODE`.
    Dtd,
    /// `XML_ELEMENT_DECL`.
    ElementDecl,
    /// `XML_ATTRIBUTE_DECL`.
    AttributeDecl,
    /// `XML_ENTITY_DECL`.
    EntityDecl,
    /// `XML_NAMESPACE_DECL`.
    NamespaceDecl,
    /// `XML_XINCLUDE_START`.
    XIncludeStart,
    /// `XML_XINCLUDE_END`.
    XIncludeEnd,
    /// Any other value.
    Other(i32),
}

impl NodeType {
    /// Maps libxml2's numeric type.
    pub fn from_raw(t: c_int) -> Self {
        match t {
            ffi::XML_ELEMENT_NODE => Self::Element,
            ffi::XML_ATTRIBUTE_NODE => Self::Attribute,
            ffi::XML_TEXT_NODE => Self::Text,
            ffi::XML_CDATA_SECTION_NODE => Self::CData,
            ffi::XML_ENTITY_REF_NODE => Self::EntityRef,
            ffi::XML_ENTITY_NODE => Self::Entity,
            ffi::XML_PI_NODE => Self::ProcessingInstruction,
            ffi::XML_COMMENT_NODE => Self::Comment,
            ffi::XML_DOCUMENT_NODE => Self::Document,
            ffi::XML_DOCUMENT_TYPE_NODE => Self::DocumentType,
            ffi::XML_DOCUMENT_FRAG_NODE => Self::DocumentFragment,
            ffi::XML_NOTATION_NODE => Self::Notation,
            ffi::XML_HTML_DOCUMENT_NODE => Self::HtmlDocument,
            ffi::XML_DTD_NODE => Self::Dtd,
            ffi::XML_ELEMENT_DECL => Self::ElementDecl,
            ffi::XML_ATTRIBUTE_DECL => Self::AttributeDecl,
            ffi::XML_ENTITY_DECL => Self::EntityDecl,
            ffi::XML_NAMESPACE_DECL => Self::NamespaceDecl,
            ffi::XML_XINCLUDE_START => Self::XIncludeStart,
            ffi::XML_XINCLUDE_END => Self::XIncludeEnd,
            other => Self::Other(other),
        }
    }

    /// libxml2's numeric type (`XML_*_NODE`, the value of `nodeType`).
    pub fn to_raw(self) -> i32 {
        match self {
            Self::Element => ffi::XML_ELEMENT_NODE,
            Self::Attribute => ffi::XML_ATTRIBUTE_NODE,
            Self::Text => ffi::XML_TEXT_NODE,
            Self::CData => ffi::XML_CDATA_SECTION_NODE,
            Self::EntityRef => ffi::XML_ENTITY_REF_NODE,
            Self::Entity => ffi::XML_ENTITY_NODE,
            Self::ProcessingInstruction => ffi::XML_PI_NODE,
            Self::Comment => ffi::XML_COMMENT_NODE,
            Self::Document => ffi::XML_DOCUMENT_NODE,
            Self::DocumentType => ffi::XML_DOCUMENT_TYPE_NODE,
            Self::DocumentFragment => ffi::XML_DOCUMENT_FRAG_NODE,
            Self::Notation => ffi::XML_NOTATION_NODE,
            Self::HtmlDocument => ffi::XML_HTML_DOCUMENT_NODE,
            Self::Dtd => ffi::XML_DTD_NODE,
            Self::ElementDecl => ffi::XML_ELEMENT_DECL,
            Self::AttributeDecl => ffi::XML_ATTRIBUTE_DECL,
            Self::EntityDecl => ffi::XML_ENTITY_DECL,
            Self::NamespaceDecl => ffi::XML_NAMESPACE_DECL,
            Self::XIncludeStart => ffi::XML_XINCLUDE_START,
            Self::XIncludeEnd => ffi::XML_XINCLUDE_END,
            Self::Other(n) => n,
        }
    }

    /// Whether nodes of this type may be inserted as children / freed as
    /// detached roots by this layer.
    fn is_tree_content(self) -> bool {
        matches!(
            self,
            Self::Element
                | Self::Text
                | Self::CData
                | Self::EntityRef
                | Self::ProcessingInstruction
                | Self::Comment
                | Self::DocumentFragment
        )
    }
}

/// A namespace binding (`xmlNs`), copied out of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Namespace {
    /// Prefix (`None` for the default namespace).
    pub prefix: Option<Vec<u8>>,
    /// Namespace URI.
    pub href: Vec<u8>,
}

/// Why a tree operation was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeError {
    /// The nodes belong to different documents.
    WrongDocument,
    /// The node type cannot be used here (e.g. inserting an attribute as a
    /// child, or a parent that cannot have children).
    InvalidNodeType,
    /// Inserting a node into itself or its own descendant.
    Hierarchy,
    /// The reference node is not a child of the parent.
    NotFound,
    /// libxml2 failed (out of memory or rejected input).
    Failed,
}

impl std::fmt::Display for TreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::WrongDocument => "node belongs to a different document",
            Self::InvalidNodeType => "invalid node type for this operation",
            Self::Hierarchy => "cannot insert a node into itself or its descendant",
            Self::NotFound => "reference node is not a child of this node",
            Self::Failed => "libxml2 operation failed",
        })
    }
}

impl std::error::Error for TreeError {}

/// Failure of [`Document::parse_memory`] / [`Document::parse_file`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    /// libxml2 produced no document (I/O failure, empty input, fatal error).
    NoDocument,
    /// The document is not well-formed and recovery was not requested.
    NotWellFormed,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoDocument => "libxml2 did not produce a document",
            Self::NotWellFormed => "document is not well-formed",
        })
    }
}

impl std::error::Error for ParseError {}

/// Options for parsing a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseOptions {
    /// `LIBXML_*` / `XML_PARSE_*` option bits.
    pub options: i32,
    /// Base URL of the document (`ctxt->input->filename` for messages).
    pub url: Option<Vec<u8>>,
    /// Encoding override.
    pub encoding: Option<Vec<u8>>,
    /// How errors are reported when internal errors are off.
    pub channels: ParserChannels,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            options: 0,
            url: None,
            encoding: None,
            channels: ParserChannels::CTX,
        }
    }
}

/// A hash of a node's address: a multiplication, as every handle made and
/// dropped looks one up.
#[derive(Default)]
struct AddrHasher(u64);

impl Hasher for AddrHasher {
    fn finish(&self) -> u64 {
        // The table takes its bucket from the low bits, where a product
        // is weakest.
        self.0 ^ (self.0 >> 32)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    fn write_usize(&mut self, n: usize) {
        self.write_u64(n as u64);
    }
}

type LiveHandles = HashMap<usize, usize, BuildHasherDefault<AddrHasher>>;

struct DocInner {
    ptr: NonNull<ffi::xmlDoc>,
    /// Live handle count per node address.
    live: RefCell<LiveHandles>,
    /// Shared with another object model ([`SharedDocument`]): a node whose
    /// `_private` is set is referenced by that model (PHP's convention:
    /// `_private` points at the owning PHP object) and counts as live.
    shared: std::cell::Cell<bool>,
    /// Bumped by every structural mutation made through this layer (the
    /// cache tag other models compare against).
    generation: std::cell::Cell<u64>,
    /// `php_libxml_ref_obj.class_type` for a document imported into DOM:
    /// `None` until then, then whether it was imported as `Dom\` nodes
    /// (`true`) or legacy `DOMNode`s. It lives and dies with the document.
    family: std::cell::Cell<Option<bool>>,
}

impl DocInner {
    fn doc(&self) -> *mut ffi::xmlDoc {
        self.ptr.as_ptr()
    }

    fn is_live(&self, node: *mut ffi::xmlNode) -> bool {
        self.is_pinned(node) || self.foreign_ref(node)
    }

    /// Whether this layer holds handles to `node`.
    fn is_pinned(&self, node: *mut ffi::xmlNode) -> bool {
        self.live
            .borrow()
            .get(&(node as usize))
            .is_some_and(|&n| n > 0)
    }

    /// Whether another object model references `node` (shared mode only).
    #[allow(clippy::used_underscore_binding)]
    fn foreign_ref(&self, node: *mut ffi::xmlNode) -> bool {
        // SAFETY: node is a live node of this document; `_private` is the
        // first field of every node struct.
        self.shared.get() && !unsafe { (*node)._private }.is_null()
    }

    fn touch(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
    }

    fn acquire(&self, node: *mut ffi::xmlNode) {
        *self.live.borrow_mut().entry(node as usize).or_insert(0) += 1;
    }

    /// Returns true when this was the last handle.
    fn release(&self, node: *mut ffi::xmlNode) -> bool {
        let mut live = self.live.borrow_mut();
        let key = node as usize;
        match live.get_mut(&key) {
            Some(n) if *n > 1 => {
                *n -= 1;
                false
            }
            Some(_) => {
                live.remove(&key);
                true
            }
            None => false,
        }
    }

    /// Ensures `doc->oldNs` starts with the `xml` namespace declaration.
    fn ensure_xml_decl(&self) {
        let doc = self.doc();
        // SAFETY: doc is live; xmlSearchNs with prefix "xml" creates the
        // reserved oldNs entry (xmlTreeEnsureXMLDecl) when missing.
        unsafe {
            ffi::xmlSearchNs(doc, doc.cast(), c"xml".as_ptr().cast());
        }
    }

    /// Gives a detached attribute a private copy of its namespace kept in
    /// `doc->oldNs` (freed with the document).
    fn pin_attr_ns(&self, attr: *mut ffi::xmlNode) {
        // SAFETY: attr is a live attribute of this document.
        unsafe {
            let a = attr.cast::<ffi::xmlAttr>();
            let ns = (*a).ns;
            if ns.is_null() {
                return;
            }
            self.ensure_xml_decl();
            let doc = self.doc();
            if !(*doc).oldNs.is_null() && ns == (*doc).oldNs {
                return;
            }
            let copy = ffi::xmlNewNs(std::ptr::null_mut(), (*ns).href, (*ns).prefix);
            if copy.is_null() || (*doc).oldNs.is_null() {
                return;
            }
            (*copy).next = (*(*doc).oldNs).next;
            (*(*doc).oldNs).next = copy;
            (*a).ns = copy;
        }
    }

    /// Keeps the namespace declarations of an element about to be freed in
    /// `doc->oldNs` (`php_libxml_set_old_ns_list`): a node unlinked from
    /// below it may still be in one of them.
    fn save_declarations(&self, node: *mut ffi::xmlNode) {
        // SAFETY: node is a live node of this document; its declarations
        // move to the document's own list, which is freed with it.
        unsafe {
            if (*node).type_ != ffi::XML_ELEMENT_NODE || (*node).nsDef.is_null() {
                return;
            }
            let doc = self.doc();
            if (*doc).oldNs.is_null() {
                self.ensure_xml_decl();
                if (*doc).oldNs.is_null() {
                    return;
                }
            }
            let first = (*node).nsDef;
            let mut last = first;
            while !(*last).next.is_null() {
                last = (*last).next;
            }
            (*last).next = (*(*doc).oldNs).next;
            (*(*doc).oldNs).next = first;
            (*node).nsDef = std::ptr::null_mut();
        }
    }

    /// Unlinks `node` and makes it self-contained regarding namespaces.
    fn detach(&self, node: *mut ffi::xmlNode) {
        self.touch();
        // SAFETY: node is a live node of this document.
        unsafe {
            ffi::xmlUnlinkNode(node);
            match (*node).type_ {
                ffi::XML_ELEMENT_NODE => {
                    ffi::xmlReconciliateNs(self.doc(), node);
                }
                ffi::XML_ATTRIBUTE_NODE => self.pin_attr_ns(node),
                _ => {}
            }
        }
    }

    /// Unlinks a node that has handles out of a subtree being freed, as
    /// `php_libxml_node_free_list` does: only an element that an object of
    /// the legacy DOM stands for gets its namespaces declared again. The
    /// others keep theirs (see [`DocInner::save_declarations`]) and are
    /// written without them.
    fn rescue_node(&self, node: *mut ffi::xmlNode) {
        self.touch();
        // SAFETY: node is a live node of this document.
        unsafe {
            ffi::xmlUnlinkNode(node);
            if (*node).type_ == ffi::XML_ELEMENT_NODE
                && self.foreign_ref(node)
                && self.family.get() != Some(true)
            {
                ffi::xmlReconciliateNs(self.doc(), node);
            }
        }
    }

    /// Detaches every descendant of `node` (children and attributes) that
    /// still has handles, so that libxml2 may free the rest and the node.
    fn rescue_descendants(&self, node: *mut ffi::xmlNode) {
        self.save_declarations(node);
        self.rescue(node, true);
    }

    /// Like [`Self::rescue_descendants`] but leaves the node's own
    /// attributes alone (used before replacing an element's content).
    fn rescue_children(&self, node: *mut ffi::xmlNode) {
        self.rescue(node, false);
    }

    fn rescue(&self, node: *mut ffi::xmlNode, with_attributes: bool) {
        // SAFETY: node is a live node of this document; we only follow
        // child/property links of tree-content nodes.
        unsafe {
            let t = (*node).type_;
            if t == ffi::XML_ENTITY_REF_NODE {
                // Children of entity references belong to the declaration.
                return;
            }
            let mut child = (*node).children;
            while !child.is_null() {
                let next = (*child).next;
                if self.is_live(child) {
                    self.rescue_node(child);
                } else {
                    self.rescue_descendants(child);
                }
                child = next;
            }
            if with_attributes && t == ffi::XML_ELEMENT_NODE {
                let mut attr = (*node).properties.cast::<ffi::xmlNode>();
                while !attr.is_null() {
                    let next = (*attr).next;
                    if self.is_live(attr) {
                        self.rescue_node(attr);
                    } else {
                        self.rescue_descendants(attr);
                    }
                    attr = next;
                }
            }
        }
    }

    /// Frees a detached, handle-less node (rescuing referenced descendants).
    fn free_detached(&self, node: *mut ffi::xmlNode) {
        // SAFETY: node is live, belongs to this document, has no parent and
        // no handles; referenced descendants are detached first.
        unsafe {
            if !(*node).parent.is_null() {
                return;
            }
            let t = (*node).type_;
            if !(NodeType::from_raw(t).is_tree_content() || t == ffi::XML_ATTRIBUTE_NODE) {
                // Declarations and documents are owned elsewhere.
                return;
            }
            if self.doc().cast::<ffi::xmlNode>() == node || self.foreign_ref(node) {
                return;
            }
            self.rescue_descendants(node);
            if t == ffi::XML_ATTRIBUTE_NODE {
                ffi::xmlFreeProp(node.cast());
            } else {
                ffi::xmlFreeNode(node);
            }
        }
    }
}

impl Drop for DocInner {
    fn drop(&mut self) {
        // SAFETY: no handle references the document any more (they all hold
        // an Rc to this inner value), so the tree is exclusively ours.
        unsafe { ffi::xmlFreeDoc(self.ptr.as_ptr()) };
    }
}

/// A shared reference to a libxml2 document. See the module docs.
#[derive(Clone)]
pub struct Document {
    inner: Rc<DocInner>,
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Document")
            .field("ptr", &self.inner.ptr)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Document {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Eq for Document {}

/// A `Write` sink appending to a shared buffer.
struct SharedVec(Rc<RefCell<Vec<u8>>>);

impl Write for SharedVec {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Document {
    fn wrap(ptr: NonNull<ffi::xmlDoc>) -> Self {
        Self {
            inner: Rc::new(DocInner {
                ptr,
                live: RefCell::new(LiveHandles::default()),
                shared: std::cell::Cell::new(false),
                generation: std::cell::Cell::new(0),
                family: std::cell::Cell::new(None),
            }),
        }
    }

    /// `xmlNewDoc(version)`: an empty document.
    pub fn new(version: &[u8]) -> Result<Self, TreeError> {
        ensure_init();
        let v = c_string(version);
        // SAFETY: v is a valid C string; the returned document is owned.
        let ptr = unsafe { ffi::xmlNewDoc(v.as_ptr().cast()) };
        NonNull::new(ptr).map(Self::wrap).ok_or(TreeError::Failed)
    }

    /// Takes ownership of a document produced by libxml2 elsewhere (e.g. by
    /// an XSLT transformation or a reader expanding its tree).
    ///
    /// # Safety
    /// `ptr` must be a valid `xmlDoc` that nothing else frees or uses after
    /// this call, and whose nodes are not referenced elsewhere.
    pub unsafe fn from_raw(ptr: NonNull<ffi::xmlDoc>) -> Self {
        Self::wrap(ptr)
    }

    /// The underlying `xmlDoc` pointer (valid while `self` lives).
    pub fn as_ptr(&self) -> *mut ffi::xmlDoc {
        self.inner.doc()
    }

    /// Parses an in-memory document (`xmlCtxtReadMemory`).
    pub fn parse_memory(data: &[u8], options: &ParseOptions) -> Result<Self, ParseError> {
        Self::parse_with(options, |ctxt, url, enc| {
            let len = c_int::try_from(data.len()).unwrap_or(c_int::MAX);
            // SAFETY: data is valid for len bytes; ctxt is live.
            unsafe {
                ffi::xmlCtxtReadMemory(ctxt, data.as_ptr().cast(), len, url, enc, options.options)
            }
        })
    }

    /// Parses a document from a path or URL (`xmlCtxtReadFile`), going
    /// through the installed stream hooks.
    pub fn parse_file(path: &[u8], options: &ParseOptions) -> Result<Self, ParseError> {
        let p = c_string(path);
        Self::parse_with(options, |ctxt, _url, enc| {
            // SAFETY: p is a valid C string; ctxt is live.
            unsafe { ffi::xmlCtxtReadFile(ctxt, p.as_ptr(), enc, options.options) }
        })
    }

    fn parse_with(
        options: &ParseOptions,
        read: impl FnOnce(
            *mut ffi::xmlParserCtxt,
            *const std::ffi::c_char,
            *const std::ffi::c_char,
        ) -> *mut ffi::xmlDoc,
    ) -> Result<Self, ParseError> {
        ensure_init();
        let ctxt = ffi::xmlNewParserCtxt();
        if ctxt.is_null() {
            return Err(ParseError::NoDocument);
        }
        let url = options.url.as_deref().map(c_string);
        let enc = options.encoding.as_deref().map(c_string);
        let registration = CtxtRegistration::new(ctxt, options.channels);
        let doc = read(
            ctxt,
            url.as_ref().map_or(std::ptr::null(), |u| u.as_ptr()),
            enc.as_ref().map_or(std::ptr::null(), |e| e.as_ptr()),
        );
        // SAFETY: ctxt is still live; reading a plain field.
        let well_formed = unsafe { (*ctxt).wellFormed } != 0;
        drop(registration);
        // SAFETY: the document (if any) is detached from the context by
        // xmlCtxtRead*; the context is freed exactly once.
        unsafe { ffi::xmlFreeParserCtxt(ctxt) };
        guard::resume();
        let doc = NonNull::new(doc).ok_or(if well_formed {
            ParseError::NoDocument
        } else {
            ParseError::NotWellFormed
        })?;
        if !well_formed && options.options & ffi::XML_PARSE_RECOVER == 0 {
            // SAFETY: we own the fresh document.
            unsafe { ffi::xmlFreeDoc(doc.as_ptr()) };
            return Err(ParseError::NotWellFormed);
        }
        Ok(Self::wrap(doc))
    }

    fn handle(&self, ptr: *mut ffi::xmlNode) -> Option<Node> {
        let ptr = NonNull::new(ptr)?;
        self.inner.acquire(ptr.as_ptr());
        Some(Node {
            doc: self.inner.clone(),
            ptr,
        })
    }

    fn new_detached(&self, ptr: *mut ffi::xmlNode) -> Result<Node, TreeError> {
        self.handle(ptr).ok_or(TreeError::Failed)
    }

    /// A handle for a node of this document obtained from libxml2 directly
    /// (e.g. an `XPath` result, an `xmlTextReaderExpand` node or an XSLT
    /// output node). Returns `None` for NULL.
    ///
    /// # Safety
    /// `ptr` must point to a live node (element, attribute, text, …) whose
    /// `doc` is this document and that is either attached to this
    /// document's tree or not referenced/freed by anything else; the usual
    /// ownership rules of this module then apply to it.
    pub unsafe fn node_handle(&self, ptr: *mut ffi::xmlNode) -> Option<Node> {
        self.handle(ptr)
    }

    /// The document node itself.
    pub fn as_node(&self) -> Node {
        let ptr = self.inner.ptr.cast::<ffi::xmlNode>();
        self.inner.acquire(ptr.as_ptr());
        Node {
            doc: self.inner.clone(),
            ptr,
        }
    }

    /// The document element.
    pub fn root(&self) -> Option<Node> {
        // SAFETY: the document is live.
        self.handle(unsafe { doc_root_element(self.inner.doc()) })
    }

    /// Replaces (or sets) the document element. The previous root becomes
    /// a detached node (freed unless it has handles).
    pub fn set_root(&self, node: &Node) -> Result<(), TreeError> {
        if !Rc::ptr_eq(&self.inner, &node.doc) {
            return Err(TreeError::WrongDocument);
        }
        if node.node_type() != NodeType::Element {
            return Err(TreeError::InvalidNodeType);
        }
        self.inner.detach(node.ptr.as_ptr());
        // SAFETY: node is a detached element of this document.
        let old = unsafe { ffi::xmlDocSetRootElement(self.inner.doc(), node.ptr.as_ptr()) };
        if !old.is_null() && old != node.ptr.as_ptr() && !self.inner.is_live(old) {
            self.inner.free_detached(old);
        }
        Ok(())
    }

    /// `xmlNewDocNode`: a detached element (`name` may be `prefix:local`
    /// only when used together with [`Node::set_namespace`]).
    pub fn create_element(&self, name: &[u8]) -> Result<Node, TreeError> {
        let n = c_string(name);
        // SAFETY: the document is live; n is a valid C string.
        self.new_detached(unsafe {
            ffi::xmlNewDocNode(
                self.inner.doc(),
                std::ptr::null_mut(),
                n.as_ptr().cast(),
                std::ptr::null(),
            )
        })
    }

    /// A detached element in namespace `uri` with qualified name `qname`
    /// (the namespace is declared on the element).
    pub fn create_element_ns(&self, uri: &[u8], qname: &[u8]) -> Result<Node, TreeError> {
        let (prefix, local) = match qname.iter().position(|&b| b == b':') {
            Some(i) => (Some(&qname[..i]), &qname[i + 1..]),
            None => (None, qname),
        };
        let el = self.create_element(local)?;
        el.declare_namespace(prefix, uri, true)?;
        Ok(el)
    }

    /// A detached text node (content may contain NUL bytes).
    pub fn create_text(&self, content: &[u8]) -> Result<Node, TreeError> {
        let len = c_int::try_from(content.len()).map_err(|_| TreeError::Failed)?;
        // SAFETY: content is valid for len bytes.
        self.new_detached(unsafe { ffi::xmlNewDocTextLen(self.inner.doc(), content.as_ptr(), len) })
    }

    /// A detached comment node.
    pub fn create_comment(&self, content: &[u8]) -> Result<Node, TreeError> {
        let c = c_string(content);
        // SAFETY: c is a valid C string.
        self.new_detached(unsafe { ffi::xmlNewDocComment(self.inner.doc(), c.as_ptr().cast()) })
    }

    /// A detached CDATA section.
    pub fn create_cdata(&self, content: &[u8]) -> Result<Node, TreeError> {
        let len = c_int::try_from(content.len()).map_err(|_| TreeError::Failed)?;
        // SAFETY: content is valid for len bytes.
        self.new_detached(unsafe { ffi::xmlNewCDataBlock(self.inner.doc(), content.as_ptr(), len) })
    }

    /// A detached processing instruction.
    pub fn create_processing_instruction(
        &self,
        target: &[u8],
        data: &[u8],
    ) -> Result<Node, TreeError> {
        let t = c_string(target);
        let d = c_string(data);
        // SAFETY: valid C strings.
        self.new_detached(unsafe {
            ffi::xmlNewDocPI(self.inner.doc(), t.as_ptr().cast(), d.as_ptr().cast())
        })
    }

    /// Deep (`deep = true`) or shallow copy of a node of any document into
    /// this one, detached (`xmlDocCopyNode`).
    pub fn import(&self, node: &Node, deep: bool) -> Result<Node, TreeError> {
        // SAFETY: node is live (its document is kept alive by the handle);
        // the copy belongs to this document.
        self.new_detached(unsafe {
            ffi::xmlDocCopyNode(
                node.ptr.as_ptr(),
                self.inner.doc(),
                if deep { 1 } else { 2 },
            )
        })
    }

    fn doc_str(&self, f: impl FnOnce(&ffi::xmlDoc) -> *const u8) -> Option<Vec<u8>> {
        // SAFETY: the document is live; the string fields are C strings.
        unsafe { opt_slice(f(&*self.inner.doc())).map(<[u8]>::to_vec) }
    }

    /// `doc->version`.
    pub fn version(&self) -> Option<Vec<u8>> {
        self.doc_str(|d| d.version)
    }

    /// `doc->encoding`.
    pub fn encoding(&self) -> Option<Vec<u8>> {
        self.doc_str(|d| d.encoding)
    }

    /// `xmlEncodeEntitiesReentrant(doc, input)`, through the Rust port:
    /// input that is not UTF-8 gives the document the encoding
    /// `ISO-8859-1`, as in C.
    pub fn encode_entities(&self, input: &[u8]) -> Vec<u8> {
        let doc = self.inner.doc();
        // SAFETY: the document is live.
        let mut state = unsafe {
            DocState {
                html: (*doc).type_ == ffi::XML_HTML_DOCUMENT_NODE,
                has_encoding: !(*doc).encoding.is_null(),
            }
        };
        let had_encoding = state.has_encoding;
        let out = encode_entities_reentrant(Some(&mut state), input);
        if state.has_encoding && !had_encoding {
            // SAFETY: the document is live and had no encoding string; it
            // owns the copy from now on.
            unsafe { (*doc).encoding = ffi::xmlStrdup(c"ISO-8859-1".as_ptr().cast()) };
        }
        out
    }

    /// `doc->URL`.
    pub fn url(&self) -> Option<Vec<u8>> {
        self.doc_str(|d| d.URL)
    }

    /// `doc->standalone` (1 yes, 0 no, -1 no declaration, -2 unspecified).
    pub fn standalone(&self) -> i32 {
        // SAFETY: the document is live.
        unsafe { (*self.inner.doc()).standalone }
    }

    /// Serialises the whole document with `xmlSaveDoc` and `XML_SAVE_*`
    /// options (`php_libxml_default_dump_doc_to_str`).
    pub fn save(&self, options: i32, encoding: Option<&[u8]>) -> Option<Vec<u8>> {
        let out = Rc::new(RefCell::new(Vec::new()));
        let enc = encoding.map(c_string);
        let ctx = Box::into_raw(Box::new(Box::new(SharedVec(out.clone())) as Box<dyn Write>));
        // SAFETY: the context matches the callbacks of super::io; ownership
        // passes to the save context, which closes it in xmlSaveClose.
        let status = unsafe {
            let save = ffi::xmlSaveToIO(
                Some(super::io::write_callback),
                Some(super::io::write_close_callback),
                ctx.cast(),
                enc.as_ref().map_or(std::ptr::null(), |e| e.as_ptr()),
                options,
            );
            if save.is_null() {
                drop(Box::from_raw(ctx));
                return None;
            }
            let mut status = ffi::xmlSaveDoc(save, self.inner.doc());
            status |= std::ffi::c_long::from(ffi::xmlSaveClose(save));
            status
        };
        guard::resume();
        if status < 0 {
            return None;
        }
        Some(out.take())
    }

    /// `xmlDocDumpFormatMemoryEnc`: the classic `saveXML()` output.
    pub fn dump(&self, format: bool, encoding: Option<&[u8]>) -> Vec<u8> {
        let enc = encoding.map(c_string);
        let mut mem: *mut u8 = std::ptr::null_mut();
        let mut size: c_int = 0;
        // SAFETY: out-pointers are valid; the buffer is copied, then
        // released with xmlFree.
        unsafe {
            ffi::xmlDocDumpFormatMemoryEnc(
                self.inner.doc(),
                &raw mut mem,
                &raw mut size,
                enc.as_ref().map_or(std::ptr::null(), |e| e.as_ptr()),
                c_int::from(format),
            );
            if mem.is_null() {
                return Vec::new();
            }
            let bytes =
                std::slice::from_raw_parts(mem, usize::try_from(size).unwrap_or(0)).to_vec();
            super::xml_free(mem.cast());
            bytes
        }
    }

    /// Switches this document to shared ownership (see [`SharedDocument`]);
    /// the `Document` (and its clones and nodes) keep working unchanged.
    pub fn into_shared(self) -> SharedDocument {
        self.inner.shared.set(true);
        SharedDocument { inner: self.inner }
    }

    /// Like [`Document::into_shared`] without consuming `self`.
    pub fn to_shared(&self) -> SharedDocument {
        self.clone().into_shared()
    }

    /// Whether the tree is shared with another object model.
    pub fn is_shared(&self) -> bool {
        self.inner.shared.get()
    }

    /// The mutation counter (see [`SharedDocument::generation`]).
    pub fn generation(&self) -> u64 {
        self.inner.generation.get()
    }

    /// Records a mutation made outside this layer.
    pub fn mark_modified(&self) {
        self.inner.touch();
    }

    /// Number of distinct nodes that currently have handles.
    pub fn live_handles(&self) -> usize {
        self.inner.live.borrow().len()
    }
}

/// A [`Document`] whose tree is co-owned by another object model (DOM and
/// `SimpleXML` / XSL results sharing one `xmlDoc`, PHP's shared
/// `php_libxml_ref_obj`).
///
/// * The `xmlDoc` is freed when the last `SharedDocument`, [`Document`] and
///   [`Node`] of it are gone; the other model holds a `SharedDocument` for
///   as long as it has objects of the tree.
/// * Following PHP's convention, the other model marks every node it has
///   an object for by a non-NULL `node->_private` (php-dom does). Such
///   nodes count as referenced here: a detached subtree is never freed by
///   this layer while one of its nodes is referenced by either model, and
///   referenced descendants are rescued (unlinked) before a subtree is
///   freed (`php_libxml_node_free_list`).
/// * In the other direction, the other model asks [`SharedDocument::is_pinned`]
///   before freeing a detached node and rescues pinned descendants with
///   [`SharedDocument::detach`]; whichever model releases the last
///   reference frees the node.
/// * [`SharedDocument::generation`] changes on every structural mutation
///   made through this layer, so the other model can invalidate its caches
///   (node lists); call [`SharedDocument::mark_modified`] after mutating the
///   tree directly through FFI.
#[derive(Clone)]
pub struct SharedDocument {
    inner: Rc<DocInner>,
}

impl std::fmt::Debug for SharedDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedDocument")
            .field("ptr", &self.inner.ptr)
            .finish_non_exhaustive()
    }
}

impl PartialEq for SharedDocument {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Eq for SharedDocument {}

impl SharedDocument {
    /// Takes ownership of an `xmlDoc` in shared mode (e.g. a DOM document
    /// handed to `SimpleXML`, or an XSLT result tree).
    ///
    /// # Safety
    /// `ptr` must be a valid `xmlDoc` that from now on is only freed through
    /// this handle (the other model drops its `SharedDocument` instead of
    /// calling `xmlFreeDoc`).
    pub unsafe fn from_raw(ptr: NonNull<ffi::xmlDoc>) -> Self {
        let doc = Document::wrap(ptr);
        doc.into_shared()
    }

    /// The underlying `xmlDoc` pointer (valid while `self` lives).
    pub fn as_ptr(&self) -> *mut ffi::xmlDoc {
        self.inner.doc()
    }

    /// A [`Document`] view of the same tree (same ownership).
    pub fn document(&self) -> Document {
        Document {
            inner: self.inner.clone(),
        }
    }

    /// A [`Node`] handle pinning `ptr` (see [`Document::node_handle`]).
    ///
    /// # Safety
    /// As for [`Document::node_handle`].
    pub unsafe fn pin(&self, ptr: *mut ffi::xmlNode) -> Option<Node> {
        self.document().handle(ptr)
    }

    /// Whether this layer holds [`Node`] handles to `node` (references of
    /// the other model, i.e. `_private`, are not counted).
    pub fn is_pinned(&self, node: *const ffi::xmlNode) -> bool {
        self.inner.is_pinned(node.cast_mut())
    }

    /// Unlinks a node: how a model rescues one pinned by the other before
    /// freeing the subtree around it. The namespaces of the node stay as
    /// they are, so the model has to keep the declarations it frees in
    /// `doc->oldNs`.
    ///
    /// # Safety
    /// `node` must be a live node of this document.
    pub unsafe fn detach(&self, node: *mut ffi::xmlNode) {
        self.inner.rescue_node(node);
    }

    /// Frees a detached node that neither model references any more
    /// (rescuing referenced descendants first); a no-op when the node is
    /// attached, pinned or referenced through `_private`.
    ///
    /// # Safety
    /// `node` must be a live node of this document.
    pub unsafe fn free_if_unreferenced(&self, node: *mut ffi::xmlNode) {
        if !self.inner.is_live(node) {
            self.inner.free_detached(node);
        }
    }

    /// The mutation counter (see the type docs).
    pub fn generation(&self) -> u64 {
        self.inner.generation.get()
    }

    /// Records a mutation made outside this layer.
    pub fn mark_modified(&self) {
        self.inner.touch();
    }

    /// The node family the document was imported into DOM as
    /// (`php_libxml_ref_obj.class_type`): `Some(true)` for `Dom\`,
    /// `Some(false)` for the legacy classes, `None` before an import.
    pub fn family(&self) -> Option<bool> {
        self.inner.family.get()
    }

    /// Locks the document to a node family (see [`SharedDocument::family`]).
    pub fn set_family(&self, modern: bool) {
        self.inner.family.set(Some(modern));
    }
}

/// A handle to a node of a [`Document`]. See the module docs.
pub struct Node {
    doc: Rc<DocInner>,
    ptr: NonNull<ffi::xmlNode>,
}

impl Clone for Node {
    fn clone(&self) -> Self {
        self.doc.acquire(self.ptr.as_ptr());
        Self {
            doc: self.doc.clone(),
            ptr: self.ptr,
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let p = self.ptr.as_ptr();
        if self.doc.release(p) {
            self.doc.free_detached(p);
        }
    }
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.ptr == other.ptr
    }
}

impl Eq for Node {}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Node")
            .field("type", &self.node_type())
            .field("name", &String::from_utf8_lossy(&self.name()))
            .finish()
    }
}

impl Node {
    fn handle(&self, ptr: *mut ffi::xmlNode) -> Option<Node> {
        let ptr = NonNull::new(ptr)?;
        self.doc.acquire(ptr.as_ptr());
        Some(Node {
            doc: self.doc.clone(),
            ptr,
        })
    }

    /// A handle to `ptr`, a node reached from this one ([`Document::node_handle`]
    /// without a [`Document`] in between).
    ///
    /// # Safety
    /// As for [`Document::node_handle`], of this node's document.
    pub unsafe fn reached(&self, ptr: *mut ffi::xmlNode) -> Option<Node> {
        self.handle(ptr)
    }

    /// The document's `xmlDoc` pointer (valid while the handle lives).
    pub fn doc_ptr(&self) -> *mut ffi::xmlDoc {
        self.doc.doc()
    }

    /// The underlying `xmlNode` pointer (valid while the handle lives).
    pub fn as_ptr(&self) -> *mut ffi::xmlNode {
        self.ptr.as_ptr()
    }

    /// A stable identity for the node while it has handles.
    pub fn id(&self) -> usize {
        self.ptr.as_ptr() as usize
    }

    /// The owning document.
    pub fn document(&self) -> Document {
        Document {
            inner: self.doc.clone(),
        }
    }

    /// The node type.
    pub fn node_type(&self) -> NodeType {
        NodeType::from_raw(field!(self.ptr, type_))
    }

    fn is_element(&self) -> bool {
        field!(self.ptr, type_) == ffi::XML_ELEMENT_NODE
    }

    fn is_attribute(&self) -> bool {
        field!(self.ptr, type_) == ffi::XML_ATTRIBUTE_NODE
    }

    /// Whether the node is attached to a parent.
    pub fn is_attached(&self) -> bool {
        !field!(self.ptr, parent).is_null()
    }

    /// The local name (`node->name`); empty when NULL.
    pub fn name(&self) -> Vec<u8> {
        let name = field!(self.ptr, name);
        // SAFETY: name is NULL or a C string owned by the node/dictionary.
        unsafe { opt_slice(name) }.unwrap_or_default().to_vec()
    }

    fn ns(&self) -> Option<&ffi::xmlNs> {
        if !(self.is_element() || self.is_attribute()) {
            return None;
        }
        let ns = field!(self.ptr, ns);
        // SAFETY: elements and attributes share the `ns` field offset; it is
        // NULL or a namespace kept alive by the reconciliation rules.
        unsafe { ns.as_ref() }
    }

    /// The namespace of an element or attribute.
    pub fn namespace(&self) -> Option<Namespace> {
        self.ns().map(|ns| Namespace {
            // SAFETY: prefix/href are NULL or C strings owned by the xmlNs.
            prefix: unsafe { opt_slice(ns.prefix) }.map(<[u8]>::to_vec),
            // SAFETY: as for `prefix`.
            href: unsafe { opt_slice(ns.href) }.unwrap_or_default().to_vec(),
        })
    }

    /// `prefix:name` (or `name`) of an element or attribute; the plain
    /// name for other nodes.
    pub fn qualified_name(&self) -> Vec<u8> {
        let name = self.name();
        match self.namespace().and_then(|ns| ns.prefix) {
            Some(mut p) => {
                p.push(b':');
                p.extend_from_slice(&name);
                p
            }
            None => name,
        }
    }

    /// Parent node (the document node for the root element).
    pub fn parent(&self) -> Option<Node> {
        self.handle(field!(self.ptr, parent))
    }

    /// First child (for elements: first non-attribute child).
    pub fn first_child(&self) -> Option<Node> {
        if self.is_tree_leaf() {
            return None;
        }
        self.handle(field!(self.ptr, children))
    }

    /// Last child.
    pub fn last_child(&self) -> Option<Node> {
        if self.is_tree_leaf() {
            return None;
        }
        self.handle(field!(self.ptr, last))
    }

    /// Next sibling.
    pub fn next_sibling(&self) -> Option<Node> {
        self.handle(field!(self.ptr, next))
    }

    /// Previous sibling.
    pub fn prev_sibling(&self) -> Option<Node> {
        self.handle(field!(self.ptr, prev))
    }

    /// Text-like nodes have content, not children; entity references point
    /// at declarations that are not part of the tree.
    fn is_tree_leaf(&self) -> bool {
        matches!(
            self.node_type(),
            NodeType::Text
                | NodeType::CData
                | NodeType::Comment
                | NodeType::ProcessingInstruction
                | NodeType::EntityRef
                | NodeType::NamespaceDecl
        )
    }

    /// All children, in order.
    pub fn children(&self) -> Vec<Node> {
        let mut out = Vec::new();
        let mut cur = self.first_child();
        while let Some(n) = cur {
            cur = n.next_sibling();
            out.push(n);
        }
        out
    }

    /// The attribute nodes of an element.
    pub fn attributes(&self) -> Vec<Node> {
        let mut out = Vec::new();
        if !self.is_element() {
            return out;
        }
        let mut cur = field!(self.ptr, properties).cast::<ffi::xmlNode>();
        while let Some(n) = self.handle(cur) {
            cur = field!(n.ptr, next);
            out.push(n);
        }
        out
    }

    /// Namespace declarations made on an element (`nsDef`).
    pub fn namespace_declarations(&self) -> Vec<Namespace> {
        let mut out = Vec::new();
        if !self.is_element() {
            return out;
        }
        let mut cur = field!(self.ptr, nsDef);
        // SAFETY: nsDef is a NULL-terminated list owned by the element.
        unsafe {
            while let Some(ns) = cur.as_ref() {
                out.push(Namespace {
                    prefix: opt_slice(ns.prefix).map(<[u8]>::to_vec),
                    href: opt_slice(ns.href).unwrap_or_default().to_vec(),
                });
                cur = ns.next;
            }
        }
        out
    }

    /// `xmlNodeGetContent`: text content (concatenated for elements).
    pub fn content(&self) -> Vec<u8> {
        // SAFETY: the node is live; the result is a fresh allocation.
        unsafe { node_get_content(self.ptr.as_ptr()) }.unwrap_or_default()
    }

    /// Replaces the content (children of elements/attributes are replaced
    /// by a text node; referenced children survive detached).
    pub fn set_content(&self, content: &[u8]) {
        self.doc.touch();
        self.doc.rescue_children(self.ptr.as_ptr());
        let c = c_string(content);
        // SAFETY: referenced descendants were detached; libxml2 frees the
        // remaining ones. The node itself stays alive.
        unsafe { ffi::xmlNodeSetContent(self.ptr.as_ptr(), c.as_ptr().cast()) };
    }

    /// Attribute value by name (`xmlGetProp`, no namespace check).
    pub fn attribute(&self, name: &[u8]) -> Option<Vec<u8>> {
        if !self.is_element() {
            return None;
        }
        // SAFETY: element is live.
        unsafe { get_prop(self.ptr.as_ptr(), name) }
    }

    /// Attribute value by local name and namespace URI.
    pub fn attribute_ns(&self, name: &[u8], uri: Option<&[u8]>) -> Option<Vec<u8>> {
        if !self.is_element() {
            return None;
        }
        // SAFETY: element is live.
        unsafe { get_ns_prop(self.ptr.as_ptr(), name, uri) }
    }

    /// The attribute node `name` of an element.
    pub fn attribute_node(&self, name: &[u8]) -> Option<Node> {
        if !self.is_element() {
            return None;
        }
        // SAFETY: element is live; the attribute belongs to it.
        self.handle(unsafe { has_prop(self.ptr.as_ptr(), name) }.cast())
    }

    /// Sets (or replaces the value of) an attribute without namespace.
    pub fn set_attribute(&self, name: &[u8], value: &[u8]) -> Result<Node, TreeError> {
        self.doc.touch();
        if !self.is_element() {
            return Err(TreeError::InvalidNodeType);
        }
        let n = c_string(name);
        // SAFETY: element is live; an existing attribute's children are
        // about to be freed by xmlSetProp, so referenced ones are rescued.
        unsafe {
            let existing = has_prop(self.ptr.as_ptr(), name);
            if !existing.is_null() {
                self.doc.rescue_descendants(existing.cast());
            }
        }
        let v = c_string(value);
        // SAFETY: valid C strings, live element.
        let attr =
            unsafe { ffi::xmlSetProp(self.ptr.as_ptr(), n.as_ptr().cast(), v.as_ptr().cast()) };
        self.handle(attr.cast()).ok_or(TreeError::Failed)
    }

    /// Removes an attribute by name; returns whether one was removed. A
    /// handle to the attribute keeps it alive (detached).
    pub fn remove_attribute(&self, name: &[u8]) -> bool {
        self.doc.touch();
        match self.attribute_node(name) {
            Some(attr) => {
                attr.unlink();
                true
            }
            None => false,
        }
    }

    /// Declares a namespace on this element (`xmlNewNs`); with `use_it`
    /// the element is put into it.
    pub fn declare_namespace(
        &self,
        prefix: Option<&[u8]>,
        uri: &[u8],
        use_it: bool,
    ) -> Result<(), TreeError> {
        self.doc.touch();
        if !self.is_element() {
            return Err(TreeError::InvalidNodeType);
        }
        let p = prefix.map(c_string);
        let u = c_string(uri);
        // SAFETY: element is live; the namespace is owned by its nsDef list.
        unsafe {
            let ns = ffi::xmlNewNs(
                self.ptr.as_ptr(),
                u.as_ptr().cast(),
                p.as_ref().map_or(std::ptr::null(), |p| p.as_ptr().cast()),
            );
            if ns.is_null() {
                return Err(TreeError::Failed);
            }
            if use_it {
                ffi::xmlSetNs(self.ptr.as_ptr(), ns);
            }
        }
        Ok(())
    }

    /// Looks up the namespace URI bound to `prefix` in scope.
    pub fn lookup_namespace_uri(&self, prefix: Option<&[u8]>) -> Option<Vec<u8>> {
        let p = prefix.map(c_string);
        // SAFETY: node and document are live; the result is owned by the tree.
        unsafe {
            let ns = search_ns(
                self.doc.doc(),
                self.ptr.as_ptr(),
                p.as_ref().map_or(std::ptr::null(), |p| p.as_ptr().cast()),
            );
            ns.as_ref()
                .and_then(|ns| opt_slice(ns.href))
                .map(<[u8]>::to_vec)
        }
    }

    fn check_insert(&self, child: &Node) -> Result<(), TreeError> {
        if !Rc::ptr_eq(&self.doc, &child.doc) {
            return Err(TreeError::WrongDocument);
        }
        let parent_ok = matches!(
            self.node_type(),
            NodeType::Element
                | NodeType::Document
                | NodeType::DocumentFragment
                | NodeType::HtmlDocument
        );
        let child_type = child.node_type();
        if !parent_ok || !child_type.is_tree_content() || child_type == NodeType::DocumentFragment {
            return Err(TreeError::InvalidNodeType);
        }
        // The child must not be self or an ancestor of self.
        let mut cur = self.ptr.as_ptr();
        while !cur.is_null() {
            if cur == child.ptr.as_ptr() {
                return Err(TreeError::Hierarchy);
            }
            // SAFETY: walking parent links of live nodes.
            cur = unsafe { (*cur).parent };
        }
        Ok(())
    }

    /// Appends `child` (moving it if attached). Adjacent text nodes are not
    /// merged.
    pub fn append_child(&self, child: &Node) -> Result<(), TreeError> {
        self.insert_before(child, None)
    }

    /// Inserts `child` before `reference` (or at the end when `None`).
    pub fn insert_before(&self, child: &Node, reference: Option<&Node>) -> Result<(), TreeError> {
        self.check_insert(child)?;
        if let Some(r) = reference {
            if field!(r.ptr, parent) != self.ptr.as_ptr() || r.is_attribute() {
                return Err(TreeError::NotFound);
            }
            if r == child {
                return Ok(());
            }
        }
        let c = child.ptr.as_ptr();
        self.doc.detach(c);
        let parent = self.ptr.as_ptr();
        // SAFETY: `c` is detached (no parent/siblings); parent and reference
        // are live nodes of the same document; we splice the doubly linked
        // child list by hand.
        unsafe {
            (*c).parent = parent;
            match reference {
                None => {
                    let last = (*parent).last;
                    (*c).prev = last;
                    (*c).next = std::ptr::null_mut();
                    if last.is_null() {
                        (*parent).children = c;
                    } else {
                        (*last).next = c;
                    }
                    (*parent).last = c;
                }
                Some(r) => {
                    let r = r.ptr.as_ptr();
                    let prev = (*r).prev;
                    (*c).next = r;
                    (*c).prev = prev;
                    (*r).prev = c;
                    if prev.is_null() {
                        (*parent).children = c;
                    } else {
                        (*prev).next = c;
                    }
                }
            }
            if (*c).type_ == ffi::XML_ELEMENT_NODE {
                ffi::xmlReconciliateNs(self.doc.doc(), c);
            }
        }
        Ok(())
    }

    /// Detaches the node from its parent; it stays alive while handles
    /// exist (the document node cannot be unlinked).
    pub fn unlink(&self) {
        if self.node_type() == NodeType::Document {
            return;
        }
        self.doc.detach(self.ptr.as_ptr());
    }

    /// `xmlUnlinkNode` alone: the node stays in the namespaces it is in,
    /// whose declarations outlive the elements that made them (they go to
    /// `doc->oldNs` when those are freed), and is written without them.
    pub fn unlink_as_is(&self) {
        if self.node_type() == NodeType::Document {
            return;
        }
        self.doc.touch();
        // SAFETY: a live node of this document, kept by this handle.
        unsafe { ffi::xmlUnlinkNode(self.ptr.as_ptr()) };
    }

    /// Copies the node into the same document, detached.
    pub fn copy(&self, deep: bool) -> Result<Node, TreeError> {
        self.document().import(self, deep)
    }

    /// `xmlGetLineNo`.
    pub fn line(&self) -> i64 {
        #[allow(clippy::useless_conversion)]
        // SAFETY: the node is live.
        unsafe {
            line_no(self.ptr.as_ptr())
        }
    }

    /// `xmlGetNodePath` (e.g. `/root/child[2]`).
    pub fn path(&self) -> Option<Vec<u8>> {
        // SAFETY: the node is live.
        unsafe { node_path(self.ptr.as_ptr()) }
    }

    /// `xmlNodeGetBase`.
    pub fn base_uri(&self) -> Option<Vec<u8>> {
        // SAFETY: the node and document are live.
        unsafe { node_get_base(self.doc.doc(), self.ptr.as_ptr()) }
    }

    /// Serialises the node (`xmlNodeDumpOutput`,
    /// `php_libxml_default_dump_node_to_str`).
    pub fn dump(&self, format: bool, encoding: Option<&[u8]>) -> Vec<u8> {
        let out = Rc::new(RefCell::new(Vec::new()));
        let buf = output_buffer_from_writer(Box::new(SharedVec(out.clone())), std::ptr::null_mut());
        if buf.is_null() {
            return Vec::new();
        }
        let enc = encoding.map(c_string);
        // SAFETY: buf is a fresh output buffer, closed exactly once; node
        // and document are live.
        unsafe {
            ffi::xmlNodeDumpOutput(
                buf,
                self.doc.doc(),
                self.ptr.as_ptr(),
                0,
                c_int::from(format),
                enc.as_ref().map_or(std::ptr::null(), |e| e.as_ptr()),
            );
            ffi::xmlOutputBufferFlush(buf);
            ffi::xmlOutputBufferClose(buf);
        }
        guard::resume();
        out.take()
    }
}

/// A node as the port of `xmlGetNodePath` reads it. An attribute is read
/// through the fields `xmlAttr` shares with `xmlNode`, and a document
/// through its type alone, as C does.
#[derive(Clone, Copy)]
struct PathPtr(NonNull<ffi::xmlNode>);

impl PathNode for PathPtr {
    fn node_type(&self) -> i32 {
        field!(self.0, type_)
    }

    fn name(&self) -> &[u8] {
        let name = field!(self.0, name);
        // SAFETY: a node's name is NULL or a C string it owns.
        unsafe { super::opt_slice(name) }.unwrap_or_default()
    }

    fn parent(&self) -> Option<Self> {
        NonNull::new(field!(self.0, parent)).map(Self)
    }

    fn prev(&self) -> Option<Self> {
        NonNull::new(field!(self.0, prev)).map(Self)
    }

    fn next(&self) -> Option<Self> {
        NonNull::new(field!(self.0, next)).map(Self)
    }

    fn ns(&self) -> Option<(usize, Option<&[u8]>)> {
        let ns = field!(self.0, ns);
        // SAFETY: a node's namespace is NULL or live, with a NULL or owned
        // C string prefix.
        (!ns.is_null()).then(|| (ns as usize, unsafe { super::opt_slice((*ns).prefix) }))
    }
}

/// `xmlGetNodePath(node)`, through the Rust port; `None` for NULL.
///
/// # Safety
/// `node` must be NULL or a live node (or attribute, document or
/// namespace declaration) of a tree nothing modifies during the call.
pub unsafe fn node_path(node: *const ffi::xmlNode) -> Option<Vec<u8>> {
    get_node_path(&PathPtr(NonNull::new(node.cast_mut())?))
}

/// A node as the port of `htmlGetMetaEncoding` reads it; its strings live
/// as long as the tree, `'a`.
#[derive(Clone, Copy)]
struct MetaPtr<'a>(NonNull<ffi::xmlNode>, std::marker::PhantomData<&'a ()>);

impl<'a> MetaNode<'a> for MetaPtr<'a> {
    fn node_type(&self) -> i32 {
        field!(self.0, type_)
    }

    fn name(&self) -> Option<&'a [u8]> {
        let name = field!(self.0, name);
        // SAFETY: a node's name is NULL or a C string it owns.
        unsafe { super::opt_slice(name) }
    }

    fn children(&self) -> Option<Self> {
        NonNull::new(field!(self.0, children)).map(|n| Self(n, std::marker::PhantomData))
    }

    fn next(&self) -> Option<Self> {
        NonNull::new(field!(self.0, next)).map(|n| Self(n, std::marker::PhantomData))
    }

    fn text_attributes(&self) -> Vec<(&'a [u8], Option<&'a [u8]>)> {
        let mut out = Vec::new();
        if field!(self.0, type_) != ffi::XML_ELEMENT_NODE {
            return out;
        }
        let mut attr = field!(self.0, properties);
        // SAFETY: an element's attributes, their names and children are
        // live parts of the same document.
        unsafe {
            while let Some(a) = attr.as_ref() {
                if let Some(child) = a.children.as_ref() {
                    if child.type_ == ffi::XML_TEXT_NODE && child.next.is_null() {
                        let name = super::opt_slice(a.name).unwrap_or_default();
                        out.push((name, super::opt_slice(child.content)));
                    }
                }
                attr = a.next;
            }
        }
        out
    }
}

/// `htmlGetMetaEncoding(doc)`, through the Rust port.
///
/// # Safety
/// `doc` must be a live document nothing modifies during the call.
pub unsafe fn meta_encoding(doc: *const ffi::xmlDoc) -> Option<Vec<u8>> {
    // SAFETY: per the contract.
    unsafe { meta_encoding_slice(doc) }.map(<[u8]>::to_vec)
}

/// The port's `htmlGetMetaEncoding(doc)` as a slice of the tree.
///
/// # Safety
/// As [`meta_encoding`]; the slice lives as long as the tree is unchanged.
unsafe fn meta_encoding_slice<'a>(doc: *const ffi::xmlDoc) -> Option<&'a [u8]> {
    // SAFETY: per the contract.
    let first = unsafe { (*doc).children };
    get_meta_encoding(NonNull::new(first).map(|n| MetaPtr(n, std::marker::PhantomData)))
}

/// `htmlGetMetaEncoding(doc)` as C returns it: a pointer into the
/// `content` attribute's text, or NULL.
///
/// # Safety
/// As [`meta_encoding`].
pub(crate) unsafe fn meta_encoding_ptr(doc: *const ffi::xmlDoc) -> *const u8 {
    // SAFETY: per the contract. The slice runs to the end of the
    // attribute's NUL-terminated text, so its start is a C string.
    unsafe { meta_encoding_slice(doc) }.map_or(std::ptr::null(), <[u8]>::as_ptr)
}

/// A node as the port of `xmlGetNsList` reads it.
#[derive(Clone, Copy)]
struct NsListPtr(NonNull<ffi::xmlNode>);

impl NsListNode for NsListPtr {
    type Ns = *mut ffi::xmlNs;

    fn node_type(&self) -> i32 {
        field!(self.0, type_)
    }

    fn parent(&self) -> Option<Self> {
        NonNull::new(field!(self.0, parent)).map(Self)
    }

    fn ns_defs(&self) -> Vec<(Self::Ns, Option<&[u8]>)> {
        let mut out = Vec::new();
        let mut ns = field!(self.0, nsDef);
        // SAFETY: only called for elements, whose `nsDef` list and its
        // prefixes are live.
        unsafe {
            while let Some(n) = ns.as_ref() {
                out.push((ns, super::opt_slice(n.prefix)));
                ns = n.next;
            }
        }
        out
    }
}

/// `xmlGetNsList(doc, node)`, through the Rust port: empty where C
/// returns NULL.
///
/// # Safety
/// `node` must be NULL or a live node of a tree nothing modifies during
/// the call.
pub unsafe fn ns_list(node: *const ffi::xmlNode) -> Vec<*mut ffi::xmlNs> {
    NonNull::new(node.cast_mut()).map_or_else(Vec::new, |n| get_ns_list(NsListPtr(n)))
}

/// A node as the ports of `xmlSearchNs` and `xmlSearchNsByHref` read it.
#[derive(Clone, Copy)]
struct NsSearchPtr(NonNull<ffi::xmlNode>);

impl NsSearchPtr {
    /// # Safety
    /// `ns` must be NULL or a live namespace.
    unsafe fn view<'a>(ns: *mut ffi::xmlNs) -> Option<NsView<'a, *mut ffi::xmlNs>> {
        // SAFETY: per the contract; prefix and href are NULL or C strings.
        unsafe {
            ns.as_ref().map(|n| NsView {
                ns,
                prefix: super::opt_slice(n.prefix),
                href: super::opt_slice(n.href),
            })
        }
    }
}

impl NsSearchNode for NsSearchPtr {
    type Ns = *mut ffi::xmlNs;

    fn node_type(&self) -> i32 {
        field!(self.0, type_)
    }

    fn parent(&self) -> Option<Self> {
        NonNull::new(field!(self.0, parent)).map(Self)
    }

    fn same(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    fn ns_defs(&self) -> Vec<NsView<'_, Self::Ns>> {
        let mut out = Vec::new();
        let mut ns = field!(self.0, nsDef);
        // SAFETY: only called for elements, whose nsDef list is live.
        while let Some(view) = unsafe { Self::view(ns) } {
            out.push(view);
            // SAFETY: `view` came from a live namespace.
            ns = unsafe { (*ns).next };
        }
        out
    }

    fn ns(&self) -> Option<NsView<'_, Self::Ns>> {
        let ns = field!(self.0, ns);
        // SAFETY: only called for elements, whose namespace is NULL or live.
        unsafe { Self::view(ns) }
    }
}

/// The port's `xmlSearchNs` lookup, `None` for a NULL node; the `xml`
/// prefix is reported as [`NsLookup::Xml`] for the caller to resolve.
///
/// # Safety
/// `node` must be NULL or live, in a tree nothing modifies during the
/// call, and `prefix` NULL or a C string.
pub(crate) unsafe fn search_ns_lookup(
    node: *mut ffi::xmlNode,
    prefix: *const u8,
) -> Option<NsLookup<*mut ffi::xmlNs>> {
    let n = NonNull::new(node)?;
    // SAFETY: per the contract.
    Some(port_search_ns(NsSearchPtr(n), unsafe {
        super::opt_slice(prefix)
    }))
}

/// The port's `xmlSearchNsByHref` lookup, `None` for a NULL node or href;
/// the XML namespace is reported as [`NsLookup::Xml`].
///
/// # Safety
/// As [`search_ns_lookup`], with `href` NULL or a C string.
pub(crate) unsafe fn search_ns_by_href_lookup(
    node: *mut ffi::xmlNode,
    href: *const u8,
) -> Option<NsLookup<*mut ffi::xmlNs>> {
    let n = NonNull::new(node)?;
    // SAFETY: per the contract.
    let h = unsafe { super::opt_slice(href) }?;
    Some(port_search_ns_by_href(&NsSearchPtr(n), h))
}

/// `xmlSearchNs(doc, node, prefix)`, through the Rust port; the `xml`
/// prefix, whose declaration libxml2 allocates on first use, still goes
/// to libxml2.
///
/// # Safety
/// `doc` and `node` must be NULL or live, `node` in a tree nothing
/// modifies during the call, and `prefix` NULL or a C string.
pub unsafe fn search_ns(
    doc: *mut ffi::xmlDoc,
    node: *mut ffi::xmlNode,
    prefix: *const u8,
) -> *mut ffi::xmlNs {
    let Some(n) = NonNull::new(node) else {
        return std::ptr::null_mut();
    };
    // SAFETY: per the contract.
    match port_search_ns(NsSearchPtr(n), unsafe { super::opt_slice(prefix) }) {
        NsLookup::Found(ns) => ns,
        NsLookup::Missing => std::ptr::null_mut(),
        // SAFETY: per the contract.
        NsLookup::Xml => unsafe { ffi::xmlSearchNs(doc, node, prefix) },
    }
}

/// `xmlSearchNsByHref(doc, node, href)`, through the Rust port; the XML
/// namespace still goes to libxml2, as in [`search_ns`].
///
/// # Safety
/// As for [`search_ns`], with `href` NULL or a C string.
pub unsafe fn search_ns_by_href(
    doc: *mut ffi::xmlDoc,
    node: *mut ffi::xmlNode,
    href: *const u8,
) -> *mut ffi::xmlNs {
    let Some(n) = NonNull::new(node) else {
        return std::ptr::null_mut();
    };
    // SAFETY: per the contract.
    let Some(h) = (unsafe { super::opt_slice(href) }) else {
        return std::ptr::null_mut();
    };
    match port_search_ns_by_href(&NsSearchPtr(n), h) {
        NsLookup::Found(ns) => ns,
        NsLookup::Missing => std::ptr::null_mut(),
        // SAFETY: per the contract.
        NsLookup::Xml => unsafe { ffi::xmlSearchNsByHref(doc, node, href) },
    }
}

/// `xmlDocGetRootElement(doc)` in Rust: the document's first element
/// child, or NULL.
///
/// # Safety
/// `doc` must be NULL or a live document.
pub unsafe fn doc_root_element(doc: *const ffi::xmlDoc) -> *mut ffi::xmlNode {
    // SAFETY: per the contract; children of a live document are live.
    unsafe {
        let Some(d) = doc.as_ref() else {
            return std::ptr::null_mut();
        };
        let mut cur = d.children;
        while let Some(c) = cur.as_ref() {
            if c.type_ == ffi::XML_ELEMENT_NODE {
                break;
            }
            cur = c.next;
        }
        cur
    }
}

/// `xmlGetIntSubset(doc)` in Rust: the DTD among the document's children,
/// else `doc->intSubset`.
///
/// # Safety
/// `doc` must be NULL or a live document.
pub unsafe fn int_subset(doc: *const ffi::xmlDoc) -> *mut ffi::xmlDtd {
    // SAFETY: per the contract.
    unsafe {
        let Some(d) = doc.as_ref() else {
            return std::ptr::null_mut();
        };
        let mut cur = d.children;
        while let Some(c) = cur.as_ref() {
            if c.type_ == ffi::XML_DTD_NODE {
                return cur.cast();
            }
            cur = c.next;
        }
        d.intSubset
    }
}

/// `xmlIsBlankNode(node)` in Rust: a text or CDATA node whose content is
/// only spaces, tabs, newlines and carriage returns (or absent).
///
/// # Safety
/// `node` must be NULL or a live node.
pub unsafe fn is_blank_node(node: *const ffi::xmlNode) -> bool {
    // SAFETY: per the contract; content is NULL or a C string.
    unsafe {
        let Some(n) = node.as_ref() else {
            return false;
        };
        if n.type_ != ffi::XML_TEXT_NODE && n.type_ != ffi::XML_CDATA_SECTION_NODE {
            return false;
        }
        super::opt_slice(n.content)
            .is_none_or(|c| c.iter().all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r')))
    }
}

/// Whether `xmlGetLineNoInternal` reads a node's own line.
fn has_line(t: c_int) -> bool {
    matches!(
        t,
        ffi::XML_ELEMENT_NODE | ffi::XML_TEXT_NODE | ffi::XML_COMMENT_NODE | ffi::XML_PI_NODE
    )
}

/// `xmlGetLineNoInternal(node, depth)`.
///
/// # Safety
/// `node` must be NULL or a live node.
unsafe fn line_no_internal(node: *const ffi::xmlNode, depth: u32) -> i64 {
    if depth >= 5 {
        return -1;
    }
    // SAFETY: per the contract; the neighbours followed are live.
    unsafe {
        let Some(n) = node.as_ref() else {
            return -1;
        };
        if has_line(n.type_) {
            let mut result = -1;
            if n.line == 65535 {
                if n.type_ == ffi::XML_TEXT_NODE && !n.psvi.is_null() {
                    // The parser's XML_PARSE_BIG_LINES stores the line here.
                    result = n.psvi as i64;
                } else if n.type_ == ffi::XML_ELEMENT_NODE && !n.children.is_null() {
                    result = line_no_internal(n.children, depth + 1);
                } else if !n.next.is_null() {
                    result = line_no_internal(n.next, depth + 1);
                } else if !n.prev.is_null() {
                    result = line_no_internal(n.prev, depth + 1);
                }
            }
            if result == -1 || result == 65535 {
                result = i64::from(n.line);
            }
            result
        } else if n.prev.as_ref().is_some_and(|p| has_line(p.type_)) {
            line_no_internal(n.prev, depth + 1)
        } else if n
            .parent
            .as_ref()
            .is_some_and(|p| p.type_ == ffi::XML_ELEMENT_NODE)
        {
            line_no_internal(n.parent, depth + 1)
        } else {
            -1
        }
    }
}

/// `xmlGetLineNo(node)` in Rust.
///
/// # Safety
/// `node` must be NULL or a live node.
pub unsafe fn line_no(node: *const ffi::xmlNode) -> i64 {
    // SAFETY: per the contract.
    unsafe { line_no_internal(node, 0) }
}

/// A node as the ports of `xmlNodeGetContent` and `xmlNodeListGetString`
/// read it: through the fields every libxml2 node struct shares, the
/// content field only for the node types that have one, and a namespace
/// declaration as an `xmlNs`.
#[derive(Clone, Copy)]
struct ContentPtr(NonNull<ffi::xmlNode>);

impl ContentNode for ContentPtr {
    fn node_type(&self) -> i32 {
        field!(self.0, type_)
    }

    fn content(&self) -> Option<&[u8]> {
        let content = field!(self.0, content);
        // SAFETY: only read for node types whose content is NULL or a C
        // string.
        unsafe { super::opt_slice(content) }
    }

    fn children(&self) -> Option<Self> {
        NonNull::new(field!(self.0, children)).map(Self)
    }

    fn next(&self) -> Option<Self> {
        NonNull::new(field!(self.0, next)).map(Self)
    }

    fn parent(&self) -> Option<Self> {
        NonNull::new(field!(self.0, parent)).map(Self)
    }

    fn same(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    fn entity_children(&self) -> Option<Option<Self>> {
        let (doc, name) = (field!(self.0, doc), field!(self.0, name));
        // SAFETY: the reference's document and name are live; the entity
        // found belongs to that document.
        unsafe {
            let ent = ffi::xmlGetDocEntity(doc, name).as_ref()?;
            Some(NonNull::new(ent.children).map(Self))
        }
    }

    fn ns_href(&self) -> Option<&[u8]> {
        // SAFETY: only read for namespace declarations, which are `xmlNs`.
        unsafe { super::opt_slice((*self.0.as_ptr().cast::<ffi::xmlNs>()).href) }
    }
}

/// `xmlNodeGetContent(node)`, through the Rust port; `None` for NULL.
///
/// # Safety
/// `node` must be NULL or a live node, attribute, document or namespace
/// declaration, in a tree nothing modifies during the call.
pub unsafe fn node_get_content(node: *const ffi::xmlNode) -> Option<Vec<u8>> {
    port_node_get_content(&ContentPtr(NonNull::new(node.cast_mut())?))
}

/// `xmlNodeListGetString(node->doc, list, 1)`, through the Rust port.
///
/// # Safety
/// `list` must be NULL or a live node, in a tree nothing modifies during
/// the call.
pub unsafe fn node_list_get_string(list: *const ffi::xmlNode) -> Option<Vec<u8>> {
    port_node_list_get_string(NonNull::new(list.cast_mut()).map(ContentPtr))
}

impl ContentPtr {
    /// The document's external (`ext`) or internal subset, if any.
    fn subset(&self, ext: bool) -> Option<*mut ffi::xmlDtd> {
        let doc = field!(self.0, doc);
        // SAFETY: a node's document is NULL or live.
        let doc = unsafe { doc.as_ref() }?;
        let dtd = if ext { doc.extSubset } else { doc.intSubset };
        (!dtd.is_null()).then_some(dtd)
    }
}

impl PropNode for ContentPtr {
    type Decl = NonNull<ffi::xmlAttribute>;

    fn name(&self) -> &[u8] {
        let name = field!(self.0, name);
        // SAFETY: a node's name is NULL or a C string it owns.
        unsafe { opt_slice(name) }.unwrap_or_default()
    }

    fn properties(&self) -> Option<Self> {
        // Only read for elements, whose attribute list is live; an
        // `xmlAttr` is read through the fields it shares with `xmlNode`.
        NonNull::new(field!(self.0, properties).cast()).map(Self)
    }

    fn ns(&self) -> Option<NsRef<'_>> {
        let ns = field!(self.0, ns);
        // SAFETY: a node's namespace is NULL or live, with NULL or owned
        // C strings.
        unsafe {
            let ns = ns.as_ref()?;
            Some((opt_slice(ns.href), opt_slice(ns.prefix)))
        }
    }

    fn has_int_subset(&self) -> bool {
        self.subset(false).is_some()
    }

    fn dtd_qattr_desc(
        &self,
        ext: bool,
        elem: &[u8],
        name: &[u8],
        prefix: Option<&[u8]>,
    ) -> Option<Self::Decl> {
        let dtd = self.subset(ext)?;
        let (elem, name, prefix) = (c_string(elem), c_string(name), prefix.map(c_string));
        let prefix = prefix
            .as_ref()
            .map_or(std::ptr::null(), |p| p.as_ptr().cast());
        // SAFETY: a live DTD and C strings that outlive the call.
        NonNull::new(unsafe {
            ffi::xmlGetDtdQAttrDesc(dtd, elem.as_ptr().cast(), name.as_ptr().cast(), prefix)
        })
    }

    fn dtd_attr_desc(&self, ext: bool, elem: &[u8], name: &[u8]) -> Option<Self::Decl> {
        let dtd = self.subset(ext)?;
        let (elem, name) = (c_string(elem), c_string(name));
        // SAFETY: as above.
        NonNull::new(unsafe {
            ffi::xmlGetDtdAttrDesc(dtd, elem.as_ptr().cast(), name.as_ptr().cast())
        })
    }

    fn decl_default<'a>(&'a self, decl: &'a Self::Decl) -> Option<&'a [u8]> {
        // SAFETY: a declaration of a live DTD, whose default value is
        // NULL or a C string it owns.
        unsafe { opt_slice(decl.as_ref().defaultValue) }
    }

    fn ns_list(&self) -> Vec<NsRef<'_>> {
        get_ns_list(NsListPtr(self.0))
            .into_iter()
            .filter_map(|ns| {
                // SAFETY: the namespaces in scope of a live node are live,
                // with NULL or owned C strings.
                unsafe {
                    ns.as_ref()
                        .map(|ns| (opt_slice(ns.href), opt_slice(ns.prefix)))
                }
            })
            .collect()
    }
}

/// A lookup's hit as C returns it: the attribute, or the declaration cast
/// to `xmlAttrPtr`.
fn prop_ptr(hit: Option<&Prop<ContentPtr, NonNull<ffi::xmlAttribute>>>) -> *mut ffi::xmlAttr {
    match hit {
        Some(Prop::Attr(a)) => a.0.as_ptr().cast(),
        Some(Prop::Decl(d)) => d.as_ptr().cast(),
        None => std::ptr::null_mut(),
    }
}

/// `xmlHasProp(node, name)`, through the Rust port: the attribute, or the
/// DTD declaration giving it a default, as an `xmlAttrPtr`.
///
/// # Safety
/// `node` must be NULL or a live node in a tree nothing modifies during
/// the call.
pub unsafe fn has_prop(node: *const ffi::xmlNode, name: &[u8]) -> *mut ffi::xmlAttr {
    prop_ptr(
        NonNull::new(node.cast_mut())
            .and_then(|n| port_has_prop(&ContentPtr(n), name))
            .as_ref(),
    )
}

/// `xmlHasNsProp(node, name, ns)`, through the Rust port.
///
/// # Safety
/// As for [`has_prop`].
pub unsafe fn has_ns_prop(
    node: *const ffi::xmlNode,
    name: &[u8],
    ns: Option<&[u8]>,
) -> *mut ffi::xmlAttr {
    prop_ptr(
        NonNull::new(node.cast_mut())
            .and_then(|n| port_has_ns_prop(&ContentPtr(n), name, ns))
            .as_ref(),
    )
}

/// `xmlGetProp(node, name)`, through the Rust port.
///
/// # Safety
/// As for [`has_prop`].
pub unsafe fn get_prop(node: *const ffi::xmlNode, name: &[u8]) -> Option<Vec<u8>> {
    port_get_prop(&ContentPtr(NonNull::new(node.cast_mut())?), name)
}

/// `xmlGetNsProp(node, name, ns)`, through the Rust port.
///
/// # Safety
/// As for [`has_prop`].
pub unsafe fn get_ns_prop(
    node: *const ffi::xmlNode,
    name: &[u8],
    ns: Option<&[u8]>,
) -> Option<Vec<u8>> {
    port_get_ns_prop(&ContentPtr(NonNull::new(node.cast_mut())?), name, ns)
}

/// `xmlGetNoNsProp(node, name)`, through the Rust port.
///
/// # Safety
/// As for [`has_prop`].
pub unsafe fn get_no_ns_prop(node: *const ffi::xmlNode, name: &[u8]) -> Option<Vec<u8>> {
    port_get_no_ns_prop(&ContentPtr(NonNull::new(node.cast_mut())?), name)
}

impl BaseNode for ContentPtr {
    fn doc(&self) -> Option<Self> {
        // A document is read through the fields it shares with `xmlNode`.
        NonNull::new(field!(self.0, doc).cast()).map(Self)
    }

    fn has_name(&self) -> bool {
        !field!(self.0, name).is_null()
    }

    fn entity_uri(&self) -> Option<&[u8]> {
        // SAFETY: only read for entity declarations, which are
        // `xmlEntity`, whose URI is NULL or an owned C string.
        unsafe { opt_slice((*self.0.as_ptr().cast::<ffi::xmlEntity>()).URI) }
    }

    fn url(&self) -> Option<&[u8]> {
        // SAFETY: only read for the document, an `xmlDoc` whose URL is
        // NULL or an owned C string.
        unsafe { opt_slice((*self.0.as_ptr().cast::<ffi::xmlDoc>()).URL) }
    }
}

/// `xmlNodeGetBase(doc, cur)`, through the Rust port.
///
/// # Safety
/// `doc` and `cur` must each be NULL or live, `cur` in a tree nothing
/// modifies during the call.
pub unsafe fn node_get_base(doc: *const ffi::xmlDoc, cur: *const ffi::xmlNode) -> Option<Vec<u8>> {
    port_node_get_base(
        NonNull::new(doc.cast_mut().cast()).map(ContentPtr),
        NonNull::new(cur.cast_mut()).map(ContentPtr),
    )
}
