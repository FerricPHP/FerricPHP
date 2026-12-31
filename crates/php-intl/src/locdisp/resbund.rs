// Derived from ICU 74.2 icu4c/source/common/uresbund.cpp (entryOpen,
// findFirstExisting, loadParentsExceptRoot, init_entry's %%ALIAS,
// getFallbackData, ures_getByKey, ures_getByKeyWithFallback,
// ures_getStringByKeyWithFallback, ures_getStringByIndex,
// getTableItemByKeyPath) and common/uresdata.cpp (res_findResource,
// res_getTableItemByKey).
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1997-2016, International Business Machines Corporation and
//   others. All Rights Reserved.
//   Copyright (C) 1999-2016, International Business Machines Corporation
//   and others. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! ICU's resource bundles, as far as the locale display names and the
//! number formats read them: a tree of bundles (`lang`, `region`,
//! `curr`, `num`) opened with `URES_OPEN_LOCALE_DEFAULT_ROOT` fallback,
//! and the item lookups that walk the opened chain.
//!
//! The trees come from `tools/gen_display_names.py`. They are read where
//! they lie in the program, in the layout `layout.rs` describes: nothing of
//! them is copied, so all processes of the program share them.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::ptr;
use std::rc::Rc;

use super::layout::{self, HEAD, LONG, SHORT};
use crate::error::UErrorCode;
use crate::icu4x::locale_fallback::parent_locale_id;

/// A resource: a string, a table (items in key order), an array, or an
/// alias (`/LOCALE/` and a key path; only `num` has them).
#[derive(Debug, Clone, Copy)]
pub enum Node {
    Str(&'static str),
    Table(Table),
    Array(Array),
    Alias(&'static str),
}

impl Node {
    fn is_container(self) -> bool {
        !matches!(self, Self::Str(_))
    }

    /// `res_countArrayItems()`: 1 for a scalar.
    fn size(self) -> usize {
        match self {
            Self::Str(_) | Self::Alias(_) => 1,
            Self::Table(t) => t.len,
            Self::Array(a) => a.len,
        }
    }

    /// `res_getTableItemByKey()`: tables only.
    pub fn item_by_key(self, key: &str) -> Option<Self> {
        match self {
            Self::Table(t) => t.get(key),
            _ => None,
        }
    }

    /// The item at `i` of a table or array.
    fn item_by_index(self, i: usize) -> Option<Self> {
        match self {
            Self::Table(t) => (i < t.len).then(|| t.item(i)),
            Self::Array(a) => a.get(i),
            Self::Str(_) | Self::Alias(_) => None,
        }
    }
}

/// The items of a table, in key order.
#[derive(Debug, Clone, Copy)]
pub struct Table {
    tree: &'static Tree,
    /// Where the nodes have the keys' offsets and the items' resources.
    keys: usize,
    items: usize,
    len: usize,
}

impl Table {
    /// The offset of the key at `i`.
    fn key(self, i: usize) -> usize {
        self.tree.short(self.keys + i * SHORT)
    }

    fn item(self, i: usize) -> Node {
        self.tree.node(self.tree.long(self.items + i * LONG))
    }

    /// The item with key `key`.
    pub fn get(self, key: &str) -> Option<Node> {
        let i = self.tree.search(self.len, |i| self.key(i), key)?;
        Some(self.item(i))
    }

    pub fn iter(self) -> impl Iterator<Item = (&'static str, Node)> {
        (0..self.len).map(move |i| (self.tree.string(self.key(i)), self.item(i)))
    }
}

/// The items of an array.
#[derive(Debug, Clone, Copy)]
pub struct Array {
    tree: &'static Tree,
    /// Where the nodes have the items' resources.
    items: usize,
    len: usize,
}

impl Array {
    /// The item at `i`.
    pub fn get(self, i: usize) -> Option<Node> {
        (i < self.len).then(|| self.tree.node(self.tree.long(self.items + i * LONG)))
    }

    pub fn iter(self) -> impl Iterator<Item = Node> {
        (0..self.len).map_while(move |i| self.get(i))
    }
}

/// One bundle of a tree.
#[derive(Debug, Clone, Copy)]
pub struct Bundle {
    tree: &'static Tree,
    /// Where the nodes have its name, alias, parent and root table.
    place: usize,
}

impl Bundle {
    fn string(self, field: usize) -> Option<&'static str> {
        let at = self.tree.long(self.place + field * LONG);
        (at != layout::NONE).then(|| self.tree.string(at))
    }

    pub fn name(self) -> &'static str {
        self.string(0).unwrap_or_default()
    }

