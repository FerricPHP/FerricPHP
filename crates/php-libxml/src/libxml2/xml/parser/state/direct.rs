// Derived from libxml2 2.15.3 parser.c and SAX2.c, through libxml-rs 0.1.0-alpha.60 src/xml/parser/state.rs and src/xml/sax/default.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! Ordinary element content, from the text straight into the tree.
//!
//! The parser proper makes a token of each construct, checks it, and hands
//! it to SAX callbacks, which copy it into nodes. Nearly all of nearly every
//! document needs none of that: elements with plain attributes, text, and
//! end tags that match. When the callbacks are the ones that build the tree
//! and there is no DTD, [`XmlParser::direct_content`] reads those from the
//! input in place and makes the nodes itself; the only copy of a string is
//! the one its node keeps.
//!
//! It decides nothing difficult. It looks at a whole construct before it
//! makes anything of it, and stops in front of the first one that is not
//! ordinary: anything malformed, a namespace declaration, a CDATA section, a
//! reference other than the five predefined ones, a carriage return without a
//! line feed, a name outside ASCII. The parser is then in the state it would have been in had
//! it read everything up to there itself, and reads that construct.

use super::{OpenElement, XmlParser};
use crate::libxml2::abi::allocator;
use crate::libxml2::abi::data_globals::{xmlStringComment, xmlStringText};
use crate::libxml2::abi::structs::{_xmlAttr, _xmlNode, _xmlNs, _xmlParserCtxt};
use crate::libxml2::abi::types::xmlElementType::{
    XML_ATTRIBUTE_NODE, XML_COMMENT_NODE, XML_ELEMENT_NODE, XML_TEXT_NODE,
};
use crate::libxml2::abi::types::{
    xmlChar, xmlParserMode, XML_PARSE_BIG_LINES, XML_PARSE_COMPACT, XML_PARSE_HUGE,
    XML_PARSE_OLDSAX,
};
use crate::libxml2::xml::dictionary;
use crate::libxml2::xml::sax::default::default_sax_handler as tree_builder;
use crate::libxml2::xml::tree;
use core::ptr;
use std::os::raw::{c_int, c_void};

/// Longer names, values and texts go to the parser proper, which knows the
/// limits on them.
const LONG: usize = 1_000_000;
const LONG_NAME: usize = 1000;

/// An element opened here whose end tag has not been read.
struct Open {
    node: *mut _xmlNode,
    /// Where in the input its name is.
    name: (usize, usize),
    line: usize,
    /// What `xml:space` says of it (parser.c `spacePush`): -2 once it has
    /// text that is not left out as blank.
    space: c_int,
}

/// A name in the input: `prefix:local`, or `local` alone.
#[derive(Clone, Copy)]
struct Name {
    start: usize,
    end: usize,
    colon: Option<usize>,
}

/// An attribute of the start tag being read.
struct Attribute {
    name: Name,
    value: (usize, usize),
    interned: *const xmlChar,
    ns: *mut _xmlNs,
}

/// Where the reading is.
#[derive(Clone, Copy)]
struct At {
    pos: usize,
    line: usize,
    /// The start of the line, once one has been passed.
    line_start: Option<usize>,
}

impl At {
    fn newline(&mut self) {
        self.pos += 1;
        self.line += 1;
        self.line_start = Some(self.pos);
    }
}

/// What the elements read in one go have in common.
struct Run<'a> {
    data: &'a [u8],
    ctxt: *mut _xmlParserCtxt,
    /// The innermost element the parser proper opened. No element made here
    /// declares a namespace, so names resolve the same everywhere below it.
    scope: *mut _xmlNode,
    default_ns: Option<*mut _xmlNs>,
    prefixes: Vec<((usize, usize), *mut _xmlNs)>,
    /// Names met, as the dictionary has them.
    names: [(*const xmlChar, usize); 64],
    attributes: Vec<Attribute>,
}

const ONES: u64 = 0x0101_0101_0101_0101;
const HIGHS: u64 = 0x8080_8080_8080_8080;

