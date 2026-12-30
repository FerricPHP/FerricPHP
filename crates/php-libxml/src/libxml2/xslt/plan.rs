// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! What the instructions of a stylesheet need each time they run, worked
//! out the first time: which instruction it is, its XPath expression
//! compiled, its names expanded, its attribute value templates taken apart,
//! and the namespaces in scope at it. libxslt keeps the like in the
//! `inst->psvi` its xsltStylePreCompute fills.
//!
//! The plans are found by the address of the instruction's node, in a table
//! that the main stylesheet owns (its `plans`), and are made while a
//! transformation runs, when the tree of the stylesheet no longer changes.
//! They hold nothing a transformation can see or change: an expression that
//! does not compile, or that 2.9.14 would stream, keeps its text alone and
//! goes the general way ([`Expr::compiled`] is None), so its errors come
//! where and when they always did.

use crate::libxml2::abi::exports_xml2::{
    eval_compiled_as, walks_as_stream, xmlXPathCastToString, xmlXPathFreeObject,
    xpath_to_object_pub, xslt_eval_expression,
};
use crate::libxml2::abi::structs::{
    _xmlNode, _xmlNs, _xmlXPathContext, _xmlXPathObject, _xsltStylesheet, _xsltTransformContext,
};
use crate::libxml2::abi::types::{xmlChar, xmlElementType};
use crate::libxml2::xml::string::xmlstr_lossy;
use crate::libxml2::xml::xpath::ast::CompiledExpr;
use crate::libxml2::xml::xpath::context::NsMap;
use crate::libxml2::xml::xpath::{self, eval};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_int, CStr};
use std::hash::{BuildHasherDefault, Hasher};
use std::ptr;
use std::rc::Rc;

/// The instructions `process_xslt_instruction` tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    ApplyTemplates,
    CallTemplate,
    ApplyImports,
    ForEach,
    ValueOf,
    CopyOf,
    Copy,
    Element,
    Attribute,
    Text,
    Comment,
    Pi,
    Number,
    Choose,
    If,
    Variable,
    Param,
    Sort,
    Message,
    Document,
    /// One that does nothing where an instruction is run: a part of another
    /// (`xsl:when`), or a top-level element.
    Ignored,
    /// Any other name.
    Unknown,
}

impl Op {
    fn from_name(name: &[u8]) -> Self {
        match name {
            b"apply-templates" => Self::ApplyTemplates,
            b"call-template" => Self::CallTemplate,
            b"apply-imports" => Self::ApplyImports,
            b"for-each" => Self::ForEach,
            b"value-of" => Self::ValueOf,
            b"copy-of" => Self::CopyOf,
            b"copy" => Self::Copy,
            b"element" => Self::Element,
            b"attribute" => Self::Attribute,
            b"text" => Self::Text,
            b"comment" => Self::Comment,
            b"processing-instruction" => Self::Pi,
            b"number" => Self::Number,
            b"choose" => Self::Choose,
            b"if" => Self::If,
            b"variable" => Self::Variable,
            b"param" => Self::Param,
            b"sort" => Self::Sort,
            b"message" => Self::Message,
            b"document" => Self::Document,
            // Only valid inside xsl:choose, xsl:call-template and
            // xsl:apply-templates, or used when an extension element is
            // unavailable.
            b"when" | b"otherwise" | b"with-param" | b"fallback"
            // Top-level elements.
            | b"output" | b"decimal-format" | b"namespace-alias" | b"attribute-set" | b"key"
            | b"strip-space" | b"preserve-space" | b"import" | b"include" | b"stylesheet"
            | b"transform" => Self::Ignored,
            _ => Self::Unknown,
        }
    }
}

/// An XPath expression of the stylesheet.
#[derive(Debug)]
pub(crate) struct Expr {
    /// Its text, NUL-terminated.
    text: Vec<u8>,
    /// Its compiled form, unless it must be evaluated from the text.
    compiled: Option<CompiledExpr>,
}

impl Expr {
    /// The expression `text`.
    pub(crate) fn new(text: &[u8]) -> Self {
        let compiled = std::str::from_utf8(text).ok().and_then(|source| {
            let compiled = xpath::compile(source)?;
            // SAFETY: a NULL context: a stylesheet's XPath context has no
            // namespaces (see xslt_eval_expression).
            let streams = !walks_as_stream(&compiled)
                && unsafe { xpath::stream::try_stream_compile(ptr::null(), source) }.is_some();
            (!streams).then_some(compiled)
        });
        Self {
            text: nul_terminated(text),
            compiled,
        }
    }

