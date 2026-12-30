// Derived from php-src ext/simplexml/simplexml.c. Similarity metric to original: 23%
//   Copyright © The PHP Group and Contributors.
//   Authors: Sterling Hughes <sterling@php.net>
//            Marcus Boerger <helly@php.net>
//            Rob Richards <rrichards@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The `SimpleXMLElement` object model (`ext/simplexml/simplexml.c`).
//!
//! A [`Sxe`] is the state of one PHP object: the `(document, node, iter)`
//! triple of `php_sxe_object`. Element and attribute access, casts,
//! property tables and iteration are associated functions taking the
//! object state (`&SxeRef`) and the [`SxeHost`]; they mirror the C object
//! handlers one to one.

use php_runtime::{Kind, Owned};
use std::any::Any;
use std::cell::{OnceCell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;

use php_libxml::ffi as lx;
use php_libxml::tree::{Document, Node};
use php_runtime::{
    ArrayKey, CastTarget, ErrorLevel, HashTable, Obj, RtResult, RuntimeContext, RuntimeError,
    Value, ZArray, ZStr,
};

use crate::ffi_extra as fx;
use crate::xnode::{c_bytes, c_string, cstr, RawNode, RawNs, XNode};

/// What `SimpleXML` needs from the VM besides [`RuntimeContext`]
/// (diagnostics, conversions).
pub trait SxeHost: RuntimeContext {
    /// `php_sxe_object_new` + `ZVAL_OBJ`: instantiates an object of class
    /// `class` (a `SimpleXMLElement` subclass, **without** calling its
    /// constructor) whose `SimpleXML` state is `sxe`.
    fn sxe_wrap(&mut self, class: &ZStr, sxe: SxeRef) -> RtResult<Value>;

    /// The `SimpleXML` state of an object, or `None` when it is not a
    /// `SimpleXMLElement`.
    fn sxe_unwrap(&mut self, obj: &Obj) -> Option<SxeRef>;

    /// `php_libxml_is_node_read_only`: whether an `XPath` evaluation or XSLT
    /// transformation that uses the tree of `node` (an `xmlNode *` of the
    /// document `doc`, an `xmlDoc *`) is in progress, so that the tree must
    /// not be changed. Trees are marked so by the DOM extension, which
    /// shares documents with `SimpleXML` (`simplexml_import_dom()`); a host
    /// without it has nothing to report.
    fn is_node_read_only(
        &mut self,
        doc: *mut std::ffi::c_void,
        node: *mut std::ffi::c_void,
    ) -> bool {
        let _ = (doc, node);
        false
    }
}

/// `SXE_ITER_*`: what an object stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IterType {
    /// `SXE_ITER_NONE`: the node itself.
    #[default]
    None,
    /// `SXE_ITER_ELEMENT`: the children of the node named `iter.name`.
    Element,
    /// `SXE_ITER_CHILD`: all children of the node (`children()`).
    Child,
    /// `SXE_ITER_ATTRLIST`: the attributes of the node (`attributes()`).
    AttrList,
}

#[derive(Debug, Clone, Default)]
struct Iter {
    kind: IterType,
    /// The name asked for, up to its first NUL.
    name: Option<ZStr>,
    /// The namespace URI or prefix, up to its first NUL.
    nsprefix: Option<ZStr>,
    isprefix: bool,
}

/// A persistent `xmlXPathContext` (`sxe->xpath`).
struct XPathCtx(NonNull<fx::xmlXPathContext>);

impl Drop for XPathCtx {
    fn drop(&mut self) {
        // SAFETY: the context is owned by this wrapper; its document is
        // still alive (State drops `xpath` before `document`).
        unsafe { fx::xmlXPathFreeContext(self.0.as_ptr()) };
    }
}

#[derive(Default)]
struct State {
    // Field order matters: the XPath context references the document.
    xpath: Option<XPathCtx>,
    data: Option<Value>,
    tmp: Option<Value>,
    node: Option<XNode>,
    document: Option<Document>,
    iter: Iter,
    /// The document belongs to the modern DOM (`Dom\XMLDocument`, PHP's
    /// `PHP_LIBXML_CLASS_MODERN`); inherited by derived objects.
    modern: bool,
    /// The table last made for `get_properties` (C's `sxe->properties`):
    /// its objects live as long as the object does or until the next one.
    properties: Option<ZArray>,
}

/// The state of one `SimpleXMLElement` object.
pub struct Sxe {
    class: ZStr,
    host_class: OnceCell<Rc<dyn Any>>,
    state: RefCell<State>,
}

/// Shared handle to an object's state.
pub type SxeRef = Rc<Sxe>;

impl std::fmt::Debug for Sxe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.state.borrow();
        f.debug_struct("Sxe")
            .field("class", &self.class)
            .field("node", &s.node)
            .field("iter", &s.iter)
            .finish_non_exhaustive()
    }
}

/// How a property/dimension is fetched (`BP_VAR_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchMode {
    /// `BP_VAR_R` (also `FUNC_ARG` in read context and `UNSET`).
    Read,
    /// `BP_VAR_W`.
    Write,
    /// `BP_VAR_RW`.
    ReadWrite,
    /// `BP_VAR_IS` (`isset()`/`??`).
    IsSet,
}

/// `has_property`/`has_dimension`'s `check_empty`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    /// `isset()` (0).
    Isset,
    /// `!empty()` (1).
    NotEmpty,
    /// `property_exists()` (2).
    Exists,
}

/// Result of `get_property_ptr_ptr` (`sxe_property_get_adr`).
#[derive(Debug, Clone)]
pub enum PropertyPtr {
    /// `NULL`: the element exists; the VM falls back to
    /// `read_property`/`write_property`.
    Fallback,
    /// The newly created element (kept in `sxe->tmp`): the VM operates on
    /// this value.
    Value(Value),
    /// `&EG(error_zval)` (a diagnostic was raised).
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Member {
    Long(i64),
    Str(ZStr),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Elements,
    Attribs,
}

/// Whether a `memory_limit` violation is pending (PHP's delayed OOM):
/// loops building large results stop early instead of running into the
/// hard limit.
fn out_of_memory() -> bool {
    php_memlimit::is_pending()
}

/// `"SimpleXMLElement is not properly initialized"`.
pub(crate) fn not_initialized() -> RuntimeError {
    RuntimeError::Error("SimpleXMLElement is not properly initialized".into())
}

fn warn(host: &mut dyn SxeHost, msg: &str) -> RtResult<()> {
    host.diagnostic(ErrorLevel::Warning, msg)
}

/// `name` up to its first NUL, as libxml2 reads it.
fn c_name(name: &ZStr) -> ZStr {
    let bytes = name.as_bytes();
    let c = cstr(bytes);
    if c.len() == bytes.len() {
        name.clone()
    } else {
        ZStr::new(c)
    }
}

/// `match_ns` (`name` without a NUL).
fn match_ns(node: RawNode<'_>, name: Option<&[u8]>, prefix: bool) -> bool {
    match (node.ns(), name) {
        (None, name) => name.is_none(),
        (Some(ns), None) => !ns.has_prefix(),
        (Some(ns), Some(name)) => ns.is(name, prefix),
    }
}

/// The walks of simplexml.c. They read the tree through [`RawNode`]s and
/// run no PHP code; the names in an `Iter` have no NUL.
impl Iter {
    #[inline]
    fn match_ns(&self, node: RawNode<'_>) -> bool {
        match_ns(
            node,
            self.nsprefix.as_ref().map(ZStr::as_bytes),
            self.isprefix,
        )
    }

    fn name_is(&self, node: RawNode<'_>) -> bool {
        self.name
            .as_ref()
            .is_some_and(|n| node.name_is(n.as_bytes()))
    }

    /// `php_sxe_iterator_fetch` (without storing data).
    fn fetch<'a>(&self, node: Option<RawNode<'a>>) -> Option<RawNode<'a>> {
        self.fetch_as(self.kind, node)
    }

    /// [`Iter::fetch`] with `iter.type` set to `kind` for the time of it.
    fn fetch_as<'a>(&self, kind: IterType, mut node: Option<RawNode<'a>>) -> Option<RawNode<'a>> {
        while let Some(n) = node {
            let hit = match kind {
                IterType::AttrList => {
                    n.is_attribute() && (self.name.is_none() || self.name_is(n)) && self.match_ns(n)
                }
                IterType::Element if self.name.is_some() => {
                    n.is_element() && self.name_is(n) && self.match_ns(n)
                }
                _ => n.is_element() && self.match_ns(n),
            };
            if hit {
                return Some(n);
            }
            node = n.next();
        }
        None
    }

    /// `php_sxe_reset_iterator_no_clear_iter_data(sxe, 0)` for an object
    /// of `node`.
    fn first<'a>(&self, node: RawNode<'a>) -> Option<RawNode<'a>> {
        self.fetch(match self.kind {
            IterType::AttrList => node.properties(),
            _ => node.children(),
        })
    }

    /// `php_sxe_get_first_node_non_destructive(sxe, node)`.
    fn first_node<'a>(&self, node: RawNode<'a>) -> Option<RawNode<'a>> {
        if self.kind == IterType::None {
            Some(node)
        } else {
            self.first(node)
        }
    }

    /// `sxe_get_element_by_offset`.
    fn element_by_offset<'a>(&self, offset: i64, node: RawNode<'a>) -> (Option<RawNode<'a>>, i64) {
        if self.kind == IterType::None {
            return if offset == 0 {
                (Some(node), 0)
            } else {
                (None, 0)
            };
        }
        let mut idx = 0;
        let mut cur = Some(node);
        while let Some(n) = cur {
            if !(offset < 0 || idx <= offset) {
                break;
            }
            if n.is_element()
                && self.match_ns(n)
                && (self.kind == IterType::Child
                    || (self.kind == IterType::Element && self.name_is(n)))
            {
                if idx == offset {
                    break;
                }
                idx += 1;
            }
            cur = n.next();
        }
        (cur, idx)
    }

    /// `sxe_find_element_by_name` (`name` without a NUL).
    fn find_element_by_name<'a>(
        &self,
        mut node: Option<RawNode<'a>>,
        name: &[u8],
    ) -> Option<RawNode<'a>> {
        while let Some(n) = node {
            if n.is_element() && n.name_is(name) && self.match_ns(n) {
                return Some(n);
            }
            node = n.next();
        }
        None
    }

    /// Whether `sxe_get_element_by_name` finds an element `name` (without
    /// a NUL) in the object of `node`.
    fn has_element_by_name(&self, node: RawNode<'_>, name: &[u8]) -> bool {
        let mut cur = match self.kind {
            IterType::AttrList => Some(node),
            IterType::None => self.fetch_as(IterType::Child, node.children()),
            kind => self.fetch_as(kind, node.children()),
        };
        if self.kind == IterType::Element {
            let own = self.name.as_ref().map_or(&b""[..], ZStr::as_bytes);
            match self.find_element_by_name(cur, own) {
                Some(element) => cur = element.children(),
                None => return false,
            }
        }
        self.find_element_by_name(cur, name).is_some()
    }

    /// The attribute filter of the prop/dim handlers.
    fn attr_matches(&self, attr: RawNode<'_>, test: bool) -> bool {
        (!test || self.name_is(attr)) && self.match_ns(attr)
    }

    /// The prop/dim handlers' search for the attribute `member` in the
    /// list that starts with `attr`, and how many it counted before.
    fn find_attribute<'a>(
        &self,
        mut attr: Option<RawNode<'a>>,
        test: bool,
        member: &Member,
    ) -> (Option<RawNode<'a>>, i64) {
        let mut idx = 0;
        match member {
            Member::Long(n) => {
                while let Some(a) = attr {
                    if idx > *n {
                        break;
                    }
                    if self.attr_matches(a, test) {
                        if idx == *n {
                            return (Some(a), idx);
                        }
                        idx += 1;
                    }
                    attr = a.next();
                }
            }
            Member::Str(name) => {
                let name = cstr(name.as_bytes());
                while let Some(a) = attr {
                    if a.name_is(name) && self.attr_matches(a, test) {
                        return (Some(a), idx);
                    }
                    attr = a.next();
                }
            }
        }
        (None, idx)
    }
}

