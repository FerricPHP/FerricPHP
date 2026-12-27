// Derived from libxslt 1.1.45 pattern.c. Similarity metric to original: 45%
// Through libxml-rs 0.1.0-alpha.60 src/xslt/patterns/mod.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT patterns, as libxslt pattern.c has them: the compiler of `match`,
//! `count` and `from` patterns into step programs, the interpreter of those
//! programs, and the template tables of a stylesheet, which
//! `xsltAddTemplate` fills and `xsltGetTemplate` searches.
//!
//! A pattern is split at its top-level `|` into alternatives, each compiled
//! on its own into an `_xsltCompMatch`: the steps are produced left to right
//! by a recursive-descent parser of XSLT 1.0 §5.2's grammar, then reversed,
//! so that matching starts at the node and walks up. A predicate is kept as
//! the XPath expression it is, compiled once, and evaluated with the node's
//! position among the siblings that pass the step before it. A step with two
//! predicates, which the position rule cannot handle, makes the alternative
//! "direct": it is evaluated as `//pattern` and the node looked up in the
//! result, which is kept per transformation and document.
//!
//! Each alternative has a default priority (XSLT 1.0 §5.5) unless the
//! template gives one. `xsltAddTemplate` files the alternatives of a
//! template under the name their last step tests, in `templatesHash`, or in
//! one of the lists by node type, each list sorted by priority with later
//! templates first among equals. `xsltGetTemplate` walks the stylesheets in
//! import-precedence order (`xsltNextImport`), and in each takes the best of
//! the name list, the type list, the element list (for documents, text,
//! comments and PIs) and the key list.

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::exports_xml2::{
    xmlGetID, xmlGetNsList, xmlHashAddEntry2, xmlHashAddEntry3, xmlHashCreate, xmlHashFree,
    xmlHashLookup2, xmlHashLookup3, xmlHashUpdateEntry3, xmlSearchNs, xmlXPathEval,
    xmlXPathFreeCompExpr, xmlXPathFreeObject,
};
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType;
use crate::libxml2::abi::types::*;
use crate::libxml2::xslt::errors::{generic_error_msg, transform_error_msg};
use std::cell::RefCell;
use std::collections::HashMap;
use std::os::raw::{c_int, c_uint, c_void};
use std::ptr;

/// XSLT_PAT_NO_PRIORITY (xsltInternals.h): the priority of a template
/// without a `priority` attribute.
pub const XSLT_PAT_NO_PRIORITY: f32 = -12_345_789.0;

const ELEMENT: c_int = xmlElementType::XML_ELEMENT_NODE as c_int;
const ATTRIBUTE: c_int = xmlElementType::XML_ATTRIBUTE_NODE as c_int;
const TEXT: c_int = xmlElementType::XML_TEXT_NODE as c_int;
const CDATA: c_int = xmlElementType::XML_CDATA_SECTION_NODE as c_int;
const PI: c_int = xmlElementType::XML_PI_NODE as c_int;
const COMMENT: c_int = xmlElementType::XML_COMMENT_NODE as c_int;
const DOCUMENT: c_int = xmlElementType::XML_DOCUMENT_NODE as c_int;
const HTML_DOCUMENT: c_int = xmlElementType::XML_HTML_DOCUMENT_NODE as c_int;
const NAMESPACE: c_int = xmlElementType::XML_NAMESPACE_DECL as c_int;

/// `XSLT_STATE_STOPPED` (xsltInternals.h).
const XSLT_STATE_STOPPED: c_int = 2;

/// `xsltOp` (pattern.c).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(i32)]
enum Op {
    End = 0,
    Root,
    Elem,
    Attr,
    Parent,
    Ancestor,
    Id,
    Key,
    Ns,
    All,
    Pi,
    Comment,
    Text,
    Node,
    Predicate,
}

/// `xsltAxis` (pattern.c): none, `child::` or `attribute::`/`@`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    None,
    Child,
    Attribute,
}

/// A string a step owns, NUL-terminated so it passes as an `xmlChar *`.
type XStr = Box<[u8]>;

fn xstr(bytes: &[u8]) -> XStr {
    let mut v = Vec::with_capacity(bytes.len() + 1);
    v.extend_from_slice(bytes);
    v.push(0);
    v.into_boxed_slice()
}

/// The bytes of `s` without its NUL.
fn text(s: &XStr) -> &[u8] {
    &s[..s.len() - 1]
}

/// `s` as a C string, or NULL.
fn cptr(s: Option<&XStr>) -> *const xmlChar {
    s.map_or(ptr::null(), |s| s.as_ptr())
}

/// The bytes of a C string, NULL giving none.
unsafe fn cbytes<'a>(s: *const xmlChar) -> &'a [u8] {
    if s.is_null() {
        &[]
    } else {
        std::ffi::CStr::from_ptr(s.cast()).to_bytes()
    }
}

/// xmlStrEqual(s, other) for a step string that is set: `other` NULL is
/// unequal. Reads `other` no further than its NUL.
unsafe fn str_eq(s: &XStr, other: *const xmlChar) -> bool {
    if other.is_null() {
        return false;
    }
    for (i, &c) in s.iter().enumerate() {
        if *other.add(i) != c {
            return false;
        }
    }
    true
}

/// `xsltStepOp` (pattern.c), without the extras of the position cache,
/// which recomputation makes unnecessary.
struct StepOp {
    op: Op,
    value: Option<XStr>,
    value2: Option<XStr>,
    value3: Option<XStr>,
    /// The compiled predicate (an `xmlXPathCompExprPtr`), or NULL.
    comp: *mut c_void,
}

impl Drop for StepOp {
    fn drop(&mut self) {
        if !self.comp.is_null() {
            // SAFETY: the expression was compiled for this step alone.
            unsafe { xmlXPathFreeCompExpr(self.comp) };
        }
    }
}

/// `struct _xsltCompMatch` (pattern.c): one alternative of a compiled
/// pattern; `next` links the alternatives, and later the entries of a
/// template list. Opaque to C callers.
pub struct _xsltCompMatch {
    next: *mut _xsltCompMatch,
    priority: f32,
    /// The alternative's text, `//` prefixed in direct mode.
    pattern: XStr,
    mode: Option<XStr>,
    mode_uri: Option<XStr>,
    template: *mut _xsltTemplate,
    /// The element the pattern is in (the instruction while matching).
    node: *mut _xmlNode,
    direct: bool,
    /// The namespaces in scope at `node` (xmlGetNsList), or NULL.
    ns_list: *mut *mut _xmlNs,
    ns_nr: c_int,
    steps: Vec<StepOp>,
}

impl Drop for _xsltCompMatch {
    fn drop(&mut self) {
        if !self.ns_list.is_null() {
            // SAFETY: xmlGetNsList gave the array, the namespaces are the
            // document's.
            unsafe { xmlFreeImpl(self.ns_list.cast()) };
        }
    }
}

/// `xsltCompMatchPtr`.
pub type xsltCompMatchPtr = *mut _xsltCompMatch;

// ── Type functions ───────────────────────────────────────────────────────

/// `xsltFreeCompMatchList` (pattern.c): free a compiled pattern and the
/// alternatives (or list entries) linked to it.
///
/// # Safety
///
/// `comp` is NULL or a list this module made and nothing else frees.
#[no_mangle]
pub unsafe extern "C" fn xsltFreeCompMatchList(comp: xsltCompMatchPtr) {
    let mut comp = comp;
    while !comp.is_null() {
        let cur = comp;
        comp = (*comp).next;
        drop(Box::from_raw(cur));
    }
}