/// The first position from `at` on whose byte is `<`, `&`, `stop`, a control
/// character or not ASCII; the end if there is none.
#[inline]
fn plain_end(data: &[u8], mut at: usize, stop: u8) -> usize {
    while let Some(chunk) = data.get(at..).and_then(<[u8]>::first_chunk::<8>) {
        let w = u64::from_le_bytes(*chunk);
        // The lowest bit set belongs to the first byte that is `c`.
        let is = |c: u8| {
            let x = w ^ (ONES * u64::from(c));
            x.wrapping_sub(ONES) & !x
        };
        let control = w.wrapping_sub(ONES * 0x20) & !w;
        let hit = (is(b'<') | is(b'&') | is(stop) | control | w) & HIGHS;
        if hit != 0 {
            return at + (hit.trailing_zeros() / 8) as usize;
        }
        at += 8;
    }
    while let Some(&b) = data.get(at) {
        if b == b'<' || b == b'&' || b == stop || !(0x20..0x80).contains(&b) {
            break;
        }
        at += 1;
    }
    at
}

/// The length of the character that starts `b`, whose first byte is not
/// ASCII; `None` if it is not well-formed UTF-8 or no XML character.
fn wide_char(b: &[u8]) -> Option<usize> {
    let tail = |r: core::ops::Range<usize>| {
        b.get(r)
            .is_some_and(|t| t.iter().all(|c| (0x80..0xC0).contains(c)))
    };
    let second = *b.get(1)?;
    match b[0] {
        0xC2..=0xDF => tail(1..2).then_some(2),
        0xE0 => (second >= 0xA0 && tail(1..3)).then_some(3),
        0xED => (second < 0xA0 && tail(1..3)).then_some(3),
        // U+FFFE and U+FFFF.
        0xEF => (tail(1..3) && !(second == 0xBF && b[2] >= 0xBE)).then_some(3),
        0xE1..=0xEF => tail(1..3).then_some(3),
        0xF0 => (second >= 0x90 && tail(1..4)).then_some(4),
        0xF1..=0xF3 => tail(1..4).then_some(4),
        0xF4 => (second < 0x90 && tail(1..4)).then_some(4),
        _ => None,
    }
}