fn add_prop(rv: &mut HashTable, name: &[u8], value: Value) {
    let key = ArrayKey::Str(ZStr::new(name));
    match rv.get_mut(&key) {
        Some(existing) if existing.as_array().is_some() => {
            if let Some(arr) = existing.as_array_mut() {
                let _ = arr.push(value);
            }
        }
        Some(existing) => {
            let old = existing.take();
            existing.set(Value::Array(ZArray::from_values([old, value])));
        }
        None => {
            rv.insert(key, value);
        }
    }
}

impl Sxe {
    /// A fresh, uninitialised object state of class `class` (what
    /// `new Foo` creates before the constructor runs).
    pub fn new(class: impl Into<ZStr>) -> SxeRef {
        Rc::new(Sxe {
            class: class.into(),
            host_class: OnceCell::new(),
            state: RefCell::new(State::default()),
        })
    }

    /// The class the object was created as (`zo.ce`).
    pub fn class(&self) -> &ZStr {
        &self.class
    }

    /// The node the object refers to (`sxe->node`), if any.
    pub fn node(&self) -> Option<XNode> {
        self.state.borrow().node.clone()
    }

    /// The document (`sxe->document`), if any.
    pub fn document(&self) -> Option<Document> {
        self.state.borrow().document.clone()
    }

    /// Marks the object's document as a modern-DOM document (set by the
    /// binding after `simplexml_import_dom()` of a `Dom\Node`).
    pub fn set_modern_document(&self, modern: bool) {
        self.state.borrow_mut().modern = modern;
    }

    /// Whether the object's document belongs to the modern DOM
    /// ([`Sxe::set_modern_document`]).
    pub fn is_modern_document(&self) -> bool {
        self.state.borrow().modern
    }

    /// What the host keeps for the object's class ([`Sxe::class`]): its
    /// own class, which every object made from this one is of as well.
    pub fn host_class(&self) -> Option<&Rc<dyn Any>> {
        self.host_class.get()
    }

    /// Sets [`Sxe::host_class`] (once).
    pub fn set_host_class(&self, class: Rc<dyn Any>) {
        let _ = self.host_class.set(class);
    }

    /// The iteration mode (`sxe->iter.type`).
    pub fn iter_type(&self) -> IterType {
        self.state.borrow().iter.kind
    }

    fn iter_state(&self) -> Iter {
        self.state.borrow().iter.clone()
    }

    /// `GET_NODE`.
    fn get_node(&self) -> RtResult<XNode> {
        self.node().ok_or_else(not_initialized)
    }

    /// `php_sxe_get_first_node_non_destructive(sxe, GET_NODE(sxe))`.
    fn first_held(&self) -> RtResult<Option<XNode>> {
        let st = self.state.borrow();
        let base = st.base()?;
        Ok(st.iter.first_node(base.raw()).map(|n| base.hold(n)))
    }

    /// `sxe_throw_if_document_read_only`.
    fn throw_if_document_read_only(&self, host: &mut dyn SxeHost) -> RtResult<()> {
        let Some((doc, node)) = self
            .state
            .borrow()
            .node
            .as_ref()
            .map(|n| (n.doc_ptr(), n.ptr()))
        else {
            return Ok(());
        };
        if host.is_node_read_only(doc.cast(), node.cast()) {
            return Err(RuntimeError::Error(
                "Cannot modify a node while an XPath evaluation or XSLT transformation that uses it is in progress"
                    .into(),
            ));
        }
        Ok(())
    }
}

impl State {
    /// `GET_NODE`, to walk from.
    fn base(&self) -> RtResult<&XNode> {
        self.node.as_ref().ok_or_else(not_initialized)
    }

    /// The contents ([`Sxe::cast_contents`]) of an object of `node`.
    fn contents(&self, node: &XNode) -> Option<ZStr> {
        let node = node.raw();
        if self.iter.kind != IterType::None {
            return self
                .iter
                .first(node)
                .and_then(RawNode::children)
                .and_then(RawNode::list_get_string);
        }
        if let Some(c) = node.children() {
            return c.list_get_string();
        }
        if matches!(node.kind(), lx::XML_COMMENT_NODE | lx::XML_PI_NODE) {
            return node.raw_content().map(ZStr::new);
        }
        None
    }
}

/// `node_as_zval`: a new object of the same class for `node`.
fn wrap(
    this: &Sxe,
    host: &mut dyn SxeHost,
    node: Option<XNode>,
    kind: IterType,
    name: Option<&ZStr>,
    nsprefix: Option<&ZStr>,
    isprefix: bool,
) -> RtResult<Value> {
    let mut iter = Iter {
        kind,
        name: name.map(c_name),
        ..Iter::default()
    };
    if let Some(p) = nsprefix.map(c_name).filter(|p| !p.is_empty()) {
        iter.nsprefix = Some(p);
        iter.isprefix = isprefix;
    }
    let (document, modern) = {
        let st = this.state.borrow();
        (st.document.clone(), st.modern)
    };
    let document = document.or_else(|| node.as_ref().map(XNode::document));
    let sxe = Rc::new(Sxe {
        class: this.class.clone(),
        host_class: this.host_class.clone(),
        state: RefCell::new(State {
            node,
            document,
            iter,
            modern,
            ..State::default()
        }),
    });
    host.sxe_wrap(&this.class, sxe)
}

/// [`wrap`] of an element or attribute in the namespace the object looks
/// in: `node_as_zval(sxe, node, rv, SXE_ITER_NONE, NULL,
/// sxe->iter.nsprefix, sxe->iter.isprefix)`.
fn wrap_found(this: &Sxe, host: &mut dyn SxeHost, node: Option<XNode>) -> RtResult<Value> {
    let (nsprefix, isprefix) = {
        let st = this.state.borrow();
        (st.iter.nsprefix.clone(), st.iter.isprefix)
    };
    wrap(
        this,
        host,
        node,
        IterType::None,
        None,
        nsprefix.as_ref(),
        isprefix,
    )
}

/// The state behind a value holding a `SimpleXML` object.
fn state_of(host: &mut dyn SxeHost, v: &Value) -> Option<SxeRef> {
    match v.kind() {
        Kind::Object(o) => host.sxe_unwrap(o),
        Kind::Reference(r) => {
            let inner = r.get();
            state_of(host, &inner)
        }
        _ => None,
    }
}

fn member_for_read(host: &mut dyn SxeHost, v: &Value) -> RtResult<Member> {
    match v.kind() {
        Kind::Int(i) => Ok(Member::Long(*i)),
        Kind::Str(s) => Ok(Member::Str(s.clone())),
        Kind::Reference(r) => member_for_read(host, &r.get()),
        _ => Ok(Member::Str(v.to_zstr(host)?)),
    }
}

/// `php_trim(str, NULL, 0, 3)`: strips `" \t\n\r\v\0"` on both sides.
fn php_trim(s: &[u8]) -> &[u8] {
    let ws = |b: &u8| matches!(*b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0);
    let start = s.iter().position(|b| !ws(b)).unwrap_or(s.len());
    let end = s.iter().rposition(|b| !ws(b)).map_or(start, |e| e + 1);
    &s[start..end]
}

/// Implementation of the property/dimension handlers.
impl Sxe {
    /// `read_property`.
    pub fn read_property(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        name: impl Into<ZStr>,
        mode: FetchMode,
    ) -> RtResult<Value> {
        let member = Member::Str(name.into());
        Self::prop_dim_read(this, host, Some(&member), Access::Elements, mode)
    }

    /// `read_dimension` (`None` = `$sxe[]`).
    pub fn read_dimension(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        offset: Option<&Value>,
        mode: FetchMode,
    ) -> RtResult<Value> {
        let member = match offset {
            Some(v) => Some(member_for_read(host, v)?),
            None => None,
        };
        Self::prop_dim_read(this, host, member.as_ref(), Access::Attribs, mode)
    }

