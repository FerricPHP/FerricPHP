// Derived from libxml2 2.15.3 xmlschemas.c.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! Validates a document (`xmlSchemaVDocWalk` and what it calls).

use std::borrow::Cow;
use std::ffi::CString;
use std::ptr;

use super::content::{At, Found, Program};
use super::model::{Body, Complex, Constraint, Content, Elements, Model, Process, ANY_TYPE};
use super::node::{display, Attr, Kind, Node};
use super::simple::{Given, Place, Report};
use super::symbols::{Name, Reader, Symbol};
use super::value::{collapse, is_blank, is_qname, normalize, Builtin, Value};
use super::XsdValidationError;
use crate::libxml2::abi::exports_misc::xmlNewDocText;
use crate::libxml2::abi::exports_tree::xmlNewNsProp;
use crate::libxml2::abi::exports_xml2::{xmlAddChild, xmlNewNs, xmlSearchNs, xmlSearchNsByHref};
use crate::libxml2::abi::structs::_xmlDoc;

/// An element that is open.
struct Frame<'d> {
    node: Node<'d>,
    next: Option<Node<'d>>,
    declaration: Option<usize>,
    ty: usize,
    nilled: bool,
    /// An error in the content was told: the rest of it isn't looked at.
    bad: bool,
    has_elements: bool,
    is_empty: bool,
    at: At<'d>,
    /// The text, where it matters.
    value: Option<Cow<'d, str>>,
}

struct Walk<'m, 'd> {
    model: &'m Model,
    names: Reader<'m, 'd>,
    root: Node<'d>,
    create: bool,
    errors: Vec<XsdValidationError>,
}

/// What an element is before its own attributes are looked at.
enum Start {
    Declared(usize),
    Typed(usize),
    Skip,
}

/// Validates `doc`, and puts the default values into it if `create` says so.
///
/// # Safety
///
/// `doc` is a document that nobody else changes or frees meanwhile.
pub(super) unsafe fn validate(
    model: &Model,
    doc: *mut _xmlDoc,
    create: bool,
) -> Vec<XsdValidationError> {
    // SAFETY: the document lives longer than the walk, which adds nodes and namespace
    // declarations to it and removes nothing.
    let Some(root) = (unsafe { Node::root(doc) }) else {
        return vec![XsdValidationError {
            code: 1872,
            node: doc.cast(),
            message: "The document has no document element.".to_string(),
        }];
    };
    let mut walk = Walk {
        model,
        names: Reader::new(&model.symbols),
        root,
        create,
        errors: Vec::new(),
    };
    walk.run();
    walk.errors
}

impl<'m, 'd> Walk<'m, 'd> {
    fn error(&mut self, node: Node<'d>, code: i32, message: &str) {
        let name = display(node.ns(), node.name());
        self.errors.push(XsdValidationError {
            code,
            node: node.ptr(),
            message: format!("Element '{name}': {message}"),
        });
    }

    fn attribute_error(&mut self, node: Node<'d>, attr: Attr<'d>, code: i32, message: &str) {
        let attribute = display(attr.ns(), attr.name());
        let name = display(node.ns(), node.name());
        self.errors.push(XsdValidationError {
            code,
            node: node.ptr(),
            message: format!("Element '{name}', attribute '{attribute}': {message}"),
        });
    }

    fn run(&mut self) {
        let root = self.root;
        let Some(id) = self.global(root) else {
            self.error(
                root,
                1845,
                "No matching global declaration available for the validation root.",
            );
            return;
        };
        let mut open = Vec::new();
        self.open(&mut open, root, Start::Declared(id));
        while let Some(frame) = open.last_mut() {
            let Some(node) = frame.next else {
                self.close(frame);
                open.pop();
                continue;
            };
            frame.next = node.next();
            match node.kind() {
                Kind::Element => {
                    let start = self.child(frame, node);
                    self.open(&mut open, node, start);
                }
                Kind::Text | Kind::CData => self.text(frame, node),
                Kind::Entity => {
                    self.errors.push(XsdValidationError {
                        code: 1818,
                        node: frame.node.ptr(),
                        message: "Internal error: xmlSchemaVDocWalk, there is at least one entity \
                                  reference in the node-tree currently being validated. Processing \
                                  of entities with this XML Schema processor is not supported \
                                  (yet). Please substitute entities before validation.."
                            .to_string(),
                    });
                    return;
                }
                Kind::Other => {}
            }
        }
    }