    /// The text, NUL-terminated.
    pub(crate) fn text(&self) -> *const xmlChar {
        self.text.as_ptr()
    }

    /// The value on `xp`, or NULL when the evaluation failed, which it has
    /// reported.
    ///
    /// # Safety
    ///
    /// `xp` must be a valid context; the caller frees the object.
    pub(crate) unsafe fn object(&self, xp: *mut _xmlXPathContext) -> *mut _xmlXPathObject {
        let Some(compiled) = &self.compiled else {
            return xslt_eval_expression(self.text(), xp);
        };
        let Some(mut value) = eval_compiled_as(xp, compiled, |ctx, e| eval::eval(ctx, e)) else {
            return ptr::null_mut();
        };
        xpath::sort_result(&mut value);
        xpath_to_object_pub(value)
    }

    /// The value as `boolean()` gives it, None as [`Self::object`] is NULL.
    ///
    /// # Safety
    ///
    /// `xp` must be a valid context.
    pub(crate) unsafe fn boolean(&self, xp: *mut _xmlXPathContext) -> Option<bool> {
        if let Some(compiled) = &self.compiled {
            return eval_compiled_as(xp, compiled, |ctx, e| eval::eval_bool(ctx, e));
        }
        let object = xslt_eval_expression(self.text(), xp);
        if object.is_null() {
            return None;
        }
        let holds = crate::libxml2::xslt::transform::xpath_obj_boolean(object);
        xmlXPathFreeObject(object);
        Some(holds)
    }

    /// Hand the value as `string()` gives it to `take`; None as
    /// [`Self::object`] is NULL.
    ///
    /// # Safety
    ///
    /// `xp` must be a valid context; `take` changes neither the tree the
    /// string may be borrowed from nor `xp`.
    pub(crate) unsafe fn string(
        &self,
        xp: *mut _xmlXPathContext,
        take: impl FnOnce(&[u8]),
    ) -> Option<()> {
        if let Some(compiled) = &self.compiled {
            return eval_compiled_as(xp, compiled, |ctx, e| {
                take(eval::eval_str(ctx, e)?.as_bytes());
                Ok(())
            });
        }
        let object = xslt_eval_expression(self.text(), xp);
        if object.is_null() {
            return None;
        }
        let string = xmlXPathCastToString(object);
        xmlXPathFreeObject(object);
        if !string.is_null() {
            take(CStr::from_ptr(string.cast()).to_bytes());
            crate::libxml2::abi::allocator::xmlFreeImpl(string.cast());
        }
        Some(())
    }
}