    /// `sxe_prop_dim_read`.
    #[allow(clippy::too_many_lines)]
    fn prop_dim_read(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        member: Option<&Member>,
        mut access: Access,
        mode: FetchMode,
    ) -> RtResult<Value> {
        // Borrowed for the search, which runs nothing that could reach
        // this object, and given back before `host` is called.
        let st = this.state.borrow();
        let iter = &st.iter;
        match member {
            None => {
                if iter.kind == IterType::AttrList {
                    return Err(RuntimeError::Error(
                        "Cannot create unnamed attribute".into(),
                    ));
                }
                access = Access::Elements;
            }
            Some(Member::Long(_)) if iter.kind != IterType::AttrList => access = Access::Elements,
            Some(_) => {}
        }
        let base = st.base()?;
        let mut node = Some(base.raw());
        let mut attr = None;
        let mut test = false;
        if iter.kind == IterType::AttrList {
            access = Access::Attribs;
            node = iter.first_node(base.raw());
            attr = node;
            test = iter.name.is_some();
        } else if iter.kind != IterType::Child {
            node = iter.first_node(base.raw());
            attr = node.and_then(RawNode::properties);
            if member.is_none() && node.is_some_and(RawNode::parent_is_xml_document) {
                return Err(RuntimeError::Error(
                    "Cannot create unnamed attribute".into(),
                ));
            }
        }
        let Some(node) = node else {
            return Ok(Value::Null);
        };
        if let (Access::Attribs, Some(member)) = (access, member) {
            let Some(found) = iter.find_attribute(attr, test, member).0 else {
                return Ok(Value::Null);
            };
            let found = base.hold(found);
            drop(st);
            return wrap_found(this, host, Some(found));
        }
        let offset = match member {
            Some(Member::Str(name)) => {
                if mode == FetchMode::IsSet
                    && iter
                        .find_element_by_name(node.children(), cstr(name.as_bytes()))
                        .is_none()
                {
                    return Ok(Value::Null);
                }
                let node = base.hold(node);
                let (nsprefix, isprefix) = (iter.nsprefix.clone(), iter.isprefix);
                drop(st);
                return wrap(
                    this,
                    host,
                    Some(node),
                    IterType::Element,
                    Some(name),
                    nsprefix.as_ref(),
                    isprefix,
                );
            }
            Some(Member::Long(n)) => Some(*n),
            None => None,
        };
        let mut cnt = 0;
        let mut appendable = true;
        let found = if iter.kind == IterType::None {
            if offset.is_some_and(|n| n != 0) {
                appendable = false;
                None
            } else {
                Some(node)
            }
        } else if let Some(n) = offset {
            let start = if iter.kind == IterType::Child {
                iter.first_node(base.raw())
            } else {
                Some(node)
            };
            start.and_then(|start| {
                let (found, count) = iter.element_by_offset(n, start);
                cnt = count;
                found
            })
        } else {
            None
        };
        if let Some(found) = found {
            let found = base.hold(found);
            drop(st);
            return wrap_found(this, host, Some(found));
        }
        if !matches!(mode, FetchMode::Write | FetchMode::ReadWrite) {
            return Ok(Value::Null);
        }
        let node = base.hold(node);
        drop(st);
        if let Some(n) = offset {
            if n < 0 || cnt < n {
                Self::warn_missing_elements(host, &node, n, cnt)?;
            }
        }
        if appendable && offset.is_none_or(|n| n >= 0) {
            if let Some(created) = node.new_text_sibling(None) {
                return wrap_found(this, host, Some(created));
            }
        }
        Ok(Value::Null)
    }

    #[cold]
    #[inline(never)]
    fn warn_missing_elements(
        host: &mut dyn SxeHost,
        node: &XNode,
        n: i64,
        cnt: i64,
    ) -> RtResult<()> {
        let msg = format!(
            "Cannot add element {} number {n} when only {cnt} such elements exist",
            php_runtime::message::text(node.raw().name().unwrap_or_default())
        );
        warn(host, &msg)
    }

    /// `write_property`. Returns `false` when PHP returns `&EG(error_zval)`
    /// (after a warning).
    pub fn write_property(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        name: impl Into<ZStr>,
        value: &Value,
    ) -> RtResult<bool> {
        let member = Member::Str(name.into());
        Self::prop_dim_write(this, host, Some(&member), Some(value), Access::Elements)
            .map(|(ok, _)| ok)
    }

    /// `write_dimension` (`None` = `$sxe[] = ...`).
    pub fn write_dimension(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        offset: Option<&Value>,
        value: &Value,
    ) -> RtResult<bool> {
        // `sxe_prop_dim_write` checks this before it converts the offset.
        this.throw_if_document_read_only(host)?;
        let member = match offset {
            None => None,
            Some(v) => Some(Self::member_for_write(host, v)?),
        };
        Self::prop_dim_write(this, host, member.as_ref(), Some(value), Access::Attribs)
            .map(|(ok, _)| ok)
    }

    fn member_for_write(host: &mut dyn SxeHost, v: &Value) -> RtResult<Member> {
        Ok(match v.kind() {
            Kind::Int(i) => Member::Long(*i),
            Kind::Str(s) => Member::Str(s.clone()),
            Kind::Reference(r) => return Self::member_for_write(host, &r.get()),
            _ => Member::Str(ZStr::new(php_trim(v.to_zstr(host)?.as_bytes()))),
        })
    }