/// `xsltFreeCompMatchListEntry` (pattern.c): the deallocator of the
/// template hash.
unsafe extern "C" fn free_comp_match_list_entry(payload: *mut c_void, _name: *mut xmlChar) {
    xsltFreeCompMatchList(payload.cast());
}

// ── The parser ───────────────────────────────────────────────────────────

fn is_blank(c: u8) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0a | 0x0d)
}

/// `xsltGetUTF8CharZ` (xsltutils.c) at `i` of a NUL-terminated buffer:
/// the character and its length, or (-1, 0) for a malformed sequence.
fn utf8_char_z(s: &[u8], i: usize) -> (i32, usize) {
    let at = |k: usize| u32::from(s.get(i + k).copied().unwrap_or(0));
    let c = at(0);
    if c & 0x80 == 0 {
        #[allow(clippy::cast_possible_wrap)]
        return (c as i32, 1);
    }
    if at(1) & 0xc0 != 0x80 {
        return (-1, 0);
    }
    let (v, len) = if c & 0xe0 == 0xe0 {
        if at(2) & 0xc0 != 0x80 {
            return (-1, 0);
        }
        if c & 0xf0 == 0xf0 {
            if c & 0xf8 != 0xf0 || at(3) & 0xc0 != 0x80 {
                return (-1, 0);
            }
            (
                ((c & 0x7) << 18) | ((at(1) & 0x3f) << 12) | ((at(2) & 0x3f) << 6) | (at(3) & 0x3f),
                4,
            )
        } else {
            (
                ((c & 0xf) << 12) | ((at(1) & 0x3f) << 6) | (at(2) & 0x3f),
                3,
            )
        }
    } else {
        (((c & 0x1f) << 6) | (at(1) & 0x3f), 2)
    };
    #[allow(clippy::cast_possible_wrap)]
    (v as i32, len)
}

/// A chvalid.h class test of a decoded character; -1 is in none.
fn is_class(v: i32, f: unsafe extern "C" fn(c_uint) -> c_int) -> bool {
    // SAFETY: the chvalid tests read nothing but their argument.
    v >= 0 && unsafe { f(v.unsigned_abs()) } != 0
}

fn is_char(v: i32) -> bool {
    is_class(v, crate::libxml2::xml::chvalid::xmlIsChar)
}

/// `xmlIsBaseCharQ || xmlIsIdeographicQ`.
fn is_letter(v: i32) -> bool {
    is_class(v, crate::libxml2::xml::chvalid::xmlIsBaseChar)
        || is_class(v, crate::libxml2::xml::chvalid::xmlIsIdeographic)
}

/// A compile error of the pattern grammar: xsltTransformError(NULL, NULL,
/// NULL, msg).
fn parse_error(msg: &[u8]) {
    transform_error_msg(ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), msg);
}

/// Compile a predicate or key expression as xsltXPathCompileFlags does:
/// with `XML_XPATH_NOVAR` when `novar`, its error reported on the generic
/// channel and NULL given back on failure.
///
/// # Safety
///
/// `expr` is NUL-terminated.
pub(crate) unsafe fn xpath_compile_flags(expr: *const xmlChar, novar: bool) -> *mut c_void {
    let text = String::from_utf8_lossy(cbytes(expr));
    match crate::libxml2::abi::exports_xml2::xpath_compile_store_flags(&text, novar) {
        Ok(comp) => comp,
        Err(e) => {
            let (_, msg) =
                crate::libxml2::xml::xpath::exports::compile_error_code_message(e.error_code);
            crate::libxml2::xslt::compiler::report_xpath_compile_error(msg);
            ptr::null_mut()
        }
    }
}

/// `xsltParserContext` (pattern.c), with the steps and priority of the
/// alternative being compiled.
struct Parser {
    style: *mut _xsltStylesheet,
    doc: *mut _xmlDoc,
    elem: *mut _xmlNode,
    /// The alternative, NUL-terminated.
    base: Vec<u8>,
    cur: usize,
    error: bool,
    steps: Vec<StepOp>,
    priority: f32,
}

impl Parser {
    fn cur(&self) -> u8 {
        self.base.get(self.cur).copied().unwrap_or(0)
    }

    fn nxt(&self, n: usize) -> u8 {
        self.base.get(self.cur + n).copied().unwrap_or(0)
    }

    fn next(&mut self) {
        if self.cur() != 0 {
            self.cur += 1;
        }
    }

    fn skip_blanks(&mut self) {
        while is_blank(self.cur()) {
            self.next();
        }
    }

    /// `xsltCompMatchAdd` (pattern.c): append a step; a predicate is
    /// compiled now, and one that does not compile is a stylesheet error
    /// that leaves the step without an expression.
    unsafe fn push(&mut self, op: Op, value: Option<XStr>, value2: Option<XStr>, novar: bool) {
        let mut comp = ptr::null_mut();
        if op == Op::Predicate {
            comp = xpath_compile_flags(cptr(value.as_ref()), novar);
            if comp.is_null() {
                transform_error_msg(
                    ptr::null_mut(),
                    self.style,
                    self.elem,
                    b"Failed to compile predicate\n",
                );
                if !self.style.is_null() {
                    (*self.style).errors += 1;
                }
            }
        }
        self.steps.push(StepOp {
            op,
            value,
            value2,
            value3: None,
            comp,
        });
    }

    /// `xsltSwapTopCompMatch` (pattern.c).
    fn swap(&mut self) {
        let n = self.steps.len();
        if n > 1 {
            self.steps.swap(n - 2, n - 1);
        }
    }

    /// `xsltScanLiteral` (pattern.c).
    fn scan_literal(&mut self) -> Option<XStr> {
        self.skip_blanks();
        let quote = self.cur();
        if quote != b'"' && quote != b'\'' {
            self.error = true;
            return None;
        }
        self.next();
        let q = self.cur;
        let mut cur = q;
        let (mut val, mut len) = utf8_char_z(&self.base, cur);
        while is_char(val) && val != i32::from(quote) {
            cur += len;
            (val, len) = utf8_char_z(&self.base, cur);
        }
        if !is_char(val) {
            self.error = true;
            return None;
        }
        let ret = xstr(&self.base[q..cur]);
        self.cur = cur + len;
        Some(ret)
    }

    /// `xsltScanNCName` (pattern.c).
    fn scan_ncname(&mut self) -> Option<XStr> {
        self.skip_blanks();
        let q = self.cur;
        let mut cur = q;
        let (mut val, mut len) = utf8_char_z(&self.base, cur);
        if !is_letter(val) && val != i32::from(b'_') {
            return None;
        }
        while is_letter(val)
            || is_class(val, crate::libxml2::xml::chvalid::xmlIsDigit)
            || val == i32::from(b'.')
            || val == i32::from(b'-')
            || val == i32::from(b'_')
            || is_class(val, crate::libxml2::xml::chvalid::xmlIsCombining)
            || is_class(val, crate::libxml2::xml::chvalid::xmlIsExtender)
        {
            cur += len;
            (val, len) = utf8_char_z(&self.base, cur);
        }
        let ret = xstr(&self.base[q..cur]);
        self.cur = cur;
        Some(ret)
    }