/// What an attribute value template (XSLT 1.0 §7.6.2) is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Token<'a> {
    /// Text; `{{` and `}}` are a brace.
    Text(&'a [u8]),
    /// The expression between two braces.
    Expr(&'a [u8]),
    /// A brace without its other half, and the text it stands for: with a
    /// left one, all that is left of the template.
    Unmatched(u8, &'a [u8]),
}

/// Give the tokens of `value` to `take`, until it returns false. The right
/// brace of an expression is not one in a string literal (libxslt bug
/// #539741).
pub(crate) fn scan<'a>(value: &'a [u8], mut take: impl FnMut(Token<'a>) -> bool) {
    let mut rest = value;
    while let Some(at) = rest.iter().position(|b| matches!(b, b'{' | b'}')) {
        if at > 0 && !take(Token::Text(&rest[..at])) {
            return;
        }
        rest = &rest[at..];
        let brace = rest[0];
        let (token, len) = if rest.get(1) == Some(&brace) {
            (Token::Text(&rest[..1]), 2)
        } else if brace == b'}' {
            (Token::Unmatched(brace, &rest[..1]), 1)
        } else {
            match closing_brace(rest) {
                Some(close) => (Token::Expr(&rest[1..close]), close + 1),
                None => (Token::Unmatched(brace, rest), rest.len()),
            }
        };
        rest = &rest[len..];
        if !take(token) {
            return;
        }
    }
    if !rest.is_empty() {
        take(Token::Text(rest));
    }
}

/// Where the expression that `text` starts with, after its brace, ends.
fn closing_brace(text: &[u8]) -> Option<usize> {
    let mut quote = None;
    for (i, &b) in text.iter().enumerate().skip(1) {
        match quote {
            Some(q) if q == b => quote = None,
            Some(_) => {}
            None if b == b'}' => return Some(i),
            None if matches!(b, b'\'' | b'"') => quote = Some(b),
            None => {}
        }
    }
    None
}

/// A piece of an attribute value template.
#[derive(Debug)]
pub(crate) enum Piece {
    Text(Vec<u8>),
    Expr(Expr),
    /// A brace to report as unmatched.
    Unmatched(u8),
}

/// An attribute value template taken apart.
#[derive(Debug, Default)]
pub(crate) struct Avt(pub(crate) Vec<Piece>);

impl Avt {
    /// The value of an attribute of an instruction, as templates.c
    /// xsltAttrTemplateValueProcessNode takes it apart when it runs: an
    /// unmatched brace is reported and stands for itself.
    pub(crate) fn new(value: &[u8]) -> Self {
        let mut pieces = Vec::new();
        scan(value, |token| {
            match token {
                Token::Text(text) => push_text(&mut pieces, text),
                Token::Expr(expr) => pieces.push(Piece::Expr(Expr::new(expr))),
                Token::Unmatched(brace, text) => {
                    pieces.push(Piece::Unmatched(brace));
                    push_text(&mut pieces, text);
                }
            }
            true
        });
        Self(pieces)
    }

    /// [`Self::new`] for an attribute that is a template only if there is a
    /// left brace in it (xsltEvalStaticAttrValueTemplate).
    pub(crate) fn unless_static(value: &[u8]) -> Self {
        if value.contains(&b'{') {
            Self::new(value)
        } else {
            Self(vec![Piece::Text(value.to_vec())])
        }
    }

    /// The value of an attribute of a literal result element, as attrvt.c
    /// xsltCompileAttr takes it apart when the stylesheet is compiled, which
    /// reported what is wrong with it: `{}` is nothing, and at an error the
    /// template ends, without the text since the last expression.
    pub(crate) fn literal(value: &[u8]) -> Self {
        let mut pieces = Vec::new();
        let mut text = Vec::new();
        scan(value, |token| {
            match token {
                Token::Text(t) => text.extend_from_slice(t),
                Token::Expr([]) => {}
                Token::Expr(expr) => {
                    push_text(&mut pieces, &text);
                    text.clear();
                    pieces.push(Piece::Expr(Expr::new(expr)));
                }
                Token::Unmatched(..) => {
                    text.clear();
                    return false;
                }
            }
            true
        });
        push_text(&mut pieces, &text);
        Self(pieces)
    }
}

/// Add `text` to the text the pieces end with.
fn push_text(pieces: &mut Vec<Piece>, text: &[u8]) {
    if text.is_empty() {
        return;
    }
    if let Some(Piece::Text(last)) = pieces.last_mut() {
        last.extend_from_slice(text);
    } else {
        pieces.push(Piece::Text(text.to_vec()));
    }
}

/// An expanded name: the local part, and the URI of its prefix.
#[derive(Debug, Default)]
pub(crate) struct Name {
    /// The local part, NUL-terminated.
    local: Vec<u8>,
    /// The URI, NUL-terminated.
    uri: Option<Vec<u8>>,
}

impl Name {
    /// The name with its parts NUL-terminated already.
    pub(crate) const fn from_terminated(local: Vec<u8>, uri: Option<Vec<u8>>) -> Self {
        Self { local, uri }
    }

    /// The name.
    pub(crate) fn new(local: &[u8], uri: Option<&[u8]>) -> Self {
        Self::from_terminated(nul_terminated(local), uri.map(nul_terminated))
    }

    /// The local part.
    pub(crate) fn local(&self) -> &[u8] {
        without_nul(&self.local)
    }

    /// The URI.
    pub(crate) fn uri(&self) -> Option<&[u8]> {
        self.uri.as_deref().map(without_nul)
    }

    /// The local part as a C string.
    pub(crate) fn local_ptr(&self) -> *const xmlChar {
        self.local.as_ptr()
    }

    /// The URI as a C string, or NULL.
    pub(crate) fn uri_ptr(&self) -> *const xmlChar {
        self.uri.as_ref().map_or(ptr::null(), |u| u.as_ptr())
    }
}

fn nul_terminated(bytes: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(bytes.len() + 1);
    v.extend_from_slice(bytes);
    v.push(0);
    v
}

fn without_nul(bytes: &[u8]) -> &[u8] {
    bytes.split_last().map_or(bytes, |(_, b)| b)
}

/// The plan of one node of a stylesheet: an instruction, or an attribute of
/// a literal result element. Each part is made when it is first asked for;
/// which attribute of the node it comes from follows from what the node is.
#[derive(Debug)]
pub(crate) struct Plan {
    /// The instruction, when the node is one.
    pub(crate) op: Op,
    /// The namespaces in scope at the node.
    namespaces: OnceCell<NsMap>,
    /// `select`, or `test`; None when the attribute is missing.
    expr: OnceCell<Option<Expr>>,
    /// The name of a variable, a parameter or a template, or a mode.
    name: OnceCell<Option<Name>>,
    /// The attribute value template of an attribute, or of `name`.
    avt: OnceCell<Option<Avt>>,
    /// Whether `disable-output-escaping` is `yes`, or an `xsl:element` is
    /// one to skip.
    flag: OnceCell<bool>,
}

impl Plan {
    /// The plan of `node`, with nothing worked out but the instruction.
    ///
    /// # Safety
    ///
    /// `node` must be a live node.
    unsafe fn new(node: *const _xmlNode) -> Self {
        let name = (*node).name;
        Self {
            op: if name.is_null() {
                Op::Unknown
            } else {
                Op::from_name(CStr::from_ptr(name.cast()).to_bytes())
            },
            namespaces: OnceCell::new(),
            expr: OnceCell::new(),
            name: OnceCell::new(),
            avt: OnceCell::new(),
            flag: OnceCell::new(),
        }
    }

    /// The expression, taken from the text `text` gives the first time.
    pub(crate) fn expr(&self, text: impl FnOnce() -> Option<Vec<u8>>) -> Option<&Expr> {
        self.expr
            .get_or_init(|| text().map(|t| Expr::new(&t)))
            .as_ref()
    }

    /// The name, which `name` gives the first time.
    pub(crate) fn name(&self, name: impl FnOnce() -> Option<Name>) -> Option<&Name> {
        self.name.get_or_init(name).as_ref()
    }

    /// The attribute value template, which `avt` gives the first time.
    pub(crate) fn avt(&self, avt: impl FnOnce() -> Option<Avt>) -> Option<&Avt> {
        self.avt.get_or_init(avt).as_ref()
    }

    /// The yes or no an instruction depends on, which `read` finds out the
    /// first time.
    pub(crate) fn flag(&self, read: impl FnOnce() -> bool) -> bool {
        *self.flag.get_or_init(read)
    }
}

/// The hash of a node's address: its bits, spread.
#[derive(Default)]
struct AddressHasher(u64);

impl Hasher for AddressHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_usize(usize::from(b));
        }
    }

    fn write_usize(&mut self, n: usize) {
        // The table takes its slot from the low bits and its tag from the
        // high ones.
        let h = (self.0 ^ n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 32);
    }
}