    /// The global declaration of an element.
    fn global(&mut self, node: Node<'d>) -> Option<usize> {
        self.model.element_names.get(self.names.element(node))
    }

    /// The attributes `xsi:type` and `xsi:nil`.
    fn metas(&mut self, node: Node<'d>) -> (Option<Attr<'d>>, Option<Attr<'d>>) {
        let (mut ty, mut nil) = (None, None);
        for attr in node.attributes() {
            match self.names.attribute(attr) {
                Name {
                    ns: Symbol::XSI,
                    local: Symbol::TYPE,
                } => ty = ty.or(Some(attr)),
                Name {
                    ns: Symbol::XSI,
                    local: Symbol::NIL,
                } => nil = nil.or(Some(attr)),
                _ => {}
            }
        }
        (ty, nil)
    }

    fn program(&self, elements: &'m Elements) -> Option<&'m Program> {
        elements
            .program
            .get_or_init(|| Program::new(self.model, &elements.particle))
            .as_ref()
    }

    /// `xmlSchemaValidateChildElem`: which declaration a child element has.
    fn child(&mut self, parent: &mut Frame<'d>, node: Node<'d>) -> Start {
        parent.is_empty = false;
        let refused = if parent.nilled {
            (1848, "Neither character nor element content is allowed, because the element was 'nilled'.")
        } else if parent.ty == ANY_TYPE {
            parent.has_elements = true;
            return self.lax(node);
        } else {
            match &self.model.types[parent.ty].body {
                Body::Open => return Start::Skip,
                Body::Simple(_) => {
                    (1828, "Element content is not allowed, because the type definition is simple.")
                }
                Body::Complex(Complex { content, .. }) => match content {
                    Content::Open => return Start::Skip,
                    Content::Empty => {
                        (1841, "Element content is not allowed, because the content type is empty.")
                    }
                    Content::Simple(_) => (
                        1842,
                        "Element content is not allowed, because the content type is a simple type \
                         definition.",
                    ),
                    Content::Elements(elements) => {
                        let Some(program) = self.program(elements) else { return Start::Skip };
                        match program.step(self.model, &mut parent.at, node, &mut self.names) {
                            Ok(found) => {
                                parent.has_elements = true;
                                return self.found(node, found);
                            }
                            Err(expected) => {
                                let message = unexpected("This element is not expected.", &expected);
                                self.error(node, 1871, &message);
                            }
                        }
                        (0, "")
                    }
                },
            }
        };
        if refused.0 != 0 {
            self.error(parent.node, refused.0, refused.1);
        }
        parent.bad = true;
        parent.next = None;
        Start::Skip
    }

    fn found(&mut self, node: Node<'d>, found: Found) -> Start {
        match found {
            Found::Element(id) => Start::Declared(id),
            Found::Any(Process::Skip) => Start::Skip,
            Found::Any(Process::Lax) => self.lax(node),
            Found::Any(Process::Strict) => {
                if let Some(id) = self.global(node) {
                    return Start::Declared(id);
                }
                self.error(
                    node,
                    1845,
                    "No matching global element declaration available, but demanded by the strict \
                     wildcard.",
                );
                Start::Skip
            }
        }
    }

    /// An element that is validated if there is a declaration or a type for it.
    fn lax(&mut self, node: Node<'d>) -> Start {
        if let Some(id) = self.global(node) {
            return Start::Declared(id);
        }
        match self.metas(node).0 {
            Some(attr) => self
                .instance_type(node, attr, None)
                .map_or(Start::Skip, Start::Typed),
            None => Start::Typed(ANY_TYPE),
        }
    }

    /// `xmlSchemaProcessXSIType`: the type that `xsi:type` names, if it may be there.
    fn instance_type(
        &mut self,
        node: Node<'d>,
        attr: Attr<'d>,
        declared: Option<usize>,
    ) -> Option<usize> {
        let text = attr.value();
        let name = collapse(&text);
        let (prefix, local) = name
            .split_once(':')
            .map_or((None, &*name), |(p, l)| (Some(p), l));
        if !is_qname(&name) {
            let message = format!("'{text}' is not a valid value of the atomic type 'xs:QName'.");
            self.attribute_error(node, attr, 1824, &message);
            return None;
        }
        let ns = node.lookup(prefix);
        if prefix.is_some() && ns.is_none() {
            let message = format!(
                "The QName value '{text}' has no corresponding namespace declaration in scope."
            );
            self.attribute_error(node, attr, 1824, &message);
            return None;
        }
        let Some(ty) = self
            .model
            .type_names
            .get(self.model.symbols.name(ns, local))
        else {
            let message = format!(
                "The QName value '{}' of the xsi:type attribute does not resolve to a type \
                 definition.",
                display(ns, local)
            );
            self.attribute_error(node, attr, 1851, &message);
            return None;
        };
        if let Some(id) = declared {
            let element = &self.model.elements[id];
            let mut blocked = element.block;
            let own = &self.model.types[element.ty];
            blocked.extension |= own.block.extension;
            blocked.restriction |= own.block.restriction;
            // What isn't known is taken as derived.
            let unknown = self.has_open_base(ty) || matches!(own.body, Body::Open);
            if !unknown && !self.model.is_derived(ty, element.ty, blocked) {
                let message = format!(
                    "The type definition '{}', specified by xsi:type, is blocked or not validly \
                     derived from the type definition of the element declaration.",
                    display(ns, local)
                );
                self.attribute_error(node, attr, 1852, &message);
                return None;
            }
        }
        Some(ty)
    }

    fn has_open_base(&self, id: usize) -> bool {
        let mut next = Some(id);
        for _ in 0..=self.model.types.len() {
            let Some(id) = next else { return false };
            if matches!(self.model.types[id].body, Body::Open) {
                return true;
            }
            next = self.model.types[id].base;
        }
        true
    }

    /// `xmlSchemaValidateElem` from the declaration on: adds the element to those that are open,
    /// if its content is to be looked at.
    fn open(&mut self, open: &mut Vec<Frame<'d>>, node: Node<'d>, start: Start) {
        let mut nilled = false;
        let (declaration, ty) = match start {
            Start::Skip => return,
            Start::Typed(ty) => (None, ty),
            Start::Declared(id) => {
                let element = &self.model.elements[id];
                if element.is_abstract {
                    self.error(node, 1846, "The element declaration is abstract.");
                    return;
                }
                let (own, nil) = self.metas(node);
                if let Some(attr) = nil {
                    nilled = self.is_nilled(node, attr, id);
                }
                let own = own.and_then(|attr| self.instance_type(node, attr, Some(id)));
                (Some(id), own.unwrap_or(element.ty))
            }
        };
        if self.model.types[ty].is_abstract {
            self.error(node, 1876, "The type definition is abstract.");
            return;
        }
        match &self.model.types[ty].body {
            Body::Open => return,
            Body::Simple(_) => {
                for attr in node.attributes() {
                    if !self.names.attribute(attr).is_meta() {
                        self.not_allowed(node, attr, 1827);
                    }
                }
            }
            Body::Complex(complex) => self.attributes(node, complex),
        }
        open.push(Frame {
            node,
            next: node.first_child(),
            declaration,
            ty,
            nilled,
            bad: false,
            has_elements: false,
            is_empty: true,
            at: At::default(),
            value: None,
        });
    }

    fn is_nilled(&mut self, node: Node<'d>, attr: Attr<'d>, id: usize) -> bool {
        let text = attr.value();
        let value = match text.trim_matches(is_blank) {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => {
                let message =
                    format!("'{text}' is not a valid value of the atomic type 'xs:boolean'.");
                self.attribute_error(node, attr, 1824, &message);
                return false;
            }
        };
        let element = &self.model.elements[id];
        if !element.nillable {
            self.error(node, 1847, "The element is not 'nillable'.");
            return false;
        }
        if value && element.constraint.as_ref().is_some_and(|c| c.fixed) {
            self.error(
                node,
                1849,
                "The element cannot be 'nilled' because there is a fixed value constraint defined \
                 for it.",
            );
            return false;
        }
        value
    }

    fn not_allowed(&mut self, node: Node<'d>, attr: Attr<'d>, code: i32) {
        let message = format!(
            "The attribute '{}' is not allowed.",
            display(attr.ns(), attr.name())
        );
        self.attribute_error(node, attr, code, &message);
    }

    /// Checks a value and tells what is wrong with it.
    fn check<'a>(
        &mut self,
        ty: usize,
        text: &'a str,
        place: Place<'d>,
        given: Given,
    ) -> Result<Option<Value<'a>>, ()>
    where
        'd: 'a,
    {
        let mut errors = Vec::new();
        let report: &mut Report<'_> = &mut |code, message| errors.push((code, message));
        let result = self.model.check(ty, text, place, given, Some(report));
        for (code, message) in errors {
            match place {
                Place::Attribute(node, attr) => self.attribute_error(node, attr, code, &message),
                Place::Element(node) => self.error(node, code, &message),
                Place::Schema(_) => {}
            }
        }
        result.map_err(|_| ())
    }

