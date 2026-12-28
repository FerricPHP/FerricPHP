// Derived from libxml2 2.15.3 xmlschemas.c.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! A compiled schema: the components of a schema document and of those it includes and imports.
//!
//! libxml2 refuses a schema that is wrong. This port doesn't look for such faults: what it can't
//! make sense of (a name nobody declares, a facet without a value) is [`Body::Open`] or left out,
//! so that nothing is refused because of it.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::ffi::CString;
use std::ptr;
use std::rc::Rc;

use super::content::Program;
use super::node::{display, free, Node};
use super::simple::{Facet, Facets, Limit};
use super::symbols::{Name, Symbol, Symbols, Table};
use super::value::{collapse, is_qname, Builtin, Space, Value, ATOMIC};
use crate::libxml2::abi::exports_tree::xmlNodeGetBase;
use crate::libxml2::abi::exports_uri::xmlBuildURI;
use crate::libxml2::abi::exports_xml2::{xmlFreeDoc, xmlReadFile};
use crate::libxml2::abi::structs::_xmlDoc;

pub(super) const XS: &str = "http://www.w3.org/2001/XMLSchema";

/// Namespace and local name.
pub(super) type QName = (Option<String>, String);

pub(super) const ANY_TYPE: usize = 0;
pub(super) const ANY_SIMPLE: usize = 1;

/// `XML_PARSE_NOENT`, with which libxml2 reads schemas.
pub(super) const PARSE_OPTIONS: i32 = 2;
/// How deep documents, groups and attribute groups may refer to one another.
const MAX_DEPTH: usize = 100;

/// The components of a kind by their names.
#[derive(Debug, Default)]
pub(super) struct Names(Table<Name, usize>);

impl Names {
    pub(super) fn get(&self, name: Name) -> Option<usize> {
        self.0.get(&name).copied()
    }

    fn set(&mut self, name: Name, id: usize) {
        self.0.insert(name, id);
    }
}

#[derive(Debug, Default)]
pub(super) struct Model {
    /// All names and namespaces of the schema.
    pub(super) symbols: Symbols,
    pub(super) types: Vec<Type>,
    pub(super) elements: Vec<Element>,
    pub(super) attributes: Vec<Attribute>,
    /// What the named model groups are made of.
    pub(super) groups: Vec<Option<Particle>>,
    pub(super) type_names: Names,
    pub(super) element_names: Names,
    pub(super) attribute_names: Names,
    pub(super) notations: Names,
}

/// What `block` or `final` lists.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Methods {
    pub(super) extension: bool,
    pub(super) restriction: bool,
    pub(super) substitution: bool,
}

#[derive(Debug)]
pub(super) struct Type {
    /// The name of a global type.
    pub(super) name: Option<QName>,
    pub(super) builtin: bool,
    pub(super) base: Option<usize>,
    /// Derived by extension, not by restriction.
    pub(super) extends: bool,
    /// Made by `list` or `union`.
    pub(super) constructed: bool,
    pub(super) is_abstract: bool,
    pub(super) block: Methods,
    pub(super) finals: Methods,
    pub(super) body: Body,
}

#[derive(Debug)]
pub(super) enum Body {
    /// Not known: everything is right.
    Open,
    Simple(Simple),
    Complex(Complex),
}

#[derive(Clone, Debug)]
pub(super) struct Simple {
    pub(super) variety: Variety,
    pub(super) space: Space,
    pub(super) facets: Facets,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Variety {
    Atomic(Builtin),
    List(usize),
    Union(Rc<[usize]>),
}

#[derive(Debug)]
pub(super) struct Complex {
    pub(super) content: Content,
    pub(super) mixed: bool,
    pub(super) uses: Vec<Use>,
    pub(super) wildcard: Option<Wildcard>,
    /// An attribute group isn't known: other attributes may be there.
    pub(super) open_attributes: bool,
}

#[derive(Clone, Debug)]
pub(super) enum Content {
    Open,
    Empty,
    Simple(usize),
    Elements(Rc<Elements>),
}

#[derive(Debug)]
pub(super) struct Elements {
    pub(super) particle: Particle,
    /// Made when it is needed first; `None` when the particle can't be made sense of.
    pub(super) program: OnceCell<Option<Program>>,
}

#[derive(Clone, Debug)]
pub(super) struct Particle {
    pub(super) min: u32,
    pub(super) max: Option<u32>,
    pub(super) term: Term,
}

#[derive(Clone, Debug)]
pub(super) enum Term {
    Element(usize),
    Any(Wildcard),
    Sequence(Vec<Particle>),
    Choice(Vec<Particle>),
    All(Vec<Particle>),
    Group(usize),
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Process {
    Skip,
    Lax,
    Strict,
}

#[derive(Clone, Debug)]
pub(super) struct Wildcard {
    pub(super) namespaces: Namespaces,
    pub(super) process: Process,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Namespaces {
    Any,
    /// Every one but this. Names in no namespace aren't in here either.
    Not(Symbol),
    Set(Vec<Symbol>),
}

impl Namespaces {
    pub(super) fn has(&self, ns: Symbol) -> bool {
        match self {
            Self::Any => true,
            Self::Not(not) => ns != Symbol::NONE && ns != *not,
            Self::Set(set) => set.contains(&ns),
        }
    }

    /// `xmlSchemaUnionWildcards`; [`Self::Any`] where the union has no notation.
    fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Any, _) | (_, Self::Any) => Self::Any,
            (Self::Set(mut a), Self::Set(b)) => {
                a.extend(b);
                Self::Set(a)
            }
            (Self::Not(a), Self::Not(b)) => Self::Not(if a == b { a } else { Symbol::NONE }),
            (Self::Not(not), Self::Set(set)) | (Self::Set(set), Self::Not(not)) => {
                match (
                    set.contains(&Symbol::NONE),
                    not == Symbol::NONE || set.contains(&not),
                ) {
                    (true, _) => Self::Any,
                    (false, true) => Self::Not(Symbol::NONE),
                    (false, false) => Self::Not(not),
                }
            }
        }
    }

    /// `xmlSchemaIntersectWildcards`; more than the intersection where that has no notation.
    fn intersection(self, other: Self) -> Self {
        match (self, other) {
            (Self::Any, x) | (x, Self::Any) => x,
            (Self::Not(a), Self::Not(b)) => match (a, b) {
                (Symbol::NONE, x) | (x, Symbol::NONE) => Self::Not(x),
                (a, b) => Self::Not(if a == b { a } else { Symbol::NONE }),
            },
            (Self::Set(set), other) | (other, Self::Set(set)) => {
                Self::Set(set.into_iter().filter(|ns| other.has(*ns)).collect())
            }
        }
    }
}