const fn starts_name(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

/// Which bytes go on with a name.
const IN_NAME: [bool; 256] = {
    let mut t = [false; 256];
    let mut b = 0;
    while b < 256 {
        let c = b as u8;
        t[b] = c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.');
        b += 1;
    }
    t
};

/// The name at `start`, if it is ASCII and has at most one colon, inside.
#[inline]
fn name_at(data: &[u8], start: usize) -> Option<Name> {
    let part = |from: usize| {
        starts_name(*data.get(from)?).then(|| {
            let mut end = from + 1;
            while data.get(end).is_some_and(|&b| IN_NAME[usize::from(b)]) {
                end += 1;
            }
            end
        })
    };
    let mut end = part(start)?;
    let mut colon = None;
    if data.get(end) == Some(&b':') {
        colon = Some(end);
        end = part(end + 1)?;
    }
    (end - start < LONG_NAME).then_some(Name { start, end, colon })
}

/// Reads the text at `at`, up to the `<` or `&` that ends it. The result
/// says too whether it has carriage returns, each before a line feed, and
/// whether it has characters outside ASCII.
#[inline]
fn text_at(data: &[u8], mut at: At) -> Option<(At, bool, bool)> {
    let (mut returns, mut wide) = (false, false);
    loop {
        at.pos = plain_end(data, at.pos, b']');
        match *data.get(at.pos)? {
            b'<' | b'&' => return Some((at, returns, wide)),
            b'\n' => at.newline(),
            b'\t' => at.pos += 1,
            b']' if !data[at.pos..].starts_with(b"]]>") => at.pos += 1,
            b'\r' if data.get(at.pos + 1) == Some(&b'\n') => {
                at.pos += 1;
                at.newline();
                returns = true;
            }
            0x80.. => {
                at.pos += wide_char(&data[at.pos..])?;
                wide = true;
            }
            _ => return None,
        }
    }
}

/// The line a text node gets that is made from `run`, all the input up to
/// the next `<` or `&`, which starts on `line`: where parser.c
/// `xmlParseCharData` was when it had the first part of it to hand over.
/// That is at the first carriage return or character outside ASCII, and once
/// it has met one of these without a part (`xmlParseCharDataComplex`), after
/// 300 bytes.
pub(super) fn first_part_line(run: &[u8], mut line: usize) -> usize {
    let plain = |b: &u8| matches!(b, b'\t' | b'\n' | 0x20..=0x7F);
    let (mut at, mut part) = (0, 0);
    loop {
        let rest = &run[at..];
        let n = rest.iter().take_while(|b| plain(b)).count();
        line += rest[..n].iter().filter(|b| **b == b'\n').count();
        if n > 0 || rest.is_empty() {
            return line;
        }
        if part > 0 || !rest.starts_with(b"\r\n") {
            break;
        }
        // The line feed starts the next part.
        (at, part, line) = (2, 1, line + 1);
    }
    while let Some(&b) = run.get(at) {
        let (bytes, len) = match b {
            b'\r' if run.get(at + 1) == Some(&b'\n') => (1, 2),
            0..=0xBF => (1, 1),
            0xC0..=0xDF => (2, 2),
            0xE0..=0xEF => (3, 3),
            _ => (4, 4),
        };
        line += usize::from(b == b'\n' || len > bytes);
        at += len;
        part += bytes;
        if part >= 300 {
            break;
        }
    }
    line
}

/// Reads the attribute value at `pos`, behind its opening `quote`; returns
/// where the closing one is.
#[inline]
fn value_at(data: &[u8], mut pos: usize, quote: u8) -> Option<usize> {
    loop {
        pos = plain_end(data, pos, quote);
        match *data.get(pos)? {
            b if b == quote => return Some(pos),
            0x80.. => pos += wide_char(&data[pos..])?,
            _ => return None,
        }
    }
}

/// Reads the comment at `at`, its `<!--`, to behind its `-->`.
#[inline]
fn comment_at(data: &[u8], mut at: At) -> Option<At> {
    at.pos += 4;
    loop {
        at.pos = plain_end(data, at.pos, b'-');
        match *data.get(at.pos)? {
            b'-' if data.get(at.pos + 1) == Some(&b'-') => {
                at.pos += 3;
                return (data.get(at.pos - 1) == Some(&b'>')).then_some(at);
            }
            b'\n' => at.newline(),
            b'-' | b'<' | b'&' | b'\t' => at.pos += 1,
            0x80.. => at.pos += wide_char(&data[at.pos..])?,
            _ => return None,
        }
    }
}

/// A new text node with a copy of `s`, inside the node itself if it fits and
/// `compact` (SAX2.c `xmlSAX2TextNode`). NULL when out of memory.
///
/// # Safety
///
/// `parent` must be a live node of its document.
unsafe fn text_node(parent: *mut _xmlNode, s: &[u8], compact: bool) -> *mut _xmlNode {
    unsafe {
        let node = allocator::xmlMallocZero(size_of::<_xmlNode>()).cast::<_xmlNode>();
        if node.is_null() {
            return node;
        }
        let content = if compact && s.len() < 16 {
            (&raw mut (*node).properties).cast::<xmlChar>()
        } else {
            allocator::xmlMallocImpl(s.len() + 1).cast::<xmlChar>()
        };
        if content.is_null() {
            allocator::xmlFreeImpl(node.cast());
            return ptr::null_mut();
        }
        ptr::copy_nonoverlapping(s.as_ptr(), content, s.len());
        *content.add(s.len()) = 0;
        (*node).type_ = XML_TEXT_NODE as c_int;
        (*node).name = xmlStringText.as_ptr();
        (*node).content = content;
        (*node).parent = parent;
        (*node).doc = (*parent).doc;
        node
    }
}

/// Makes `node`, linked to nothing but its `parent`, the parent's last child.
///
/// # Safety
///
/// Both must be live nodes of the same document.
unsafe fn append(parent: *mut _xmlNode, node: *mut _xmlNode) {
    unsafe {
        let last = (*parent).last;
        (*node).prev = last;
        if last.is_null() {
            (*parent).children = node;
        } else {
            (*last).next = node;
        }
        (*parent).last = node;
    }
}

impl Run<'_> {
    fn bytes(&self, at: (usize, usize)) -> &[u8] {
        &self.data[at.0..at.1]
    }

    /// The dictionary's copy of the name at `at`; NULL if it takes no more.
    unsafe fn intern(&mut self, at: (usize, usize)) -> *const xmlChar {
        let name = self.bytes(at);
        let len = name.len();
        let slot = (len * 5
            + usize::from(name[0])
            + usize::from(name[len / 2]) * 3
            + usize::from(name[len - 1]) * 7)
            % self.names.len();
        let (known, known_len) = self.names[slot];
        // SAFETY: a name kept here is a string of the dictionary, which lives
        // as long as the parser context.
        if known_len == len && unsafe { core::slice::from_raw_parts(known, len) } == name {
            return known;
        }
        let interned = unsafe {
            dictionary::dict_lookup((*self.ctxt).dict.cast(), name.as_ptr(), len as c_int)
        };
        if !interned.is_null() {
            self.names[slot] = (interned, len);
        }
        interned
    }

    /// The namespace `name` is in: `None` if that takes the parser proper to
    /// say.
    unsafe fn namespace(&mut self, name: Name, is_attribute: bool) -> Option<*mut _xmlNs> {
        let usable = |ns: *mut _xmlNs| unsafe { !(*ns).href.is_null() && *(*ns).href != 0 };
        let doc = unsafe { (*self.ctxt).myDoc };
        let Some(colon) = name.colon else {
            if is_attribute {
                return Some(ptr::null_mut());
            }
            let ns = match self.default_ns {
                Some(ns) => ns,
                None => {
                    let ns = unsafe { tree::search_ns(doc, self.scope, ptr::null()) };
                    self.default_ns = Some(ns);
                    ns
                }
            };
            return (ns.is_null() || usable(ns)).then_some(ns);
        };
        let prefix = self.bytes((name.start, colon));
        if let Some(&(_, ns)) = self.prefixes.iter().find(|(p, _)| self.bytes(*p) == prefix) {
            return Some(ns);
        }
        if prefix == b"xml" || prefix == b"xmlns" {
            return None;
        }
        let mut z = prefix.to_vec();
        z.push(0);
        let ns = unsafe { tree::search_ns(doc, self.scope, z.as_ptr()) };
        if ns.is_null() || !usable(ns) {
            return None;
        }
        self.prefixes.push(((name.start, colon), ns));
        Some(ns)
    }

    /// Reads the start tag at `at`, its `<`, and makes the element under
    /// `parent`. Returns where the tag ends, the element, its name and
    /// whether it is `<a/>`; `None` with nothing made if the tag is not
    /// ordinary.
    unsafe fn element(
        &mut self,
        parent: *mut _xmlNode,
        mut at: At,
    ) -> Option<(At, *mut _xmlNode, Name, bool)> {
        let data = self.data;
        let name = name_at(data, at.pos + 1)?;
        at.pos = name.end;
        self.attributes.clear();
        let empty = loop {
            let mut blank = false;
            loop {
                match *data.get(at.pos)? {
                    b' ' | b'\t' => at.pos += 1,
                    b'\n' => at.newline(),
                    _ => break,
                }
                blank = true;
            }
            match data[at.pos] {
                b'>' => {
                    at.pos += 1;
                    break false;
                }
                b'/' if data.get(at.pos + 1) == Some(&b'>') => {
                    at.pos += 2;
                    break true;
                }
                _ if !blank => return None,
                _ => {}
            }
            let name = name_at(data, at.pos)?;
            if data.get(name.end) != Some(&b'=') {
                return None;
            }
            let quote = *data.get(name.end + 1)?;
            if quote != b'"' && quote != b'\'' {
                return None;
            }
            let start = name.end + 2;
            let end = value_at(data, start, quote)?;
            if end - start > LONG || self.bytes((name.start, name.end)) == b"xmlns" {
                return None;
            }
            let ns = unsafe { self.namespace(name, true)? };
            let local = name.colon.map_or(name.start, |c| c + 1);
            let interned = unsafe { self.intern((local, name.end)) };
            // Two of one name: twice the same, or in two namespaces.
            if interned.is_null() || self.attributes.iter().any(|a| a.interned == interned) {
                return None;
            }
            self.attributes.push(Attribute {
                name,
                value: (start, end),
                interned,
                ns,
            });
            at.pos = end + 1;
        };
        let ns = unsafe { self.namespace(name, false)? };
        let local = name.colon.map_or(name.start, |c| c + 1);
        let interned = unsafe { self.intern((local, name.end)) };
        if interned.is_null() {
            return None;
        }
        // SAFETY: the context, its document and the parent are live, and the
        // nodes are made here.
        unsafe {
            let node = allocator::xmlMallocZero(size_of::<_xmlNode>()).cast::<_xmlNode>();
            if node.is_null() {
                return None;
            }
            let c = &*self.ctxt;
            (*node).type_ = XML_ELEMENT_NODE as c_int;
            (*node).name = interned;
            (*node).ns = ns;
            if !ns.is_null() {
                (*ns).context = node.cast();
            }
            (*node).doc = c.myDoc;
            (*node).parent = parent;
            if c.linenumbers != 0 {
                (*node).line = u16::try_from(at.line).unwrap_or(u16::MAX);
            }
            let compact = c.options & XML_PARSE_COMPACT != 0;
            let mut last: *mut _xmlAttr = ptr::null_mut();
            for a in &self.attributes {
                let attr = allocator::xmlMallocZero(size_of::<_xmlAttr>()).cast::<_xmlAttr>();
                if attr.is_null() {
                    break;
                }
                (*attr).type_ = XML_ATTRIBUTE_NODE as c_int;
                (*attr).name = a.interned;
                (*attr).ns = a.ns;
                (*attr).parent = node;
                (*attr).doc = c.myDoc;
                let value = self.bytes(a.value);
                // SAX2.c xmlSAX2AttributeNs: only these are kept compact.
                let compact = compact && (value.is_empty() || c.replaceEntities != 0);
                let text = text_node(attr.cast(), value, compact);
                (*attr).children = text;
                (*attr).last = text;
                (*attr).prev = last;
                if last.is_null() {
                    (*node).properties = attr;
                } else {
                    (*last).next = attr;
                }
                last = attr;
            }
            append(parent, node);
            if empty && c.parseMode == xmlParserMode::XML_PARSE_READER as c_int {
                (*node).extra |= crate::libxml2::xml::reader::NODE_IS_EMPTY;
            }
            Some((at, node, name, empty))
        }
    }

    /// Makes a comment of `s`, whose end is on `line`, under `parent` (SAX2.c
    /// `xmlSAX2Comment`). False if there is no memory.
    unsafe fn comment(&self, parent: *mut _xmlNode, s: &[u8], line: usize) -> bool {
        // SAFETY: the context and the parent are live.
        unsafe {
            let node = text_node(parent, s, false);
            if node.is_null() {
                return false;
            }
            (*node).type_ = XML_COMMENT_NODE as c_int;
            (*node).name = xmlStringComment.as_ptr();
            if (*self.ctxt).linenumbers != 0 {
                (*node).line = u16::try_from(line).unwrap_or(u16::MAX);
            }
            append(parent, node);
            true
        }
    }

    /// Adds `s`, whose end is on `line`, to the text at the end of `parent`
    /// (SAX2.c `xmlSAX2Characters`). False, with nothing done, if that takes
    /// the parser proper.
    unsafe fn text(&self, parent: *mut _xmlNode, s: &[u8], line: usize) -> bool {
        // SAFETY: the context and the parent are live.
        unsafe {
            let c = &mut *self.ctxt;
            let last = (*parent).last;
            if !last.is_null() && (*last).type_ == XML_TEXT_NODE as c_int {
                if !ptr::eq((*last).name, xmlStringText.as_ptr())
                    || c.nodemem <= 0
                    || c.nodelen as usize + s.len() > LONG
                {
                    return false;
                }
                return tree_builder::merge_into_text_node(
                    self.ctxt,
                    last,
                    s.as_ptr(),
                    s.len() as c_int,
                );
            }
            let node = text_node(parent, s, c.options & XML_PARSE_COMPACT != 0);
            if node.is_null() {
                return false;
            }
            append(parent, node);
            c.nodelen = s.len() as c_int;
            c.nodemem = c.nodelen + 1;
            if c.linenumbers != 0 {
                (*node).line = u16::try_from(line).unwrap_or(u16::MAX);
                if (*node).line == u16::MAX && c.options & XML_PARSE_BIG_LINES != 0 {
                    (*node).psvi = line as *mut c_void;
                }
            }
            true
        }
    }
}