    pub fn alias(self) -> Option<&'static str> {
        self.string(1)
    }

    pub fn parent(self) -> Option<&'static str> {
        self.string(2)
    }

    pub fn root(self) -> Node {
        self.tree.node(self.tree.long(self.place + 3 * LONG))
    }
}

/// A tree of bundles (`lang`, `region`, `curr`, `num`, and the rules of
/// `rbnf.rs`): its strings and nodes, as `layout.rs` writes them.
pub struct Tree {
    strings: &'static str,
    nodes: &'static [u8],
}

impl std::fmt::Debug for Tree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tree").finish_non_exhaustive()
    }
}

impl Tree {
    pub const fn new(strings: &'static str, nodes: &'static [u8]) -> Self {
        Self { strings, nodes }
    }

    /// The number of items or the key's offset at `at`.
    fn short(&self, at: usize) -> usize {
        let b = &self.nodes[at..at + SHORT];
        u16::from_le_bytes([b[0], b[1]]).into()
    }

    /// The offset or the resource at `at`.
    fn long(&self, at: usize) -> usize {
        let b = &self.nodes[at..at + LONG];
        u32::from_le_bytes([b[0], b[1], b[2], 0]) as usize
    }

    fn string(&self, at: usize) -> &'static str {
        let s = &self.strings[at..];
        s.split_once('\n').map_or(s, |(s, _)| s)
    }

    fn node(&'static self, resource: usize) -> Node {
        let at = resource >> 2;
        match resource & 3 {
            layout::STRING => Node::Str(self.string(at)),
            layout::TABLE => {
                let keys = self.long(at);
                Node::Table(Table {
                    tree: self,
                    keys: keys + SHORT,
                    items: at + LONG,
                    len: self.short(keys),
                })
            }
            layout::ARRAY => Node::Array(Array {
                tree: self,
                items: at + SHORT,
                len: self.short(at),
            }),
            kind => {
                debug_assert_eq!(kind, layout::ALIAS);
                Node::Alias(self.string(at))
            }
        }
    }

    /// The index below `len` of the string `s`; `at` gives the strings'
    /// offsets, which are in byte order.
    fn search(&self, len: usize, at: impl Fn(usize) -> usize, s: &str) -> Option<usize> {
        // The newline that ends a string is below all bytes of those
        // searched here, so it takes part in the comparison: first of up to
        // `HEAD` bytes as one number, as most strings are shorter or differ
        // there.
        let s = s.as_bytes();
        let whole = || s.iter().chain(b"\n");
        let number = |n, b: &u8| n << 8 | u64::from(*b);
        let head = whole().take(HEAD).fold(0, number);
        let unused = 8 * (HEAD - 1).saturating_sub(s.len());
        let (mut from, mut to) = (0, len);
        while from < to {
            let mid = usize::midpoint(from, to);
            let there = &self.strings.as_bytes()[at(mid)..];
            // (The strings end with as many newlines more.)
            let there_head = there.first_chunk().map_or(0, |b| u64::from_be_bytes(*b)) >> unused;
            if there_head != head {
                if there_head < head {
                    from = mid + 1;
                } else {
                    to = mid;
                }
                continue;
            }
            match there.iter().take(s.len() + 1).cmp(whole()) {
                Ordering::Less => from = mid + 1,
                Ordering::Greater => to = mid,
                // (An `s` with a newline goes on in the next string.)
                Ordering::Equal => return (!s.contains(&b'\n')).then_some(mid),
            }
        }
        None
    }

    /// The bundle `name`.
    pub fn bundle(&'static self, name: &str) -> Option<Bundle> {
        let place = |i: usize| SHORT + LONG + i * 4 * LONG;
        let i = self.search(self.short(0), |i| self.long(place(i)), name)?;
        Some(Bundle {
            tree: self,
            place: place(i),
        })
    }

    /// The bundle `root`, the last of each chain.
    fn root_bundle(&'static self) -> Bundle {
        Bundle {
            tree: self,
            place: self.long(SHORT),
        }
    }

    /// The root table of bundle `name` (an empty one when it does not
    /// exist).
    pub fn root(&'static self, name: &str) -> Node {
        let empty = Table {
            tree: self,
            keys: 0,
            items: 0,
            len: 0,
        };
        self.bundle(name).map_or(Node::Table(empty), Bundle::root)
    }

    /// `init_entry()`: the bundle `name` opens, following `%%ALIAS`, if
    /// it has real data.
    fn init_entry(&'static self, name: &str) -> Option<Bundle> {
        let name = if name.is_empty() { "root" } else { name };
        let b = self.bundle(name)?;
        match b.alias() {
            Some(target) if !target.is_empty() => self.init_entry(target),
            _ => Some(b),
        }
    }
}

