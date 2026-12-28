// Derived from libxml2 2.15.3 xmlschemas.c and xmlschemastypes.c.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! Whether a string is a value of a simple type (`xmlSchemaVCheckCVCSimpleType`).

use std::borrow::Cow;
use std::cmp::Ordering;
use std::ffi::{c_int, CString};
use std::mem::discriminant;
use std::ptr;
use std::rc::Rc;

use super::model::{Body, Model, Simple, Variety};
use super::node::{Attr, Node};
use super::regex::Regex;
use super::value::{collapse, is_blank, is_qname, normalize, parse, Builtin, Space, Value};
use crate::libxml2::abi::exports_xml2::{xmlAddID, xmlGetDocEntity};
use crate::libxml2::abi::types::xmlAttributeType::XML_ATTRIBUTE_ID;

/// `XML_EXTERNAL_GENERAL_UNPARSED_ENTITY`
const UNPARSED_ENTITY: c_int = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Limit {
    MinInclusive,
    MaxInclusive,
    MinExclusive,
    MaxExclusive,
}

/// A facet, with its text where a message shows that.
#[derive(Clone, Debug)]
pub(super) enum Facet {
    Length(usize),
    MinLength(usize),
    MaxLength(usize),
    TotalDigits(usize, String),
    FractionDigits(usize, String),
    Limit(Limit, Value<'static>, String),
}

/// The patterns of one derivation. One that can't be read fits everything.
type Patterns = Vec<(Option<Regex>, String)>;

/// A value of an enumeration with its text.
pub(super) type Allowed = (Option<Value<'static>>, String);

#[derive(Clone, Debug, Default)]
pub(super) struct Facets {
    list: Vec<Facet>,
    /// One of each derivation has to fit. The nearest comes first.
    patterns: Vec<Rc<Patterns>>,
    /// Those of the nearest derivation that has some; without a value where it isn't known.
    values: Option<Rc<Vec<Allowed>>>,
}

impl Facets {
    fn is_empty(&self) -> bool {
        self.list.is_empty() && self.patterns.is_empty() && self.values.is_none()
    }

    /// Adds the facets of a derivation; they replace the inherited ones of their kinds.
    pub(super) fn derive(&mut self, own: Vec<Facet>, patterns: Patterns, values: Vec<Allowed>) {
        let kind = |facet: &Facet| match facet {
            Facet::Limit(limit, ..) => (discriminant(facet), Some(*limit)),
            _ => (discriminant(facet), None),
        };
        let inherited = std::mem::replace(&mut self.list, own);
        for facet in inherited {
            if !self.list.iter().any(|own| kind(own) == kind(&facet)) {
                self.list.push(facet);
            }
        }
        if !patterns.is_empty() {
            self.patterns.insert(0, Rc::new(patterns));
        }
        if !values.is_empty() {
            self.values = Some(Rc::new(values));
        }
    }
}

/// Takes the code of an error and what comes after "Element 'x': ".
pub(super) type Report<'r> = dyn FnMut(i32, String) + 'r;

/// Where a value stands.
#[derive(Clone, Copy)]
pub(super) enum Place<'d> {
    /// In the schema; the element is the one whose prefixes count.
    Schema(Option<Node<'d>>),
    Element(Node<'d>),
    Attribute(Node<'d>, Attr<'d>),
}

/// What is known about the white space of a value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Given {
    /// Nothing is done to it unless a pattern or an enumeration needs that.
    Raw,
    ToNormalize,
    Normalized,
}

/// A value that isn't one of its type.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Invalid;

impl Model {
    /// The value in a schema that `text` stands for.
    pub(super) fn value(&self, ty: usize, text: &str, node: Node<'_>) -> Option<Value<'static>> {
        let value = self.check(
            ty,
            text,
            Place::Schema(Some(node)),
            Given::ToNormalize,
            None,
        );
        value.ok()?.map(Value::into_owned)
    }

    /// The same for a value without names that have a prefix; `None` for a value with names.
    pub(super) fn value_without_names(&self, ty: usize, text: &str) -> Option<Value<'static>> {
        let named = |value: &Value<'_>| matches!(value, Value::Name(..));
        let value = self
            .check(ty, text, Place::Schema(None), Given::ToNormalize, None)
            .ok()??;
        let has_names = match &value {
            Value::List(items) => items.iter().any(named),
            value => named(value),
        };
        (!has_names).then(|| value.into_owned())
    }

    /// Checks `text` against a simple type. The value is `None` where the type isn't known.
    pub(super) fn check<'a>(
        &self,
        ty: usize,
        text: &'a str,
        place: Place<'a>,
        given: Given,
        report: Option<&mut Report<'_>>,
    ) -> Result<Option<Value<'a>>, Invalid> {
        let Body::Simple(simple) = &self.types[ty].body else {
            return Ok(None);
        };
        let facets = &simple.facets;
        let needed = given == Given::ToNormalize
            || given == Given::Raw && (!facets.patterns.is_empty() || facets.values.is_some());
        let space = match &simple.variety {
            Variety::Atomic(_) => simple.space,
            Variety::List(_) => Space::Collapse,
            Variety::Union(members) => {
                return self.check_union(ty, simple, members, text, place, needed, report);
            }
        };
        if !needed {
            return self.check_clean(ty, simple, text, place, report);
        }
        match normalize(text, space) {
            Cow::Borrowed(text) => self.check_clean(ty, simple, text, place, report),
            Cow::Owned(text) => self
                .check_clean(ty, simple, &text, place, report)
                .map(|value| value.map(Value::into_owned)),
        }
    }

