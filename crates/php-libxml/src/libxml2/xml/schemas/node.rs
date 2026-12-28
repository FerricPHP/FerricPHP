// Derived from libxml2 2.15.3 xmlschemas.c.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! What the schema code reads of a tree: elements, attributes, names, the namespaces in scope.

use std::borrow::Cow;
use std::ffi::{c_int, CStr};
use std::marker::PhantomData;
use std::ptr::NonNull;

use crate::libxml2::abi::structs::{_xmlAttr, _xmlDoc, _xmlNode, _xmlNs};
use crate::libxml2::abi::types::xmlElementType::{
    XML_CDATA_SECTION_NODE, XML_ELEMENT_NODE, XML_ENTITY_NODE, XML_ENTITY_REF_NODE, XML_TEXT_NODE,
};

const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// A node of a tree that lives, and whose names and namespaces stay, for `'d`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Node<'d>(NonNull<_xmlNode>, PhantomData<&'d _xmlDoc>);

/// An attribute of such a tree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Attr<'d>(NonNull<_xmlAttr>, PhantomData<&'d _xmlDoc>);

/// What the walks tell apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Element,
    Text,
    CData,
    Entity,
    Other,
}

/// The string at `p`, or `None` for NULL and for what isn't UTF-8 (libxml2's strings are).
///
/// # Safety
///
/// `p` is NULL or a NUL-terminated string that lives for `'d`.
unsafe fn text<'d>(p: *const u8) -> Option<&'d str> {
    if p.is_null() {
        return None;
    }
    // SAFETY: not NULL, and terminated per contract.
    unsafe { CStr::from_ptr(p.cast()) }.to_str().ok()
}

/// Whether the string at `p` is `text`; NULL is the empty one.
///
/// # Safety
///
/// `p` is NULL or a NUL-terminated string.
unsafe fn is(p: *const u8, text: &str) -> bool {
    let text = text.as_bytes();
    // SAFETY: not NULL where it is read, and terminated per contract.
    unsafe {
        if p.is_null() || Some(&*p) != text.first() {
            return text.is_empty() && (p.is_null() || *p == 0);
        }
        CStr::from_ptr(p.cast()).to_bytes() == text
    }
}

/// Where a string of a document is, if it is anywhere.
#[derive(Clone, Copy)]
pub(super) struct Address<'d>(*const u8, PhantomData<&'d _xmlDoc>);

impl<'d> Address<'d> {
    pub(super) const fn get(self) -> *const u8 {
        self.0
    }

    pub(super) fn bytes(self) -> &'d [u8] {
        if self.0.is_null() {
            return &[];
        }
        // SAFETY: made of a name or a URI of a live tree: NUL-terminated, and there for `'d`.
        unsafe { CStr::from_ptr(self.0.cast()) }.to_bytes()
    }

    /// # Safety
    ///
    /// `ns` is NULL or a namespace that lives for `'d`.
    unsafe fn of_ns(ns: *const _xmlNs) -> Self {
        let href = if ns.is_null() {
            std::ptr::null()
        } else {
            // SAFETY: a valid namespace per contract.
            unsafe { (*ns).href.cast() }
        };
        Self(href, PhantomData)
    }
}

/// The URI of a namespace declaration; none for NULL and for `xmlns=""`.
///
/// # Safety
///
/// `ns` is NULL or a namespace that lives for `'d`.
unsafe fn href<'d>(ns: *const _xmlNs) -> Option<&'d str> {
    if ns.is_null() {
        return None;
    }
    // SAFETY: a valid namespace per contract.
    unsafe { text((*ns).href.cast()) }.filter(|uri| !uri.is_empty())
}

impl<'d> Node<'d> {
    /// # Safety
    ///
    /// `node` is NULL or a node of a tree that nobody frees or changes the names of for `'d`.
    pub(super) unsafe fn new(node: *mut _xmlNode) -> Option<Self> {
        NonNull::new(node).map(|node| Self(node, PhantomData))
    }