/// `chopLocale()`.
fn chop(name: &mut String) -> bool {
    match name.rfind('_') {
        Some(i) => {
            name.truncate(i);
            true
        }
        None => false,
    }
}

/// `mayHaveParent()`.
fn may_have_parent(name: &str) -> bool {
    !name.is_empty() && "nb nn".contains(name)
}

/// What `findFirstExisting()` reports besides the bundle (its out
/// parameters).
#[allow(clippy::struct_excessive_bools)]
struct Found {
    bundle: Option<Bundle>,
    is_root: bool,
    has_chopped: bool,
    is_default: bool,
    /// A locale ID without a bundle was tried (`U_USING_FALLBACK_WARNING`).
    missed: bool,
}

/// `findFirstExisting()` for `URES_OPEN_LOCALE_DEFAULT_ROOT`; `name` is
/// left as the next locale ID to try.
fn find_first_existing(tree: &'static Tree, name: &mut String, default: &str) -> Found {
    let orig = name.clone();
    let mut found = Found {
        bundle: None,
        is_root: false,
        has_chopped: true,
        is_default: false,
        missed: false,
    };
    while found.has_chopped && found.bundle.is_none() {
        let r = tree.init_entry(name);
        found.is_default = default.as_bytes().starts_with(name.as_bytes());
        match r {
            Some(r) => r.name().clone_into(name),
            None => found.missed = true,
        }
        found.bundle = r;
        found.is_root = name == "root";
        found.has_chopped = if r.is_none() {
            match parent_locale_id(name, &orig, true) {
                Some(p) => {
                    *name = p;
                    true
                }
                None => false,
            }
        } else {
            chop(name)
        };
        if found.has_chopped && name.is_empty() {
            "und".clone_into(name);
        }
    }
    found
}

/// `loadParentsExceptRoot()`: the parents of the chain's last bundle, from
/// `%%Parent` or truncation; bundles without data stay in the chain.
fn load_parents(tree: &'static Tree, chain: &mut Vec<Option<Bundle>>, name: &mut String) {
    loop {
        if let Some(Some(t1)) = chain.last() {
            if let Some(p) = t1.parent() {
                p.clone_into(name);
                if name == "root" {
                    return;
                }
            }
        }
        let t2 = tree.init_entry(name);
        if let (Some(Some(t1)), Some(t2)) = (chain.last(), t2) {
            if t1.place == t2.place {
                // ICU links the entry to itself, which ends its loop.
                return;
            }
        }
        chain.push(t2);
        if !(chop(name) || may_have_parent(name)) {
            return;
        }
    }
}

/// An opened bundle (`ures_open()`): the chain of bundles with data, root
/// last, and the status the open left.
#[derive(Debug)]
pub struct Opened {
    pub tree: &'static Tree,
    pub chain: Vec<Bundle>,
    pub status: UErrorCode,
    /// `uloc_getDefault()`, for the warnings of fallback lookups.
    default: String,
}

thread_local! {
    /// The bundle opened last of each tree, with its locale ID. A display
    /// name is made twice (the first time for its length), and a currency
    /// takes several of its locale's resources.
    static LAST: RefCell<Vec<(Vec<u8>, Rc<Opened>)>> = const { RefCell::new(Vec::new()) };
}