    /// The same for a list or an atomic type, when the white space is as it has to be.
    fn check_clean<'a>(
        &self,
        ty: usize,
        simple: &Simple,
        text: &'a str,
        place: Place<'a>,
        report: Option<&mut Report<'_>>,
    ) -> Result<Option<Value<'a>>, Invalid> {
        match &simple.variety {
            Variety::Atomic(builtin) => {
                let Some(value) = self.atomic(*builtin, text, place) else {
                    if let Some(report) = report {
                        if *builtin == Builtin::QName && is_qname(text.trim_matches(is_blank)) {
                            report(1824, format!(
                                "The QName value '{text}' has no corresponding namespace declaration in scope."));
                        }
                        report(1824, self.not_a_value(ty, "atomic", text));
                    }
                    return Err(Invalid);
                };
                if !simple.facets.is_empty() {
                    check_facets(simple, text, &value, None, place, report)?;
                }
                Ok(Some(value))
            }
            Variety::List(item) => {
                let mut report = report;
                let mut values = Some(Vec::new());
                let mut count = 0;
                let mut valid = Ok(());
                for word in text.split(is_blank).filter(|word| !word.is_empty()) {
                    count += 1;
                    match self.check(*item, word, place, Given::Normalized, report.as_deref_mut()) {
                        Ok(Some(value)) => {
                            if let Some(values) = &mut values {
                                values.push(value);
                            }
                        }
                        Ok(None) => values = None,
                        Err(Invalid) => {
                            valid = Err(Invalid);
                            break;
                        }
                    }
                }
                let value = values.map(Value::List);
                if let (Ok(()), Some(value)) = (&valid, &value) {
                    valid = check_facets(
                        simple,
                        text,
                        value,
                        Some(count),
                        place,
                        report.as_deref_mut(),
                    );
                }
                if let (Err(_), Some(report)) = (&valid, report) {
                    report(1825, self.not_a_value(ty, "list", &collapse(text)));
                }
                valid.map(|()| value)
            }
            Variety::Union(_) => Ok(None),
        }
    }

    #[allow(clippy::too_many_arguments)] // `check` with what it knows by then
    fn check_union<'a>(
        &self,
        ty: usize,
        simple: &Simple,
        members: &[usize],
        text: &'a str,
        place: Place<'a>,
        needed: bool,
        mut report: Option<&mut Report<'_>>,
    ) -> Result<Option<Value<'a>>, Invalid> {
        let found = members.iter().find_map(|&member| {
            let value = self
                .check(member, text, place, Given::ToNormalize, None)
                .ok()?;
            Some((member, value))
        });
        let valid = match &found {
            None => Err(Invalid),
            Some((_, None)) => Ok(()),
            Some((member, Some(value))) => {
                let text = match self.simple(*member) {
                    Some(member) if needed => normalize(text, member.space),
                    _ => Cow::Borrowed(text),
                };
                check_facets(simple, &text, value, None, place, report.as_deref_mut())
            }
        };
        if let (Err(_), Some(report)) = (&valid, report) {
            report(1826, self.not_a_value(ty, "union", text));
        }
        valid.map(|()| found.and_then(|(_, value)| value))
    }

    fn not_a_value(&self, ty: usize, variety: &str, text: &str) -> String {
        if self.types[ty].name.is_some() {
            let name = self.type_name(ty);
            format!("'{text}' is not a valid value of the {variety} type '{name}'.")
        } else {
            format!("'{text}' is not a valid value of the local {variety} type.")
        }
    }

    fn atomic<'a>(&self, builtin: Builtin, text: &'a str, place: Place<'a>) -> Option<Value<'a>> {
        let node = match place {
            Place::Schema(node) => node,
            Place::Element(node) | Place::Attribute(node, _) => Some(node),
        };
        let value = parse(builtin, text, |prefix| node?.lookup(prefix))?;
        let in_schema = matches!(place, Place::Schema(_));
        match (builtin, &value) {
            (Builtin::Notation, Value::Name(ns, local)) if !in_schema => {
                let ns = ns.as_deref().filter(|_| text.contains(':'));
                self.notations.get(self.symbols.name(ns, local))?;
            }
            (Builtin::Entity, _) if !in_schema => {
                let Place::Attribute(node, _) = place else {
                    return None;
                };
                let name = CString::new(text.trim_matches(is_blank)).ok()?;
                // SAFETY: the document of a live node, and a NUL-terminated string.
                unsafe {
                    let entity = xmlGetDocEntity(node.doc(), name.as_ptr().cast());
                    if entity.is_null() || (*entity).etype != UNPARSED_ENTITY {
                        return None;
                    }
                }
            }
            (Builtin::Id, _) => {
                if let Place::Attribute(node, attr) = place {
                    let name = CString::new(text.trim_matches(is_blank)).ok()?;
                    // SAFETY: a live attribute of a live document, and a NUL-terminated string,
                    // which is copied.
                    unsafe {
                        if (*attr.ptr()).atype != XML_ATTRIBUTE_ID as c_int
                            && xmlAddID(
                                ptr::null_mut(),
                                node.doc(),
                                name.as_ptr().cast(),
                                attr.ptr(),
                            )
                            .is_null()
                        {
                            return None;
                        }
                    }
                }
            }
            _ => {}
        }
        Some(value)
    }
}