    /// `)` closing a node type test, then the step.
    unsafe fn node_type_end(&mut self, op: Op, novar: bool) {
        self.next();
        self.skip_blanks();
        if self.cur() != b')' {
            parse_error(b"xsltCompileIdKeyPattern : ) expected\n");
            self.error = true;
            return;
        }
        self.next();
        self.push(op, None, None, novar);
    }

    /// `xsltCompileIdKeyPattern` (pattern.c): `id(Literal)`,
    /// `key(Literal, Literal)` where `aid`, and the node type tests.
    unsafe fn compile_id_key_pattern(&mut self, name: &XStr, aid: bool, novar: bool, axis: Axis) {
        if self.cur() != b'(' {
            parse_error(b"xsltCompileIdKeyPattern : ( expected\n");
            self.error = true;
            return;
        }
        let name = text(name);
        if aid && (name == b"id" || name == b"key") {
            if axis != Axis::None {
                parse_error(b"xsltCompileIdKeyPattern : NodeTest expected\n");
                self.error = true;
                return;
            }
            self.next();
            self.skip_blanks();
            let lit = self.scan_literal();
            if self.error {
                parse_error(b"xsltCompileIdKeyPattern : Literal expected\n");
                return;
            }
            self.skip_blanks();
            let mut lit2 = None;
            if name == b"key" {
                if self.cur() != b',' {
                    parse_error(b"xsltCompileIdKeyPattern : , expected\n");
                    self.error = true;
                    return;
                }
                self.next();
                self.skip_blanks();
                lit2 = self.scan_literal();
                if self.error {
                    parse_error(b"xsltCompileIdKeyPattern : Literal expected\n");
                    return;
                }
                self.skip_blanks();
            }
            if self.cur() != b')' {
                parse_error(b"xsltCompileIdKeyPattern : ) expected\n");
                self.error = true;
                return;
            }
            self.next();
            let op = if name == b"key" { Op::Key } else { Op::Id };
            self.push(op, lit, lit2, novar);
        } else if name == b"processing-instruction" {
            self.next();
            self.skip_blanks();
            let mut lit = None;
            if self.cur() != b')' {
                lit = self.scan_literal();
                if self.error {
                    parse_error(b"xsltCompileIdKeyPattern : Literal expected\n");
                    return;
                }
                self.skip_blanks();
                if self.cur() != b')' {
                    parse_error(b"xsltCompileIdKeyPattern : ) expected\n");
                    self.error = true;
                    return;
                }
            }
            self.next();
            self.push(Op::Pi, lit, None, novar);
        } else if name == b"text" {
            self.node_type_end(Op::Text, novar);
        } else if name == b"comment" {
            self.node_type_end(Op::Comment, novar);
        } else if name == b"node" {
            let op = if axis == Axis::Attribute {
                Op::Attr
            } else {
                Op::Node
            };
            self.node_type_end(op, novar);
        } else if aid {
            parse_error(b"xsltCompileIdKeyPattern : expecting 'key' or 'id' or node type\n");
            self.error = true;
        } else {
            parse_error(b"xsltCompileIdKeyPattern : node type\n");
            self.error = true;
        }
    }

    /// `xsltCompileStepPattern` (pattern.c): an axis, a node test and its
    /// predicates; `token` is a name the caller has scanned already.
    unsafe fn compile_step_pattern(&mut self, token: Option<XStr>, novar: bool) {
        let mut token = token;
        let mut axis = Axis::None;
        self.skip_blanks();
        if token.is_none() && self.cur() == b'@' {
            self.next();
            axis = Axis::Attribute;
        }
        loop {
            if token.is_none() {
                token = self.scan_ncname();
            }
            let Some(tok) = token.take() else {
                if self.cur() == b'*' {
                    self.next();
                    let op = if axis == Axis::Attribute {
                        Op::Attr
                    } else {
                        Op::All
                    };
                    self.push(op, None, None, novar);
                    break;
                }
                parse_error(b"xsltCompileStepPattern : Name expected\n");
                self.error = true;
                return;
            };
            self.skip_blanks();
            if self.cur() == b'(' {
                self.compile_id_key_pattern(&tok, false, novar, axis);
                if self.error {
                    return;
                }
            } else if self.cur() == b':' {
                self.next();
                if self.cur() != b':' {
                    // A namespace test, `prefix:name` or `prefix:*`.
                    let prefix = tok;
                    let local = self.scan_ncname();
                    let ns = xmlSearchNs(self.doc, self.elem, prefix.as_ptr());
                    if ns.is_null() {
                        let mut m =
                            b"xsltCompileStepPattern : no namespace bound to prefix ".to_vec();
                        m.extend_from_slice(text(&prefix));
                        m.push(b'\n');
                        parse_error(&m);
                        self.error = true;
                        return;
                    }
                    let url = (!(*ns).href.is_null()).then(|| xstr(cbytes((*ns).href)));
                    match local {
                        None => {
                            if self.cur() != b'*' {
                                parse_error(b"xsltCompileStepPattern : Name expected\n");
                                self.error = true;
                                return;
                            }
                            self.next();
                            if axis == Axis::Attribute {
                                self.push(Op::Attr, None, url, novar);
                            } else {
                                self.push(Op::Ns, url, None, novar);
                            }
                        }
                        Some(local) => {
                            let op = if axis == Axis::Attribute {
                                Op::Attr
                            } else {
                                Op::Elem
                            };
                            self.push(op, Some(local), url, novar);
                        }
                    }
                } else {
                    // An axis, `child::` or `attribute::`.
                    if axis != Axis::None {
                        parse_error(b"xsltCompileStepPattern : NodeTest expected\n");
                        self.error = true;
                        return;
                    }
                    self.next();
                    axis = match text(&tok) {
                        b"child" => Axis::Child,
                        b"attribute" => Axis::Attribute,
                        _ => {
                            parse_error(
                                b"xsltCompileStepPattern : 'child' or 'attribute' expected\n",
                            );
                            self.error = true;
                            return;
                        }
                    };
                    self.skip_blanks();
                    token = self.scan_ncname();
                    continue;
                }
            } else {
                // xsltGetQNameURI(ctxt->elem, &token): the name has no
                // prefix, so no URI, but there must be an element.
                if self.elem.is_null() {
                    let mut m = b"QName: no element for namespace lookup ".to_vec();
                    m.extend_from_slice(text(&tok));
                    m.push(b'\n');
                    generic_error_msg(&m);
                    self.error = true;
                    return;
                }
                let op = if axis == Axis::Attribute {
                    Op::Attr
                } else {
                    Op::Elem
                };
                self.push(op, Some(tok), None, novar);
            }
            break;
        }
        // The predicates.
        self.skip_blanks();
        let mut level = 0;
        while self.cur() == b'[' {
            level += 1;
            self.next();
            let q = self.cur;
            while self.cur() != 0 {
                match self.cur() {
                    b'[' => level += 1,
                    b']' => {
                        level -= 1;
                        if level == 0 {
                            break;
                        }
                    }
                    quote @ (b'"' | b'\'') => {
                        self.next();
                        while self.cur() != 0 && self.cur() != quote {
                            self.next();
                        }
                    }
                    _ => {}
                }
                self.next();
            }
            if self.cur() == 0 {
                parse_error(b"xsltCompileStepPattern : ']' expected\n");
                self.error = true;
                return;
            }
            let ret = xstr(&self.base[q..self.cur]);
            self.push(Op::Predicate, Some(ret), None, novar);
            // The predicate goes below the step it filters.
            self.swap();
            self.next();
            self.skip_blanks();
        }
    }