type ByAddress<T> = HashMap<usize, T, BuildHasherDefault<AddressHasher>>;

/// The plans of a stylesheet and its imports.
#[derive(Default)]
struct Plans {
    nodes: RefCell<ByAddress<Rc<Plan>>>,
    /// The namespace lists of its patterns, by the address of the list.
    lists: RefCell<ByAddress<NsMap>>,
}

/// The table of the transformation's main stylesheet, made when it is first
/// wanted; None without a stylesheet.
///
/// # Safety
///
/// `ctxt` must be NULL or a live transformation; the table lives as long as
/// its stylesheet.
unsafe fn plans<'a>(ctxt: *mut _xsltTransformContext) -> Option<&'a Plans> {
    if ctxt.is_null() || (*ctxt).style.is_null() {
        return None;
    }
    let style = (*ctxt).style;
    if (*style).plans.is_null() {
        let table = crate::libxml2::c_heap(|| Box::into_raw(Box::<Plans>::default()));
        (*style).plans = table.cast();
    }
    (*style).plans.cast::<Plans>().as_ref()
}

/// Free the plans of a stylesheet that is being freed.
///
/// # Safety
///
/// `style` must be a live stylesheet that no transformation uses.
pub(crate) unsafe fn free(style: *mut _xsltStylesheet) {
    let table = std::mem::replace(&mut (*style).plans, ptr::null_mut());
    if !table.is_null() {
        crate::libxml2::c_heap(|| drop(Box::from_raw(table.cast::<Plans>())));
    }
}