    /// The string a written value is converted to (`zval_get_string` for
    /// scalars, the `SimpleXML` cast for `SimpleXMLElement` objects).
    fn value_string(host: &mut dyn SxeHost, value: &Value, access: Access) -> RtResult<ZStr> {
        match value.kind() {
            Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_) | Kind::Str(_) => {
                value.to_zstr(host)
            }
            Kind::Reference(r) => Self::value_string(host, &r.get(), access),
            Kind::Object(o) if o.class_name().as_bytes() == b"SimpleXMLElement" => {
                match host.sxe_unwrap(o) {
                    Some(s) => Ok(Self::cast_contents(&s)?.unwrap_or_default()),
                    None => Ok(ZStr::empty()),
                }
            }
            _ => Err(RuntimeError::TypeError(format!(
                "It's not possible to assign a complex type to {}, {} given",
                if access == Access::Attribs {
                    "attributes"
                } else {
                    "properties"
                },
                value.value_name()
            ))),
        }
    }

    /// `sxe_prop_dim_write`. Returns `(ok, newnode)`.
    #[allow(clippy::too_many_lines)]
    fn prop_dim_write(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        member: Option<&Member>,
        value: Option<&Value>,
        mut access: Access,
    ) -> RtResult<(bool, Option<XNode>)> {
        this.throw_if_document_read_only(host)?;
        let iter = this.iter_state();
        match member {
            None => {
                if iter.kind == IterType::AttrList {
                    return Err(RuntimeError::Error(
                        "Cannot append to an attribute list".into(),
                    ));
                }
                access = Access::Elements;
            }
            Some(Member::Long(_)) => {
                if iter.kind != IterType::AttrList {
                    access = Access::Elements;
                }
            }
            Some(Member::Str(s)) => {
                if s.is_empty() {
                    return Err(RuntimeError::ValueError(format!(
                        "Cannot create {} with an empty name",
                        if access == Access::Attribs {
                            "attribute"
                        } else {
                            "element"
                        }
                    )));
                }
            }
        }
        let start = this.get_node()?;
        let node = match iter.kind {
            IterType::AttrList => {
                access = Access::Attribs;
                Some(start.clone())
            }
            IterType::Child => Some(start.clone()),
            IterType::None | IterType::Element => {
                let first = iter.first_node(start.raw());
                if member.is_none() && first.is_some_and(RawNode::parent_is_xml_document) {
                    return Err(RuntimeError::ValueError(
                        "Cannot append to an attribute list".into(),
                    ));
                }
                match first {
                    Some(n) => Some(start.hold(n)),
                    None if access == Access::Attribs && iter.kind == IterType::Element => start
                        .new_child(
                            start.raw().ns_ptr(),
                            iter.name.as_ref().map_or(&b""[..], ZStr::as_bytes),
                            None,
                        ),
                    None => None,
                }
            }
        };
        let value_str = match value {
            Some(v) => Some(Self::value_string(host, v, access)?),
            None => None,
        };
        let value_str = value_str.as_ref().map(ZStr::as_bytes);
        let Some(node) = node else {
            return Ok((true, None));
        };
        let offset = match member {
            Some(Member::Long(n)) => Some(*n),
            _ => None,
        };
        let mut counter = 0;
        let mut nodendx = 0;
        let mut cnt = 0;
        let mut newnode: Option<XNode> = None;
        match member {
            Some(member) if access == Access::Attribs => {
                let (attr, test) = match iter.kind {
                    IterType::AttrList => (iter.first(start.raw()), iter.name.is_some()),
                    IterType::Child => (None, false),
                    IterType::None | IterType::Element => (node.raw().properties(), false),
                };
                let (found, before) = iter.find_attribute(attr, test, member);
                nodendx = before;
                if let Some(a) = found {
                    counter = 1;
                    newnode = Some(node.hold(a));
                }
            }
            Some(Member::Str(name)) => {
                let name = cstr(name.as_bytes());
                let mut c = node.raw().children();
                let mut last = None;
                while let Some(child) = c {
                    if !child.is_text() && child.name_is(name) && iter.match_ns(child) {
                        last = Some(child);
                        counter += 1;
                        if counter > 1 {
                            // More than one is all there is to know.
                            break;
                        }
                    }
                    c = child.next();
                }
                newnode = last.map(|n| node.hold(n));
            }
            Some(Member::Long(_)) | None => {
                if node.raw().is_attribute() {
                    return Err(RuntimeError::Error(
                        "Cannot create duplicate attribute".into(),
                    ));
                }
                if iter.kind == IterType::None {
                    if let Some(n) = offset.filter(|n| *n != 0) {
                        Self::warn_missing_elements(host, &node, n, 0)?;
                        return Ok((false, None));
                    }
                    newnode = Some(node.clone());
                    counter += 1;
                } else if let Some(n) = offset {
                    let (found, count) = iter.element_by_offset(n, node.raw());
                    cnt = count;
                    if let Some(found) = found {
                        counter += 1;
                        newnode = Some(node.hold(found));
                    }
                }
            }
        }
        let mut ok = true;
        if counter == 1 {
            if let (Some(v), Some(target)) = (value_str, &newnode) {
                let mut c = target.raw().children().map(|n| target.hold(n));
                while let Some(child) = c {
                    c = child.raw().next().map(|n| child.hold(n));
                    child.unlink();
                }
                target.set_value(v);
            }
        } else if counter > 1 {
            warn(
                host,
                "Cannot assign to an array of nodes (duplicate subnodes or attr detected)",
            )?;
            ok = false;
        } else if access == Access::Elements {
            if let Some(Member::Str(name)) = member {
                newnode = node.new_text_child(std::ptr::null_mut(), name.as_bytes(), value_str);
            } else {
                if let Some(n) = offset {
                    if n < 0 || cnt < n {
                        Self::warn_missing_elements(host, &node, n, cnt)?;
                    }
                }
                if offset.is_some_and(|n| n < 0) {
                    ok = false;
                } else {
                    newnode = node.new_text_sibling(value_str);
                }
            }
        } else if let Some(n) = offset {
            warn(
                host,
                &format!("Cannot change attribute number {n} when only {nodendx} attributes exist"),
            )?;
        } else if let Some(Member::Str(name)) = member {
            newnode = node.new_prop(std::ptr::null_mut(), name.as_bytes(), value_str);
        }
        Ok((ok, newnode))
    }

    /// `get_property_ptr_ptr` (`sxe_property_get_adr`).
    pub fn property_ptr(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        name: impl Into<ZStr>,
    ) -> RtResult<PropertyPtr> {
        let name = name.into();
        {
            let st = this.state.borrow();
            let base = st.base()?;
            if st
                .iter
                .has_element_by_name(base.raw(), cstr(name.as_bytes()))
            {
                return Ok(PropertyPtr::Fallback);
            }
        }
        let member = Member::Str(name);
        let (ok, newnode) =
            Self::prop_dim_write(this, host, Some(&member), None, Access::Elements)?;
        if !ok {
            return Ok(PropertyPtr::Error);
        }
        let v = wrap_found(this, host, newnode)?;
        let old = this.state.borrow_mut().tmp.replace(v.clone());
        // (Its destructor may come back to this object.)
        drop(old);
        Ok(PropertyPtr::Value(v))
    }

    /// Has `place`, a reference to what [`Self::property_ptr`] found, stand
    /// for it in `sxe->tmp`: an operator's result goes there.
    pub fn keep_place(this: &SxeRef, place: Value) {
        let old = this.state.borrow_mut().tmp.replace(place);
        drop(old);
    }

    /// `has_property`.
    pub fn has_property(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        name: impl Into<ZStr>,
        check: CheckKind,
    ) -> RtResult<bool> {
        let _ = host;
        let member = Member::Str(name.into());
        Self::prop_dim_exists(this, &member, check, Access::Elements)
    }

    /// `has_dimension`.
    pub fn has_dimension(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        offset: &Value,
        check: CheckKind,
    ) -> RtResult<bool> {
        let member = member_for_read(host, offset)?;
        Self::prop_dim_exists(this, &member, check, Access::Attribs)
    }

    /// What `sxe_prop_dim_exists` and `sxe_prop_dim_delete` look through
    /// for `member`: the way of access, the node it starts at, the first
    /// attribute and whether attributes have to be of the iterated name.
    fn scope<'a>(
        iter: &Iter,
        base: RawNode<'a>,
        member: &Member,
        mut access: Access,
    ) -> (Access, Option<RawNode<'a>>, Option<RawNode<'a>>, bool) {
        if matches!(member, Member::Long(_)) && iter.kind != IterType::AttrList {
            access = Access::Elements;
            if iter.kind == IterType::Child {
                return (access, iter.first_node(base), None, false);
            }
        }
        match iter.kind {
            IterType::AttrList => {
                let first = iter.first_node(base);
                (Access::Attribs, first, first, iter.name.is_some())
            }
            IterType::Child => (access, Some(base), None, false),
            IterType::None | IterType::Element => {
                let first = iter.first_node(base);
                (access, first, first.and_then(RawNode::properties), false)
            }
        }
    }

    /// `sxe_prop_dim_exists`.
    fn prop_dim_exists(
        this: &SxeRef,
        member: &Member,
        check: CheckKind,
        access: Access,
    ) -> RtResult<bool> {
        let st = this.state.borrow();
        let iter = &st.iter;
        let base = st.base()?.raw();
        let (access, node, attr, test) = Self::scope(iter, base, member, access);
        let Some(node) = node else { return Ok(false) };
        let empty_text = |v: Option<&[u8]>| v.is_none_or(|c| c.is_empty() || c == b"0");
        if access == Access::Attribs {
            let Some(a) = iter.find_attribute(attr, test, member).0 else {
                return Ok(false);
            };
            return Ok(check != CheckKind::NotEmpty
                || !empty_text(a.children().and_then(RawNode::raw_content)));
        }
        let found = match member {
            Member::Long(n) => {
                let start = if iter.kind == IterType::Child {
                    iter.first_node(base)
                } else {
                    Some(node)
                };
                start.and_then(|s| iter.element_by_offset(*n, s).0)
            }
            Member::Str(name) => iter.find_element_by_name(node.children(), cstr(name.as_bytes())),
        };
        let Some(n) = found else { return Ok(false) };
        if check == CheckKind::NotEmpty {
            match n.children() {
                None => return Ok(false),
                Some(c) if c.is_text() && !c.has_next() && empty_text(c.raw_content()) => {
                    return Ok(false)
                }
                _ => {}
            }
        }
        Ok(true)
    }

    /// `unset_property`.
    pub fn unset_property(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        name: impl Into<ZStr>,
    ) -> RtResult<()> {
        let member = Member::Str(name.into());
        Self::prop_dim_delete(this, host, &member, Access::Elements)
    }

    /// `unset_dimension`.
    pub fn unset_dimension(this: &SxeRef, host: &mut dyn SxeHost, offset: &Value) -> RtResult<()> {
        // `sxe_prop_dim_delete` checks this before it converts the offset.
        this.throw_if_document_read_only(host)?;
        let member = member_for_read(host, offset)?;
        Self::prop_dim_delete(this, host, &member, Access::Attribs)
    }

    /// `sxe_prop_dim_delete`.
    fn prop_dim_delete(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        member: &Member,
        access: Access,
    ) -> RtResult<()> {
        this.throw_if_document_read_only(host)?;
        let iter = this.iter_state();
        let base = this.get_node()?;
        let (access, node, attr, test) = Self::scope(&iter, base.raw(), member, access);
        let Some(node) = node else { return Ok(()) };
        // Every node to unlink, and the one the walk goes on from, gets a
        // reference of its own first.
        if access == Access::Attribs {
            if let Some(a) = iter.find_attribute(attr, test, member).0 {
                base.hold(a).unlink();
            }
            return Ok(());
        }
        match member {
            Member::Long(n) => {
                let start = if iter.kind == IterType::Child {
                    iter.first_node(base.raw())
                } else {
                    Some(node)
                };
                if let Some(found) = start.and_then(|s| iter.element_by_offset(*n, s).0) {
                    base.hold(found).unlink();
                }
            }
            Member::Str(name) => {
                let name = cstr(name.as_bytes());
                let mut from = node.children().map(|c| base.hold(c));
                while let Some(start) = from {
                    let mut c = Some(start.raw());
                    while let Some(child) = c {
                        if !child.is_text() && child.name_is(name) && iter.match_ns(child) {
                            break;
                        }
                        c = child.next();
                    }
                    let Some(found) = c else { break };
                    from = found.next().map(|n| base.hold(n));
                    base.hold(found).unlink();
                }
            }
        }
        Ok(())
    }
}

/// Casts, property tables, comparison, counting.
impl Sxe {
    /// The text a string cast yields (`sxe_object_cast_ex` before the type
    /// conversion); `None` is PHP's NULL contents.
    fn cast_contents(this: &Sxe) -> RtResult<Option<ZStr>> {
        {
            let st = this.state.borrow();
            if let Some(node) = &st.node {
                return Ok(st.contents(node));
            }
            if st.iter.kind != IterType::None {
                return Err(not_initialized());
            }
        }
        let root = this.document().and_then(|d| d.root()).map(XNode::from_node);
        let Some(node) = root else {
            return Ok(None);
        };
        let mut st = this.state.borrow_mut();
        let contents = st.contents(&node);
        st.node = Some(node);
        Ok(contents)
    }

    /// What `__toString()` answers, when the object refers to a node: read
    /// from the tree alone, without the VM.
    pub fn text(this: &Sxe) -> Option<ZStr> {
        let st = this.state.borrow();
        let node = st.node.as_ref()?;
        Some(st.contents(node).unwrap_or_default())
    }

    /// `cast_object` (`sxe_object_cast_ex`). `Ok(None)` is `FAILURE`
    /// (unsupported target). The VM checks for a user `__toString`
    /// override first (`sxe_object_cast`).
    pub fn cast(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        target: CastTarget,
    ) -> RtResult<Option<Value>> {
        if target == CastTarget::Bool {
            let has_first = {
                let st = this.state.borrow();
                if st.iter.kind == IterType::None {
                    false
                } else {
                    let base = st.base()?;
                    st.iter.first(base.raw()).is_some()
                }
            };
            return Ok(Some(Value::Bool(has_first || !Self::is_empty(this)?)));
        }
        let base = match Self::cast_contents(this)? {
            Some(c) => Value::Str(c),
            None => Value::Null,
        };
        Ok(match target {
            CastTarget::String => Some(Value::Str(base.to_zstr(host)?)),
            CastTarget::Int => Some(Value::Int(base.to_long(host)?)),
            CastTarget::Float => Some(Value::Float(base.to_double(host)?)),
            CastTarget::Number => Some(if base.is_null() {
                Value::Int(0)
            } else {
                base.to_number(host)?
            }),
            _ => None,
        })
    }

