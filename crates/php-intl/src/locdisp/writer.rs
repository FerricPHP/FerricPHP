// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Writes the resource trees (`layout.rs` has the layout) from the text
//! files of `tools/gen_display_names.py` and `tools/gen_rbnf.py`.  Only
//! `build.rs` and the tests run this.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use super::layout::{ALIAS, ARRAY, HEAD, LONG, NONE, SHORT, STRING, TABLE};

/// A resource, as the text files give it.
pub enum Item<'a> {
    Str(Cow<'a, str>),
    Alias(&'a str),
    Table(Vec<(&'a str, Item<'a>)>),
    Array(Vec<Item<'a>>),
}

/// A bundle of a tree.
pub struct Bundle<'a> {
    pub name: &'a str,
    pub alias: Option<&'a str>,
    pub parent: Option<&'a str>,
    pub root: Item<'a>,
}

/// The bundles of a `tools/gen_display_names.py` tree.
pub fn parse_tree(text: &str) -> Vec<Bundle<'_>> {
    let mut bundles = Vec::new();
    // The open containers of the bundle, with their keys.
    let mut open: Vec<(&str, Item)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("@B ") {
            assert!(open.is_empty(), "{name}: the bundle before it is open");
            bundles.push(Bundle {
                name,
                alias: None,
                parent: None,
                root: Item::Table(Vec::new()),
            });
            continue;
        }
        let bundle = bundles.last_mut().expect("a bundle's name");
        let (key, item) = if let Some(alias) = line.strip_prefix("@A ") {
            bundle.alias = Some(alias);
            continue;
        } else if let Some(parent) = line.strip_prefix("@P ") {
            bundle.parent = Some(parent);
            continue;
        } else if let Some(key) = line.strip_prefix('{') {
            open.push((key, Item::Table(Vec::new())));
            continue;
        } else if let Some(key) = line.strip_prefix('[') {
            open.push((key, Item::Array(Vec::new())));
            continue;
        } else if line == "}" || line == "]" {
            open.pop().expect("an open table or array")
        } else if let Some(alias) = line.strip_prefix('>') {
            let (key, path) = alias.split_once('\t').expect("an alias's path");
            (key, Item::Alias(path))
        } else {
            let (key, s) = line.split_once('\t').expect("a string");
            (key, Item::Str(Cow::Borrowed(s)))
        };
        match open.last_mut().map_or(&mut bundle.root, |(_, items)| items) {
            Item::Table(items) => items.push((key, item)),
            Item::Array(items) => items.push(item),
            Item::Str(_) | Item::Alias(_) => unreachable!("only containers are open"),
        }
    }
    assert!(open.is_empty(), "the last bundle is open");
    bundles
}

/// The bundles of `tools/gen_rbnf.py`'s file: a table of the rules' types,
/// the lines of each type's rules put together.
pub fn parse_rules(text: &str) -> Vec<Bundle<'_>> {
    fn bundle<'a, 'b>(bundles: &'b mut Vec<Bundle<'a>>, name: &'a str) -> &'b mut Bundle<'a> {
        let i = bundles.iter().position(|b| b.name == name);
        let i = i.unwrap_or_else(|| {
            bundles.push(Bundle {
                name,
                alias: None,
                parent: None,
                root: Item::Table(Vec::new()),
            });
            bundles.len() - 1
        });
        &mut bundles[i]
    }
    let mut bundles = Vec::new();
    let mut current = None;
    for line in text.lines() {
        if let Some(rules) = line.strip_prefix('|') {
            let (name, kind) = current.expect("the rules' type");
            let Item::Table(kinds) = &mut bundle(&mut bundles, name).root else {
                unreachable!("made as a table");
            };
            match kinds.binary_search_by_key(&kind, |&(k, _)| k) {
                Ok(i) => {
                    if let Item::Str(s) = &mut kinds[i].1 {
                        s.to_mut().push_str(rules);
                    }
                }
                Err(i) => kinds.insert(i, (kind, Item::Str(Cow::Borrowed(rules)))),
            }
            continue;
        }
        let Some(mark @ ('@' | '^' | '=')) = line.chars().next() else {
            continue;
        };
        let (name, value) = line[1..].split_once(' ').expect("a name and a value");
        let b = bundle(&mut bundles, name);
        match mark {
            '@' => current = Some((name, value)),
            '^' => b.parent = Some(value).filter(|&p| p != "-"),
            _ => b.alias = Some(value),
        }
    }
    bundles
}