    /// `xsltCompileRelativePathPattern` (pattern.c): steps joined by `/`
    /// and `//`.
    unsafe fn compile_relative_path_pattern(&mut self, token: Option<XStr>, novar: bool) {
        self.compile_step_pattern(token, novar);
        if self.error {
            return;
        }
        self.skip_blanks();
        while self.cur() != 0 && self.cur() != b'|' {
            if self.cur() == b'/' && self.nxt(1) == b'/' {
                self.push(Op::Ancestor, None, None, novar);
                self.next();
                self.next();
                self.skip_blanks();
                self.compile_step_pattern(None, novar);
            } else if self.cur() == b'/' {
                self.push(Op::Parent, None, None, novar);
                self.next();
                self.skip_blanks();
                self.compile_step_pattern(None, novar);
            } else {
                self.error = true;
            }
            if self.error {
                return;
            }
            self.skip_blanks();
        }
    }

    /// `xsltCompileLocationPathPattern` (pattern.c): `/`, `//`, `id()` or
    /// `key()` first, or a relative path.
    unsafe fn compile_location_path_pattern(&mut self, novar: bool) {
        self.skip_blanks();
        if self.cur() == b'/' && self.nxt(1) == b'/' {
            // Reversed, a leading `//` can go; it is not priority 0.
            self.next();
            self.next();
            self.priority = 0.5;
            self.compile_relative_path_pattern(None, novar);
        } else if self.cur() == b'/' {
            self.next();
            self.skip_blanks();
            self.push(Op::Root, None, None, novar);
            if self.cur() != 0 && self.cur() != b'|' {
                self.push(Op::Parent, None, None, novar);
                self.compile_relative_path_pattern(None, novar);
            }
        } else if self.cur() == b'*' || self.cur() == b'@' {
            self.compile_relative_path_pattern(None, novar);
        } else {
            let Some(name) = self.scan_ncname() else {
                parse_error(b"xsltCompileLocationPathPattern : Name expected\n");
                self.error = true;
                return;
            };
            self.skip_blanks();
            if self.cur() == b'('
                && crate::libxml2::xml::xpath::exports::xmlXPathIsNodeType(name.as_ptr()) == 0
            {
                self.compile_id_key_pattern(&name, true, novar, Axis::None);
                if self.error {
                    return;
                }
                if self.cur() == b'/' && self.nxt(1) == b'/' {
                    self.push(Op::Ancestor, None, None, novar);
                    self.next();
                    self.next();
                    self.skip_blanks();
                    self.compile_relative_path_pattern(None, novar);
                } else if self.cur() == b'/' {
                    self.push(Op::Parent, None, None, novar);
                    self.next();
                    self.skip_blanks();
                    self.compile_relative_path_pattern(None, novar);
                }
                return;
            }
            self.compile_relative_path_pattern(Some(name), novar);
        }
    }
}

/// The default priority of a compiled alternative (pattern.c
/// xsltCompilePatternInternal), when its parse did not set one.
fn default_priority(steps: &[StepOp]) -> f32 {
    let (Some(first), Some(second)) = (steps.first(), steps.get(1)) else {
        return 0.5;
    };
    if second.op != Op::End {
        return 0.5;
    }
    match first.op {
        Op::Elem | Op::Attr | Op::Pi if first.value.is_some() => 0.0,
        Op::Attr if first.value2.is_some() => -0.25,
        Op::Ns if first.value.is_some() => -0.25,
        Op::Attr => -0.5,
        Op::Pi | Op::Text | Op::All | Op::Node | Op::Comment => -0.5,
        _ => 0.5,
    }
}

/// `xsltCompilePatternInternal` (pattern.c): compile each `|` alternative
/// of `pattern`, giving the list, or NULL with the error reported.
/// `novar` forbids variables in predicates (template patterns).
///
/// # Safety
///
/// `pattern` is NULL or NUL-terminated; `doc`, `node` and `style` are NULL
/// or valid.
unsafe fn compile_pattern_internal(
    pattern: *const xmlChar,
    doc: *mut _xmlDoc,
    node: *mut _xmlNode,
    style: *mut _xsltStylesheet,
    novar: bool,
) -> xsltCompMatchPtr {
    if pattern.is_null() {
        transform_error_msg(
            ptr::null_mut(),
            ptr::null_mut(),
            node,
            b"xsltCompilePattern : NULL pattern\n",
        );
        return ptr::null_mut();
    }
    let pat = cbytes(pattern);
    let at = |k: usize| pat.get(k).copied().unwrap_or(0);
    let mut first: xsltCompMatchPtr = ptr::null_mut();
    let mut previous: xsltCompMatchPtr = ptr::null_mut();
    let mut current = 0;
    let mut end = 0;
    while at(current) != 0 {
        let start = current;
        while is_blank(at(current)) {
            current += 1;
        }
        end = current;
        let mut level = 0;
        while at(end) != 0 && (at(end) != b'|' || level != 0) {
            match at(end) {
                b'[' => level += 1,
                b']' => level -= 1,
                quote @ (b'\'' | b'"') => {
                    end += 1;
                    while at(end) != 0 && at(end) != quote {
                        end += 1;
                    }
                }
                _ => {}
            }
            if at(end) == 0 {
                break;
            }
            end += 1;
        }
        if current == end {
            transform_error_msg(
                ptr::null_mut(),
                ptr::null_mut(),
                node,
                b"xsltCompilePattern : NULL pattern\n",
            );
            xsltFreeCompMatchList(first);
            return ptr::null_mut();
        }
        let ns_list = xmlGetNsList(doc, node);
        let mut ns_nr = 0;
        if !ns_list.is_null() {
            while !(*ns_list.add(ns_nr)).is_null() {
                ns_nr += 1;
            }
        }
        let mut base = pat[start..end].to_vec();
        base.push(0);
        let element = Box::into_raw(Box::new(_xsltCompMatch {
            next: ptr::null_mut(),
            priority: 0.0,
            pattern: base.clone().into_boxed_slice(),
            mode: None,
            mode_uri: None,
            template: ptr::null_mut(),
            node,
            direct: false,
            ns_list,
            ns_nr: c_int::try_from(ns_nr).unwrap_or(c_int::MAX),
            steps: Vec::new(),
        }));
        if first.is_null() {
            first = element;
        } else if !previous.is_null() {
            (*previous).next = element;
        }
        previous = element;
        let mut parser = Parser {
            style,
            doc,
            elem: node,
            base,
            cur: current - start,
            error: false,
            steps: Vec::with_capacity(10),
            priority: 0.0,
        };
        parser.compile_location_path_pattern(novar);
        let element = &mut *element;
        element.steps = std::mem::take(&mut parser.steps);
        element.priority = parser.priority;
        if parser.error {
            let mut m = b"xsltCompilePattern : failed to compile '".to_vec();
            m.extend_from_slice(text(&element.pattern));
            m.extend_from_slice(b"'\n");
            transform_error_msg(ptr::null_mut(), style, node, &m);
            if !style.is_null() {
                (*style).errors += 1;
            }
            xsltFreeCompMatchList(first);
            return ptr::null_mut();
        }
        // xsltReverseCompMatch: reversed for matching from the node up.
        element.steps.reverse();
        element.steps.push(StepOp {
            op: Op::End,
            value: None,
            value2: None,
            value3: None,
            comp: ptr::null_mut(),
        });
        // Two predicates in a row are evaluated directly.
        if element
            .steps
            .windows(2)
            .any(|w| w[0].op == Op::Predicate && w[1].op == Op::Predicate)
        {
            element.direct = true;
            if element.pattern.first() != Some(&b'/') {
                let mut query = b"//".to_vec();
                query.extend_from_slice(&element.pattern);
                element.pattern = query.into_boxed_slice();
            }
        }
        if element.priority == 0.0 {
            element.priority = default_priority(&element.steps);
        }
        if at(end) == b'|' {
            end += 1;
        }
        current = end;
    }
    if end == 0 {
        transform_error_msg(
            ptr::null_mut(),
            style,
            node,
            b"xsltCompilePattern : NULL pattern\n",
        );
        if !style.is_null() {
            (*style).errors += 1;
        }
        xsltFreeCompMatchList(first);
        return ptr::null_mut();
    }
    first
}