    /// `SimpleXMLElement::__toString()`.
    pub fn to_string(this: &SxeRef, host: &mut dyn SxeHost) -> RtResult<ZStr> {
        match Self::cast(this, host, CastTarget::String)?.map(Value::into_owned) {
            Some(Owned::Str(s)) => Ok(s),
            _ => Ok(ZStr::empty()),
        }
    }

    /// `sxe_prop_is_empty` (used by the bool cast).
    pub fn is_empty(this: &SxeRef) -> RtResult<bool> {
        let st = this.state.borrow();
        let iter = &st.iter;
        let base = st.base()?.raw();
        let first = iter.first_node(base);
        let attrs_of = if iter.kind == IterType::Element {
            first
        } else {
            Some(base)
        };
        if let Some(n) = attrs_of.filter(|n| n.kind() != lx::XML_ENTITY_DECL) {
            let test = iter.name.is_some() && iter.kind == IterType::AttrList;
            let mut attr = n.properties();
            while let Some(a) = attr {
                if iter.attr_matches(a, test) {
                    return Ok(false);
                }
                attr = a.next();
            }
        }
        let Some(node) = first else { return Ok(true) };
        if iter.kind == IterType::AttrList {
            return Ok(true);
        }
        if node.is_attribute() {
            return Ok(false);
        }
        let mut use_iter = false;
        let mut cur = if iter.kind == IterType::Child {
            Some(node)
        } else {
            let first = node.children();
            let simple = iter.kind == IterType::None
                || first.is_none()
                || !node.has_parent()
                || first.is_some_and(|c| c.has_next() || c.has_children())
                || node.parent_has_single_child();
            if simple {
                first
            } else {
                use_iter = true;
                iter.first(base)
            }
        };
        while let Some(n) = cur {
            let skip = if n.has_children() || n.has_prev() || n.has_next() {
                n.is_text()
            } else if n.is_text() {
                if n.raw_content().is_some_and(|c| !c.is_empty()) {
                    return Ok(false);
                }
                true
            } else {
                false
            };
            let ns_ok = !n.is_element() || iter.match_ns(n);
            if !skip && ns_ok && n.name().is_some() {
                return Ok(false);
            }
            cur = n.next();
            if use_iter {
                cur = iter.fetch(cur);
            }
        }
        Ok(true)
    }

    /// `get_base_node_value`.
    fn base_node_value(
        this: &Sxe,
        host: &mut dyn SxeHost,
        node: &XNode,
        iter: &Iter,
    ) -> RtResult<Value> {
        if let Some(c) = node.raw().children() {
            if c.is_text() && !c.is_blank() {
                return Ok(Value::Str(c.list_get_string().unwrap_or_default()));
            }
        }
        wrap(
            this,
            host,
            Some(node.clone()),
            IterType::None,
            None,
            iter.nsprefix.as_ref(),
            iter.isprefix,
        )
    }

    /// `sxe_get_prop_hash`: the property table used by `var_dump()`/
    /// `print_r()`/`var_export()` (`is_debug`, i.e. `__debugInfo()`) and by
    /// `(array)`, `get_object_vars()`, `json_encode()`, `foreach` over
    /// properties (`!is_debug`, the `get_properties` handler). The latter
    /// table is kept by the object, which shows in the handles and in the
    /// time its elements are released: the next one empties it first.
    pub fn properties(this: &SxeRef, host: &mut dyn SxeHost, is_debug: bool) -> RtResult<ZArray> {
        if is_debug {
            return Self::prop_hash(this, host, true);
        }
        let old = this.state.borrow_mut().properties.take();
        // (Outside the borrow: a destructor may come back to this object.)
        drop(old);
        let table = Self::prop_hash(this, host, false)?;
        let old = this.state.borrow_mut().properties.replace(table.clone());
        drop(old);
        Ok(table)
    }

    #[allow(clippy::too_many_lines)]
    fn prop_hash(this: &SxeRef, host: &mut dyn SxeHost, is_debug: bool) -> RtResult<ZArray> {
        let mut rv = HashTable::new();
        let iter = this.iter_state();
        let start = this.get_node()?;
        let base = start.raw();
        let first = iter.first_node(base);
        if is_debug || iter.kind != IterType::Child {
            let node = if iter.kind == IterType::Element {
                first
            } else {
                Some(base)
            };
            if let Some(n) = node.filter(|n| n.kind() != lx::XML_ENTITY_DECL) {
                let test = iter.name.is_some() && iter.kind == IterType::AttrList;
                let mut attrs: Option<HashTable> = None;
                let mut attr = n.properties();
                while let Some(a) = attr {
                    if iter.attr_matches(a, test) {
                        let value = a
                            .children()
                            .and_then(RawNode::list_get_string)
                            .unwrap_or_default();
                        let name = a.name().unwrap_or_default();
                        attrs
                            .get_or_insert_with(HashTable::new)
                            .insert(ArrayKey::from_bytes(name), Value::Str(value));
                    }
                    attr = a.next();
                }
                if let Some(t) = attrs {
                    add_prop(&mut rv, b"@attributes", Value::Array(ZArray::from_table(t)));
                }
            }
        }
        let Some(node) = first else {
            return Ok(ZArray::from_table(rv));
        };
        if iter.kind == IterType::AttrList {
            return Ok(ZArray::from_table(rv));
        }
        let mut use_iter = false;
        let cur = if node.is_attribute() {
            let s = node
                .children()
                .and_then(RawNode::list_get_string)
                .unwrap_or_default();
            let _ = rv.push(Value::Str(s));
            None
        } else if iter.kind == IterType::Child {
            Some(node)
        } else {
            let first = node.children();
            let simple = iter.kind == IterType::None
                || first.is_none()
                || !node.has_parent()
                || !node.has_next()
                || first.is_some_and(|c| c.has_next() || c.has_children())
                || node.parent_has_single_child();
            if simple {
                first
            } else {
                use_iter = true;
                iter.first(base)
            }
        };
        // The walk goes on from a reference of its own: making an object
        // for a child calls the host in between.
        let mut cur = cur.map(|n| start.hold(n));
        while let Some(held) = cur {
            if out_of_memory() {
                // Stop building: the VM raises the pending "Allowed memory
                // size" fatal error at its next check.
                break;
            }
            let n = held.raw();
            let mut process = true;
            if n.has_children() || n.has_prev() || n.has_next() || n.is_blank() {
                if n.is_text() {
                    process = false;
                }
            } else if n.is_text() {
                if n.raw_content().is_some_and(|c| !c.is_empty()) {
                    let _ = rv.push(Value::Str(n.list_get_string().unwrap_or_default()));
                }
                process = false;
            }
            if process && n.is_element() && !iter.match_ns(n) {
                process = false;
            }
            if process && n.name().is_some() {
                let value = Self::base_node_value(this, host, &held, &iter)?;
                if use_iter {
                    let _ = rv.push(value);
                } else {
                    add_prop(&mut rv, n.name().unwrap_or_default(), value);
                }
            }
            if n.kind() == lx::XML_ENTITY_DECL {
                break;
            }
            let mut next = n.next();
            if use_iter {
                next = iter.fetch(next);
            }
            let next = next.map(|n| held.hold(n));
            cur = next;
        }
        Ok(ZArray::from_table(rv))
    }

    /// `compare` (`sxe_objects_compare`) for two `SimpleXML` objects:
    /// `0` (equal) or `1` (`ZEND_UNCOMPARABLE`).
    pub fn compare(a: &SxeRef, b: &SxeRef) -> RtResult<i32> {
        if Rc::ptr_eq(a, b) {
            return Ok(0);
        }
        let (sa, sb) = (a.state.borrow(), b.state.borrow());
        match (&sa.node, &sb.node) {
            (Some(na), Some(nb)) => {
                let n1 = sa.iter.first_node(na.raw());
                let n2 = sb.iter.first_node(nb.raw());
                let equal = match (n1, n2) {
                    (Some(x), Some(y)) => x == y,
                    (None, None) => na == nb,
                    _ => false,
                };
                Ok(i32::from(!equal))
            }
            (None, None) => match (&sa.document, &sb.document) {
                (Some(d1), Some(d2)) if d1 == d2 => Ok(0),
                _ => Ok(1),
            },
            _ => Ok(1),
        }
    }

    /// `SimpleXMLElement::count()` / the `count_elements` handler (the VM
    /// calls a user `count()` override instead when there is one).
    pub fn count(this: &SxeRef) -> RtResult<i64> {
        let st = this.state.borrow();
        let mut n = 0;
        let mut node = st.iter.first(st.base()?.raw());
        while let Some(cur) = node {
            n += 1;
            node = st.iter.fetch(cur.next());
        }
        Ok(n)
    }

    /// `clone_obj` (`sxe_object_clone`): a root element clones the whole
    /// document, any other node is deep-copied (detached) into the same
    /// document.
    pub fn clone_object(this: &SxeRef) -> RtResult<SxeRef> {
        let st = this.state.borrow();
        let node = st.node.clone();
        let is_root = node.as_ref().is_some_and(|n| n.raw().parent_is_document());
        let mut out = State {
            iter: Iter {
                kind: st.iter.kind,
                name: st.iter.name.clone(),
                nsprefix: st.iter.nsprefix.clone(),
                isprefix: st.iter.isprefix,
            },
            ..State::default()
        };
        drop(st);
        if is_root {
            let doc = this.document().ok_or_else(not_initialized)?;
            // SAFETY: xmlCopyDoc returns a fresh document we take ownership of.
            let copy = unsafe { fx::xmlCopyDoc(doc.as_ptr(), 1) };
            let copy = NonNull::new(copy).ok_or_else(not_initialized)?;
            // SAFETY: the copy is exclusively ours.
            let copy = unsafe { Document::from_raw(copy) };
            out.node = copy.root().map(XNode::from_node);
            out.document = Some(copy);
        } else {
            out.document = this.document();
            out.modern = this.state.borrow().modern;
            if let (Some(n), Some(doc)) = (node, &out.document) {
                out.node = n
                    .node()
                    .and_then(|pin| doc.import(pin, true).ok())
                    .map(XNode::from_node);
            }
        }
        Ok(Rc::new(Sxe {
            class: this.class.clone(),
            host_class: this.host_class.clone(),
            state: RefCell::new(out),
        }))
    }
}