/// `default` or `fixed`.
#[derive(Clone, Debug)]
pub(super) struct Constraint {
    pub(super) fixed: bool,
    pub(super) text: String,
    /// What it stands for, of an attribute.
    pub(super) value: Option<Value<'static>>,
    /// What it stands for if it is a `QName`: only the schema knows its prefixes.
    name: Option<QName>,
}

#[derive(Debug)]
pub(super) struct Element {
    pub(super) name: QName,
    pub(super) symbol: Name,
    pub(super) ty: usize,
    own_type: bool,
    head: Option<usize>,
    pub(super) nillable: bool,
    pub(super) is_abstract: bool,
    pub(super) block: Methods,
    pub(super) constraint: Option<Constraint>,
    /// What may be in its place.
    pub(super) members: Vec<usize>,
}

#[derive(Debug)]
pub(super) struct Attribute {
    pub(super) name: QName,
    pub(super) symbol: Name,
    pub(super) ty: usize,
    pub(super) constraint: Option<Constraint>,
}

#[derive(Clone, Debug)]
pub(super) struct Use {
    pub(super) attribute: usize,
    pub(super) symbol: Name,
    pub(super) required: bool,
    pub(super) constraint: Option<Constraint>,
}

/// Something to tell about the schema, with the file and the line of the element.
#[derive(Clone, Debug)]
pub(super) struct Notice {
    pub(super) code: i32,
    /// The schema can't be used.
    pub(super) fatal: bool,
    pub(super) file: Option<String>,
    pub(super) line: i32,
    pub(super) message: String,
}

struct Source {
    doc: *mut _xmlDoc,
    owned: bool,
    url: Option<String>,
    target: Option<String>,
    /// Included by a schema with a target namespace, and has none itself.
    chameleon: bool,
    qualified_elements: bool,
    qualified_attributes: bool,
    block: Methods,
    finals: Methods,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Global {
    Type,
    Element,
    Attribute,
    Group,
    AttributeGroup,
}

struct Pending<'s> {
    kind: Global,
    node: Node<'s>,
    source: usize,
    id: usize,
    name: QName,
    /// What this one redefines.
    old: Option<usize>,
}

/// A type before the one it is derived from is known.
enum Raw<'s> {
    Simple { facets: Vec<(&'s str, Node<'s>)> },
    List(Option<usize>),
    Union(Option<Vec<usize>>),
    Complex(RawComplex<'s>),
}

struct RawComplex<'s> {
    simple_content: bool,
    mixed: bool,
    particle: Option<Particle>,
    inner: Option<usize>,
    facets: Vec<(&'s str, Node<'s>)>,
    uses: RawUses,
}

#[derive(Default)]
struct RawUses {
    uses: Vec<RawUse>,
    wildcard: Option<Wildcard>,
}

enum RawUse {
    Use(Use),
    Prohibited(QName),
    Group(Option<usize>),
}

#[derive(Default)]
struct Uses {
    uses: Vec<Use>,
    prohibited: Vec<QName>,
    wildcard: Option<Wildcard>,
    open: bool,
}

struct Builder<'s> {
    model: Model,
    sources: Vec<Source>,
    raw: Vec<Option<Raw<'s>>>,
    group_names: Names,
    attribute_groups: Vec<RawUses>,
    attribute_group_names: Names,
    pending: Vec<Pending<'s>>,
    /// The component being read, if it redefines another one.
    redefining: Option<(Global, QName, usize)>,
    notices: Vec<Notice>,
}

fn is_xs(node: Node<'_>) -> bool {
    node.is_in(XS)
}

fn child<'s>(node: Node<'s>, names: &[&str]) -> Option<Node<'s>> {
    node.elements()
        .find(|n| is_xs(*n) && names.contains(&n.name()))
}

fn flag(node: Node<'_>, name: &str) -> bool {
    node.attribute(name)
        .is_some_and(|value| matches!(&*collapse(&value), "true" | "1"))
}

fn methods(node: Node<'_>, name: &str) -> Option<Methods> {
    let value = node.attribute(name)?;
    let has = |method| {
        value
            .split_whitespace()
            .any(|word| word == method || word == "#all")
    };
    Some(Methods {
        extension: has("extension"),
        restriction: has("restriction"),
        substitution: has("substitution"),
    })
}

fn constraint(node: Node<'_>) -> Option<Constraint> {
    let (fixed, text) = match node.attribute("fixed") {
        Some(text) => (true, text.into_owned()),
        None => (false, node.attribute("default")?.into_owned()),
    };
    let name = collapse(&text);
    let (prefix, local) = name
        .split_once(':')
        .map_or((None, &*name), |(p, l)| (Some(p), l));
    let name = Some((node.lookup(prefix).map(str::to_string), local.to_string()))
        .filter(|(ns, _)| is_qname(&name) && (prefix.is_none() || ns.is_some()));
    Some(Constraint {
        fixed,
        text,
        value: None,
        name,
    })
}

/// `minOccurs` and `maxOccurs`
fn occurs(node: Node<'_>) -> (u32, Option<u32>) {
    // A larger number is the largest one, as in `xmlGetMinOccurs`.
    let count = |text: &str| {
        let add = |n: u32, digit| n.saturating_mul(10).saturating_add(u32::from(digit - b'0'));
        let is_number = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        is_number.then(|| text.bytes().fold(0, add).min(i32::MAX.unsigned_abs()))
    };
    let read = |name| node.attribute(name);
    let min = read("minOccurs")
        .and_then(|min| count(&collapse(&min)))
        .unwrap_or(1);
    let max = match read("maxOccurs") {
        Some(max) if collapse(&max) == "unbounded" => None,
        Some(max) => Some(count(&collapse(&max)).unwrap_or(1).max(min)),
        None => Some(min.max(1)),
    };
    (min, max)
}

