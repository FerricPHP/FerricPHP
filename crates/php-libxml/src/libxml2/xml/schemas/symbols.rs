// Derived from libxml2 2.15.3 xmlschemas.c.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! The names of a schema as numbers. libxml2 puts the names of the schema and of the document into
//! one dictionary (`xmlDictLookup`) and compares addresses; here a name of the document is looked
//! up once for each address it is at.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::ptr;

use super::node::{Attr, Node};

pub(super) const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";

/// The number of a local name or of the URI of a namespace.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Symbol(u32);

impl Symbol {
    /// No namespace.
    pub(super) const NONE: Self = Self(0);
    /// Any string that isn't in the schema.
    const UNKNOWN: Self = Self(1);
    pub(super) const XSI: Self = Self(2);
    pub(super) const TYPE: Self = Self(3);
    pub(super) const NIL: Self = Self(4);
    const SCHEMA_LOCATION: Self = Self(5);
    const NO_NAMESPACE_SCHEMA_LOCATION: Self = Self(6);
}

/// The strings that have a number in every schema, from [`Symbol::XSI`] on.
const KNOWN: [&str; 5] = [
    XSI,
    "type",
    "nil",
    "schemaLocation",
    "noNamespaceSchemaLocation",
];

/// Namespace and local name.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct Name {
    pub(super) ns: Symbol,
    pub(super) local: Symbol,
}

impl Name {
    /// Whether it is one of the attributes that say something about the validation.
    pub(super) fn is_meta(self) -> bool {
        self.ns == Symbol::XSI
            && matches!(
                self.local,
                Symbol::TYPE
                    | Symbol::NIL
                    | Symbol::SCHEMA_LOCATION
                    | Symbol::NO_NAMESPACE_SCHEMA_LOCATION
            )
    }
}

/// A quick hash. Only names of the schema are ever put into a table.
#[derive(Default)]
pub(super) struct Mix(u64);

impl Mix {
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for Mix {
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for word in words {
            self.add(u64::from_le_bytes(*word));
        }
        let rest = rest.iter().fold(0, |word, b| word << 8 | u64::from(*b));
        self.add(rest);
    }

    fn write_u32(&mut self, number: u32) {
        self.add(number.into());
    }

    fn write_usize(&mut self, number: usize) {
        self.add(number as u64);
    }

    fn finish(&self) -> u64 {
        self.0.rotate_left(26)
    }
}

pub(super) type Table<K, V> = HashMap<K, V, BuildHasherDefault<Mix>>;

#[derive(Debug)]
pub(super) struct Symbols {
    ids: Table<Box<[u8]>, Symbol>,
    texts: Vec<String>,
}

impl Default for Symbols {
    fn default() -> Self {
        let mut symbols = Self {
            ids: Table::default(),
            texts: Vec::new(),
        };
        for text in KNOWN {
            symbols.intern(text);
        }
        symbols
    }
}

impl Symbols {
    /// The number of a string of the schema.
    pub(super) fn intern(&mut self, text: &str) -> Symbol {
        if let Some(&symbol) = self.ids.get(text.as_bytes()) {
            return symbol;
        }
        let count = u32::try_from(self.texts.len()).unwrap_or(u32::MAX);
        let symbol = Symbol(count.saturating_add(Symbol::XSI.0));
        self.texts.push(text.to_string());
        self.ids.insert(text.as_bytes().into(), symbol);
        symbol
    }

    pub(super) fn intern_ns(&mut self, ns: Option<&str>) -> Symbol {
        ns.map_or(Symbol::NONE, |ns| self.intern(ns))
    }

    pub(super) fn intern_name(&mut self, name: &(Option<String>, String)) -> Name {
        Name {
            ns: self.intern_ns(name.0.as_deref()),
            local: self.intern(&name.1),
        }
    }

    fn get(&self, text: &[u8]) -> Symbol {
        self.ids.get(text).copied().unwrap_or(Symbol::UNKNOWN)
    }

    pub(super) fn name(&self, ns: Option<&str>, local: &str) -> Name {
        Name {
            ns: ns.map_or(Symbol::NONE, |ns| self.get(ns.as_bytes())),
            local: self.get(local.as_bytes()),
        }
    }

    /// The string of a number of the schema; `None` for [`Symbol::NONE`].
    pub(super) fn text(&self, symbol: Symbol) -> Option<&str> {
        let index = symbol.0.checked_sub(Symbol::XSI.0)?;
        self.texts.get(index as usize).map(String::as_str)
    }
}

const SLOTS: usize = 256;

/// Gives the names of a document their numbers.
pub(super) struct Reader<'m, 'd> {
    symbols: &'m Symbols,
    /// What was found at an address. The strings there stay as they are for `'d`.
    slots: Vec<(*const u8, Symbol)>,
    document: std::marker::PhantomData<&'d ()>,
}

impl<'m, 'd> Reader<'m, 'd> {
    pub(super) fn new(symbols: &'m Symbols) -> Self {
        Self {
            symbols,
            slots: vec![(ptr::null(), Symbol::NONE); SLOTS],
            document: std::marker::PhantomData,
        }
    }

    pub(super) fn element(&mut self, node: Node<'d>) -> Name {
        Name {
            ns: self.at(node.ns_address(), Symbol::NONE),
            local: self.at(node.name_address(), Symbol::UNKNOWN),
        }
    }

    pub(super) fn attribute(&mut self, attr: Attr<'d>) -> Name {
        Name {
            ns: self.at(attr.ns_address(), Symbol::NONE),
            local: self.at(attr.name_address(), Symbol::UNKNOWN),
        }
    }

    /// The number of the string at an address of the document, `empty` for none.
    fn at(&mut self, address: Address<'d>, empty: Symbol) -> Symbol {
        let place = address.get();
        if place.is_null() {
            return empty;
        }
        let number = place as usize;
        let slot = (number >> 4 ^ number >> 12) % SLOTS;
        if self.slots[slot].0 == place {
            return self.slots[slot].1;
        }
        let symbol = match address.bytes() {
            [] => empty,
            text => self.symbols.get(text),
        };
        self.slots[slot] = (place, symbol);
        symbol
    }
}

pub(super) use super::node::Address;

#[cfg(test)]
mod tests {
    use super::{Name, Symbol, Symbols, XSI};

    #[test]
    fn numbers_of_names() {
        let mut symbols = Symbols::default();
        assert_eq!(
            symbols.name(Some(XSI), "type"),
            Name {
                ns: Symbol::XSI,
                local: Symbol::TYPE
            }
        );
        assert!(symbols.name(Some(XSI), "nil").is_meta());
        assert!(symbols
            .name(Some(XSI), "noNamespaceSchemaLocation")
            .is_meta());
        assert!(!symbols.name(None, "nil").is_meta());

        let name = symbols.intern_name(&(None, "a rather long name".to_string()));
        assert_eq!(symbols.name(None, "a rather long name"), name);
        assert_eq!((name.ns, symbols.text(name.ns)), (Symbol::NONE, None));
        assert_eq!(symbols.text(name.local), Some("a rather long name"));

        // What the schema doesn't have is equal to nothing it has.
        assert_eq!(
            symbols.name(Some("urn:x"), "x"),
            Name {
                ns: Symbol::UNKNOWN,
                local: Symbol::UNKNOWN
            }
        );
        let x = symbols.intern_ns(Some("urn:x"));
        assert!(x != Symbol::UNKNOWN && x == symbols.intern("urn:x"));
    }
}