/// `ures_open(path, locale_id)`; `default` is `uloc_getDefault()`. What it
/// gives depends on nothing else.
pub fn open(
    tree: &'static Tree,
    locale_id: &[u8],
    default: &str,
) -> Result<Rc<Opened>, UErrorCode> {
    let of_tree = |(_, o): &&mut (Vec<u8>, Rc<Opened>)| ptr::eq(o.tree, tree);
    let last = LAST.with_borrow_mut(|last| {
        let (id, o) = last.iter_mut().find(of_tree)?;
        (id == locale_id && o.default == default).then(|| Rc::clone(o))
    });
    if let Some(o) = last {
        return Ok(o);
    }
    let opened = Rc::new(open_chain(tree, locale_id, default)?);
    let entry = (locale_id.to_vec(), Rc::clone(&opened));
    LAST.with_borrow_mut(|last| match last.iter_mut().find(of_tree) {
        Some(e) => *e = entry,
        None => last.push(entry),
    });
    Ok(opened)
}

/// `uloc_getBaseName()`, then `entryOpen(URES_OPEN_LOCALE_DEFAULT_ROOT)`.
fn open_chain(tree: &'static Tree, locale_id: &[u8], default: &str) -> Result<Opened, UErrorCode> {
    let base = crate::uloc::base_name(locale_id).map_err(|_| UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
    let mut name = String::from_utf8_lossy(&base).into_owned();
    let mut chain: Vec<Option<Bundle>> = Vec::new();
    let mut status = UErrorCode::ZERO;
    let mut f = find_first_existing(tree, &mut name, default);
    if f.missed {
        status = UErrorCode::USING_FALLBACK_WARNING;
    }
    if f.bundle.is_none() && !f.is_default && !f.is_root {
        default.clone_into(&mut name);
        f = find_first_existing(tree, &mut name, default);
        status = UErrorCode::USING_DEFAULT_WARNING;
    }
    if let Some(r) = f.bundle {
        chain.push(Some(r));
        if (f.has_chopped || may_have_parent(&name)) && !f.is_root {
            load_parents(tree, &mut chain, &mut name);
        }
    } else {
        status = UErrorCode::USING_DEFAULT_WARNING;
    }
    let mut chain: Vec<Bundle> = chain.into_iter().flatten().collect();
    let root = tree.root_bundle();
    if chain.last().is_none_or(|b| b.place != root.place) {
        chain.push(root);
    }
    Ok(Opened {
        tree,
        chain,
        status,
        default: default.to_owned(),
    })
}

/// A resource of an opened chain (a `UResourceBundle`).
#[derive(Debug, Clone)]
pub struct Res {
    /// The chain index of the bundle it is in.
    entry: usize,
    /// `fResPath`: the keys to it, each followed by `/`.
    path: String,
    node: Node,
    /// `fHasFallback`: the opened bundle itself.
    top: bool,
}

impl Opened {
    /// The root table of bundle `entry` of the chain.
    pub fn root(&self, entry: usize) -> Node {
        self.chain[entry].root()
    }

    /// The root tables of the chain's bundles, the opened one's first.
    pub fn bundles(&self) -> impl Iterator<Item = Node> + '_ {
        self.chain.iter().map(|b| b.root())
    }

    /// The resource at key path `path` (`a/b/0`: an array part is an
    /// index) in the first bundle of the chain that has it, following
    /// aliases: a `/LOCALE/` alias, met at any part of the path, restarts
    /// its key path with the rest of `path` from the opened bundle
    /// (`getAliasTargetAsResourceBundle()`, for the aliases ICU's locale
    /// data has).
    pub fn lookup_node(&self, path: &str) -> Option<Node> {
        self.lookup_at(path, 0).map(|(_, node)| node)
    }

    /// What [`Self::lookup_node`] finds, and the name of the bundle that
    /// has it (`ULOC_ACTUAL_LOCALE`).
    pub fn lookup_with_locale(&self, path: &str) -> Option<(&'static str, Node)> {
        let (entry, node) = self.lookup_at(path, 0)?;
        Some((self.chain[entry].name(), node))
    }

    /// The string at key path `path`, as [`Self::lookup_node`] finds it.
    pub fn lookup(&self, path: &str) -> Option<&'static str> {
        match self.lookup_node(path)? {
            Node::Str(s) => Some(s),
            _ => None,
        }
    }

    fn lookup_at(&self, path: &str, depth: u32) -> Option<(usize, Node)> {
        // URES_MAX_ALIAS_LEVEL
        if depth > 256 {
            return None;
        }
        'bundles: for e in 0..self.chain.len() {
            let mut node = self.root(e);
            let mut rest = path;
            while !rest.is_empty() {
                let (part, next) = rest.split_once('/').unwrap_or((rest, ""));
                let item = match node {
                    Node::Array(a) => part.parse::<usize>().ok().and_then(|i| a.get(i)),
                    n => n.item_by_key(part),
                };
                match item {
                    Some(Node::Alias(target)) => {
                        let target = target.strip_prefix("/LOCALE/")?;
                        let full = if next.is_empty() {
                            target.to_owned()
                        } else {
                            format!("{target}/{next}")
                        };
                        return self.lookup_at(&full, depth + 1);
                    }
                    Some(n) => node = n,
                    None => continue 'bundles,
                }
                rest = next;
            }
            return Some((e, node));
        }
        None
    }

    /// The opened bundle's root table.
    pub fn top(&self) -> Res {
        Res {
            entry: 0,
            path: String::new(),
            node: self.root(0),
            top: true,
        }
    }

    /// The warning for an item found in bundle `entry` of the chain.
    fn fallback_warning(&self, entry: usize) -> UErrorCode {
        let name = self.chain[entry].name();
        if name == self.default || name == "root" {
            UErrorCode::USING_DEFAULT_WARNING
        } else {
            UErrorCode::USING_FALLBACK_WARNING
        }
    }

    fn child(res: &Res, entry: usize, key: &str, node: Node) -> Res {
        let mut path = res.path.clone();
        path.push_str(key);
        if !path.ends_with('/') {
            path.push('/');
        }
        Res {
            entry,
            path,
            node,
            top: false,
        }
    }

    /// `ures_getByKey()`: `key` in the table `res`, else (for the opened
    /// bundle) in its parents.
    pub fn by_key(&self, res: Option<&Res>, key: &str, status: &mut UErrorCode) -> Option<Res> {
        if status.is_failure() {
            return None;
        }
        let Some(res) = res else {
            *status = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
            return None;
        };
        if !matches!(res.node, Node::Table(_)) {
            *status = UErrorCode::RESOURCE_TYPE_MISMATCH;
            return None;
        }
        if let Some(n) = res.node.item_by_key(key) {
            return Some(Self::child(res, res.entry, key, n));
        }
        if res.top {
            for e in res.entry + 1..self.chain.len() {
                if let Some(n) = self.root(e).item_by_key(key) {
                    *status = self.fallback_warning(e);
                    return Some(Self::child(res, e, key, n));
                }
            }
        }
        *status = UErrorCode::MISSING_RESOURCE_ERROR;
        None
    }

    /// `ures_getByKeyWithFallback()`: the key path `key` in the table
    /// `res`, else the same path in the bundles after `res`'s.
    pub fn by_key_with_fallback(
        &self,
        res: Option<&Res>,
        key: &str,
        status: &mut UErrorCode,
    ) -> Option<Res> {
        if status.is_failure() {
            return None;
        }
        let Some(res) = res else {
            *status = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
            return None;
        };
        if !matches!(res.node, Node::Table(_)) {
            *status = UErrorCode::RESOURCE_TYPE_MISMATCH;
            return None;
        }
        if let Some(n) = table_item_by_key_path(res.node, key) {
            return Some(Self::child(res, res.entry, key, n));
        }
        let full = format!("{}{key}", res.path);
        let mut e = res.entry;
        let mut did_root_once = false;
        while e + 1 < self.chain.len() || !did_root_once {
            if e + 1 < self.chain.len() {
                e += 1;
            } else {
                did_root_once = true;
            }
            let root = self.root(e);
            let mut path = full.as_str();
            // Continue until the whole path is consumed: a scalar part way
            // restarts the rest of the path at the bundle's root.
            let found = loop {
                let (r, rest) = find_resource(root, path);
                path = rest;
                if r.is_none() || path.is_empty() {
                    break r;
                }
            };
            if let Some(n) = found {
                *status = self.fallback_warning(e);
                return Some(Self::child(res, e, key, n));
            }
        }
        *status = UErrorCode::MISSING_RESOURCE_ERROR;
        None
    }

    /// `ures_getStringByKeyWithFallback()` (`∅∅∅` reads as missing).
    pub fn string_by_key_with_fallback(
        &self,
        res: Option<&Res>,
        key: &str,
        status: &mut UErrorCode,
    ) -> Option<&'static str> {
        let r = self.by_key_with_fallback(res, key, status);
        let s = string(r.as_ref(), status)?;
        if s == "\u{2205}\u{2205}\u{2205}" {
            *status = UErrorCode::MISSING_RESOURCE_ERROR;
            return None;
        }
        Some(s)
    }
}

