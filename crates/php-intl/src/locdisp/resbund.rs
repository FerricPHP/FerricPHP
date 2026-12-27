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
//! The trees come from `tools/gen_display_names.py`; a bundle is parsed
//! the first time a chain reaches it.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::error::UErrorCode;
use crate::icu4x::locale_fallback::parent_locale_id;

/// A resource: a string, a table (items in key order), an array, or an
/// alias (`/LOCALE/` and a key path; only `num` has them).
#[derive(Debug)]
pub enum Node {
    Str(&'static str),
    Table(Vec<(&'static str, Node)>),
    Array(Vec<Node>),
    Alias(&'static str),
}

impl Node {
    fn is_container(&self) -> bool {
        !matches!(self, Self::Str(_))
    }

    /// `res_countArrayItems()`: 1 for a scalar.
    fn size(&self) -> usize {
        match self {
            Self::Str(_) | Self::Alias(_) => 1,
            Self::Table(t) => t.len(),
            Self::Array(a) => a.len(),
        }
    }

    /// `res_getTableItemByKey()`: tables only.
    pub fn item_by_key(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Table(t) => t
                .binary_search_by(|(k, _)| k.as_bytes().cmp(key.as_bytes()))
                .ok()
                .map(|i| &t[i].1),
            _ => None,
        }
    }

    /// The item at `i` of a table or array.
    fn item_by_index(&self, i: usize) -> Option<&Self> {
        match self {
            Self::Table(t) => t.get(i).map(|(_, n)| n),
            Self::Array(a) => a.get(i),
            Self::Str(_) | Self::Alias(_) => None,
        }
    }
}

/// One bundle of a tree.
#[derive(Debug)]
struct Bundle {
    /// Its lines after `@B name`.
    body: &'static str,
    alias: Option<&'static str>,
    parent: Option<&'static str>,
    root: OnceLock<Node>,
}

/// A tree of bundles (`lang`, `region`, `curr`).
#[derive(Debug)]
pub struct Tree {
    bundles: HashMap<&'static str, Bundle>,
}

impl Tree {
    /// Indexes the bundles of a `tools/gen_display_names.py` tree.
    pub fn new(data: &'static str) -> Self {
        let mut bundles = HashMap::new();
        let data = data.strip_prefix("@B ").unwrap_or("");
        for section in data.split("\n@B ") {
            let (name, body) = section.split_once('\n').unwrap_or((section, ""));
            let mut alias = None;
            let mut parent = None;
            for line in body.lines().take(2) {
                if let Some(a) = line.strip_prefix("@A ") {
                    alias = Some(a);
                } else if let Some(p) = line.strip_prefix("@P ") {
                    parent = Some(p);
                }
            }
            bundles.insert(
                name,
                Bundle {
                    body,
                    alias,
                    parent,
                    root: OnceLock::new(),
                },
            );
        }
        Self { bundles }
    }

    /// The root table of bundle `name` (an empty one when it does not
    /// exist).
    pub fn root(&self, name: &str) -> &Node {
        static EMPTY: Node = Node::Table(Vec::new());
        self.bundles
            .get(name)
            .map_or(&EMPTY, |b| b.root.get_or_init(|| parse(b.body)))
    }

    /// `init_entry()`: the bundle `name` opens, following `%%ALIAS`, if
    /// it has real data.
    fn init_entry(&self, name: &str) -> Option<&'static str> {
        let name = if name.is_empty() { "root" } else { name };
        let (&key, b) = self.bundles.get_key_value(name)?;
        match b.alias {
            Some(target) if !target.is_empty() => self.init_entry(target),
            _ => Some(key),
        }
    }
}

/// Parses a bundle's lines into its root table.
fn parse(body: &'static str) -> Node {
    enum Frame {
        Table(&'static str, Vec<(&'static str, Node)>),
        Array(&'static str, Vec<Node>),
    }
    fn push(stack: &mut [Frame], key: &'static str, node: Node) {
        match stack.last_mut() {
            Some(Frame::Table(_, items)) => items.push((key, node)),
            Some(Frame::Array(_, items)) => items.push(node),
            None => {}
        }
    }
    let mut stack = vec![Frame::Table("", Vec::new())];
    for line in body.lines() {
        if line.starts_with('@') {
            continue;
        }
        if let Some(k) = line.strip_prefix('{') {
            stack.push(Frame::Table(k, Vec::new()));
        } else if let Some(k) = line.strip_prefix('[') {
            stack.push(Frame::Array(k, Vec::new()));
        } else if line == "}" || line == "]" {
            if stack.len() > 1 {
                let (key, node) = match stack.pop() {
                    Some(Frame::Table(k, items)) => (k, Node::Table(items)),
                    Some(Frame::Array(k, items)) => (k, Node::Array(items)),
                    None => continue,
                };
                push(&mut stack, key, node);
            }
        } else if let Some(a) = line.strip_prefix('>') {
            let (k, v) = a.split_once('\t').unwrap_or((a, ""));
            push(&mut stack, k, Node::Alias(v));
        } else {
            let (k, v) = line.split_once('\t').unwrap_or((line, ""));
            push(&mut stack, k, Node::Str(v));
        }
    }
    match stack.into_iter().next() {
        Some(Frame::Table(_, items)) => Node::Table(items),
        _ => Node::Table(Vec::new()),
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
    bundle: Option<&'static str>,
    is_root: bool,
    has_chopped: bool,
    is_default: bool,
    /// A locale ID without a bundle was tried (`U_USING_FALLBACK_WARNING`).
    missed: bool,
}

/// `findFirstExisting()` for `URES_OPEN_LOCALE_DEFAULT_ROOT`; `name` is
/// left as the next locale ID to try.
fn find_first_existing(tree: &Tree, name: &mut String, default: &str) -> Found {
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
            Some(r) => r.clone_into(name),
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
fn load_parents(tree: &Tree, chain: &mut Vec<Option<&'static str>>, name: &mut String) {
    loop {
        if let Some(Some(t1)) = chain.last() {
            if let Some(p) = tree.bundles.get(t1).and_then(|b| b.parent) {
                p.clone_into(name);
                if name == "root" {
                    return;
                }
            }
        }
        let t2 = tree.init_entry(name);
        if chain.last() == Some(&t2) && t2.is_some() {
            // ICU links the entry to itself, which ends its loop.
            return;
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
    pub chain: Vec<&'static str>,
    pub status: UErrorCode,
    /// `uloc_getDefault()`, for the warnings of fallback lookups.
    default: String,
}

/// `ures_open(path, locale_id)`: `uloc_getBaseName()`, then
/// `entryOpen(URES_OPEN_LOCALE_DEFAULT_ROOT)`.
pub fn open(tree: &'static Tree, locale_id: &[u8], default: &str) -> Result<Opened, UErrorCode> {
    let base = crate::uloc::base_name(locale_id).map_err(|_| UErrorCode::ILLEGAL_ARGUMENT_ERROR)?;
    let mut name = String::from_utf8_lossy(&base).into_owned();
    let mut chain: Vec<Option<&'static str>> = Vec::new();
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
    let mut chain: Vec<&'static str> = chain.into_iter().flatten().collect();
    if chain.last() != Some(&"root") {
        chain.push("root");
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
    node: &'static Node,
    /// `fHasFallback`: the opened bundle itself.
    top: bool,
}

impl Opened {
    /// The root table of bundle `entry` of the chain.
    pub fn root(&self, entry: usize) -> &'static Node {
        self.tree.root(self.chain[entry])
    }

    /// The resource at key path `path` (`a/b/0`: an array part is an
    /// index) in the first bundle of the chain that has it, following
    /// aliases: a `/LOCALE/` alias, met at any part of the path, restarts
    /// its key path with the rest of `path` from the opened bundle
    /// (`getAliasTargetAsResourceBundle()`, for the aliases ICU's locale
    /// data has).
    pub fn lookup_node(&self, path: &str) -> Option<&'static Node> {
        self.lookup_at(path, 0)
    }

    /// The string at key path `path`, as [`Self::lookup_node`] finds it.
    pub fn lookup(&self, path: &str) -> Option<&'static str> {
        match self.lookup_node(path)? {
            Node::Str(s) => Some(s),
            _ => None,
        }
    }

    fn lookup_at(&self, path: &str, depth: u32) -> Option<&'static Node> {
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
            return Some(node);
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
        let name = self.chain[entry];
        if name == self.default || name == "root" {
            UErrorCode::USING_DEFAULT_WARNING
        } else {
            UErrorCode::USING_FALLBACK_WARNING
        }
    }

    fn child(res: &Res, entry: usize, key: &str, node: &'static Node) -> Res {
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
fn table_item_by_key_path<'a>(table: &'a Node, key: &str) -> Option<&'a Node> {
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
fn find_resource<'a, 'p>(r: &'a Node, path: &'p str) -> (Option<&'a Node>, &'p str) {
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
    use super::*;

    fn tree() -> &'static Tree {
        static T: OnceLock<Tree> = OnceLock::new();
        T.get_or_init(|| {
            Tree::new(concat!(
                "@B de\n{Keys\ncalendar\tKalender\n}\n{Languages\nde\tDeutsch\nen\tEnglisch\n}\n",
                "@B de_AT\n{Keys\ncalendar\tKalender AT\n}\n{Languages\nde\tÖsterreichisches Deutsch\n}\n",
                "@B de_CH\n@P de\n",
                "@B en\n{Languages\nen\tEnglish\nfr\t\u{2205}\u{2205}\u{2205}\n}\n[Arr\n\ta\n\tb\n]\n",
                "@B root\n{Languages\nund\tUnknown\n}\n",
                "@B zh_TW\n@A zh_Hant_TW\n",
                "@B zh_Hant_TW\n",
                "@B zh_Hant\n",
                "@B zh\n",
            ))
        })
    }

    fn ok() -> UErrorCode {
        UErrorCode::ZERO
    }

    #[test]
    fn chains() {
        let t = tree();
        let o = open(t, b"de_AT", "en_US").unwrap();
        assert_eq!(o.chain, ["de_AT", "de", "root"]);
        assert_eq!(o.status, UErrorCode::ZERO);
        let o = open(t, b"de_DE", "en_US").unwrap();
        assert_eq!(o.chain, ["de", "root"]);
        assert_eq!(o.status, UErrorCode::USING_FALLBACK_WARNING);
        let o = open(t, b"xx", "en_US").unwrap();
        assert_eq!(o.chain, ["en", "root"]);
        assert_eq!(o.status, UErrorCode::USING_DEFAULT_WARNING);
        let o = open(t, b"zh_TW", "en_US").unwrap();
        assert_eq!(o.chain, ["zh_Hant_TW", "zh_Hant", "zh", "root"]);
        let o = open(t, b"", "en_US").unwrap();
        assert_eq!(o.chain, ["root"]);
        assert_eq!(o.status, UErrorCode::ZERO);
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
        assert_eq!(strtol_index("+1"), Some(1));
        assert_eq!(strtol_index("4294967297"), Some(1));
        assert_eq!(strtol_index("1x"), None);
    }
}