/// Whether a blank text at the end of `node` is left out when blanks are not
/// kept (parser.c `areBlanks`, without a DTD): `space` is what `xml:space`
/// says there, `next` what follows the text.
///
/// # Safety
///
/// `node` must be a live element.
unsafe fn blank_is_left_out(node: *mut _xmlNode, space: c_int, next: &[u8]) -> bool {
    // SAFETY: the caller's node and its children are live.
    unsafe {
        if space == 1 || space == -2 || next.first() != Some(&b'<') {
            return false;
        }
        let is_text = |n: *mut _xmlNode| (*n).type_ == XML_TEXT_NODE as c_int;
        if (*node).children.is_null() {
            return next.get(1) != Some(&b'/');
        }
        !is_text((*node).last) && !is_text((*node).children)
    }
}

/// The predefined entity whose reference starts `b`: its character and the
/// reference's length.
fn predefined(b: &[u8]) -> Option<(&'static [u8], usize)> {
    [
        (b"&amp;" as &[u8], b"&" as &[u8]),
        (b"&lt;", b"<"),
        (b"&gt;", b">"),
        (b"&quot;", b"\""),
        (b"&apos;", b"'"),
    ]
    .into_iter()
    .find(|(r, _)| b.starts_with(r))
    .map(|(r, c)| (c, r.len()))
}