impl Model {
    fn with_builtins() -> Self {
        let mut model = Self::default();
        let mut add = |name: &str, base, body, constructed| {
            let name = (Some(XS.to_string()), name.to_string());
            let symbol = model.symbols.intern_name(&name);
            model.type_names.set(symbol, model.types.len());
            model.types.push(Type {
                name: Some(name),
                builtin: true,
                base,
                extends: false,
                constructed,
                is_abstract: false,
                block: Methods::default(),
                finals: Methods::default(),
                body,
            });
        };
        let simple = |variety, space| {
            Body::Simple(Simple {
                variety,
                space,
                facets: Facets::default(),
            })
        };
        let anything = Wildcard {
            namespaces: Namespaces::Any,
            process: Process::Lax,
        };
        let particle = Particle {
            min: 0,
            max: None,
            term: Term::Any(anything.clone()),
        };
        let any_type = Complex {
            content: Content::Elements(Rc::new(Elements {
                particle,
                program: OnceCell::new(),
            })),
            mixed: true,
            uses: Vec::new(),
            wildcard: Some(anything),
            open_attributes: false,
        };
        add("anyType", None, Body::Complex(any_type), false);
        let any_simple = simple(Variety::Atomic(Builtin::AnySimple), Space::Preserve);
        add("anySimpleType", Some(ANY_TYPE), any_simple, false);
        let id = |builtin| {
            ATOMIC
                .iter()
                .position(|(_, b, _)| *b == builtin)
                .map_or(ANY_SIMPLE, |i| i + 2)
        };
        for (name, builtin, base) in ATOMIC {
            let space = match builtin {
                Builtin::String => Space::Preserve,
                Builtin::NormalizedString => Space::Replace,
                _ => Space::Collapse,
            };
            add(
                name,
                Some(id(base)),
                simple(Variety::Atomic(builtin), space),
                false,
            );
        }
        for (name, item) in [
            ("NMTOKENS", Builtin::Nmtoken),
            ("IDREFS", Builtin::IdRef),
            ("ENTITIES", Builtin::Entity),
        ] {
            let list = simple(Variety::List(id(item)), Space::Collapse);
            add(name, Some(ANY_SIMPLE), list, true);
        }
        model
    }

    /// Reads a schema document and all it includes and imports.
    ///
    /// `None` when `doc` isn't a schema.
    ///
    /// # Safety
    ///
    /// `doc` is a document nobody changes or frees meanwhile.
    pub(super) unsafe fn read(doc: *mut _xmlDoc, url: Option<&str>) -> Option<(Self, Vec<Notice>)> {
        // SAFETY: the caller's document lives until this function has ended.
        let root =
            unsafe { Node::root(doc) }.filter(|root| root.name() == "schema" && is_xs(*root))?;
        let model = Self::with_builtins();
        let mut builder = Builder {
            raw: model.types.iter().map(|_| None).collect(),
            model,
            sources: Vec::new(),
            group_names: Names::default(),
            attribute_groups: Vec::new(),
            attribute_group_names: Names::default(),
            pending: Vec::new(),
            redefining: None,
            notices: Vec::new(),
        };
        let target = root
            .attribute("targetNamespace")
            .filter(|uri| !uri.is_empty())
            .map(Cow::into_owned);
        builder.add_source(doc, false, root, url.map(str::to_string), target, false, 0);
        builder.compile();
        builder.finish();
        let Builder {
            model,
            sources,
            notices,
            ..
        } = builder;
        for source in sources.into_iter().filter(|source| source.owned) {
            // SAFETY: loaded by `load`; the builder, which had pointers into it, is gone.
            unsafe { xmlFreeDoc(source.doc) };
        }
        Some((model, notices))
    }

    /// How libxml2 names a type in a message: "the atomic type 'xs:int'".
    pub(super) fn type_name(&self, id: usize) -> String {
        let ty = &self.types[id];
        match &ty.name {
            Some((_, local)) if ty.builtin => format!("xs:{local}"),
            Some((ns, local)) => display(ns.as_deref(), local),
            None => String::new(),
        }
    }

    pub(super) fn simple(&self, id: usize) -> Option<&Simple> {
        match &self.types[id].body {
            Body::Simple(simple) => Some(simple),
            _ => None,
        }
    }

    /// Whether `id` may stand where `base` is declared: `xmlSchemaCheckCOSCTDerivedOK` and
    /// `xmlSchemaCheckCOSSTDerivedOK`.
    pub(super) fn is_derived(&self, mut id: usize, base: usize, blocked: Methods) -> bool {
        for _ in 0..=self.types.len() {
            if id == base {
                return true;
            }
            let ty = &self.types[id];
            let Some(from) = ty.base else { return false };
            if let Body::Simple(simple) = &ty.body {
                if blocked.restriction || self.types[from].finals.restriction {
                    return false;
                }
                if from != base {
                    if base == ANY_SIMPLE && !matches!(simple.variety, Variety::Atomic(_)) {
                        return true;
                    }
                    if let Some(Variety::Union(members)) = self.simple(base).map(|b| &b.variety) {
                        if members
                            .iter()
                            .any(|&m| m != base && self.is_derived(id, m, blocked))
                        {
                            return true;
                        }
                    }
                }
            } else if if ty.extends {
                blocked.extension
            } else {
                blocked.restriction
            } {
                return false;
            }
            if from == ANY_TYPE && base != ANY_TYPE {
                return false;
            }
            id = from;
        }
        false
    }
}

impl<'s> Builder<'s> {
    #[allow(clippy::too_many_arguments)]
    fn add_source(
        &mut self,
        doc: *mut _xmlDoc,
        owned: bool,
        root: Node<'s>,
        url: Option<String>,
        target: Option<String>,
        chameleon: bool,
        depth: usize,
    ) {
        let qualified = |name| {
            root.attribute(name)
                .is_some_and(|value| collapse(&value) == "qualified")
        };
        let source = self.sources.len();
        self.sources.push(Source {
            doc,
            owned,
            url,
            target,
            chameleon,
            qualified_elements: qualified("elementFormDefault"),
            qualified_attributes: qualified("attributeFormDefault"),
            block: methods(root, "blockDefault").unwrap_or_default(),
            finals: methods(root, "finalDefault").unwrap_or_default(),
        });
        for node in root.elements().filter(|n| is_xs(*n)) {
            match node.name() {
                "include" => self.load(node, source, false, depth),
                "import" => self.load(node, source, true, depth),
                "redefine" => {
                    self.load(node, source, false, depth);
                    for node in node.elements().filter(|n| is_xs(*n)) {
                        self.register(node, source, true);
                    }
                }
                _ => self.register(node, source, false),
            }
        }
    }