/// `ures_getString()`.
pub fn string(res: Option<&Res>, status: &mut UErrorCode) -> Option<&'static str> {
    if status.is_failure() {
        return None;
    }
    let Some(res) = res else {
        *status = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
        return None;
    };
    if let Node::Str(s) = res.node {
        Some(s)
    } else {
        *status = UErrorCode::RESOURCE_TYPE_MISMATCH;
        None
    }
}

/// `ures_getStringByIndex()`: `Ok(None)` for an item that is not a string
/// (ICU's null pointer without an error).
pub fn string_by_index(
    res: Option<&Res>,
    index: usize,
    status: &mut UErrorCode,
) -> Option<&'static str> {
    if status.is_failure() {
        return None;
    }
    let Some(res) = res else {
        *status = UErrorCode::ILLEGAL_ARGUMENT_ERROR;
        return None;
    };
    if index >= res.node.size() {
        *status = UErrorCode::MISSING_RESOURCE_ERROR;
        return None;
    }
    match res.node {
        Node::Str(s) => Some(s),
        n => match n.item_by_index(index) {
            Some(Node::Str(s)) => Some(s),
            _ => None,
        },
    }
}

/// `getTableItemByKeyPath()`: `a/b/c` from `table`.
fn table_item_by_key_path(table: Node, key: &str) -> Option<Node> {
    let mut res = table;
    let mut rest = key;
    while !rest.is_empty() && res.is_container() {
        let (part, next) = rest.split_once('/').unwrap_or((rest, ""));
        res = res.item_by_key(part)?;
        rest = next;
    }
    rest.is_empty().then_some(res)
}