/// Parsing and construction.
impl Sxe {
    fn read_memory(data: &[u8], options: i32) -> Option<Document> {
        php_libxml::raw::ensure_init();
        let len = i32::try_from(data.len()).ok()?;
        // SAFETY: data is valid for len bytes; the document is owned by us.
        let doc = unsafe {
            fx::xmlReadMemory(
                data.as_ptr().cast(),
                len,
                std::ptr::null(),
                std::ptr::null(),
                options,
            )
        };
        // SAFETY: a fresh document nothing else references.
        NonNull::new(doc).map(|d| unsafe { Document::from_raw(d) })
    }

    fn read_file(path: &[u8], options: i32) -> Option<Document> {
        php_libxml::raw::ensure_init();
        let p = c_string(path);
        // SAFETY: valid C string; the document is owned by us.
        let doc = unsafe { fx::xmlReadFile(p.as_ptr(), std::ptr::null(), options) };
        // SAFETY: a fresh document nothing else references.
        NonNull::new(doc).map(|d| unsafe { Document::from_raw(d) })
    }

    fn init(&self, doc: Document, ns: &[u8], is_prefix: bool) {
        // A constructor called again keeps what the object iterates over and
        // the values it holds; only the document and the node are new.
        let mut st = self.state.borrow_mut();
        let old = std::mem::take(&mut *st);
        *st = State {
            data: old.data,
            tmp: old.tmp,
            properties: old.properties,
            iter: Iter {
                kind: old.iter.kind,
                name: old.iter.name,
                nsprefix: (!ns.is_empty()).then(|| ZStr::new(cstr(ns))),
                isprefix: is_prefix,
            },
            node: doc.root().map(XNode::from_node),
            document: Some(doc),
            ..State::default()
        };
    }

    /// `SimpleXMLElement::__construct($data, $options, $dataIsURL,
    /// $namespaceOrPrefix, $isPrefix)`.
    pub fn construct(
        this: &SxeRef,
        data: &[u8],
        options: i64,
        data_is_url: bool,
        ns: &[u8],
        is_prefix: bool,
    ) -> RtResult<()> {
        if data.contains(&0) {
            return Err(RuntimeError::ValueError(
                "SimpleXMLElement::__construct(): Argument #1 ($data) must not contain any null bytes"
                    .into(),
            ));
        }
        let exception = |m: &str| RuntimeError::Custom {
            class: ZStr::from("Exception"),
            message: m.to_owned(),
        };
        if i32::try_from(data.len()).is_err() {
            return Err(exception(
                "SimpleXMLElement::__construct(): Argument #1 ($data) is too long",
            ));
        }
        let Ok(opts) = i32::try_from(options) else {
            return Err(exception(
                "SimpleXMLElement::__construct(): Argument #2 ($options) is invalid",
            ));
        };
        let doc = if data_is_url {
            Self::read_file(data, opts)
        } else {
            Self::read_memory(data, opts)
        };
        let doc = doc.ok_or_else(|| exception("String could not be parsed as XML"))?;
        this.init(doc, ns, is_prefix);
        Ok(())
    }

    /// `simplexml_load_string()`: `false` when parsing fails.
    pub fn load_string(
        host: &mut dyn SxeHost,
        data: &[u8],
        class: Option<&ZStr>,
        options: i64,
        ns: &[u8],
        is_prefix: bool,
    ) -> RtResult<Value> {
        if i32::try_from(data.len()).is_err() {
            return Err(RuntimeError::ValueError(
                "simplexml_load_string(): Argument #1 ($data) is too long".into(),
            ));
        }
        let Ok(opts) = i32::try_from(options) else {
            return Err(RuntimeError::ValueError(
                "simplexml_load_string(): Argument #3 ($options) is too large".into(),
            ));
        };
        let Some(doc) = Self::read_memory(data, opts) else {
            return Ok(Value::Bool(false));
        };
        Self::wrap_document(host, doc, class, ns, is_prefix)
    }

    /// `simplexml_load_file()`: `false` when loading fails.
    pub fn load_file(
        host: &mut dyn SxeHost,
        filename: &[u8],
        class: Option<&ZStr>,
        options: i64,
        ns: &[u8],
        is_prefix: bool,
    ) -> RtResult<Value> {
        if filename.contains(&0) {
            return Err(RuntimeError::ValueError(
                "simplexml_load_file(): Argument #1 ($filename) must not contain any null bytes"
                    .into(),
            ));
        }
        let Ok(opts) = i32::try_from(options) else {
            return Err(RuntimeError::ValueError(
                "simplexml_load_file(): Argument #3 ($options) is too large".into(),
            ));
        };
        let Some(doc) = Self::read_file(filename, opts) else {
            return Ok(Value::Bool(false));
        };
        Self::wrap_document(host, doc, class, ns, is_prefix)
    }

    fn wrap_document(
        host: &mut dyn SxeHost,
        doc: Document,
        class: Option<&ZStr>,
        ns: &[u8],
        is_prefix: bool,
    ) -> RtResult<Value> {
        let class = class
            .cloned()
            .unwrap_or_else(|| ZStr::from("SimpleXMLElement"));
        let sxe = Sxe::new(class.clone());
        sxe.init(doc, ns, is_prefix);
        host.sxe_wrap(&class, sxe)
    }

    /// An object of class `class` attached to the document node itself
    /// (what `XSLTProcessor::transformToDoc($doc, $returnClass)` creates:
    /// `getName()` is `""` and the root element is a child).
    pub fn from_document_node(
        host: &mut dyn SxeHost,
        doc: Document,
        class: Option<&ZStr>,
    ) -> RtResult<Value> {
        let class = class
            .cloned()
            .unwrap_or_else(|| ZStr::from("SimpleXMLElement"));
        let sxe = Sxe::new(class.clone());
        {
            let mut st = sxe.state.borrow_mut();
            st.node = Some(XNode::from_node(doc.as_node()));
            st.document = Some(doc);
        }
        host.sxe_wrap(&class, sxe)
    }

    /// `simplexml_import_dom($node, $class)`. `node` is the libxml node of
    /// the DOM object (`None` when the object is not a valid XML node).
    pub fn import_dom(
        host: &mut dyn SxeHost,
        node: Option<Node>,
        class: Option<&ZStr>,
    ) -> RtResult<Value> {
        let Some(node) = node else {
            return Err(RuntimeError::TypeError(
                "simplexml_import_dom(): Argument #1 ($node) must be a valid XML node".into(),
            ));
        };
        let doc = node.document();
        let target = match node.node_type() {
            php_libxml::tree::NodeType::Document | php_libxml::tree::NodeType::HtmlDocument => {
                doc.root()
            }
            _ => Some(node),
        };
        match target {
            Some(n) if n.node_type() == php_libxml::tree::NodeType::Element => {
                let class = class
                    .cloned()
                    .unwrap_or_else(|| ZStr::from("SimpleXMLElement"));
                let sxe = Sxe::new(class.clone());
                {
                    let mut st = sxe.state.borrow_mut();
                    st.document = Some(doc);
                    st.node = Some(XNode::from_node(n));
                }
                host.sxe_wrap(&class, sxe)
            }
            _ => {
                warn(host, "Invalid Nodetype to import")?;
                Ok(Value::Null)
            }
        }
    }

    /// `simplexml_export_node` (the `dom_import_simplexml()` hook): the
    /// node the object currently designates.
    pub fn export_node(this: &SxeRef) -> RtResult<Option<Node>> {
        let node = this.first_held()?;
        Ok(node.and_then(|n| n.node().cloned()))
    }
}

/// The public methods of `SimpleXMLElement`.
impl Sxe {
    /// `SimpleXMLElement::xpath($expression)`: an array of elements,
    /// `null` (attribute lists / no node) or `false`.
    pub fn xpath(this: &SxeRef, host: &mut dyn SxeHost, expression: &[u8]) -> RtResult<Value> {
        if this.iter_type() == IterType::AttrList {
            return Ok(Value::Null);
        }
        let Some(node) = this.first_held()? else {
            return Ok(Value::Null);
        };
        let ctx = this.xpath_ctx()?;
        let hits = match eval_xpath(ctx, &node, expression) {
            Ok(hits) => hits,
            Err(None) => return Ok(Value::Bool(false)),
            Err(Some(kind)) => {
                let name = match kind {
                    fx::XPATH_BOOLEAN => "bool",
                    fx::XPATH_NUMBER => "number",
                    fx::XPATH_STRING => "string",
                    _ => "undefined",
                };
                warn(
                    host,
                    &format!("XPath expression must return a node set, {name} returned"),
                )?;
                return Ok(Value::Bool(false));
            }
        };
        // `array_init_size(return_value, nodeset->nodeNr)`: a packed array
        // of 16-byte slots behind a 56-byte header.
        let table = hits.len().saturating_mul(16).saturating_add(56);
        if php_memlimit::try_reserve(table).is_err() {
            // The VM raises "Allowed memory size ... exhausted" after the
            // call.
            return Ok(Value::Null);
        }
        let mut out = HashTable::new();
        for hit in hits {
            if out_of_memory() {
                break;
            }
            let v = match hit {
                Hit::Node(n) => wrap(this, host, Some(n), IterType::None, None, None, false)?,
                Hit::Attr(parent, name, href) => wrap(
                    this,
                    host,
                    Some(parent),
                    IterType::AttrList,
                    Some(&name),
                    href.as_ref(),
                    false,
                )?,
            };
            let _ = out.push(v);
        }
        Ok(Value::Array(ZArray::from_table(out)))
    }