/// A tree's strings and nodes.
///
/// # Panics
///
/// When two bundles have one name, none is called `root`, or a table's keys
/// are not in byte order or not distinct: the reader searches by halves.
pub fn write(mut bundles: Vec<Bundle<'_>>) -> (String, Vec<u8>) {
    bundles.sort_by_key(|b| b.name);
    assert!(
        bundles.windows(2).all(|w| w[0].name < w[1].name),
        "a bundle is there twice"
    );
    let place = |i: usize| SHORT + LONG + 4 * i * LONG;
    let root = bundles.iter().position(|b| b.name == "root");
    let root = root.expect("each chain ends in it");
    let mut keys = BTreeSet::new();
    for b in &bundles {
        collect_keys(&b.root, &mut keys);
    }
    let mut searched = keys.iter().copied().chain(bundles.iter().map(|b| b.name));
    assert!(
        searched.all(|s| s.bytes().all(|b| b > b'\n')),
        "the newline after a string has to be below its bytes"
    );
    let mut w = Writer::default();
    for key in keys {
        w.string(key);
    }
    let names: Vec<usize> = bundles.iter().map(|b| w.string(b.name)).collect();
    // The bundles' place, filled in when their resources have theirs.
    w.nodes.extend(short(bundles.len()));
    w.nodes.extend(long(place(root)));
    w.nodes.resize(place(bundles.len()), 0);
    for (i, b) in bundles.iter().enumerate() {
        let alias = b.alias.map_or(NONE, |s| w.string(s));
        let parent = b.parent.map_or(NONE, |s| w.string(s));
        let root = w.resource(&b.root);
        for (j, v) in [names[i], alias, parent, root].into_iter().enumerate() {
            let at = place(i) + j * LONG;
            w.nodes[at..at + LONG].copy_from_slice(&long(v));
        }
    }
    w.strings.push_str(&"\n".repeat(HEAD));
    (w.strings, w.nodes)
}

fn collect_keys<'a>(item: &Item<'a>, keys: &mut BTreeSet<&'a str>) {
    match item {
        Item::Str(_) | Item::Alias(_) => {}
        Item::Table(items) => {
            for (key, item) in items {
                keys.insert(key);
                collect_keys(item, keys);
            }
        }
        Item::Array(items) => items.iter().for_each(|item| collect_keys(item, keys)),
    }
}

fn short(n: usize) -> [u8; SHORT] {
    u16::try_from(n)
        .expect("a table has few keys, and they come first")
        .to_le_bytes()
}

fn long(n: usize) -> [u8; LONG] {
    assert!(n <= NONE, "an offset has three bytes");
    let b = n.to_le_bytes();
    [b[0], b[1], b[2]]
}

fn tagged(at: usize, kind: usize) -> usize {
    at << 2 | kind
}

#[derive(Default)]
struct Writer {
    strings: String,
    nodes: Vec<u8>,
    /// Where each string is.
    string_at: HashMap<String, usize>,
    /// Where each container and each list of keys is, by its bytes.
    piece_at: HashMap<Vec<u8>, usize>,
}

impl Writer {
    fn string(&mut self, s: &str) -> usize {
        if let Some(&at) = self.string_at.get(s) {
            return at;
        }
        assert!(!s.contains('\n'), "a newline ends a string");
        let at = self.strings.len();
        self.strings.push_str(s);
        self.strings.push('\n');
        self.string_at.insert(s.to_owned(), at);
        at
    }

    fn piece(&mut self, bytes: Vec<u8>) -> usize {
        let nodes = &mut self.nodes;
        *self.piece_at.entry(bytes).or_insert_with_key(|bytes| {
            let at = nodes.len();
            nodes.extend(bytes);
            at
        })
    }

    fn resource(&mut self, item: &Item) -> usize {
        match item {
            Item::Str(s) => tagged(self.string(s), STRING),
            Item::Alias(path) => tagged(self.string(path), ALIAS),
            Item::Table(items) => {
                assert!(
                    items.windows(2).all(|w| w[0].0 < w[1].0),
                    "a table's keys are not in order"
                );
                let mut keys = short(items.len()).to_vec();
                for (key, _) in items {
                    keys.extend(short(self.string(key)));
                }
                let mut table = long(self.piece(keys)).to_vec();
                for (_, item) in items {
                    table.extend(long(self.resource(item)));
                }
                tagged(self.piece(table), TABLE)
            }
            Item::Array(items) => {
                let mut array = short(items.len()).to_vec();
                for item in items {
                    array.extend(long(self.resource(item)));
                }
                tagged(self.piece(array), ARRAY)
            }
        }
    }
}