impl XmlParser {
    /// Whether what this parser reads goes into a tree and nowhere else, with
    /// no DTD to have a say in it.
    fn builds_plain_tree(&self) -> bool {
        // SAFETY: the context is live, and so are its handlers and document.
        unsafe {
            let c = &*self.ctxt;
            if c.disableSAX != 0
                || c.validate != 0
                || c.html != 0
                || c.dictNames == 0
                || c.dict.is_null()
                || c.myDoc.is_null()
                || c.node.is_null()
                || c.sax.is_null()
                || !ptr::eq(c.userData, self.ctxt.cast())
                || !(self.pull_document || c.parseMode == xmlParserMode::XML_PARSE_READER as c_int)
                || self.sax_blocked()
                || self.sax_suppress_until != 0
                || !(*c.myDoc).intSubset.is_null()
                || !(*c.myDoc).extSubset.is_null()
                || !self.dtd_attr_defaults.is_empty()
                || !self.dtd_attr_types.is_empty()
                || crate::libxml2::xml::globals::get_register_node_default().is_some()
            {
                return false;
            }
            let sax = &*c.sax;
            sax.startElementNs.map(|f| f as usize)
                == Some(tree_builder::startElementNs as *const () as usize)
                && sax.endElementNs.map(|f| f as usize)
                    == Some(tree_builder::endElementNs as *const () as usize)
                && sax.characters.map(|f| f as usize)
                    == Some(tree_builder::characters as *const () as usize)
                && sax.comment.map(|f| f as usize)
                    == Some(tree_builder::comment as *const () as usize)
                && self.sax2_mode()
        }
    }