/// `xsltCompilePattern` (pattern.c): compile `pattern`, which may contain
/// variables, into a list for xsltTestCompMatchList.
///
/// # Safety
///
/// `pattern` is NULL or NUL-terminated; the other pointers are NULL or
/// valid.
#[no_mangle]
pub unsafe extern "C" fn xsltCompilePattern(
    pattern: *const xmlChar,
    doc: *mut _xmlDoc,
    node: *mut _xmlNode,
    style: *mut _xsltStylesheet,
    runtime: *mut _xsltTransformContext,
) -> xsltCompMatchPtr {
    let _ = runtime;
    compile_pattern_internal(pattern, doc, node, style, false)
}

// ── The interpreter ──────────────────────────────────────────────────────

/// Whether `node` is a document or namespace node, which have no parent
/// to step to.
unsafe fn is_doc_or_ns(node: *mut _xmlNode) -> bool {
    matches!((*node).type_, DOCUMENT | HTML_DOCUMENT | NAMESPACE)
}

/// The namespace URI test of an element step: no namespace needs no URI,
/// a namespace with a URI needs that URI.
unsafe fn elem_ns_matches(node: *mut _xmlNode, uri: Option<&XStr>) -> bool {
    let ns = (*node).ns;
    if ns.is_null() {
        uri.is_none()
    } else if (*ns).href.is_null() {
        true
    } else {
        uri.is_some_and(|u| str_eq(u, (*ns).href))
    }
}

/// `xsltTestStepMatch` (pattern.c): 1 if `node` passes the step, 0 if not,
/// -1 for a step that is not a node test.
unsafe fn test_step_match(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    step: &StepOp,
) -> c_int {
    if node.is_null() {
        return 0;
    }
    let typ = (*node).type_;
    let pass = match step.op {
        Op::Root => {
            matches!(typ, DOCUMENT | HTML_DOCUMENT)
                || (typ == ELEMENT && !(*node).name.is_null() && *(*node).name == b' ')
        }
        Op::Elem => {
            typ == ELEMENT
                && step.value.as_ref().is_none_or(|v| {
                    str_eq(v, (*node).name) && elem_ns_matches(node, step.value2.as_ref())
                })
        }
        Op::Attr => {
            if typ != ATTRIBUTE {
                return 0;
            }
            if let Some(v) = &step.value {
                if !str_eq(v, (*node).name) {
                    return 0;
                }
            }
            let ns = (*node).ns;
            if ns.is_null() {
                step.value2.is_none()
            } else {
                step.value2.as_ref().is_none_or(|u| str_eq(u, (*ns).href))
            }
        }
        Op::Id => {
            if typ != ELEMENT {
                return 0;
            }
            let id = xmlGetID((*node).doc, cptr(step.value.as_ref()));
            !id.is_null() && (*id).parent == node
        }
        Op::Key => {
            let list = crate::libxml2::xslt::keys::xsltGetKey(
                ctxt,
                cptr(step.value.as_ref()),
                cptr(step.value3.as_ref()),
                cptr(step.value2.as_ref()),
            );
            if list.is_null() {
                return 0;
            }
            let nr = usize::try_from((*list).nodeNr).unwrap_or(0);
            (0..nr).any(|k| *(*list).nodeTab.add(k) == node)
        }
        Op::Ns => {
            if typ != ELEMENT {
                return 0;
            }
            let ns = (*node).ns;
            if ns.is_null() {
                step.value.is_none()
            } else if (*ns).href.is_null() {
                true
            } else {
                step.value.as_ref().is_some_and(|u| str_eq(u, (*ns).href))
            }
        }
        Op::All => typ == ELEMENT,
        Op::Pi => typ == PI && step.value.as_ref().is_none_or(|v| str_eq(v, (*node).name)),
        Op::Comment => typ == COMMENT,
        Op::Text => typ == TEXT || typ == CDATA,
        Op::Node => matches!(typ, ELEMENT | CDATA | PI | COMMENT | TEXT),
        Op::End | Op::Parent | Op::Ancestor | Op::Predicate => {
            let m = format!(
                "xsltTestStepMatch: unexpected step op {}\n",
                step.op as c_int
            );
            transform_error_msg(ctxt, ptr::null_mut(), node, m.as_bytes());
            return -1;
        }
    };
    c_int::from(pass)
}

/// `xsltTestPredicateMatch` (pattern.c): evaluate the predicate `step` on
/// `node`, with the node's position among the siblings that pass `sel`,
/// the step before it, as the context position and size.
unsafe fn test_predicate_match(
    ctxt: *mut _xsltTransformContext,
    comp: &_xsltCompMatch,
    node: *mut _xmlNode,
    step: &StepOp,
    sel: &StepOp,
) -> c_int {
    if step.value.is_none() || step.comp.is_null() {
        return 0;
    }
    let xp = (*ctxt).xpathCtxt;
    if xp.is_null() {
        return 0;
    }
    let old_cs = (*xp).contextSize;
    let old_cp = (*xp).proximityPosition;
    let mut pos: c_int = 0;
    let mut len: c_int = 0;
    let parent = if (*node).type_ == NAMESPACE {
        ptr::null_mut()
    } else {
        (*node).parent
    };
    let mut sibling = if parent.is_null() {
        ptr::null_mut()
    } else {
        (*parent).children
    };
    while !sibling.is_null() {
        if sibling == node {
            len += 1;
            pos = len;
        } else if test_step_match(ctxt, sibling, sel) != 0 {
            len += 1;
        }
        sibling = (*sibling).next;
    }
    if pos != 0 {
        (*xp).contextSize = len;
        (*xp).proximityPosition = pos;
    }
    let old_node = (*ctxt).node;
    (*ctxt).node = node;
    let matched = crate::libxml2::abi::exports_xslt_functions::xsltEvalXPathPredicate(
        ctxt,
        step.comp,
        comp.ns_list,
        comp.ns_nr,
    );
    if pos != 0 {
        (*xp).contextSize = old_cs;
        (*xp).proximityPosition = old_cp;
    }
    (*ctxt).node = old_node;
    matched
}

thread_local! {
    /// The node-sets of direct-mode patterns, per transformation and
    /// pattern, with the document each was computed for (the runtime
    /// extras of pattern.c xsltTestCompMatchDirect).
    static DIRECT_LISTS: RefCell<HashMap<(usize, usize), (usize, usize)>> =
        RefCell::new(HashMap::new());
}