    /// The root element of a document.
    ///
    /// # Safety
    ///
    /// `doc` is a document that nobody frees or changes the names of for `'d`.
    pub(super) unsafe fn root(doc: *mut _xmlDoc) -> Option<Self> {
        // SAFETY: a valid document per contract.
        let mut node = unsafe { Self::new((*doc).children) };
        while let Some(n) = node {
            if n.kind() == Kind::Element {
                break;
            }
            node = n.next();
        }
        node
    }

    pub(super) const fn ptr(self) -> *mut _xmlNode {
        self.0.as_ptr()
    }

    pub(super) fn doc(self) -> *mut _xmlDoc {
        // SAFETY: a live node (see `new`).
        unsafe { (*self.ptr()).doc }
    }

    /// The line of an element in its document.
    pub(super) fn line(self) -> i32 {
        // SAFETY: a live node (see `new`).
        i32::from(unsafe { (*self.ptr()).line })
    }

    pub(super) fn kind(self) -> Kind {
        const ELEMENT: c_int = XML_ELEMENT_NODE as c_int;
        const TEXT: c_int = XML_TEXT_NODE as c_int;
        const CDATA: c_int = XML_CDATA_SECTION_NODE as c_int;
        const ENTITY: c_int = XML_ENTITY_NODE as c_int;
        const ENTITY_REF: c_int = XML_ENTITY_REF_NODE as c_int;
        // SAFETY: a live node (see `new`).
        match unsafe { (*self.ptr()).type_ } {
            ELEMENT => Kind::Element,
            TEXT => Kind::Text,
            CDATA => Kind::CData,
            ENTITY | ENTITY_REF => Kind::Entity,
            _ => Kind::Other,
        }
    }

    pub(super) fn next(self) -> Option<Self> {
        // SAFETY: a live node (see `new`), whose siblings live as long.
        unsafe { Self::new((*self.ptr()).next) }
    }

    pub(super) fn first_child(self) -> Option<Self> {
        // SAFETY: a live node (see `new`), whose children live as long.
        unsafe { Self::new((*self.ptr()).children) }
    }

    pub(super) fn next_element(self) -> Option<Self> {
        std::iter::successors(self.next(), |n| n.next()).find(|n| n.kind() == Kind::Element)
    }

    /// The child elements.
    pub(super) fn elements(self) -> impl Iterator<Item = Self> {
        std::iter::successors(self.first_child(), |n| n.next())
            .filter(|n| n.kind() == Kind::Element)
    }

    /// The local name of an element.
    pub(super) fn name(self) -> &'d str {
        // SAFETY: a live node (see `new`); the name of an element is a string.
        unsafe { text((*self.ptr()).name.cast()) }.unwrap_or_default()
    }

    /// The namespace of an element.
    pub(super) fn ns(self) -> Option<&'d str> {
        // SAFETY: a live node (see `new`), whose namespace lives as long.
        unsafe { href((*self.ptr()).ns) }
    }

    pub(super) fn is_in(self, ns: &str) -> bool {
        // SAFETY: a live node (see `new`), whose namespace lives as long.
        unsafe { is(Address::of_ns((*self.ptr()).ns).0, ns) }
    }

    pub(super) fn name_address(self) -> Address<'d> {
        // SAFETY: a live node (see `new`); the name of an element is a string.
        Address(unsafe { (*self.ptr()).name.cast() }, PhantomData)
    }

    pub(super) fn ns_address(self) -> Address<'d> {
        // SAFETY: a live node (see `new`), whose namespace lives as long.
        unsafe { Address::of_ns((*self.ptr()).ns) }
    }

    /// Whether a text node has nothing but white space.
    pub(super) fn is_blank(self) -> bool {
        // SAFETY: a live node (see `new`), whose content is NULL or NUL-terminated.
        unsafe {
            let mut at: *const u8 = (*self.ptr()).content.cast();
            while !at.is_null() && matches!(*at, b' ' | b'\t' | b'\n' | b'\r') {
                at = at.add(1);
            }
            at.is_null() || *at == 0
        }
    }

    /// The characters of a text node or a CDATA section.
    pub(super) fn content(self) -> &'d str {
        // SAFETY: a live node (see `new`); nothing changes the texts that are there.
        unsafe { text((*self.ptr()).content.cast()) }.unwrap_or_default()
    }

    /// The attributes of an element.
    pub(super) fn attributes(self) -> impl Iterator<Item = Attr<'d>> {
        // SAFETY: a live element (see `new`), whose attributes live as long.
        let first = NonNull::new(unsafe { (*self.ptr()).properties });
        // SAFETY: as above.
        std::iter::successors(first, |a| NonNull::new(unsafe { (*a.as_ptr()).next }))
            .map(|a| Attr(a, PhantomData))
    }

    /// The value of the attribute `name` that is in no namespace.
    pub(super) fn attribute(self, name: &str) -> Option<Cow<'d, str>> {
        self.attributes()
            .find(|a| a.is_named(name) && a.ns().is_none())
            .map(Attr::value)
    }

    /// The namespace a prefix (or none) stands for here.
    pub(super) fn lookup(self, prefix: Option<&str>) -> Option<&'d str> {
        if prefix == Some("xml") {
            return Some(XML_NS);
        }
        let mut node = Some(self);
        while let Some(n) = node.filter(|n| n.kind() == Kind::Element) {
            // SAFETY: a live element (see `new`), whose declarations live as long.
            let mut ns = unsafe { (*n.ptr()).nsDef };
            while !ns.is_null() {
                // SAFETY: a declaration of this element.
                unsafe {
                    if text((*ns).prefix.cast()) == prefix {
                        return href(ns);
                    }
                    ns = (*ns).next;
                }
            }
            // SAFETY: a live node, whose parent lives as long.
            node = unsafe { Self::new((*n.ptr()).parent) };
        }
        None
    }
}