    /// Whether a text that counts as blank just vanishes.
    fn leaves_blanks_out(&self) -> bool {
        // SAFETY: the context and its handlers are live.
        unsafe {
            (*self.ctxt).keepBlanks == 0
                || (*(*self.ctxt).sax).ignorableWhitespace.is_none_or(|f| {
                    f as usize
                        == crate::libxml2::abi::exports_xml2::xmlSAX2IgnorableWhitespace
                            as *const () as usize
                })
        }
    }

    /// Reads the ordinary part of the content of `cur`, whose ancestors are
    /// in `stack`, from where the tokenizer is up to the first construct that
    /// is not ordinary or that ends `cur`. The elements then open are on
    /// `stack` and `cur`, and on the context's stacks.
    pub(super) fn direct_content(&mut self, stack: &mut Vec<OpenElement>, cur: &mut OpenElement) {
        let Some((data, start, line, col)) = self.tokenizer.direct_input() else {
            return;
        };
        // A look ahead, before anything is set up: most of what the parser
        // proper is called for comes in front of more of the same.
        match data.get(start..) {
            Some([b'<', b, ..]) if starts_name(*b) || *b == b'!' => {}
            Some([b, ..]) if *b != b'<' => {}
            _ => return,
        }
        if !self.builds_plain_tree() {
            return;
        }
        // SAFETY: nothing below touches the input until its position is set.
        let data = unsafe { core::slice::from_raw_parts(data.as_ptr(), data.len()) };
        let ctxt = self.ctxt;
        let (scope, options, well_formed, name_nr) = unsafe {
            let c = &*ctxt;
            (c.node, c.options, c.wellFormed != 0, c.nameNr.max(c.nodeNr))
        };
        let room = if options & XML_PARSE_HUGE == 0 {
            (super::parser_max_depth() as usize).saturating_sub(name_nr.max(0) as usize)
        } else {
            usize::MAX
        };
        let check_blanks = self.xml_check_blanks();
        // SAFETY: the slot is NULL or the top of the context's stack.
        let space = unsafe { (*ctxt).space };
        if check_blanks && (space.is_null() || !self.leaves_blanks_out()) {
            return;
        }
        let mut scope_space = if space.is_null() {
            -1
        } else {
            unsafe { *space }
        };
        let references =
            well_formed && !self.started_unwellformed && options & XML_PARSE_OLDSAX == 0;
        let mut run = Run {
            data,
            ctxt,
            scope,
            default_ns: None,
            prefixes: Vec::new(),
            names: [(ptr::null(), 0); 64],
            attributes: Vec::new(),
        };
        let mut opened: Vec<Open> = Vec::new();
        let mut parent = scope;
        let mut at = At {
            pos: start,
            line,
            line_start: None,
        };
        // SAFETY: the nodes are those of the tree being built, and `data`
        // outlives the loop.
        unsafe {
            loop {
                match data.get(at.pos) {
                    Some(b'<') if data.get(at.pos + 1) == Some(&b'/') => {
                        let Some(open) = opened.last() else { break };
                        let (name, from) = (run.bytes(open.name), at.pos + 2);
                        let end = from + name.len();
                        if data.get(end) != Some(&b'>') || &data[from..end] != name {
                            break;
                        }
                        at.pos = end + 1;
                        parent = (*parent).parent;
                        opened.pop();
                    }
                    Some(b'<') if data[at.pos..].starts_with(b"<!--") => {
                        let Some(after) = comment_at(data, at) else {
                            break;
                        };
                        let s = &data[at.pos + 4..after.pos - 3];
                        if s.len() > LONG || !run.comment(parent, s, after.line) {
                            break;
                        }
                        at = after;
                    }
                    Some(b'<') => {
                        if opened.len() >= room {
                            break;
                        }
                        let Some((after, node, name, empty)) = run.element(parent, at) else {
                            break;
                        };
                        at = after;
                        if !empty {
                            let space = opened.last().map_or(scope_space, |o| o.space);
                            parent = node;
                            opened.push(Open {
                                node,
                                name: (name.start, name.end),
                                line: at.line,
                                space: match space {
                                    -2 => -1,
                                    s => s,
                                },
                            });
                        }
                    }
                    Some(b'&') => {
                        let Some((c, len)) = predefined(&data[at.pos..]) else {
                            break;
                        };
                        if !references || !run.text(parent, c, at.line) {
                            break;
                        }
                        at.pos += len;
                    }
                    Some(_) => {
                        let Some((after, returns, wide)) = text_at(data, at) else {
                            break;
                        };
                        let s = &data[at.pos..after.pos];
                        if s.len() > LONG {
                            break;
                        }
                        let line = if (returns || wide) && after.line != at.line {
                            first_part_line(s, at.line)
                        } else {
                            after.line
                        };
                        if check_blanks {
                            let space =
                                opened.last_mut().map_or(&mut scope_space, |o| &mut o.space);
                            if s.iter().all(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r')) {
                                if returns {
                                    break;
                                }
                                if blank_is_left_out(parent, *space, &data[after.pos..]) {
                                    at = after;
                                    continue;
                                }
                            }
                            if *space == -1 {
                                *space = -2;
                            }
                        }
                        let made = if returns {
                            // Without the carriage returns: a piece per line.
                            let mut rest = s;
                            loop {
                                let next = rest.iter().position(|b| *b == b'\r');
                                let piece = &rest[..next.unwrap_or(rest.len())];
                                if !piece.is_empty() && !run.text(parent, piece, line) {
                                    break false;
                                }
                                match next {
                                    Some(n) => rest = &rest[n + 1..],
                                    None => break true,
                                }
                            }
                        } else {
                            run.text(parent, s, line)
                        };
                        if !made {
                            break;
                        }
                        at = after;
                    }
                    None => break,
                }
            }
        }
        if at.pos == start {
            return;
        }
        // One column per character, from the start of the line or the run.
        let (from, first) = at.line_start.map_or((start, col), |l| (l, 1));
        let chars = data[from..at.pos]
            .iter()
            .filter(|b| !(0x80..0xC0).contains(*b))
            .count();
        self.tokenizer.direct_done(at.pos, at.line, first + chars);
        // SAFETY: as above; `push_name` moves the slot to the new element.
        if check_blanks {
            unsafe { *space = scope_space };
        }
        for open in opened {
            let name = run.bytes(open.name);
            self.push_name(name);
            if check_blanks {
                unsafe { *(*ctxt).space = open.space };
            }
            // SAFETY: the context is live, and the element is in its tree.
            unsafe { tree_builder::push_node(&mut *ctxt, open.node) };
            let element = OpenElement {
                name: name.to_vec(),
                open_line: open.line,
                ns_scope_mark: self.ns_scope.len(),
                empty: false,
            };
            stack.push(core::mem::replace(cur, element));
        }
        // (An error that is next shows the place in the context's input.)
        self.sync_input_position();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_has_the_line_of_its_first_part() {
        let long = "\u{e9}".to_string() + &"a".repeat(297);
        for (run, line) in [
            ("a\r\nb", 1),
            ("\r\nb", 2),
            ("\r\n\r\n", 3),
            ("a\n\r\nb", 2),
            ("\u{e9}\r\nz\r\n", 3),
            ("\r\n\tb\r\n", 2),
            ("a\rb", 1),
            ("\r\n\u{e9}\r\nz", 3),
            ("\r\n\r\n\u{e9}\n", 4),
            ("\r\n\n\u{e9}\n", 3),
            ("abc\n\u{e9}\n", 2),
            ("\t\u{e9}\n", 1),
            (&format!("{long}\nb\nc"), 2),
            (&format!("{long}a\nb\nc"), 1),
            (&format!("{long}\r\nb\nc"), 2),
        ] {
            assert_eq!(first_part_line(run.as_bytes(), 1), line, "{run:?}");
        }
    }

    #[test]
    fn plain_text_ends_at_the_first_special_byte() {
        for len in 0..40usize {
            for special in [b'<', b'&', b']', b'\n', 0x1F, 0x80, 0xFF, 0x00] {
                let mut s = vec![b'>'; len];
                s.push(special);
                s.extend_from_slice(b"  <&]   \n");
                assert_eq!(plain_end(&s, 0, b']'), len, "{special:#x} at {len}");
            }
            assert_eq!(plain_end(&vec![b'='; len], 0, b'"'), len);
        }
    }

    #[test]
    fn only_xml_characters_are_wide_characters() {
        for cp in (0x80..=0x0010_FFFF).filter(|cp| cp % 7 == 0 || cp & 0xFFF > 0xFF0) {
            if let Some(c) = char::from_u32(cp) {
                let mut b = [0u8; 4];
                let s = c.encode_utf8(&mut b).as_bytes();
                let want = (cp != 0xFFFE && cp != 0xFFFF).then_some(s.len());
                assert_eq!(wide_char(s), want, "{cp:#x}");
                assert_eq!(wide_char(&s[..s.len() - 1]), None, "{cp:#x} cut off");
            }
        }
        for bad in [
            &b"\xC0\x80"[..],
            b"\xE0\x9F\x80",
            b"\xED\xA0\x80",
            b"\xF0\x8F\x80\x80",
            b"\xF4\x90\x80\x80",
            b"\xF5\x80\x80\x80",
            b"\x80\x80",
            b"\xE1\x80A",
        ] {
            assert_eq!(wide_char(bad), None, "{bad:x?}");
        }
    }

    #[test]
    fn names_have_at_most_one_colon_inside() {
        let name = |s: &str| name_at(s.as_bytes(), 0).map(|n| (n.end, n.colon));
        assert_eq!(name("a-b.c_1>"), Some((7, None)));
        assert_eq!(name("a:b="), Some((3, Some(1))));
        assert_eq!(name("a:b:c"), Some((3, Some(1))));
        for bad in [":a", "a:", "a:1", "1a", "-a", "", "\u{e9}t"] {
            assert_eq!(name(bad), None, "{bad}");
        }
    }
}