/// Free the direct-mode node-sets of a transformation, at its end.
pub(crate) fn free_direct_lists(ctxt: *mut _xsltTransformContext) {
    let lists: Vec<usize> = DIRECT_LISTS.with(|c| {
        let mut c = c.borrow_mut();
        let keys: Vec<(usize, usize)> =
            c.keys().filter(|k| k.0 == ctxt as usize).copied().collect();
        keys.iter()
            .filter_map(|k| c.remove(k))
            .map(|v| v.1)
            .collect()
    });
    for list in lists {
        // SAFETY: the object was evaluated for this cache and is in it once.
        unsafe { xmlXPathFreeObject(list as *mut _xmlXPathObject) };
    }
}

/// `xsltTestCompMatchDirect` (pattern.c): whether `node` is in the result
/// of the alternative evaluated as an XPath expression.
unsafe fn test_comp_match_direct(
    ctxt: *mut _xsltTransformContext,
    comp: *mut _xsltCompMatch,
    node: *mut _xmlNode,
) -> c_int {
    let xp = (*ctxt).xpathCtxt;
    if xp.is_null() {
        return -1;
    }
    let doc = if (*node).type_ == NAMESPACE {
        ptr::null_mut()
    } else {
        (*node).doc
    };
    let is_rvt =
        !doc.is_null() && crate::libxml2::xslt::documents::is_result_tree_fragment(ctxt, doc);
    let key = (ctxt as usize, comp as usize);
    let cached = DIRECT_LISTS.with(|c| c.borrow().get(&key).copied());
    let mut nocache = false;
    let list = match cached {
        Some((d, list)) if d == doc as usize => list as *mut _xmlXPathObject,
        _ => {
            let old_node = (*xp).node;
            let old_doc = (*xp).doc;
            let old_ns_nr = (*xp).nsNr;
            let old_namespaces = (*xp).namespaces;
            let old_cs = (*xp).contextSize;
            let old_cp = (*xp).proximityPosition;
            (*xp).node = node;
            (*xp).doc = doc;
            (*xp).namespaces = (*comp).ns_list;
            (*xp).nsNr = (*comp).ns_nr;
            let newlist = xmlXPathEval((*comp).pattern.as_ptr(), xp);
            (*xp).node = old_node;
            (*xp).doc = old_doc;
            (*xp).namespaces = old_namespaces;
            (*xp).nsNr = old_ns_nr;
            (*xp).contextSize = old_cs;
            (*xp).proximityPosition = old_cp;
            if newlist.is_null() {
                return -1;
            }
            if (*newlist).type_ != xmlXPathObjectType::XPATH_NODESET as c_int {
                xmlXPathFreeObject(newlist);
                return -1;
            }
            let parent = if (*node).type_ == NAMESPACE {
                ptr::null_mut()
            } else {
                (*node).parent
            };
            nocache = parent.is_null() || doc.is_null() || is_rvt;
            if !nocache {
                let old = DIRECT_LISTS
                    .with(|c| c.borrow_mut().insert(key, (doc as usize, newlist as usize)));
                if let Some((_, old)) = old {
                    xmlXPathFreeObject(old as *mut _xmlXPathObject);
                }
            }
            newlist
        }
    };
    let set = (*list).nodesetval.cast::<_xmlNodeSet>();
    let found = !set.is_null() && {
        let nr = usize::try_from((*set).nodeNr).unwrap_or(0);
        (0..nr).any(|j| *(*set).nodeTab.add(j) == node)
    };
    if nocache {
        xmlXPathFreeObject(list);
    }
    c_int::from(found)
}

/// How a pass over the steps of a pattern ended.
enum Outcome {
    Found,
    Rollback,
    Direct(c_int),
}

/// Whether a mode of a pattern is the mode asked for: both absent, or the
/// same string.
unsafe fn mode_is(own: Option<&XStr>, asked: *const xmlChar) -> bool {
    match own {
        None => asked.is_null(),
        Some(m) => str_eq(m, asked),
    }
}

/// `xsltTestCompMatch` (pattern.c): 1 if `match_node` matches the
/// alternative `comp` in the mode, 0 if not, -1 on failure.
unsafe fn test_comp_match(
    ctxt: *mut _xsltTransformContext,
    comp: *mut _xsltCompMatch,
    match_node: *mut _xmlNode,
    mode: *const xmlChar,
    mode_uri: *const xmlChar,
) -> c_int {
    if comp.is_null() || match_node.is_null() || ctxt.is_null() {
        transform_error_msg(
            ctxt,
            ptr::null_mut(),
            match_node,
            b"xsltTestCompMatch: null arg\n",
        );
        return -1;
    }
    let c = &*comp;
    if !mode_is(c.mode.as_ref(), mode) || !mode_is(c.mode_uri.as_ref(), mode_uri) {
        return 0;
    }
    // Some XPath functions rely on inst being set correctly.
    let old_inst = (*ctxt).inst;
    (*ctxt).inst = c.node;
    let steps = &c.steps;
    let mut states: Vec<(usize, *mut _xmlNode)> = Vec::new();
    let mut node = match_node;
    let mut i = 0;
    let mut sel = 0;
    let found = loop {
        let outcome = loop {
            let Some(step) = steps.get(i) else {
                break Outcome::Found;
            };
            if step.op != Op::Predicate {
                sel = i;
            }
            match step.op {
                Op::End => break Outcome::Found,
                Op::Parent => {
                    if node.is_null() || is_doc_or_ns(node) {
                        break Outcome::Rollback;
                    }
                    node = (*node).parent;
                    if node.is_null() {
                        break Outcome::Rollback;
                    }
                    if let Some(v) = &step.value {
                        if !str_eq(v, (*node).name) || !elem_ns_matches(node, step.value2.as_ref())
                        {
                            break Outcome::Rollback;
                        }
                    }
                }
                Op::Ancestor => {
                    // The step the ancestor must pass.
                    let mut st = i;
                    if step.value.is_none() {
                        st = i + 1;
                        match steps.get(st).map(|s| s.op) {
                            Some(Op::Root) => break Outcome::Found,
                            Some(Op::Elem | Op::All | Op::Ns | Op::Id | Op::Key) => {}
                            _ => break Outcome::Rollback,
                        }
                    }
                    if node.is_null() || is_doc_or_ns(node) {
                        break Outcome::Rollback;
                    }
                    node = (*node).parent;
                    let target = &steps[st];
                    if target.op != Op::Elem && target.op != Op::All {
                        states.push((i, node));
                        i += 1;
                        continue;
                    }
                    i += 1;
                    sel = st;
                    let Some(v) = &target.value else {
                        // `*` is not tested: the parent of the next step
                        // may be the document.
                        states.push((i - 1, node));
                        i += 1;
                        continue;
                    };
                    while !node.is_null() {
                        if (*node).type_ == ELEMENT && str_eq(v, (*node).name) {
                            let ns = (*node).ns;
                            if ns.is_null() {
                                if target.value2.is_none() {
                                    break;
                                }
                            } else if !(*ns).href.is_null()
                                && target
                                    .value2
                                    .as_ref()
                                    .is_some_and(|u| str_eq(u, (*ns).href))
                            {
                                break;
                            }
                        }
                        node = (*node).parent;
                    }
                    if node.is_null() {
                        break Outcome::Rollback;
                    }
                    states.push((i - 1, node));
                }
                Op::Predicate => {
                    if c.direct {
                        break Outcome::Direct(test_comp_match_direct(ctxt, comp, match_node));
                    }
                    if test_predicate_match(ctxt, c, node, step, &steps[sel]) == 0 {
                        break Outcome::Rollback;
                    }
                }
                _ => {
                    if test_step_match(ctxt, node, step) != 1 {
                        break Outcome::Rollback;
                    }
                }
            }
            i += 1;
        };
        match outcome {
            Outcome::Found => break 1,
            Outcome::Direct(r) => break r,
            Outcome::Rollback => match states.pop() {
                Some((s, n)) => {
                    i = s;
                    node = n;
                }
                None => break 0,
            },
        }
    };
    (*ctxt).inst = old_inst;
    found
}