    /// `xmlSchemaVAttributesComplex`
    fn attributes(&mut self, node: Node<'d>, complex: &'m Complex) {
        let model = self.model;
        if complex.uses.is_empty() && node.attributes().next().is_none() {
            return;
        }
        let is_id = |ty: usize| {
            model
                .simple(ty)
                .is_some_and(|s| s.variety == super::model::Variety::Atomic(Builtin::Id))
        };
        // Errors in values come first, then the others in the order of the attributes.
        let mut later: Vec<(Option<Attr<'d>>, i32, String)> = Vec::new();
        let mut wild_id = false;
        let mut used = 0;
        for attr in node.attributes() {
            let name = self.names.attribute(attr);
            if name.is_meta() {
                continue;
            }
            let declared = complex.uses.iter().find(|entry| entry.symbol == name);
            let (ty, constraint) = if let Some(entry) = declared {
                used += 1;
                (
                    model.attributes[entry.attribute].ty,
                    entry.constraint.as_ref(),
                )
            } else if complex.open_attributes {
                continue;
            } else {
                let Some(wildcard) = &complex.wildcard else {
                    later.push((Some(attr), 1866, String::new()));
                    continue;
                };
                if !wildcard.namespaces.has(name.ns) {
                    later.push((Some(attr), 1867, String::new()));
                    continue;
                }
                if wildcard.process == Process::Skip {
                    continue;
                }
                let Some(id) = model.attribute_names.get(name) else {
                    if wildcard.process == Process::Strict {
                        later.push((
                            Some(attr),
                            1878,
                            "No matching global attribute declaration available, but demanded by \
                             the strict wildcard."
                                .to_string(),
                        ));
                    }
                    continue;
                };
                let attribute = &model.attributes[id];
                if is_id(attribute.ty) {
                    // One ID is enough; libxml2 leaves the others alone without a word.
                    let other =
                        |entry: &super::model::Use| is_id(model.attributes[entry.attribute].ty);
                    if std::mem::replace(&mut wild_id, true) || complex.uses.iter().any(other) {
                        continue;
                    }
                }
                (attribute.ty, attribute.constraint.as_ref())
            };
            let fixed = constraint.filter(|c| c.fixed);
            let given = if fixed.is_some() {
                Given::ToNormalize
            } else {
                Given::Raw
            };
            let text = attr.value();
            let value = self.check(ty, &text, Place::Attribute(node, attr), given);
            if let (
                Ok(Some(value)),
                Some(Constraint {
                    text: wanted,
                    value: Some(fixed),
                    ..
                }),
            ) = (value, fixed)
            {
                // A list without items has no value in libxml2.
                let compared = !matches!(&value, Value::List(items) if items.is_empty());
                if compared && !value.equals(fixed) {
                    later.push((
                        Some(attr),
                        1874,
                        format!("The value '{text}' does not match the fixed value constraint '{wanted}'."),
                    ));
                }
            }
        }
        if used < complex.uses.len() {
            for entry in &complex.uses {
                let wanted = entry.required || self.create && entry.constraint.is_some();
                if !wanted
                    || node
                        .attributes()
                        .any(|a| self.names.attribute(a) == entry.symbol)
                {
                    continue;
                }
                let attribute = &model.attributes[entry.attribute];
                let (ns, name) = (attribute.name.0.as_deref(), attribute.name.1.as_str());
                if entry.required {
                    let message = format!(
                        "The attribute '{}' is required but missing.",
                        display(ns, name)
                    );
                    later.push((None, 1868, message));
                } else if let Some(constraint) = entry.constraint.as_ref().filter(|_| self.create) {
                    let space = model.simple(attribute.ty).map(|s| s.space);
                    let value = space.map_or((&*constraint.text).into(), |s| {
                        normalize(&constraint.text, s)
                    });
                    self.create_attribute(node, ns, name, &value);
                }
            }
        }
        for (attr, code, message) in later {
            match attr {
                Some(attr) if message.is_empty() => self.not_allowed(node, attr, code),
                Some(attr) => self.attribute_error(node, attr, code, &message),
                None => self.error(node, code, &message),
            }
        }
    }

    fn create_attribute(&self, node: Node<'d>, ns: Option<&str>, name: &str, value: &str) {
        let (Ok(name), Ok(value)) = (CString::new(name), CString::new(value)) else {
            return;
        };
        let uri = ns.and_then(|ns| CString::new(ns).ok());
        // SAFETY: live nodes of one document and NUL-terminated strings, which are copied. The
        // attribute has no namesake: the caller looked for one.
        unsafe {
            let mut found = ptr::null_mut();
            if let Some(uri) = uri {
                found = xmlSearchNsByHref(node.doc(), node.ptr(), uri.as_ptr().cast());
                let mut number = 0;
                while found.is_null() && number <= 1000 {
                    let prefix = format!("p{number}\0");
                    if xmlSearchNs(node.doc(), node.ptr(), prefix.as_ptr().cast()).is_null() {
                        found =
                            xmlNewNs(self.root.ptr(), uri.as_ptr().cast(), prefix.as_ptr().cast());
                        break;
                    }
                    number += 1;
                }
                if found.is_null() {
                    return;
                }
            }
            xmlNewNsProp(
                node.ptr(),
                found,
                name.as_ptr().cast(),
                value.as_ptr().cast(),
            );
        }
    }

    /// `xmlSchemaVPushText`
    fn text(&mut self, frame: &mut Frame<'d>, node: Node<'d>) {
        if frame.nilled {
            let message =
                "Neither character nor element content is allowed because the element is 'nilled'.";
            self.error(frame.node, 1848, message);
            return;
        }
        let constrained = || {
            frame
                .declaration
                .is_some_and(|id| self.model.elements[id].constraint.is_some())
        };
        if let Body::Complex(complex) = &self.model.types[frame.ty].body {
            match &complex.content {
                Content::Open => return,
                Content::Empty => {
                    let message =
                        "Character content is not allowed, because the content type is empty.";
                    self.error(frame.node, 1841, message);
                    return;
                }
                Content::Elements(_) if !complex.mixed => {
                    if node.kind() == Kind::CData || !node.is_blank() {
                        let message = "Character content other than whitespace is not allowed \
                                       because the content type is 'element-only'.";
                        self.error(frame.node, 1843, message);
                    }
                    return;
                }
                Content::Elements(_) if !constrained() => return,
                _ => {}
            }
        }
        let text = node.content();
        if !text.is_empty() {
            frame.is_empty = false;
            *frame.value.get_or_insert_default() += text;
        }
    }

    /// `xmlSchemaValidatorPopElem`
    fn close(&mut self, frame: &mut Frame<'d>) {
        let node = frame.node;
        let (mut simple, mut mixed) = (None, false);
        match &self.model.types[frame.ty].body {
            Body::Open => return,
            Body::Simple(_) => simple = Some(frame.ty),
            Body::Complex(complex) => match &complex.content {
                Content::Open | Content::Empty => return,
                Content::Simple(ty) => simple = Some(*ty),
                Content::Elements(elements) => {
                    if frame.ty != ANY_TYPE && !frame.bad && !frame.nilled {
                        if let Some(program) = self.program(elements) {
                            if let Err(expected) =
                                program.finish(self.model, &mut frame.at, &mut self.names)
                            {
                                let message = unexpected("Missing child element(s).", &expected);
                                self.error(node, 1871, &message);
                            }
                        }
                    }
                    if !complex.mixed {
                        return;
                    }
                    mixed = true;
                }
            },
        }
        let constraint = frame
            .declaration
            .and_then(|id| self.model.elements[id].constraint.as_ref());
        if frame.nilled {
            return;
        }
        if let Some(constraint) = constraint.filter(|_| frame.is_empty) {
            if let Some(ty) = simple {
                if self
                    .check(ty, &constraint.text, Place::Element(node), Given::Raw)
                    .is_err()
                {
                    return;
                }
            }
            if self.create {
                let space = self.model.simple(frame.ty).map(|s| s.space);
                let text = space.map_or((&*constraint.text).into(), |s| {
                    normalize(&constraint.text, s)
                });
                if let Ok(text) = CString::new(&*text) {
                    // SAFETY: a live element and a new text node of its document.
                    unsafe {
                        let text = xmlNewDocText(node.doc(), text.as_ptr().cast());
                        if !text.is_null() {
                            xmlAddChild(node.ptr(), text);
                        }
                    }
                }
            }
            return;
        }
        let value = frame.value.as_deref().unwrap_or_default();
        if let Some(ty) = simple {
            if self
                .check(ty, value, Place::Element(node), Given::Raw)
                .is_err()
            {
                return;
            }
        }
        let Some(Constraint {
            fixed: true,
            text: wanted,
            ..
        }) = constraint
        else {
            return;
        };
        if frame.has_elements {
            let message = "The content must not contain element nodes since there is a fixed value constraint.";
            self.error(node, 1856, message);
        } else if frame.value.as_deref() != Some(wanted) {
            // As libxml2 writes a value that isn't there.
            let value = frame.value.as_deref().unwrap_or("(null)");
            let (code, kind) = if mixed {
                (1857, "initial")
            } else {
                (1858, "actual")
            };
            let message = format!(
                "The {kind} value '{value}' does not match the fixed value constraint '{wanted}'."
            );
            self.error(node, code, &message);
        }
    }
}

/// `xmlSchemaComplexTypeErr`
fn unexpected(message: &str, expected: &[String]) -> String {
    match expected {
        [] => message.to_string(),
        [one] => format!("{message} Expected is ( {one} )."),
        many => format!("{message} Expected is one of ( {} ).", many.join(", ")),
    }
}
