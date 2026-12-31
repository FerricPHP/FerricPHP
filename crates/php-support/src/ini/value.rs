// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Values produced by the INI parser and the ordered map that
//! `parse_ini_string()` returns.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

/// A scalar value as the INI parser hands it to its callback.
#[derive(Debug, Clone, PartialEq)]
pub enum IniScalar {
    /// A string (the only kind produced outside `INI_SCANNER_TYPED`).
    Str(Vec<u8>),
    /// An integer (typed mode numbers and `|`/`&`/`^`/`~`/`!` results).
    Long(i64),
    /// A float (typed mode).
    Double(f64),
    /// `true`/`on`/`yes` and `false`/`off`/`no`/`none` in typed mode.
    Bool(bool),
    /// `null` in typed mode.
    Null,
}

impl IniScalar {
    /// String form as PHP's `zval_get_string()` would produce it (floats
    /// use precision 14, matching the default `precision` INI setting).
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Str(s) => s.clone(),
            Self::Long(l) => l.to_string().into_bytes(),
            Self::Double(d) => {
                crate::fmt::format_double(*d, 14, crate::fmt::DoubleMode::Plain).into_bytes()
            }
            Self::Bool(true) => b"1".to_vec(),
            Self::Bool(false) | Self::Null => Vec::new(),
        }
    }

    /// [`Self::to_bytes`] without the copy of a string.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        match self {
            Self::Str(s) => s,
            other => other.to_bytes(),
        }
    }
}

/// An array key (`zend_ulong` index or string).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IniKey {
    /// Integer key.
    Int(i64),
    /// String key.
    Str(Vec<u8>),
}

#[derive(PartialEq, Eq, Hash)]
enum IniKeyRef<'a> {
    Int(i64),
    Str(&'a [u8]),
}

trait IniKeyLookup {
    fn key_ref(&self) -> IniKeyRef<'_>;
}

impl IniKeyLookup for IniKey {
    fn key_ref(&self) -> IniKeyRef<'_> {
        match self {
            IniKey::Int(i) => IniKeyRef::Int(*i),
            IniKey::Str(s) => IniKeyRef::Str(s.as_slice()),
        }
    }
}

impl IniKeyLookup for IniKeyRef<'_> {
    fn key_ref(&self) -> IniKeyRef<'_> {
        match *self {
            IniKeyRef::Int(i) => IniKeyRef::Int(i),
            IniKeyRef::Str(s) => IniKeyRef::Str(s),
        }
    }
}

impl PartialEq for dyn IniKeyLookup + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.key_ref() == other.key_ref()
    }
}

impl Eq for dyn IniKeyLookup + '_ {}

impl Hash for dyn IniKeyLookup + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_ref().hash(state);
    }
}

impl Hash for IniKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_ref().hash(state);
    }
}

impl<'a> Borrow<dyn IniKeyLookup + 'a> for IniKey {
    fn borrow(&self) -> &(dyn IniKeyLookup + 'a) {
        self
    }
}

impl IniKey {
    /// Converts a string key the way `zend_symtable_update()` does:
    /// canonical decimal integers become integer keys.
    pub fn symtable(key: &[u8]) -> Self {
        match canonical_int(key) {
            Some(i) => Self::Int(i),
            None => Self::Str(key.to_vec()),
        }
    }
}

/// `ZEND_HANDLE_NUMERIC_STR`: `"123"`, `"-5"` and `"0"` are integers,
/// `"0123"`, `"-0"`, `" 1"`, `"1 "`, `"+1"` and out-of-range values are not.
fn canonical_int(s: &[u8]) -> Option<i64> {
    let digits = s.strip_prefix(b"-").unwrap_or(s);
    if digits.is_empty() || digits.len() > 20 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if digits[0] == b'0' && (digits.len() > 1 || s.len() != digits.len()) {
        return None;
    }
    std::str::from_utf8(s).ok()?.parse::<i64>().ok()
}

/// A value stored in an [`IniMap`].
#[derive(Debug, Clone, PartialEq)]
pub enum IniValue {
    /// A scalar.
    Scalar(IniScalar),
    /// A nested array (sections, `a[] = …` entries).
    Array(IniMap),
}

impl From<IniScalar> for IniValue {
    fn from(s: IniScalar) -> Self {
        Self::Scalar(s)
    }
}

/// A multiply-rotate hasher (the Fx scheme): the keys are short names
/// from the configuration, so `SipHash`'s `DoS` resistance buys nothing and
/// costs ~300 instructions per `get_cfg_var()` lookup.
#[derive(Default)]
struct FastHasher(u64);

impl FastHasher {
    const K: u64 = 0x517c_c1b7_2722_0a95;

    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(Self::K);
    }
}

impl Hasher for FastHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            let mut w = [0u8; 8];
            w.copy_from_slice(c);
            self.add(u64::from_le_bytes(w));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut w = [0u8; 8];
            w[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(w));
        }
    }

    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }

    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }

    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// An insertion-ordered map with PHP array semantics (enough of them for