/// `xmlSchemaValidateFacets`. A list has a number of `items`.
fn check_facets(
    simple: &Simple,
    text: &str,
    value: &Value<'_>,
    items: Option<usize>,
    place: Place<'_>,
    mut report: Option<&mut Report<'_>>,
) -> Result<(), Invalid> {
    let mut valid = Ok(());
    let length = || {
        items.or_else(|| match value {
            Value::Str(text) if simple.space == Space::Collapse => {
                Some(collapse(text).chars().count())
            }
            Value::Str(text) => Some(text.chars().count()),
            Value::Binary(_, octets) => Some(*octets),
            _ => None,
        })
    };
    let mut fail = |code, facet: &str, message: String| {
        if let Some(report) = &mut report {
            report(code, format!("[facet '{facet}'] {message}"));
        }
        valid = Err(Invalid);
    };
    let has_length = |length| match place {
        Place::Attribute(..) => format!("The value '{text}' has a length of '{length}'"),
        _ => format!("The value has a length of '{length}'"),
    };
    let union = matches!(simple.variety, Variety::Union(_));
    for facet in simple.facets.list.iter().filter(|_| !union) {
        match facet {
            Facet::Length(is) => match length() {
                Some(n) if n != *is => fail(
                    1830,
                    "length",
                    format!(
                        "{}; this differs from the allowed length of '{is}'.",
                        has_length(n)
                    ),
                ),
                _ => {}
            },
            Facet::MinLength(min) => match length() {
                Some(n) if n < *min => fail(
                    1831,
                    "minLength",
                    format!(
                        "{}; this underruns the allowed minimum length of '{min}'.",
                        has_length(n)
                    ),
                ),
                _ => {}
            },
            Facet::MaxLength(max) => match length() {
                Some(n) if n > *max => fail(
                    1832,
                    "maxLength",
                    format!(
                        "{}; this exceeds the allowed maximum length of '{max}'.",
                        has_length(n)
                    ),
                ),
                _ => {}
            },
            _ if items.is_some() => {}
            Facet::TotalDigits(max, shown) => {
                if value.digits().is_some_and(|(all, _)| all > *max) {
                    fail(
                        1837,
                        "totalDigits",
                        format!("The value '{text}' has more digits than are allowed ('{shown}')."),
                    );
                }
            }
            Facet::FractionDigits(max, shown) => {
                if value.digits().is_some_and(|(_, fraction)| fraction > *max) {
                    fail(1838, "fractionDigits", format!(
                        "The value '{text}' has more fractional digits than are allowed ('{shown}')."));
                }
            }
            Facet::Limit(limit, than, shown) => {
                let order = value.compare(than);
                match limit {
                    Limit::MinInclusive if !order.is_some_and(Ordering::is_ge) => fail(1833, "minInclusive",
                        format!("The value '{text}' is less than the minimum value allowed ('{shown}').")),
                    Limit::MaxInclusive if !order.is_some_and(Ordering::is_le) => fail(1834, "maxInclusive",
                        format!("The value '{text}' is greater than the maximum value allowed ('{shown}').")),
                    Limit::MinExclusive if !order.is_some_and(Ordering::is_gt) => fail(1835, "minExclusive",
                        format!("The value '{text}' must be greater than '{shown}'.")),
                    Limit::MaxExclusive if !order.is_some_and(Ordering::is_lt) => fail(1836, "maxExclusive",
                        format!("The value '{text}' must be less than '{shown}'.")),
                    _ => {}
                }
            }
        }
    }
    if let Some(values) = &simple.facets.values {
        let fits =
            |(allowed, _): &Allowed| allowed.as_ref().is_none_or(|allowed| allowed.equals(value));
        if !values.iter().any(fits) {
            let set: Vec<_> = values
                .iter()
                .map(|(_, text)| format!("'{}'", normalize(text, simple.space)))
                .collect();
            let set = set.join(", ");
            fail(
                1840,
                "enumeration",
                format!("The value '{text}' is not an element of the set {{{set}}}."),
            );
        }
    }
    let string = if let Value::Str(string) = value {
        string
    } else {
        text
    };
    for patterns in &simple.facets.patterns {
        let fits = |(regex, _): &(Option<Regex>, String)| {
            regex.as_ref().is_none_or(|regex| regex.matches(string))
        };
        if let (false, Some((_, pattern))) = (patterns.iter().any(fits), patterns.last()) {
            fail(
                1839,
                "pattern",
                format!("The value '{text}' is not accepted by the pattern '{pattern}'."),
            );
        }
    }
    valid
}