    /// Reads the document that an `include`, `redefine` or `import` names.
    fn load(&mut self, node: Node<'s>, source: usize, import: bool, depth: usize) {
        let from = &self.sources[source];
        let namespace = node
            .attribute("namespace")
            .filter(|uri| !uri.is_empty())
            .map(Cow::into_owned);
        let Some(location) = node
            .attribute("schemaLocation")
            .filter(|_| depth < MAX_DEPTH)
        else {
            return;
        };
        let location = collapse(&location).into_owned();
        let url = CString::new(location.as_str()).ok().and_then(|uri| {
            // SAFETY: a node of a living document and NUL-terminated strings; what the functions
            // allocate is copied and freed.
            unsafe {
                let base = xmlNodeGetBase(node.doc(), node.ptr());
                let full = xmlBuildURI(uri.as_ptr(), base.cast());
                let url = (!full.is_null()).then(|| {
                    std::ffi::CStr::from_ptr(full.cast())
                        .to_string_lossy()
                        .into_owned()
                });
                free(base.cast());
                free(full.cast());
                url
            }
        });
        let url = url.unwrap_or_else(|| location.clone());
        let same_url = |s: &Source| s.url.as_deref() == Some(url.as_str());
        let loaded = if import {
            // One document for each namespace.
            namespace == from.target || self.sources[1..].iter().any(|s| s.target == namespace)
        } else {
            self.sources
                .iter()
                .any(|s| same_url(s) && s.target == from.target)
        };
        if loaded {
            return;
        }
        let includer = from.target.clone();
        let doc = CString::new(url.as_str()).map_or(ptr::null_mut(), |path| {
            // SAFETY: a NUL-terminated string.
            unsafe { xmlReadFile(path.as_ptr(), ptr::null(), PARSE_OPTIONS) }
        });
        if doc.is_null() {
            let kind = node.name();
            let (code, message) = if import {
                // XML_SCHEMAP_WARN_UNLOCATED_SCHEMA
                (
                    3084,
                    format!(
                        "Failed to locate a schema at location '{location}'. Skipping the import."
                    ),
                )
            } else {
                // XML_SCHEMAP_SRC_INCLUDE and XML_SCHEMAP_SRC_REDEFINE
                let (code, what) = if kind == "include" {
                    (3050, "inclusion")
                } else {
                    (3081, "redefinition")
                };
                (
                    code,
                    format!("Failed to load the document '{url}' for {what}."),
                )
            };
            self.notices.push(Notice {
                code,
                fatal: !import,
                file: self.sources[source].url.clone(),
                line: node.line(),
                message: format!("Element '{{{XS}}}{kind}': {message}\n"),
            });
            return;
        }
        // SAFETY: the document is freed by `Model::read`, after the builder.
        let root =
            unsafe { Node::root(doc) }.filter(|root| root.name() == "schema" && is_xs(*root));
        let target = root
            .and_then(|root| root.attribute("targetNamespace"))
            .filter(|uri| !uri.is_empty())
            .map(Cow::into_owned);
        let fits = if import {
            target == namespace
        } else {
            target.is_none() || target == includer
        };
        match root.filter(|_| fits) {
            Some(root) => {
                let chameleon = !import && target.is_none() && includer.is_some();
                let target = if chameleon { includer } else { target };
                self.add_source(doc, true, root, Some(url), target, chameleon, depth + 1);
            }
            // SAFETY: loaded above, and nothing refers to it.
            None => unsafe { xmlFreeDoc(doc) },
        }
    }

    /// Notes a global component; it is read when all are known.
    fn register(&mut self, node: Node<'s>, source: usize, redefines: bool) {
        let Some(local) = node.attribute("name") else {
            return;
        };
        let name = (
            self.sources[source].target.clone(),
            collapse(&local).into_owned(),
        );
        let symbol = self.model.symbols.intern_name(&name);
        let (kind, names) = match node.name() {
            "simpleType" | "complexType" => (Global::Type, &self.model.type_names),
            "element" => (Global::Element, &self.model.element_names),
            "attribute" => (Global::Attribute, &self.model.attribute_names),
            "group" => (Global::Group, &self.group_names),
            "attributeGroup" => (Global::AttributeGroup, &self.attribute_group_names),
            "notation" => {
                self.model.notations.set(symbol, 0);
                return;
            }
            _ => return,
        };
        let old = names.get(symbol);
        if old.is_some() && !redefines {
            return;
        }
        let id = match kind {
            Global::Type => self.new_type(),
            Global::Element => self.new_element(name.clone()),
            Global::Attribute => {
                self.model.attributes.push(Attribute {
                    name: name.clone(),
                    symbol,
                    ty: ANY_SIMPLE,
                    constraint: None,
                });
                self.model.attributes.len() - 1
            }
            Global::Group => {
                self.model.groups.push(None);
                self.model.groups.len() - 1
            }
            Global::AttributeGroup => {
                self.attribute_groups.push(RawUses::default());
                self.attribute_groups.len() - 1
            }
        };
        let names = match kind {
            Global::Type => &mut self.model.type_names,
            Global::Element => &mut self.model.element_names,
            Global::Attribute => &mut self.model.attribute_names,
            Global::Group => &mut self.group_names,
            Global::AttributeGroup => &mut self.attribute_group_names,
        };
        names.set(symbol, id);
        self.pending.push(Pending {
            kind,
            node,
            source,
            id,
            name,
            old,
        });
    }

    fn new_type(&mut self) -> usize {
        self.model.types.push(Type {
            name: None,
            builtin: false,
            base: None,
            extends: false,
            constructed: false,
            is_abstract: false,
            block: Methods::default(),
            finals: Methods::default(),
            body: Body::Open,
        });
        self.raw.push(None);
        self.model.types.len() - 1
    }

    fn new_element(&mut self, name: QName) -> usize {
        let symbol = self.model.symbols.intern_name(&name);
        self.model.elements.push(Element {
            name,
            symbol,
            ty: ANY_TYPE,
            own_type: false,
            head: None,
            nillable: false,
            is_abstract: false,
            block: Methods::default(),
            constraint: None,
            members: Vec::new(),
        });
        self.model.elements.len() - 1
    }