    fn xpath_ctx(&self) -> RtResult<*mut fx::xmlXPathContext> {
        let doc = self.document().ok_or_else(not_initialized)?;
        let mut st = self.state.borrow_mut();
        if st.xpath.is_none() {
            php_libxml::raw::ensure_init();
            // SAFETY: a fresh context for the object's document.
            let ctx = unsafe { fx::xmlXPathNewContext(doc.as_ptr()) };
            st.xpath = Some(XPathCtx(NonNull::new(ctx).ok_or_else(not_initialized)?));
        }
        Ok(st
            .xpath
            .as_ref()
            .map_or(std::ptr::null_mut(), |c| c.0.as_ptr()))
    }

    /// `SimpleXMLElement::registerXPathNamespace($prefix, $namespace)`.
    pub fn register_xpath_namespace(
        this: &SxeRef,
        prefix: &[u8],
        namespace: &[u8],
    ) -> RtResult<bool> {
        if this.document().is_none() {
            return Err(not_initialized());
        }
        let ctx = this.xpath_ctx()?;
        let p = c_string(prefix);
        let n = c_string(namespace);
        // SAFETY: live context; valid C strings (copied by libxml2).
        let ret = unsafe { fx::xmlXPathRegisterNs(ctx, p.as_ptr().cast(), n.as_ptr().cast()) };
        Ok(ret == 0)
    }

    /// `SimpleXMLElement::asXML($filename)` / `saveXML()`: the XML string,
    /// or (with a filename) whether writing succeeded; `false` without a
    /// node.
    pub fn as_xml(this: &SxeRef, filename: Option<&[u8]>) -> RtResult<Value> {
        if filename.is_some_and(|f| f.contains(&0)) {
            return Err(RuntimeError::ValueError(
                "SimpleXMLElement::asXML(): Argument #1 ($filename) must not contain any null bytes"
                    .into(),
            ));
        }
        let Some(node) = this.first_held()? else {
            return Ok(Value::Bool(false));
        };
        let doc = node.document();
        let encoding = doc.encoding();
        let whole_doc = node.raw().parent_is_xml_document();
        if let Some(f) = filename {
            php_libxml::raw::ensure_init();
            let path = c_string(f);
            let enc = encoding.as_deref().map(c_string);
            // SAFETY: valid C strings; document and node are live; the
            // output buffer is closed exactly once.
            let bytes = unsafe {
                if whole_doc {
                    i64::from(fx::xmlSaveFormatFileEnc(
                        path.as_ptr(),
                        doc.as_ptr(),
                        enc.as_ref().map_or(std::ptr::null(), |e| e.as_ptr()),
                        0,
                    ))
                } else {
                    let buf =
                        fx::xmlOutputBufferCreateFilename(path.as_ptr(), std::ptr::null_mut(), 0);
                    if buf.is_null() {
                        -1
                    } else {
                        lx::xmlNodeDumpOutput(
                            buf,
                            doc.as_ptr(),
                            node.ptr(),
                            0,
                            0,
                            std::ptr::null(),
                        );
                        i64::from(lx::xmlOutputBufferClose(buf))
                    }
                }
            };
            return Ok(Value::Bool(bytes != -1));
        }
        let out = if whole_doc {
            doc.save(0, encoding.as_deref())
        } else {
            node.node().map(|n| n.dump(false, encoding.as_deref()))
        };
        Ok(match out {
            Some(s) => Value::Str(ZStr::new(s)),
            None => Value::Bool(false),
        })
    }

    /// `SimpleXMLElement::getNamespaces($recursive)`.
    pub fn get_namespaces(this: &SxeRef, recursive: bool) -> RtResult<ZArray> {
        let mut out = HashTable::new();
        let st = this.state.borrow();
        if let Some(node) = st.iter.first_node(st.base()?.raw()) {
            if node.is_element() {
                add_namespaces(node, recursive, &mut out);
            } else if let Some(ns) = node.ns() {
                add_namespace(&mut out, ns);
            }
        }
        Ok(ZArray::from_table(out))
    }

    /// `SimpleXMLElement::getDocNamespaces($recursive, $fromRoot)`: an
    /// array, or `false` without a root.
    ///
    /// For documents of the modern DOM ([`Sxe::set_modern_document`]),
    /// attributes in the `xmlns` namespace count as declarations too.
    pub fn get_doc_namespaces(this: &SxeRef, recursive: bool, from_root: bool) -> RtResult<Value> {
        let include_xmlns_attributes = this.state.borrow().modern;
        let node = if from_root {
            let doc = this.document().ok_or_else(not_initialized)?;
            doc.root().map(XNode::from_node)
        } else {
            Some(this.get_node()?)
        };
        let Some(node) = node else {
            return Ok(Value::Bool(false));
        };
        let mut out = HashTable::new();
        add_registered_namespaces(node.raw(), recursive, include_xmlns_attributes, &mut out);
        Ok(Value::Array(ZArray::from_table(out)))
    }

    /// `SimpleXMLElement::children($namespaceOrPrefix, $isPrefix)`.
    pub fn children(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        ns: Option<&ZStr>,
        is_prefix: bool,
    ) -> RtResult<Value> {
        if this.iter_type() == IterType::AttrList {
            return Ok(Value::Null);
        }
        let Some(node) = this.first_held()? else {
            return Ok(Value::Null);
        };
        wrap(this, host, Some(node), IterType::Child, None, ns, is_prefix)
    }

    /// `SimpleXMLElement::attributes($namespaceOrPrefix, $isPrefix)`.
    pub fn attributes(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        ns: Option<&ZStr>,
        is_prefix: bool,
    ) -> RtResult<Value> {
        let Some(node) = this.first_held()? else {
            return Ok(Value::Null);
        };
        if this.iter_type() == IterType::AttrList {
            return Ok(Value::Null);
        }
        wrap(
            this,
            host,
            Some(node),
            IterType::AttrList,
            None,
            ns,
            is_prefix,
        )
    }

    /// `SimpleXMLElement::getName()`.
    pub fn get_name(this: &SxeRef) -> RtResult<ZStr> {
        let st = this.state.borrow();
        let first = st.iter.first_node(st.base()?.raw());
        Ok(first.map(RawNode::name_str).unwrap_or_default())
    }

    /// `SimpleXMLElement::addChild($qualifiedName, $value, $namespace)`.
    pub fn add_child(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        qname: &[u8],
        value: Option<&[u8]>,
        namespace: Option<&[u8]>,
    ) -> RtResult<Value> {
        if qname.is_empty() {
            return Err(RuntimeError::ValueError(
                "SimpleXMLElement::addChild(): Argument #1 ($qualifiedName) must not be empty"
                    .into(),
            ));
        }
        this.get_node()?;
        this.throw_if_document_read_only(host)?;
        if this.iter_type() == IterType::AttrList {
            warn(host, "Cannot add element to attributes")?;
            return Ok(Value::Null);
        }
        let Some(node) = this.first_held()? else {
            warn(
                host,
                "Cannot add child. Parent is not a permanent member of the XML tree",
            )?;
            return Ok(Value::Null);
        };
        let (local, prefix) = split_qname(qname);
        let Some(newnode) = node.new_child(std::ptr::null_mut(), &local, value) else {
            return Ok(Value::Null);
        };
        if let Some(uri) = namespace {
            if uri.is_empty() {
                newnode.set_ns(std::ptr::null_mut());
                newnode.new_ns(uri, prefix.as_deref());
            } else {
                let mut ns = node.search_ns_by_href(uri);
                if ns.is_null() {
                    ns = newnode.new_ns(uri, prefix.as_deref());
                }
                newnode.set_ns(ns);
            }
        }
        let retprefix = if prefix.is_some() || namespace.is_some() {
            newnode.raw().ns().and_then(RawNs::prefix).map(ZStr::new)
        } else {
            None
        };
        wrap(
            this,
            host,
            Some(newnode),
            IterType::None,
            Some(&ZStr::from(local)),
            retprefix.as_ref(),
            true,
        )
    }

    /// `SimpleXMLElement::addAttribute($qualifiedName, $value, $namespace)`.
    pub fn add_attribute(
        this: &SxeRef,
        host: &mut dyn SxeHost,
        qname: &[u8],
        value: &[u8],
        namespace: Option<&[u8]>,
    ) -> RtResult<()> {
        if qname.is_empty() {
            return Err(RuntimeError::ValueError(
                "SimpleXMLElement::addAttribute(): Argument #1 ($qualifiedName) must not be empty"
                    .into(),
            ));
        }
        this.get_node()?;
        this.throw_if_document_read_only(host)?;
        let mut node = this.first_held()?;
        if let Some(n) = node.as_ref().filter(|n| !n.raw().is_element()) {
            node = n.raw().parent().map(|p| n.hold(p));
        }
        let Some(node) = node else {
            return warn(host, "Unable to locate parent Element");
        };
        let (local, prefix, split) = match split_qname2(qname) {
            Some((l, p)) => (l, Some(p), true),
            None => (qname.to_vec(), None, false),
        };
        if !split && namespace.is_some_and(|n| !n.is_empty()) {
            return warn(host, "Attribute requires prefix for namespace");
        }
        if node.has_ns_prop(&local, namespace) {
            return warn(host, "Attribute already exists");
        }
        let mut ns = std::ptr::null_mut();
        if let Some(uri) = namespace {
            ns = node.search_ns_by_href(uri);
            if ns.is_null() {
                ns = node.new_ns(uri, prefix.as_deref());
            }
        }
        node.new_prop(ns, &local, Some(value));
        Ok(())
    }
}

/// One `XPath` result as `SimpleXML` exposes it.
enum Hit {
    /// An element, comment or PI (text nodes map to their parent).
    Node(XNode),
    /// An attribute: its element, name and namespace URI.
    Attr(XNode, ZStr, Option<ZStr>),
}