/// `xsltTestCompMatchList` (pattern.c): whether `node` matches one of the
/// alternatives of `comp`; -1 without a context or node.
///
/// # Safety
///
/// `ctxt` and `node` are NULL or valid; `comp` NULL or a compiled pattern.
#[no_mangle]
pub unsafe extern "C" fn xsltTestCompMatchList(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    comp: xsltCompMatchPtr,
) -> c_int {
    if ctxt.is_null() || node.is_null() {
        return -1;
    }
    let mut comp = comp;
    while !comp.is_null() {
        if test_comp_match(ctxt, comp, node, ptr::null(), ptr::null()) == 1 {
            return 1;
        }
        comp = (*comp).next;
    }
    0
}

/// `xsltCompMatchClearCache` (pattern.c): drop the direct-mode node-set of
/// `comp` in `ctxt`.
///
/// # Safety
///
/// `ctxt` and `comp` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn xsltCompMatchClearCache(
    ctxt: *mut _xsltTransformContext,
    comp: xsltCompMatchPtr,
) {
    if ctxt.is_null() || comp.is_null() {
        return;
    }
    let old = DIRECT_LISTS.with(|c| c.borrow_mut().remove(&(ctxt as usize, comp as usize)));
    if let Some((_, list)) = old {
        xmlXPathFreeObject(list as *mut _xmlXPathObject);
    }
}

// ── The template tables ──────────────────────────────────────────────────

/// Insert `pat` into the list at `top`, before the first entry whose
/// priority is not above its own: among equals, the later template first.
unsafe fn insert_by_priority(top: *mut *mut c_void, pat: xsltCompMatchPtr) {
    let list = (*top).cast::<_xsltCompMatch>();
    if list.is_null() {
        *top = pat.cast();
        (*pat).next = ptr::null_mut();
    } else if (*list).priority <= (*pat).priority {
        (*pat).next = list;
        *top = pat.cast();
    } else {
        let mut list = list;
        while !(*list).next.is_null() {
            if (*(*list).next).priority <= (*pat).priority {
                break;
            }
            list = (*list).next;
        }
        (*pat).next = (*list).next;
        (*list).next = pat;
    }
}

/// `xsltAddTemplate` (pattern.c): register the template `cur`, by name and
/// by its compiled `match` pattern, in `style`'s tables. 0 on success, -1
/// on error.
///
/// # Safety
///
/// `style` and `cur` are NULL or valid; `mode` and `mode_uri` NULL or
/// NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn xsltAddTemplate(
    style: *mut _xsltStylesheet,
    cur: *mut _xsltTemplate,
    mode: *const xmlChar,
    mode_uri: *const xmlChar,
) -> c_int {
    if style.is_null() || cur.is_null() {
        return -1;
    }
    if !(*cur).next.is_null() {
        (*cur).position = (*(*cur).next).position + 1;
    }
    // Register the named template.
    if !(*cur).name.is_null() {
        if (*style).namedTemplates.is_null() {
            (*style).namedTemplates = xmlHashCreate(10);
            if (*style).namedTemplates.is_null() {
                return -1;
            }
        } else if !xmlHashLookup2((*style).namedTemplates, (*cur).name, (*cur).nameURI).is_null() {
            let mut m = b"xsl:template: error duplicate name '".to_vec();
            m.extend_from_slice(cbytes((*cur).name));
            m.extend_from_slice(b"'\n");
            transform_error_msg(ptr::null_mut(), style, (*cur).elem, &m);
            (*style).errors += 1;
            return -1;
        }
        xmlHashAddEntry2(
            (*style).namedTemplates,
            (*cur).name,
            (*cur).nameURI,
            cur.cast(),
        );
    }
    if (*cur).r#match.is_null() {
        if (*cur).name.is_null() {
            transform_error_msg(
                ptr::null_mut(),
                style,
                (*cur).elem,
                b"xsl:template: need to specify match or name attribute\n",
            );
            (*style).errors += 1;
            return -1;
        }
        return 0;
    }
    let priority = (*cur).priority;
    let mut pat = compile_pattern_internal((*cur).r#match, (*style).doc, (*cur).elem, style, true);
    if pat.is_null() {
        return -1;
    }
    let own = |s: *const xmlChar| (!s.is_null()).then(|| xstr(cbytes(s)));
    while !pat.is_null() {
        let next = (*pat).next;
        (*pat).next = ptr::null_mut();
        (*pat).template = cur;
        (*pat).mode = own(mode);
        (*pat).mode_uri = own(mode_uri);
        // Not `!=`: a NaN priority attribute is a priority.
        if priority.to_bits() != XSLT_PAT_NO_PRIORITY.to_bits() {
            (*pat).priority = priority;
        }
        // File it under the name its last step tests, or by node type.
        let pat_steps: &Vec<StepOp> = &(*pat).steps;
        let first = &pat_steps[0];
        let mut name: *const xmlChar = ptr::null();
        let mut top: *mut *mut c_void = ptr::null_mut();
        match first.op {
            Op::Attr if first.value.is_some() => name = cptr(first.value.as_ref()),
            Op::Attr => top = &raw mut (*style).attrMatch,
            Op::Parent | Op::Ancestor | Op::Id | Op::Ns | Op::All => {
                top = &raw mut (*style).elemMatch;
            }
            Op::Root => top = &raw mut (*style).rootMatch,
            Op::Key => top = &raw mut (*style).keyMatch,
            Op::Pi if first.value.is_some() => name = cptr(first.value.as_ref()),
            Op::Pi => top = &raw mut (*style).piMatch,
            Op::Comment => top = &raw mut (*style).commentMatch,
            Op::Text => top = &raw mut (*style).textMatch,
            Op::Elem | Op::Node if first.value.is_some() => name = cptr(first.value.as_ref()),
            Op::Elem | Op::Node => top = &raw mut (*style).elemMatch,
            Op::End | Op::Predicate => {}
        }
        let mut success = false;
        if !name.is_null() {
            if (*style).templatesHash.is_null() {
                (*style).templatesHash = xmlHashCreate(1024);
                success = !(*style).templatesHash.is_null()
                    && xmlHashAddEntry3((*style).templatesHash, name, mode, mode_uri, pat.cast())
                        >= 0;
            } else {
                let list = xmlHashLookup3((*style).templatesHash, name, mode, mode_uri)
                    .cast::<_xsltCompMatch>();
                if list.is_null() {
                    success =
                        xmlHashAddEntry3((*style).templatesHash, name, mode, mode_uri, pat.cast())
                            >= 0;
                } else {
                    let mut head: *mut c_void = list.cast();
                    insert_by_priority(&raw mut head, pat);
                    if head != list.cast() {
                        xmlHashUpdateEntry3(
                            (*style).templatesHash,
                            name,
                            mode,
                            mode_uri,
                            head,
                            None,
                        );
                    }
                    success = true;
                }
            }
        } else if !top.is_null() {
            insert_by_priority(top, pat);
            success = true;
        }
        if !success {
            transform_error_msg(
                ptr::null_mut(),
                style,
                ptr::null_mut(),
                b"xsltAddTemplate: invalid compiled pattern\n",
            );
            drop(Box::from_raw(pat));
            xsltFreeCompMatchList(next);
            return -1;
        }
        pat = next;
    }
    0
}