    fn compile(&mut self) {
        for global in std::mem::take(&mut self.pending) {
            let Pending {
                kind,
                node,
                source,
                id,
                name,
                old,
            } = global;
            self.redefining = old.map(|old| (kind, name.clone(), old));
            match kind {
                Global::Type => {
                    self.model.types[id].name = Some(name);
                    self.read_type(node, source, id);
                }
                Global::Element => self.read_element(node, source, id),
                Global::Attribute => {
                    let ty = self.attribute_type(node, source);
                    let attribute = &mut self.model.attributes[id];
                    attribute.ty = ty;
                    attribute.constraint = constraint(node);
                }
                Global::Group => {
                    self.model.groups[id] = child(node, &["all", "choice", "sequence"])
                        .and_then(|n| self.particle(n, source));
                    if self.model.groups[id].is_none() {
                        self.model.groups[id] = Some(Particle {
                            min: 1,
                            max: Some(1),
                            term: Term::Sequence(Vec::new()),
                        });
                    }
                }
                Global::AttributeGroup => self.attribute_groups[id] = self.uses(node, source),
            }
        }
        self.redefining = None;
    }

    /// The name that the attribute `name` of `node` refers to.
    fn reference(&self, node: Node<'s>, name: &str, source: usize) -> Option<QName> {
        Some(self.qualify(node, &node.attribute(name)?, source))
    }

    fn qualify(&self, node: Node<'s>, text: &str, source: usize) -> QName {
        let text = collapse(text);
        let (prefix, local) = match text.split_once(':') {
            Some((prefix, local)) => (Some(prefix), local),
            None => (None, &*text),
        };
        let mut ns = node.lookup(prefix).map(str::to_string);
        if ns.is_none() && prefix.is_none() && self.sources[source].chameleon {
            ns.clone_from(&self.sources[source].target);
        }
        (ns, local.to_string())
    }

    fn find(&self, kind: Global, name: &QName) -> Option<usize> {
        if let Some((_, _, old)) = self
            .redefining
            .as_ref()
            .filter(|(k, n, _)| *k == kind && n == name)
        {
            return Some(*old);
        }
        let names = match kind {
            Global::Type => &self.model.type_names,
            Global::Element => &self.model.element_names,
            Global::Attribute => &self.model.attribute_names,
            Global::Group => &self.group_names,
            Global::AttributeGroup => &self.attribute_group_names,
        };
        names.get(self.model.symbols.name(name.0.as_deref(), &name.1))
    }

    /// The type that an attribute of `node` names: an open one if nobody declares it.
    fn named_type(&mut self, node: Node<'s>, name: &str, source: usize) -> Option<usize> {
        let name = self.reference(node, name, source)?;
        Some(
            self.find(Global::Type, &name)
                .unwrap_or_else(|| self.new_type()),
        )
    }

    fn local_type(&mut self, node: Node<'s>, names: &[&str], source: usize) -> Option<usize> {
        let node = child(node, names)?;
        let id = self.new_type();
        self.read_type(node, source, id);
        Some(id)
    }

    fn attribute_type(&mut self, node: Node<'s>, source: usize) -> usize {
        self.named_type(node, "type", source)
            .or_else(|| self.local_type(node, &["simpleType"], source))
            .unwrap_or(ANY_SIMPLE)
    }

    fn read_type(&mut self, node: Node<'s>, source: usize, id: usize) {
        let from = &self.sources[source];
        let block = methods(node, "block").unwrap_or(from.block);
        let finals = methods(node, "final").unwrap_or(from.finals);
        let ty = &mut self.model.types[id];
        ty.block = block;
        ty.finals = finals;
        ty.is_abstract = flag(node, "abstract");
        let (base, raw) = if node.name() == "simpleType" {
            self.read_simple(node, source, id)
        } else {
            self.read_complex(node, source, id)
        };
        self.model.types[id].base = base;
        self.raw[id] = raw;
    }

    fn read_simple(
        &mut self,
        node: Node<'s>,
        source: usize,
        id: usize,
    ) -> (Option<usize>, Option<Raw<'s>>) {
        let Some(from) = child(node, &["restriction", "list", "union"]) else {
            return (Some(ANY_SIMPLE), None);
        };
        self.model.types[id].constructed = from.name() != "restriction";
        match from.name() {
            "restriction" => {
                let base = self
                    .named_type(from, "base", source)
                    .or_else(|| self.local_type(from, &["simpleType"], source));
                (
                    base,
                    Some(Raw::Simple {
                        facets: facets(from),
                    }),
                )
            }
            "list" => {
                let item = self
                    .named_type(from, "itemType", source)
                    .or_else(|| self.local_type(from, &["simpleType"], source));
                (Some(ANY_SIMPLE), Some(Raw::List(item)))
            }
            _ => {
                let mut members = Vec::new();
                let named = from.attribute("memberTypes").unwrap_or_default();
                for name in named.split_whitespace() {
                    let name = self.qualify(from, name, source);
                    members.push(self.find(Global::Type, &name));
                }
                for member in from
                    .elements()
                    .filter(|n| is_xs(*n) && n.name() == "simpleType")
                {
                    let id = self.new_type();
                    self.read_type(member, source, id);
                    members.push(Some(id));
                }
                (
                    Some(ANY_SIMPLE),
                    Some(Raw::Union(members.into_iter().collect())),
                )
            }
        }
    }

    fn read_complex(
        &mut self,
        node: Node<'s>,
        source: usize,
        id: usize,
    ) -> (Option<usize>, Option<Raw<'s>>) {
        let mut mixed = flag(node, "mixed");
        let content = child(node, &["complexContent", "simpleContent"]);
        let derivation = content.and_then(|c| child(c, &["restriction", "extension"]));
        let body = match (content, derivation) {
            (Some(_), None) => return (None, None),
            (Some(content), Some(derivation)) => {
                mixed |= flag(content, "mixed");
                self.model.types[id].extends = derivation.name() == "extension";
                derivation
            }
            _ => node,
        };
        let simple_content = content.is_some_and(|c| c.name() == "simpleContent");
        let base = match derivation {
            Some(derivation) => self.named_type(derivation, "base", source),
            None => Some(ANY_TYPE),
        };
        let mut raw = RawComplex {
            simple_content,
            mixed,
            particle: None,
            inner: None,
            facets: Vec::new(),
            uses: self.uses(body, source),
        };
        if simple_content {
            raw.inner = self.local_type(body, &["simpleType"], source);
            raw.facets = facets(body);
        } else {
            raw.particle = child(body, &["group", "all", "choice", "sequence"])
                .and_then(|n| self.particle(n, source));
        }
        (base, Some(Raw::Complex(raw)))
    }