/// The plan of `node`, a node of the transformation's stylesheets.
///
/// # Safety
///
/// `ctxt` must be a live transformation; `node` a live node.
pub(crate) unsafe fn of(ctxt: *mut _xsltTransformContext, node: *const _xmlNode) -> Rc<Plan> {
    let Some(plans) = plans(ctxt) else {
        return Rc::new(Plan::new(node));
    };
    if let Some(plan) = plans.nodes.borrow().get(&(node as usize)) {
        return Rc::clone(plan);
    }
    let plan = crate::libxml2::c_heap(|| Rc::new(Plan::new(node)));
    plans
        .nodes
        .borrow_mut()
        .insert(node as usize, Rc::clone(&plan));
    plan
}

/// The namespaces in scope at `node` (2.9.14 xmlGetNsList: the declarations
/// of its element ancestors and its own, the innermost of a prefix
/// winning); the default namespace is under the empty prefix.
///
/// # Safety
///
/// `ctxt` must be a live transformation; `node` NULL or a live node of its
/// stylesheets.
pub(crate) unsafe fn namespaces(ctxt: *mut _xsltTransformContext, node: *const _xmlNode) -> NsMap {
    // The bindings are those of the nearest element that declares any: the
    // instructions below it share them.
    let mut node = node;
    while !node.is_null() && !declares(node) {
        node = (*node).parent;
    }
    if node.is_null() {
        return NsMap::new();
    }
    of(ctxt, node)
        .namespaces
        .get_or_init(|| in_scope(node))
        .clone()
}

/// Whether `node` is an element with namespace declarations.
unsafe fn declares(node: *const _xmlNode) -> bool {
    (*node).type_ == xmlElementType::XML_ELEMENT_NODE as c_int && !(*node).nsDef.is_null()
}

unsafe fn in_scope(node: *const _xmlNode) -> NsMap {
    let mut map = NsMap::new();
    let mut cur = node;
    while !cur.is_null() {
        if declares(cur) {
            let mut ns = (*cur).nsDef;
            while !ns.is_null() {
                bind(&mut map, ns, true);
                ns = (*ns).next;
            }
        }
        cur = (*cur).parent;
    }
    map
}

/// Bind the prefix of `ns` in `map` unless it is bound; a declaration of the
/// default namespace counts if `default` is set.
unsafe fn bind(map: &mut NsMap, ns: *const _xmlNs, default: bool) {
    if (*ns).href.is_null() || ((*ns).prefix.is_null() && !default) {
        return;
    }
    let prefix = if (*ns).prefix.is_null() {
        "".into()
    } else {
        xmlstr_lossy((*ns).prefix)
    };
    if !map.contains_key(&prefix) {
        map.insert(prefix.into_owned(), xmlstr_lossy((*ns).href).into_owned());
    }
}

/// The namespaces of a list as xmlGetNsList gives it, which a pattern of the
/// stylesheet owns.
///
/// # Safety
///
/// `ctxt` must be a live transformation; `list` NULL or an array of `len`
/// pointers to live namespaces, or NULL ones.
pub(crate) unsafe fn listed_namespaces(
    ctxt: *mut _xsltTransformContext,
    list: *mut *mut _xmlNs,
    len: c_int,
) -> NsMap {
    let len = usize::try_from(len).unwrap_or(0);
    if list.is_null() || len == 0 {
        return NsMap::new();
    }
    let read = || {
        let mut map = NsMap::new();
        for &ns in std::slice::from_raw_parts(list, len) {
            if !ns.is_null() {
                bind(&mut map, ns, false);
            }
        }
        map
    };
    let Some(plans) = plans(ctxt) else {
        return read();
    };
    let mut lists = plans.lists.borrow_mut();
    lists.entry(list as usize).or_insert_with(read).clone()
}