/// `uprv_strtol(s, &end, 10)` as an `int32_t`, and whether it read all of
/// `s`.
fn strtol_index(s: &str) -> Option<i32> {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut v: i64 = 0;
    for c in digits.bytes() {
        v = v.saturating_mul(10).saturating_add(i64::from(c - b'0'));
    }
    if neg {
        v = -v;
    }
    // strtol saturates at LONG_MAX/LONG_MIN; the result is truncated to
    // int32_t.
    #[allow(clippy::cast_possible_truncation)]
    Some(v as i32)
}

/// `res_findResource()`: walks `path` from `r` until it is used up, a part
/// is missing, or a scalar is reached; returns the resource and the rest
/// of the path.
fn find_resource(r: Node, path: &str) -> (Option<Node>, &str) {
    if path.is_empty() {
        return (Some(r), path);
    }
    if !r.is_container() {
        return (None, path);
    }
    let mut t1 = r;
    let mut p = path;
    while !p.is_empty() && t1.is_container() {
        let (part, rest) = match p.find('/') {
            // Empty key string.
            Some(0) => return (None, p),
            Some(i) => (&p[..i], &p[i + 1..]),
            None => (p, ""),
        };
        let t2 = match t1 {
            Node::Table(_) => t1.item_by_key(part),
            Node::Array(a) => strtol_index(part)
                .and_then(|i| usize::try_from(i).ok())
                .and_then(|i| a.get(i)),
            Node::Str(_) | Node::Alias(_) => None,
        };
        p = rest;
        match t2 {
            Some(n) => t1 = n,
            None => return (None, p),
        }
    }
    (Some(t1), p)
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use super::super::writer::{self, Bundle as Source, Item};
    use super::*;

    fn tree() -> &'static Tree {
        static T: OnceLock<Tree> = OnceLock::new();
        T.get_or_init(|| {
            let (strings, nodes) = writer::write(writer::parse_tree(concat!(
                "@B de\n{Keys\ncalendar\tKalender\n}\n{Languages\nde\tDeutsch\nen\tEnglisch\n}\n",
                "@B de_AT\n{Keys\ncalendar\tKalender AT\n}\n{Languages\nde\tÖsterreichisches Deutsch\n}\n",
                "@B de_CH\n@P de\n",
                "@B en\n[Arr\n\ta\n\tb\n]\n{Languages\nen\tEnglish\nfr\t\u{2205}\u{2205}\u{2205}\n}\n",
                "@B root\n{Languages\nund\tUnknown\n}\n",
                "@B zh_TW\n@A zh_Hant_TW\n",
                "@B zh_Hant_TW\n",
                "@B zh_Hant\n",
                "@B zh\n",
            )));
            Tree::new(strings.leak(), nodes.leak())
        })
    }

    fn ok() -> UErrorCode {
        UErrorCode::ZERO
    }

    fn names(o: &Opened) -> Vec<&'static str> {
        o.chain.iter().map(|b| b.name()).collect()
    }

    #[test]
    fn chains() {
        let t = tree();
        let o = open(t, b"de_AT", "en_US").unwrap();
        assert_eq!(names(&o), ["de_AT", "de", "root"]);
        assert_eq!(o.status, UErrorCode::ZERO);
        let o = open(t, b"de_DE", "en_US").unwrap();
        assert_eq!(names(&o), ["de", "root"]);
        assert_eq!(o.status, UErrorCode::USING_FALLBACK_WARNING);
        let o = open(t, b"xx", "en_US").unwrap();
        assert_eq!(names(&o), ["en", "root"]);
        assert_eq!(o.status, UErrorCode::USING_DEFAULT_WARNING);
        let o = open(t, b"zh_TW", "en_US").unwrap();
        assert_eq!(names(&o), ["zh_Hant_TW", "zh_Hant", "zh", "root"]);
        let o = open(t, b"", "en_US").unwrap();
        assert_eq!(names(&o), ["root"]);
        assert_eq!(o.status, UErrorCode::ZERO);
    }

    /// The chain kept is only given for the same tree, locale and default.
    #[test]
    fn the_last_chain_is_kept() {
        let t = tree();
        let a = open(t, b"xx", "en_US").unwrap();
        assert!(Rc::ptr_eq(&a, &open(t, b"xx", "en_US").unwrap()));
        assert_eq!(names(&a), ["en", "root"]);
        let b = open(t, b"xx", "de").unwrap();
        assert_eq!(names(&b), ["de", "root"]);
        let c = open(t, b"de_AT", "de").unwrap();
        assert_eq!(names(&c), ["de_AT", "de", "root"]);
        let other = open(crate::locdisp::lang(), b"de_AT", "de").unwrap();
        assert!(ptr::eq(other.tree, crate::locdisp::lang()));
        assert!(Rc::ptr_eq(&c, &open(t, b"de_AT", "de").unwrap()));
        // What is held stays as it is.
        open(t, b"en", "de").unwrap();
        assert_eq!(names(&c), ["de_AT", "de", "root"]);
    }

    #[test]
    fn lookups() {
        let t = tree();
        let o = open(t, b"de_AT", "en_US").unwrap();
        let top = o.top();
        let mut st = UErrorCode::ZERO;
        let langs = o.by_key_with_fallback(Some(&top), "Languages", &mut st);
        assert_eq!(
            o.string_by_key_with_fallback(langs.as_ref(), "de", &mut st),
            Some("Österreichisches Deutsch")
        );
        assert_eq!(
            o.string_by_key_with_fallback(langs.as_ref(), "en", &mut st),
            Some("Englisch")
        );
        assert_eq!(st, UErrorCode::USING_FALLBACK_WARNING);
        let mut st = UErrorCode::ZERO;
        assert_eq!(
            o.string_by_key_with_fallback(langs.as_ref(), "und", &mut st),
            Some("Unknown")
        );
        assert_eq!(st, UErrorCode::USING_DEFAULT_WARNING);
        let mut st = UErrorCode::ZERO;
        assert_eq!(
            o.string_by_key_with_fallback(langs.as_ref(), "xx", &mut st),
            None
        );
        assert_eq!(st, UErrorCode::MISSING_RESOURCE_ERROR);
        // A scalar part way restarts the rest of the path at the root.
        let keys = o.by_key_with_fallback(Some(&top), "Keys", &mut ok());
        let mut st = UErrorCode::ZERO;
        assert_eq!(
            o.string_by_key_with_fallback(keys.as_ref(), "calendar/Languages/en", &mut st),
            Some("Englisch")
        );
        let mut st = UErrorCode::ZERO;
        assert_eq!(
            o.string_by_key_with_fallback(keys.as_ref(), "calendar/", &mut st),
            Some("Kalender AT")
        );
        let o = open(t, b"en", "en_US").unwrap();
        let top = o.top();
        let langs = o.by_key_with_fallback(Some(&top), "Languages", &mut ok());
        let mut st = UErrorCode::ZERO;
        assert_eq!(
            o.string_by_key_with_fallback(langs.as_ref(), "fr", &mut st),
            None
        );
        assert_eq!(st, UErrorCode::MISSING_RESOURCE_ERROR);
        let mut st = UErrorCode::ZERO;
        let arr = o.by_key(Some(&top), "Arr", &mut st);
        assert_eq!(string_by_index(arr.as_ref(), 1, &mut st), Some("b"));
        assert_eq!(string_by_index(arr.as_ref(), 2, &mut st), None);
        assert_eq!(st, UErrorCode::MISSING_RESOURCE_ERROR);
        // The keys follow each other in the strings: a key with a newline is
        // none of them, nor is a part of one.
        for missing in [
            "",
            "e",
            "en\nfr",
            "en\nfr\n",
            "en\n",
            "en\x01",
            "\n",
            "Languages\nde",
        ] {
            assert!(langs.as_ref().unwrap().node.item_by_key(missing).is_none());
        }
        assert_eq!(strtol_index("+1"), Some(1));
        assert_eq!(strtol_index("4294967297"), Some(1));
        assert_eq!(strtol_index("1x"), None);
    }

    /// Whether the tree in the program has just what its text file has.
    fn same(tree: &'static Tree, bundles: &[Source]) {
        fn same_item(node: Node, item: &Item) -> bool {
            match (node, item) {
                (Node::Str(a), Item::Str(b)) => a == b,
                (Node::Alias(a), Item::Alias(b)) => a == *b,
                (Node::Array(a), Item::Array(b)) => {
                    a.len == b.len() && a.iter().zip(b).all(|(a, b)| same_item(a, b))
                }
                (Node::Table(a), Item::Table(b)) => {
                    a.len == b.len()
                        && a.iter()
                            .zip(b)
                            .all(|((k, a), (key, b))| k == *key && same_item(a, b))
                        && b.iter()
                            .all(|(key, b)| a.get(key).is_some_and(|a| same_item(a, b)))
                }
                _ => false,
            }
        }
        assert_eq!(tree.short(0), bundles.len());
        assert_eq!(tree.root_bundle().name(), "root");
        for b in bundles {
            let found = tree.bundle(b.name).expect(b.name);
            assert_eq!(
                (found.name(), found.alias(), found.parent()),
                (b.name, b.alias, b.parent)
            );
            assert!(same_item(found.root(), &b.root), "{}", b.name);
        }
        for missing in ["", "a", "de_", "de\n", "de\x01", "de\nde_AT", "rooz", "zzz"] {
            assert!(tree.bundle(missing).is_none(), "{missing}");
            assert_eq!(tree.root(missing).size(), 0);
        }
    }

    #[test]
    fn the_program_has_what_the_text_files_have() {
        use crate::locdisp::{cal, curr, lang, num, region, zone};
        same(lang(), &writer::parse_tree(include_str!("lang.txt")));
        same(region(), &writer::parse_tree(include_str!("region.txt")));
        same(curr(), &writer::parse_tree(include_str!("curr.txt")));
        same(num(), &writer::parse_tree(include_str!("num.txt")));
        same(cal(), &writer::parse_tree(include_str!("cal.txt")));
        same(zone(), &writer::parse_tree(include_str!("zone.txt")));
        same(
            crate::icu4x::rbnf::rules(),
            &writer::parse_rules(include_str!("../icu4x/rbnf_data.txt")),
        );
    }

    #[test]
    #[should_panic(expected = "not in order")]
    fn a_table_out_of_order_is_refused() {
        writer::write(writer::parse_tree("@B root\nb\t1\na\t2\n"));
    }
}