    fn read_element(&mut self, node: Node<'s>, source: usize, id: usize) {
        let ty = self
            .named_type(node, "type", source)
            .or_else(|| self.local_type(node, &["simpleType", "complexType"], source));
        let head = self
            .reference(node, "substitutionGroup", source)
            .and_then(|name| self.find(Global::Element, &name));
        let element = &mut self.model.elements[id];
        element.ty = ty.unwrap_or(ANY_TYPE);
        element.own_type = ty.is_some();
        element.head = head;
        element.nillable = flag(node, "nillable");
        element.is_abstract = flag(node, "abstract");
        element.block = methods(node, "block").unwrap_or(self.sources[source].block);
        element.constraint = constraint(node);
    }

    /// Whether a local declaration has the target namespace.
    fn local_name(&self, node: Node<'s>, qualified: bool, source: usize) -> QName {
        let form = node.attribute("form");
        let qualified = form.map_or(qualified, |form| collapse(&form) == "qualified");
        let name = node.attribute("name").unwrap_or_default();
        let ns = self.sources[source].target.clone().filter(|_| qualified);
        (ns, collapse(&name).into_owned())
    }

    fn particle(&mut self, node: Node<'s>, source: usize) -> Option<Particle> {
        let (min, max) = occurs(node);
        // libxml2 leaves out what may not occur, but not an element that is declared here: that
        // one is in the automaton, with a counter that never lets it end.
        let is_local = || node.name() == "element" && node.attribute("ref").is_none();
        if max == Some(0) && !is_local() {
            return None;
        }
        let term = match node.name() {
            "element" => {
                if let Some(name) = self.reference(node, "ref", source) {
                    let id = self.find(Global::Element, &name).unwrap_or_else(|| {
                        let id = self.new_element(name);
                        self.model.elements[id].ty = self.new_type();
                        self.model.elements[id].own_type = true;
                        id
                    });
                    Term::Element(id)
                } else {
                    let qualified = self.sources[source].qualified_elements;
                    let name = self.local_name(node, qualified, source);
                    let id = self.new_element(name);
                    self.read_element(node, source, id);
                    Term::Element(id)
                }
            }
            "any" => Term::Any(self.wildcard(node, source)),
            "group" => {
                let name = self.reference(node, "ref", source)?;
                self.find(Global::Group, &name)
                    .map_or(Term::Unknown, Term::Group)
            }
            name => {
                let mut parts = Vec::new();
                for part in node
                    .elements()
                    .filter(|n| is_xs(*n) && n.name() != "annotation")
                {
                    parts.extend(self.particle(part, source));
                }
                match name {
                    "sequence" => Term::Sequence(parts),
                    "choice" => Term::Choice(parts),
                    "all" => Term::All(parts),
                    _ => Term::Unknown,
                }
            }
        };
        Some(Particle { min, max, term })
    }

    fn wildcard(&mut self, node: Node<'s>, source: usize) -> Wildcard {
        let symbols = &mut self.model.symbols;
        let target = symbols.intern_ns(self.sources[source].target.as_deref());
        let list = node.attribute("namespace").unwrap_or_default();
        let namespaces = match &*collapse(&list) {
            "" | "##any" => Namespaces::Any,
            "##other" => Namespaces::Not(target),
            list => Namespaces::Set(
                list.split(' ')
                    .map(|uri| match uri {
                        "##targetNamespace" => target,
                        "##local" => Symbol::NONE,
                        uri => symbols.intern(uri),
                    })
                    .collect(),
            ),
        };
        let process = match node.attribute("processContents").as_deref().map(str::trim) {
            Some("skip") => Process::Skip,
            Some("lax") => Process::Lax,
            _ => Process::Strict,
        };
        Wildcard {
            namespaces,
            process,
        }
    }

    /// The attributes that `node` declares.
    fn uses(&mut self, node: Node<'s>, source: usize) -> RawUses {
        let mut raw = RawUses::default();
        for node in node.elements().filter(|n| is_xs(*n)) {
            match node.name() {
                "anyAttribute" => raw.wildcard = Some(self.wildcard(node, source)),
                "attributeGroup" => {
                    let name = self.reference(node, "ref", source);
                    let id = name.and_then(|name| self.find(Global::AttributeGroup, &name));
                    raw.uses.push(RawUse::Group(id));
                }
                "attribute" => {
                    let name = self.reference(node, "ref", source);
                    let kind = node.attribute("use");
                    let kind = kind.as_deref().map(str::trim);
                    if kind == Some("prohibited") {
                        let qualified = self.sources[source].qualified_attributes;
                        let name = name.unwrap_or_else(|| self.local_name(node, qualified, source));
                        raw.uses.push(RawUse::Prohibited(name));
                        continue;
                    }
                    let declared = name
                        .as_ref()
                        .and_then(|name| self.find(Global::Attribute, name));
                    let attribute = declared.unwrap_or_else(|| {
                        let qualified = self.sources[source].qualified_attributes;
                        // A `ref` to what nobody declares may have any value.
                        let ty = if name.is_some() {
                            self.new_type()
                        } else {
                            self.attribute_type(node, source)
                        };
                        let name = name.unwrap_or_else(|| self.local_name(node, qualified, source));
                        let symbol = self.model.symbols.intern_name(&name);
                        self.model.attributes.push(Attribute {
                            name,
                            symbol,
                            ty,
                            constraint: None,
                        });
                        self.model.attributes.len() - 1
                    });
                    raw.uses.push(RawUse::Use(Use {
                        attribute,
                        symbol: self.model.attributes[attribute].symbol,
                        required: kind == Some("required"),
                        constraint: constraint(node),
                    }));
                }
                _ => {}
            }
        }
        raw
    }

    /// Puts the attributes of the groups in the place of the references to them.
    fn expand(&self, raw: &RawUses, depth: usize) -> Uses {
        let mut all = Uses {
            wildcard: raw.wildcard.clone(),
            ..Uses::default()
        };
        for entry in &raw.uses {
            match entry {
                RawUse::Use(entry) => all.uses.push(entry.clone()),
                RawUse::Prohibited(name) => all.prohibited.push(name.clone()),
                RawUse::Group(Some(id)) if depth < MAX_DEPTH => {
                    let group = self.expand(&self.attribute_groups[*id], depth + 1);
                    all.uses.extend(group.uses);
                    all.open |= group.open;
                    all.wildcard = match (all.wildcard, group.wildcard) {
                        (Some(a), Some(b)) => Some(Wildcard {
                            namespaces: a.namespaces.intersection(b.namespaces),
                            process: a.process,
                        }),
                        (a, b) => a.or(b),
                    };
                }
                RawUse::Group(_) => all.open = true,
            }
        }
        all
    }