/// The first entry of `list` that `node` matches while it can beat the
/// match so far (a higher priority, or an equal one in a later template),
/// which it then replaces.
unsafe fn best_in_list(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    list: *mut c_void,
    ret: &mut *mut _xsltTemplate,
    priority: &mut f32,
) {
    let mut list = list.cast::<_xsltCompMatch>();
    while !list.is_null()
        && ((*ret).is_null()
            || (*list).priority > *priority
            || ((*list).priority == *priority && (*(*list).template).position > (**ret).position))
    {
        if test_comp_match(ctxt, list, node, (*ctxt).mode, (*ctxt).modeURI) == 1 {
            *ret = (*list).template;
            *priority = (*list).priority;
            break;
        }
        list = (*list).next;
    }
}

/// `xsltGetTemplate` (pattern.c): the template for `node` in the current
/// mode, from `ctxt->style` on, or for xsl:apply-imports from the
/// stylesheet after `style` in import precedence up to `style` itself.
///
/// # Safety
///
/// `ctxt` and `node` are NULL or valid; `style` NULL or a stylesheet of
/// the transformation.
#[no_mangle]
pub unsafe extern "C" fn xsltGetTemplate(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    style: *mut _xsltStylesheet,
) -> *mut _xsltTemplate {
    use crate::libxml2::abi::exports_xslt_apply::xsltNextImport;
    if ctxt.is_null() || node.is_null() {
        return ptr::null_mut();
    }
    let mut curstyle = if style.is_null() {
        (*ctxt).style
    } else {
        xsltNextImport(style)
    };
    let typ = (*node).type_;
    let mut name: *const xmlChar = ptr::null();
    while !curstyle.is_null() && curstyle != style {
        let mut priority = XSLT_PAT_NO_PRIORITY;
        let mut ret: *mut _xsltTemplate = ptr::null_mut();
        if !(*curstyle).templatesHash.is_null() {
            match typ {
                ELEMENT if *(*node).name == b' ' => {}
                ELEMENT | ATTRIBUTE | PI => name = (*node).name,
                t if t == DOCUMENT
                    || t == HTML_DOCUMENT
                    || t == TEXT
                    || t == CDATA
                    || t == COMMENT
                    || (5..=20).contains(&t) => {}
                _ => return ptr::null_mut(),
            }
        }
        let mut list = if name.is_null() {
            ptr::null_mut()
        } else {
            xmlHashLookup3(
                (*curstyle).templatesHash,
                name,
                (*ctxt).mode,
                (*ctxt).modeURI,
            )
            .cast::<_xsltCompMatch>()
        };
        while !list.is_null() {
            if test_comp_match(ctxt, list, node, (*ctxt).mode, (*ctxt).modeURI) == 1 {
                ret = (*list).template;
                priority = (*list).priority;
                break;
            }
            list = (*list).next;
        }
        // The generic matches of the node's type.
        let generic = match typ {
            ELEMENT if *(*node).name == b' ' => (*curstyle).rootMatch,
            ELEMENT => (*curstyle).elemMatch,
            ATTRIBUTE => (*curstyle).attrMatch,
            PI => (*curstyle).piMatch,
            DOCUMENT | HTML_DOCUMENT => (*curstyle).rootMatch,
            TEXT | CDATA => (*curstyle).textMatch,
            COMMENT => (*curstyle).commentMatch,
            _ => ptr::null_mut(),
        };
        best_in_list(ctxt, node, generic, &mut ret, &mut priority);
        // Some of the tests for elements also apply to documents, text,
        // processing instructions and comments.
        if matches!(typ, DOCUMENT | HTML_DOCUMENT | TEXT | PI | COMMENT) {
            best_in_list(ctxt, node, (*curstyle).elemMatch, &mut ret, &mut priority);
        }
        // The key() patterns, for a node a key has given.
        loop {
            if crate::libxml2::abi::exports_xslt_functions::source_node_flags(node)
                & crate::libxml2::abi::exports_xslt_functions::XSLT_SOURCE_NODE_HAS_KEY
                != 0
            {
                best_in_list(ctxt, node, (*curstyle).keyMatch, &mut ret, &mut priority);
            } else if (*ctxt).hasTemplKeyPatterns != 0
                && ((*ctxt).document.is_null()
                    || (*(*ctxt).document).nbKeysComputed < (*ctxt).nbKeys)
            {
                // Compute the remaining keys of the document.
                if crate::libxml2::xslt::keys::compute_keys_for_template_lookup(ctxt, node) == -1 {
                    return ptr::null_mut();
                }
                if crate::libxml2::abi::exports_xslt_functions::source_node_flags(node)
                    & crate::libxml2::abi::exports_xslt_functions::XSLT_SOURCE_NODE_HAS_KEY
                    != 0
                {
                    continue;
                }
            }
            break;
        }
        if !ret.is_null() {
            return ret;
        }
        curstyle = xsltNextImport(curstyle);
    }
    ptr::null_mut()
}

/// `xsltFreeTemplateHashes` (pattern.c): free the template tables of
/// `style`; the templates themselves are freed with the template list.
///
/// # Safety
///
/// `style` is NULL or valid, its tables made by [`xsltAddTemplate`].
#[no_mangle]
pub unsafe extern "C" fn xsltFreeTemplateHashes(style: *mut _xsltStylesheet) {
    if style.is_null() {
        return;
    }
    if !(*style).templatesHash.is_null() {
        xmlHashFree((*style).templatesHash, Some(free_comp_match_list_entry));
        (*style).templatesHash = ptr::null_mut();
    }
    for top in [
        &raw mut (*style).rootMatch,
        &raw mut (*style).keyMatch,
        &raw mut (*style).elemMatch,
        &raw mut (*style).attrMatch,
        &raw mut (*style).parentMatch,
        &raw mut (*style).textMatch,
        &raw mut (*style).piMatch,
        &raw mut (*style).commentMatch,
    ] {
        xsltFreeCompMatchList((*top).cast());
        *top = ptr::null_mut();
    }
    if !(*style).namedTemplates.is_null() {
        xmlHashFree((*style).namedTemplates, None);
        (*style).namedTemplates = ptr::null_mut();
    }
}

/// Whether `style` has a template pattern ending in key(), which
/// xsltCountKeys notes (transform.c `hasTemplKeyPatterns`).
///
/// # Safety
///
/// `style` is a valid stylesheet.
pub(crate) unsafe fn style_has_key_match(style: *mut _xsltStylesheet) -> bool {
    !(*style).keyMatch.is_null()
}

#[cfg(test)]
mod tests;