/// `parse_ini_string()` results).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IniMap {
    entries: Vec<(IniKey, IniValue)>,
    index: HashMap<IniKey, usize, BuildHasherDefault<FastHasher>>,
    next_free: Option<i64>,
}

impl IniMap {
    /// An empty map.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of elements.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the map is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Iterates in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&IniKey, &IniValue)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }

    /// The value of the entry `at` places from the first ([`Self::iter`]).
    pub fn value_at(&self, at: usize) -> Option<&IniValue> {
        self.entries.get(at).map(|(_, v)| v)
    }

    /// Looks up a key.
    pub fn get(&self, key: &IniKey) -> Option<&IniValue> {
        self.index.get(key).map(|&i| &self.entries[i].1)
    }

    /// Looks up an exact byte-string key without allocating.
    pub fn get_bytes(&self, key: &[u8]) -> Option<&IniValue> {
        let lookup = IniKeyRef::Str(key);
        self.index
            .get(&lookup as &dyn IniKeyLookup)
            .map(|&i| &self.entries[i].1)
    }

    /// Looks up a string key with symtable semantics without allocating.
    pub fn get_str(&self, key: &str) -> Option<&IniValue> {
        let lookup = match canonical_int(key.as_bytes()) {
            Some(i) => IniKeyRef::Int(i),
            None => IniKeyRef::Str(key.as_bytes()),
        };
        self.index
            .get(&lookup as &dyn IniKeyLookup)
            .map(|&i| &self.entries[i].1)
    }

    /// Mutable lookup.
    pub fn get_mut(&mut self, key: &IniKey) -> Option<&mut IniValue> {
        self.index.get(key).map(|&i| &mut self.entries[i].1)
    }

    fn bump_next_free(&mut self, key: &IniKey) {
        if let IniKey::Int(h) = *key {
            if self.next_free.is_none_or(|n| h >= n) {
                self.next_free = Some(h.saturating_add(1));
            }
        }
    }

    /// Inserts or updates (`zend_hash_update`); the position of an existing
    /// key is kept.
    pub fn insert(&mut self, key: IniKey, value: IniValue) {
        if let Some(&i) = self.index.get(&key) {
            self.entries[i].1 = value;
            return;
        }
        self.bump_next_free(&key);
        self.index.insert(key.clone(), self.entries.len());
        self.entries.push((key, value));
    }

    /// Appends with the next free integer key (`add_next_index_zval`).
    /// Returns `false` when no key is available.
    pub fn push(&mut self, value: IniValue) -> bool {
        let key = IniKey::Int(self.next_free.unwrap_or(0));
        if self.index.contains_key(&key) {
            return false;
        }
        self.insert(key, value);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symtable_keys() {
        assert_eq!(IniKey::symtable(b"10"), IniKey::Int(10));
        assert_eq!(IniKey::symtable(b"-3"), IniKey::Int(-3));
        assert_eq!(IniKey::symtable(b"0"), IniKey::Int(0));
        assert_eq!(IniKey::symtable(b"-0"), IniKey::Str(b"-0".to_vec()));
        assert_eq!(IniKey::symtable(b"010"), IniKey::Str(b"010".to_vec()));
        assert_eq!(IniKey::symtable(b"1 "), IniKey::Str(b"1 ".to_vec()));
        assert_eq!(IniKey::symtable(b"+1"), IniKey::Str(b"+1".to_vec()));
        assert_eq!(
            IniKey::symtable(b"9223372036854775808"),
            IniKey::Str(b"9223372036854775808".to_vec())
        );
        assert_eq!(
            IniKey::symtable(b"-9223372036854775808"),
            IniKey::Int(i64::MIN)
        );
    }

    #[test]
    fn map_semantics() {
        let mut m = IniMap::new();
        assert!(m.push(IniScalar::Long(1).into()));
        m.insert(IniKey::Int(5), IniScalar::Long(2).into());
        assert!(m.push(IniScalar::Long(3).into()));
        assert_eq!(
            m.get(&IniKey::Int(6)),
            Some(&IniValue::Scalar(IniScalar::Long(3)))
        );
        m.insert(IniKey::Int(0), IniScalar::Null.into());
        assert_eq!(
            m.iter().next().map(|(k, _)| k.clone()),
            Some(IniKey::Int(0))
        );
        assert_eq!(m.len(), 3);
        let mut n = IniMap::new();
        n.insert(IniKey::Int(-5), IniScalar::Null.into());
        n.push(IniScalar::Null.into());
        assert!(n.get(&IniKey::Int(-4)).is_some());
        let mut x = IniMap::new();
        x.insert(IniKey::Int(i64::MAX), IniScalar::Null.into());
        assert!(!x.push(IniScalar::Null.into()));
    }

    #[test]
    fn scalar_bytes() {
        assert_eq!(IniScalar::Double(1.5).to_bytes(), b"1.5");
        assert_eq!(IniScalar::Bool(true).to_bytes(), b"1");
        assert_eq!(IniScalar::Null.to_bytes(), b"");
    }
}