    fn finish(&mut self) {
        // Local types grow the list while their owners are finished.
        let mut id = 0;
        while id < self.model.types.len() {
            // The base first, and its base before that.
            let mut chain = vec![id];
            while let Some(base) = self.model.types[chain[chain.len() - 1]].base {
                if self.raw[base].is_none() || chain.contains(&base) {
                    break;
                }
                chain.push(base);
            }
            while let Some(id) = chain.pop() {
                if let Some(raw) = self.raw[id].take() {
                    self.model.types[id].body = self.finish_type(id, raw);
                }
            }
            id += 1;
        }
        self.link_substitution_groups();
        self.finish_constraints();
    }

    fn finish_type(&mut self, id: usize, raw: Raw<'s>) -> Body {
        let list = |variety| {
            let space = if matches!(variety, Variety::List(_)) {
                Space::Collapse
            } else {
                Space::Preserve
            };
            Body::Simple(Simple {
                variety,
                space,
                facets: Facets::default(),
            })
        };
        match (raw, self.model.types[id].base) {
            (Raw::List(Some(item)), _) => list(Variety::List(item)),
            (Raw::Union(Some(members)), _) if !members.is_empty() => {
                list(Variety::Union(members.into()))
            }
            (Raw::Simple { facets }, Some(base)) => self.restrict(base, &facets),
            (Raw::Complex(raw), Some(base)) => self.finish_complex(id, base, raw),
            _ => Body::Open,
        }
    }

    /// The simple type `base` with some facets more.
    fn restrict(&self, base: usize, raw: &[(&'s str, Node<'s>)]) -> Body {
        let Some(from) = self.model.simple(base) else {
            return Body::Open;
        };
        let mut simple = from.clone();
        let mut own = Vec::new();
        let (mut patterns, mut values) = (Vec::new(), Vec::new());
        for &(kind, node) in raw {
            let Some(text) = node.attribute("value") else {
                continue;
            };
            let count = || collapse(&text).parse::<usize>().ok();
            let value = || self.model.value(base, &text, node);
            let limit = |limit| value().map(|value| Facet::Limit(limit, value, text.to_string()));
            let facet = match kind {
                "pattern" => {
                    patterns.push((super::regex::Regex::new(&text), text.into_owned()));
                    continue;
                }
                "enumeration" => {
                    values.push((value(), text.into_owned()));
                    continue;
                }
                "whiteSpace" => {
                    if matches!(simple.variety, Variety::Atomic(_)) {
                        simple.space = match &*collapse(&text) {
                            "replace" => Space::Replace,
                            "collapse" => Space::Collapse,
                            _ => simple.space,
                        };
                    }
                    continue;
                }
                "length" => count().map(Facet::Length),
                "minLength" => count().map(Facet::MinLength),
                "maxLength" => count().map(Facet::MaxLength),
                "totalDigits" => count().map(|n| Facet::TotalDigits(n, text.to_string())),
                "fractionDigits" => count().map(|n| Facet::FractionDigits(n, text.to_string())),
                "minInclusive" => limit(Limit::MinInclusive),
                "maxInclusive" => limit(Limit::MaxInclusive),
                "minExclusive" => limit(Limit::MinExclusive),
                "maxExclusive" => limit(Limit::MaxExclusive),
                _ => None,
            };
            own.extend(facet);
        }
        simple.facets.derive(own, patterns, values);
        Body::Simple(simple)
    }

    fn finish_complex(&mut self, id: usize, base: usize, raw: RawComplex<'s>) -> Body {
        let extends = self.model.types[id].extends;
        let (from, base_mixed) = match &self.model.types[base].body {
            Body::Open => return Body::Open,
            Body::Simple(_) => (Content::Simple(base), false),
            Body::Complex(complex) => (complex.content.clone(), complex.mixed),
        };
        let mut mixed = raw.mixed;
        let content = if raw.simple_content {
            mixed = false;
            match (raw.inner, from) {
                (Some(inner), _) => Content::Simple(inner),
                (None, Content::Simple(ty)) => Content::Simple(ty),
                _ => Content::Open,
            }
        } else {
            let own = raw.particle.filter(|p| {
                let group = match &p.term {
                    Term::Group(id) => self.model.groups[*id].as_ref().map(|group| &group.term),
                    _ => None,
                };
                match group.unwrap_or(&p.term) {
                    Term::Sequence(parts) | Term::All(parts) => !parts.is_empty(),
                    Term::Choice(parts) => !parts.is_empty() || p.min > 0,
                    _ => true,
                }
            });
            let elements = |particle| {
                Content::Elements(Rc::new(Elements {
                    particle,
                    program: OnceCell::new(),
                }))
            };
            let sequence = |parts| Particle {
                min: 1,
                max: Some(1),
                term: Term::Sequence(parts),
            };
            match (own, from) {
                (Some(own), Content::Elements(from)) if extends => {
                    mixed |= base_mixed;
                    elements(sequence(vec![from.particle.clone(), own]))
                }
                (None, Content::Elements(from)) if extends => {
                    mixed |= base_mixed;
                    Content::Elements(from)
                }
                (Some(_), Content::Simple(_) | Content::Open) if extends => Content::Open,
                (None, from @ (Content::Simple(_) | Content::Open)) if extends => from,
                (Some(own), _) => elements(own),
                (None, _) if mixed => elements(sequence(Vec::new())),
                (None, _) => Content::Empty,
            }
        };
        let content = match content {
            Content::Simple(ty) if raw.simple_content && !extends => {
                let local = self.new_type();
                self.model.types[local].base = Some(ty);
                self.finish_first(ty);
                self.model.types[local].body = self.restrict(ty, &raw.facets);
                Content::Simple(local)
            }
            content => content,
        };
        let mut uses = self.expand(&raw.uses, 0);
        if let Body::Complex(from) = &self.model.types[base].body {
            let mut inherited = Vec::new();
            for entry in &from.uses {
                let name = &self.model.attributes[entry.attribute].name;
                let has = |own: &Use| own.symbol == entry.symbol;
                if uses.uses.iter().any(has) || !extends && uses.prohibited.contains(name) {
                    continue;
                }
                inherited.push(entry.clone());
            }
            uses.uses.extend(inherited);
            uses.open |= from.open_attributes;
            if extends {
                uses.wildcard = match (uses.wildcard, from.wildcard.clone()) {
                    (Some(own), Some(from)) => Some(Wildcard {
                        namespaces: own.namespaces.union(from.namespaces),
                        process: own.process,
                    }),
                    (own, from) => own.or(from),
                };
            }
        }
        Body::Complex(Complex {
            content,
            mixed,
            uses: uses.uses,
            wildcard: uses.wildcard,
            open_attributes: uses.open,
        })
    }