/// Evaluates `expression` with `node` as context node and the node's
/// in-scope namespaces (`ctxt->namespaces`). `Err(None)` when evaluation
/// failed, `Err(Some(type))` for a non-node-set result.
fn eval_xpath(
    ctx: *mut fx::xmlXPathContext,
    node: &XNode,
    expression: &[u8],
) -> Result<Vec<Hit>, Option<i32>> {
    let query = c_string(expression);
    let mut hits = Vec::new();
    // SAFETY: the context belongs to the node's document; the node and the
    // namespace array are live during the evaluation; every result node is
    // held before the result object is freed. An expression's nodes are
    // those of the document, or of the detached tree of the context node.
    unsafe {
        (*ctx).node = node.ptr();
        let mut ns = php_libxml::raw::tree::ns_list(node.ptr().cast());
        let count = ns.len();
        (*ctx).namespaces = if count > 0 {
            ns.push(std::ptr::null_mut());
            ns.as_mut_ptr().cast()
        } else {
            std::ptr::null_mut()
        };
        (*ctx).nsNr = i32::try_from(count).unwrap_or(0);
        let ret = fx::xmlXPathEval(query.as_ptr().cast(), ctx);
        if count > 0 {
            (*ctx).namespaces = std::ptr::null_mut();
            (*ctx).nsNr = 0;
        }
        if ret.is_null() {
            return Err(None);
        }
        if (*ret).type_ != fx::XPATH_NODESET {
            let kind = (*ret).type_;
            fx::xmlXPathFreeObject(ret);
            return Err(Some(kind));
        }
        let set = (*ret).nodesetval;
        if !set.is_null() {
            let len = usize::try_from((*set).nodeNr).unwrap_or(0);
            for idx in 0..len {
                let p = *(*set).nodeTab.add(idx);
                match (*p).type_ {
                    lx::XML_TEXT_NODE => {
                        if let Some(parent) = NonNull::new((*p).parent) {
                            hits.push(Hit::Node(node.adopt(parent)));
                        }
                    }
                    lx::XML_ATTRIBUTE_NODE => {
                        let attr = p.cast::<lx::xmlAttr>();
                        let name = ZStr::new(c_bytes((*attr).name).unwrap_or_default());
                        let ns = (*attr).ns;
                        let href = if ns.is_null() {
                            None
                        } else {
                            c_bytes((*ns).href).map(ZStr::new)
                        };
                        if let Some(parent) = NonNull::new((*attr).parent) {
                            hits.push(Hit::Attr(node.adopt(parent), name, href));
                        }
                    }
                    lx::XML_ELEMENT_NODE | lx::XML_PI_NODE | lx::XML_COMMENT_NODE => {
                        if let Some(p) = NonNull::new(p) {
                            hits.push(Hit::Node(node.adopt(p)));
                        }
                    }
                    _ => {}
                }
            }
        }
        fx::xmlXPathFreeObject(ret);
    }
    Ok(hits)
}

/// `xmlSplitQName2`: `(local, prefix)` for `prefix:local`, `None` otherwise.
fn split_qname2(qname: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let (prefix, local) = php_libxml::port::tree::split_qname2(qname)?;
    Some((local.to_vec(), prefix.to_vec()))
}

fn split_qname(qname: &[u8]) -> (Vec<u8>, Option<Vec<u8>>) {
    match split_qname2(qname) {
        Some((l, p)) => (l, Some(p)),
        None => (cstr(qname).to_vec(), None),
    }
}

/// `sxe_add_namespace_name_raw`: first binding of a prefix wins.
fn add_ns_name(out: &mut HashTable, prefix: Option<&[u8]>, href: &[u8]) {
    let key = ArrayKey::Str(ZStr::new(prefix.unwrap_or_default()));
    if out.get(&key).is_none() {
        out.insert(key, Value::Str(ZStr::new(href)));
    }
}

/// `sxe_add_namespace_name`.
fn add_namespace(out: &mut HashTable, ns: RawNs<'_>) {
    add_ns_name(out, ns.prefix(), ns.href());
}

/// `sxe_add_namespaces`.
fn add_namespaces(node: RawNode<'_>, recursive: bool, out: &mut HashTable) {
    if let Some(ns) = node.ns() {
        add_namespace(out, ns);
    }
    let mut attr = node.properties();
    while let Some(a) = attr {
        if let Some(ns) = a.ns() {
            add_namespace(out, ns);
        }
        attr = a.next();
    }
    if recursive {
        let mut c = node.children();
        while let Some(child) = c {
            if child.is_element() {
                add_namespaces(child, recursive, out);
            }
            c = child.next();
        }
    }
}

/// `sxe_add_registered_namespaces` (legacy documents: `xmlns` attributes
/// are not considered).
fn add_registered_namespaces(
    node: RawNode<'_>,
    recursive: bool,
    include_xmlns_attributes: bool,
    out: &mut HashTable,
) {
    const XMLNS: &[u8] = b"http://www.w3.org/2000/xmlns/";
    if !node.is_element() {
        return;
    }
    node.each_ns_def(|ns| add_namespace(out, ns));
    if include_xmlns_attributes {
        // Attributes in the xmlns namespace are declarations too.
        let mut attr = node.properties();
        while let Some(a) = attr {
            if let Some(ns) = a.ns().filter(|ns| ns.href() == XMLNS) {
                let prefix = a.name().filter(|_| ns.has_prefix()).unwrap_or_default();
                let href = a
                    .children()
                    .and_then(RawNode::list_get_string)
                    .unwrap_or_default();
                add_ns_name(out, Some(prefix), href.as_bytes());
            }
            attr = a.next();
        }
    }
    if recursive {
        let mut c = node.children();
        while let Some(child) = c {
            add_registered_namespaces(child, recursive, include_xmlns_attributes, out);
            c = child.next();
        }
    }
}

/// The iteration protocol (`Iterator`/`RecursiveIterator` methods and the
/// `get_iterator` handler used by `foreach`).
impl Sxe {
    /// Makes `node` the iterator's current element (`iter.data`).
    fn set_data(this: &SxeRef, host: &mut dyn SxeHost, node: Option<XNode>) -> RtResult<()> {
        let Some(node) = node else { return Ok(()) };
        let v = wrap_found(this, host, Some(node))?;
        let old = this.state.borrow_mut().data.replace(v);
        drop(old);
        Ok(())
    }

    /// `php_sxe_reset_iterator`: `rewind()`.
    pub fn rewind(this: &SxeRef, host: &mut dyn SxeHost) -> RtResult<()> {
        // (The old element's destructor may come back to this object.)
        let old = this.state.borrow_mut().data.take();
        drop(old);
        let first = {
            let st = this.state.borrow();
            let base = st.base()?;
            st.iter.first(base.raw()).map(|n| base.hold(n))
        };
        Self::set_data(this, host, first)
    }

    /// `valid()`.
    pub fn valid(this: &SxeRef) -> bool {
        this.state.borrow().data.is_some()
    }

    fn consumed() -> RuntimeError {
        RuntimeError::Error("Iterator not initialized or already consumed".into())
    }

    /// `current()`.
    pub fn current(this: &SxeRef) -> RtResult<Value> {
        this.state.borrow().data.clone().ok_or_else(Self::consumed)
    }

    /// The `foreach` current value (`None` when exhausted).
    pub fn iter_current(this: &SxeRef) -> Option<Value> {
        this.state.borrow().data.clone()
    }

    /// `key()`: the current element's name.
    pub fn key(this: &SxeRef, host: &mut dyn SxeHost) -> RtResult<ZStr> {
        Self::data_name(this, host).ok_or_else(Self::consumed)
    }

    /// The `foreach` key: the current element's name or `null`.
    pub fn iter_key(this: &SxeRef, host: &mut dyn SxeHost) -> Value {
        Self::data_name(this, host).map_or(Value::Null, Value::Str)
    }

    /// The name of the iterator's current element.
    fn data_name(this: &SxeRef, host: &mut dyn SxeHost) -> Option<ZStr> {
        let current = {
            let st = this.state.borrow();
            let data = st.data.as_ref()?;
            state_of(host, data)
        }?;
        let st = current.state.borrow();
        st.node.as_ref().map(|n| n.raw().name_str())
    }

    /// `php_sxe_move_forward_iterator`: `next()`.
    pub fn next(this: &SxeRef, host: &mut dyn SxeHost) -> RtResult<()> {
        let data = this.state.borrow_mut().data.take();
        let Some(data) = data else { return Ok(()) };
        let node = match state_of(host, &data) {
            Some(inner) => inner.get_node()?,
            None => return Ok(()),
        };
        drop(data);
        let next = {
            let st = this.state.borrow();
            st.iter.fetch(node.raw().next()).map(|n| node.hold(n))
        };
        Self::set_data(this, host, next)
    }

    /// `hasChildren()`.
    pub fn has_children(this: &SxeRef, host: &mut dyn SxeHost) -> RtResult<bool> {
        let child = {
            let st = this.state.borrow();
            let Some(data) = &st.data else {
                return Ok(false);
            };
            if st.iter.kind == IterType::AttrList {
                return Ok(false);
            }
            state_of(host, data)
        };
        let Some(child) = child else {
            return Ok(false);
        };
        let st = child.state.borrow();
        let mut c = st.base()?.raw().children();
        while let Some(n) = c {
            if n.is_element() {
                return Ok(true);
            }
            c = n.next();
        }
        Ok(false)
    }

    /// `getChildren()`.
    pub fn get_children(this: &SxeRef) -> Value {
        let st = this.state.borrow();
        if st.iter.kind == IterType::AttrList {
            return Value::Null;
        }
        st.data.clone().unwrap_or(Value::Null)
    }

    /// The `get_iterator` handler: `foreach` by reference is an error.
    pub fn get_iterator(by_ref: bool) -> RtResult<()> {
        if by_ref {
            return Err(RuntimeError::Error(
                "An iterator cannot be used with foreach by reference".into(),
            ));
        }
        Ok(())
    }
}