impl<'d> Attr<'d> {
    pub(super) const fn ptr(self) -> *mut _xmlAttr {
        self.0.as_ptr()
    }

    pub(super) fn name(self) -> &'d str {
        // SAFETY: a live attribute (see `Node::new`).
        unsafe { text((*self.ptr()).name) }.unwrap_or_default()
    }

    pub(super) fn ns(self) -> Option<&'d str> {
        // SAFETY: a live attribute (see `Node::new`), whose namespace lives as long.
        unsafe { href((*self.ptr()).ns) }
    }

    fn is_named(self, name: &str) -> bool {
        // SAFETY: a live attribute (see `Node::new`).
        unsafe { is((*self.ptr()).name, name) }
    }

    pub(super) fn name_address(self) -> Address<'d> {
        // SAFETY: a live attribute (see `Node::new`).
        Address(unsafe { (*self.ptr()).name }, PhantomData)
    }

    pub(super) fn ns_address(self) -> Address<'d> {
        // SAFETY: a live attribute (see `Node::new`), whose namespace lives as long.
        unsafe { Address::of_ns((*self.ptr()).ns) }
    }

    pub(super) fn value(self) -> Cow<'d, str> {
        // SAFETY: a live attribute (see `Node::new`), whose children live as long.
        let first = unsafe { Node::new((*self.ptr()).children) };
        let mut value = Cow::Borrowed("");
        for n in std::iter::successors(first, |n: &Node<'d>| n.next()) {
            match n.kind() {
                Kind::Text | Kind::CData => value += n.content(),
                Kind::Entity => return Cow::Owned(self.expanded()),
                _ => {}
            }
        }
        value
    }

    /// The value with the entities it refers to put in.
    fn expanded(self) -> String {
        // SAFETY: a live attribute; the string is ours, and freed after it was copied.
        unsafe {
            let value = crate::libxml2::abi::exports_treedump::xmlNodeListGetString(
                (*self.ptr()).doc,
                (*self.ptr()).children,
                1,
            );
            let copy = text(value).unwrap_or_default().to_string();
            free(value);
            copy
        }
    }
}

/// Gives back a string of the tree functions.
///
/// # Safety
///
/// `p` is NULL or a string one of them allocated for its caller.
pub(super) unsafe fn free(p: *mut u8) {
    if !p.is_null() {
        // SAFETY: allocated by the library, per contract.
        unsafe { crate::ffi_bridge::xmlFree(p.cast()) };
    }
}

/// `{uri}local`, as libxml2 writes a name in its messages.
pub(super) fn display(ns: Option<&str>, local: &str) -> String {
    match ns {
        Some(ns) => format!("{{{ns}}}{local}"),
        None => local.to_string(),
    }
}