    /// Finishes a type that another one is made of, and its bases.
    fn finish_first(&mut self, id: usize) {
        let mut chain = vec![id];
        while let Some(base) = self.model.types[chain[chain.len() - 1]].base {
            if self.raw[base].is_none() || chain.contains(&base) {
                break;
            }
            chain.push(base);
        }
        while let Some(id) = chain.pop() {
            if let Some(raw) = self.raw[id].take() {
                self.model.types[id].body = self.finish_type(id, raw);
            }
        }
    }

    /// Finds the elements that may be in the place of others (`xmlSchemaCheckElemSubstGroup`).
    ///
    /// An element joins the groups of its head, of its head's head and so on, except of those
    /// whose `block` says no; the `block` of an element in between doesn't matter. An abstract
    /// element is no member, but its own members are. A head is dealt with before its members,
    /// which gives the order in which libxml2 names them ("Expected is one of ( ... )").
    fn link_substitution_groups(&mut self) {
        let mut linked = vec![false; self.model.elements.len()];
        for start in 0..self.model.elements.len() {
            if self.model.elements[start].head.is_none() || linked[start] {
                continue;
            }
            let mut chain = vec![start];
            linked[start] = true;
            while let Some(head) = self.model.elements[chain[chain.len() - 1]].head {
                if linked[head] {
                    // Of this chain: a circle, which is no valid schema. It ends here.
                    if chain.contains(&head) {
                        let last = chain[chain.len() - 1];
                        self.model.elements[last].head = None;
                    }
                    break;
                }
                linked[head] = true;
                chain.push(head);
            }
            for &member in chain.iter().rev() {
                self.join_groups(member);
            }
        }
    }

    fn join_groups(&mut self, member: usize) {
        let Some(head) = self.model.elements[member].head else {
            return;
        };
        let own_type = self.model.elements[member].own_type;
        if !own_type {
            self.model.elements[member].ty = self.model.elements[head].ty;
        }
        if self.model.elements[member].is_abstract {
            return;
        }
        let mut same_type = !own_type;
        let mut next = Some(head);
        while let Some(head) = next {
            let element = &self.model.elements[head];
            let blocked = element.block.substitution
                || !same_type && self.derivation_is_blocked(element, &self.model.elements[member]);
            same_type &= !element.own_type;
            next = element.head;
            if !blocked {
                self.model.elements[head].members.push(member);
            }
        }
    }

    /// Whether the type of `member` is derived from that of `head` in a way that the head, or a
    /// type from the head's up to the one the member's is made of, blocks.
    ///
    /// As in libxml2, an extension doesn't count where a restriction was made of it.
    fn derivation_is_blocked(&self, head: &Element, member: &Element) -> bool {
        let mut blocked = head.block;
        let mut used = Methods::default();
        let mut id = member.ty;
        for _ in 0..self.model.types.len() {
            let ty = &self.model.types[id];
            // What a list or a union is made of is no base, and libxml2 doesn't know how a
            // built-in type was derived.
            let known = id != head.ty && !ty.constructed && !ty.builtin;
            let Some(base) = ty.base.filter(|_| known) else {
                break;
            };
            used.extension |= ty.extends && !used.restriction;
            used.restriction |= !ty.extends;
            blocked.extension |= self.model.types[base].block.extension;
            blocked.restriction |= self.model.types[base].block.restriction;
            id = base;
        }
        used.extension && blocked.extension || used.restriction && blocked.restriction
    }

    /// Works out what the constraints of attributes stand for.
    fn finish_constraints(&mut self) {
        let model = &mut self.model;
        let known = |model: &Model, ty: usize, constraint: &Constraint| {
            let is_name = matches!(
                model.simple(ty)?.variety,
                Variety::Atomic(Builtin::QName | Builtin::Notation)
            );
            if is_name {
                return constraint
                    .name
                    .clone()
                    .map(|(ns, local)| Value::Name(ns.map(Cow::Owned), Cow::Owned(local)));
            }
            model.value_without_names(ty, &constraint.text)
        };
        for id in 0..model.attributes.len() {
            let attribute = &model.attributes[id];
            let value = attribute
                .constraint
                .as_ref()
                .and_then(|c| known(model, attribute.ty, c));
            if let Some(constraint) = &mut model.attributes[id].constraint {
                constraint.value = value;
            }
        }
        for id in 0..model.types.len() {
            let Body::Complex(complex) = &model.types[id].body else {
                continue;
            };
            let values: Vec<_> = complex
                .uses
                .iter()
                .map(|entry| {
                    let attribute = &model.attributes[entry.attribute];
                    let value = entry
                        .constraint
                        .as_ref()
                        .and_then(|c| known(model, attribute.ty, c));
                    entry
                        .constraint
                        .as_ref()
                        .map(|c| Constraint { value, ..c.clone() })
                        .or_else(|| attribute.constraint.clone())
                })
                .collect();
            if let Body::Complex(complex) = &mut model.types[id].body {
                for (entry, constraint) in complex.uses.iter_mut().zip(values) {
                    entry.constraint = constraint;
                }
            }
        }
    }
}

fn facets(node: Node<'_>) -> Vec<(&str, Node<'_>)> {
    node.elements()
        .filter(|n| is_xs(*n))
        .map(|n| (n.name(), n))
        .filter(|(name, _)| {
            name.starts_with("min")
                || name.starts_with("max")
                || matches!(
                    *name,
                    "length"
                        | "pattern"
                        | "enumeration"
                        | "whiteSpace"
                        | "totalDigits"
                        | "fractionDigits"
                )
        })
        .collect()
}