/// `inner`, and those of `outer` whose prefixes it does not bind.
pub(crate) fn overlay(inner: NsMap, outer: &NsMap) -> NsMap {
    let mut map = inner;
    if map.is_empty() {
        return outer.clone();
    }
    for (prefix, uri) in outer.iter() {
        if !map.contains_key(prefix) {
            map.insert(prefix.to_owned(), uri.to_owned());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(avt: &Avt) -> Vec<String> {
        avt.0
            .iter()
            .map(|p| match p {
                Piece::Text(t) => format!("T:{}", String::from_utf8_lossy(t)),
                Piece::Expr(e) => format!("E:{}", String::from_utf8_lossy(without_nul(&e.text))),
                Piece::Unmatched(b) => format!("!{}", char::from(*b)),
            })
            .collect()
    }

    #[test]
    fn templates_of_instructions() {
        let pieces = |value: &str| pieces(&Avt::new(value.as_bytes()));
        assert_eq!(pieces(""), Vec::<String>::new());
        assert_eq!(pieces("a"), ["T:a"]);
        assert_eq!(pieces("a{b}c"), ["T:a", "E:b", "T:c"]);
        assert_eq!(pieces("{b}{c}"), ["E:b", "E:c"]);
        assert_eq!(pieces("{{b}}"), ["T:{b}"]);
        assert_eq!(pieces("{'}'}\"{\"}\"}"), ["E:'}'", "T:\"", "E:\"}\""]);
        assert_eq!(pieces("a}b{c"), ["T:a", "!}", "T:}b", "!{", "T:{c"]);
        assert_eq!(pieces("{}"), ["E:"]);
        assert_eq!(pieces("e{a}}x}"), ["T:e", "E:a", "!}", "T:}x", "!}", "T:}"]);
        assert_eq!(pieces("{{}"), ["T:{", "!}", "T:}"]);
        assert_eq!(pieces("{'a}"), ["!{", "T:{'a}"]);
    }

    #[test]
    fn templates_of_literal_result_elements() {
        let pieces = |value: &str| pieces(&Avt::literal(value.as_bytes()));
        assert_eq!(pieces("a{b}c"), ["T:a", "E:b", "T:c"]);
        assert_eq!(pieces("a{}b"), ["T:ab"]);
        assert_eq!(pieces("{}"), Vec::<String>::new());
        assert_eq!(pieces("x{a}y}z"), ["T:x", "E:a"]);
        assert_eq!(pieces("}{a}"), Vec::<String>::new());
    }

    #[test]
    fn a_static_value_is_as_written() {
        let pieces = |value: &str| pieces(&Avt::unless_static(value.as_bytes()));
        assert_eq!(pieces("a}}"), ["T:a}}"]);
        assert_eq!(pieces(""), ["T:"]);
        assert_eq!(pieces("a}}{b}"), ["T:a}", "E:b"]);
    }

    #[test]
    fn expressions_that_stream_or_fail_keep_their_text() {
        assert!(Expr::new(b"@a").compiled.is_some());
        assert!(Expr::new(b"a/b").compiled.is_some());
        assert!(Expr::new(b"a/").compiled.is_none());
        assert!(Expr::new(b"").compiled.is_none());
        assert!(Expr::new(b"'\xff'").compiled.is_none());
    }

    #[test]
    fn inner_bindings_win() {
        let mut inner = NsMap::new();
        inner.insert("a".into(), "1".into());
        let mut outer = NsMap::new();
        outer.insert("a".into(), "2".into());
        outer.insert("b".into(), "3".into());
        let map = overlay(inner.clone(), &outer);
        assert_eq!((map.get("a"), map.get("b")), (Some("1"), Some("3")));
        assert!(overlay(NsMap::new(), &outer).is_same(&outer));
        assert!(overlay(inner.clone(), &NsMap::new()).is_same(&inner));
    }

    #[test]
    fn names_drop_their_terminators() {
        let name = Name::new(b"a", Some(b"u"));
        assert_eq!((name.local(), name.uri()), (&b"a"[..], Some(&b"u"[..])));
        assert_eq!(Op::from_name(b"when"), Op::Ignored);
        assert_eq!(Op::from_name(b"wen"), Op::Unknown);
    }
}
