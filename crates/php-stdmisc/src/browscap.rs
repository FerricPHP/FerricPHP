// Derived from php-src ext/standard/browscap.c. Similarity metric to original: 26%
//   Copyright © The PHP Group and Contributors. Author: Zeev Suraski <zeev@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `get_browser()`: the browscap.ini entry table and the user-agent
//! matcher (`ext/standard/browscap.c`).
//!
//! The binding feeds the INI parser's `INI_SCANNER_RAW` callbacks into
//! [`Browscap::section`] / [`Browscap::entry`] and asks
//! [`Browscap::lookup`] for the capabilities of an agent.

use crate::sys;
use php_runtime::{HashTable, KeyRef, Kind, Value, ZStr};
use std::collections::HashMap;
use std::rc::Rc;

/// `BROWSCAP_NUM_CONTAINS`.
const NUM_CONTAINS: usize = 5;

/// Stack scratch size for lower-casing the input user-agent once per lookup.
const UA_STACK_CAP: usize = 256;

/// `DEFAULT_SECTION_NAME`: the fallback when no pattern matches.
pub const DEFAULT_SECTION_NAME: &[u8] = b"Default Browser Capability Settings";

/// One `[pattern]` section (`browscap_entry`).
#[derive(Debug, Clone)]
struct Entry {
    /// The original-case section name, shared with [`Browscap::index`]'s key
    /// and returned verbatim as `browser_name_pattern`.
    pattern: Rc<[u8]>,
    /// Pre-lowercased pattern (shares `pattern` when already all lower-case;
    /// shared with [`Browscap::exact_lc`]).
    pattern_lc: Rc<[u8]>,
    parent: Option<Box<[u8]>>,
    kv_start: usize,
    kv_end: usize,
    contains_start: [u16; NUM_CONTAINS],
    contains_len: [u8; NUM_CONTAINS],
    /// Leading literal prefix length before the first `*` or `?`.
    prefix_len: u16,
    /// Exact minimum matching agent length (`count(c != b'*')`).
    min_len: u16,
    /// Number of literal (non-wildcard) characters in `pattern` (tie-break score).
    literal_len: u16,
}

/// A diagnostic raised while loading the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadDiagnostic {
    /// `E_WARNING` "Skipping excessively long pattern of length N".
    LongPattern(usize),
    /// `E_CORE_ERROR`: a section is its own parent (the message names the
    /// section; the binding appends the file).
    SelfParent(Vec<u8>),
}

/// The parsed browscap data (`browser_data`).
///
/// # Observability invariants
/// - `exact_lc` preserves C's two-stage exact-match precedence: an
///   all-lowercase section name hits ahead of any mixed-case section
///   (`zend_hash_find_ptr(bdata->htab, lookup_browser_name)`), while among
///   mixed-case sections with the same lower-case spelling the earliest in INI
///   order wins.
/// - Only wildcard patterns (`*` or `?`) are indexed in `by_first` /
///   `wildcard_start`, because wildcard-free sections can only match via
///   `exact_lc`.
/// - Wildcard matching prunes on `literal_len`, `min_len`, pre-lowercased
///   prefix, and `contains`, while tracking `(best_literal_len, best_idx)`
///   across both `by_first[ua_lc[0]]` and `wildcard_start` so ties ALWAYS pick
///   the smaller INI entry index — 100% identical to a full linear scan.
#[derive(Debug, Clone)]
pub struct Browscap {
    /// Entries in hash order (`zend_hash_update_ptr` keeps the position of
    /// a redefined section).
    entries: Vec<Entry>,
    /// Exact original-case pattern -> index into `entries` (for `Parent`
    /// lookups, `DEFAULT_SECTION_NAME`, and section redefinitions).
    index: HashMap<Rc<[u8]>, usize>,
    /// Pre-lowercased pattern -> winning exact-match index into `entries`.
    exact_lc: HashMap<Rc<[u8]>, usize>,
    /// 256-way first-byte index of wildcard entries with `prefix_len >= 1`,
    /// keyed by `pattern_lc[0]`, each bucket in ascending INI order.
    by_first: Box<[Vec<u32>; 256]>,
    /// Wildcard entries starting with `*` or `?` (`prefix_len == 0`), in
    /// ascending INI order.
    wildcard_start: Vec<u32>,
    /// Lower-cased keys and normalized values of every entry (`bdata->kv`).
    kv: Vec<(Box<[u8]>, Box<[u8]>)>,
    /// The section receiving entries (`ctx->current_entry`).
    current: Option<usize>,
    /// Diagnostics raised by the callbacks.
    pub diagnostics: Vec<LoadDiagnostic>,
}

impl Default for Browscap {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn is_placeholder(c: u8) -> bool {
    c == b'?' || c == b'*'
}

/// Full leading literal prefix length (bytes before the first `*` or `?`).
fn compute_prefix_len(pattern: &[u8]) -> u16 {
    let n = pattern
        .iter()
        .position(|&c| is_placeholder(c))
        .unwrap_or(pattern.len());
    u16::try_from(n).unwrap_or(u16::MAX)
}

/// `browscap_compute_contains`: the next literal run of at least two
/// characters (or the last single one) after `start`.
fn compute_contains(pattern: &[u8], start: usize) -> (u16, u8, usize) {
    let mut i = start;
    while i < pattern.len() {
        if !is_placeholder(pattern[i]) && i + 1 < pattern.len() && !is_placeholder(pattern[i + 1]) {
            break;
        }
        i += 1;
    }
    let contains_start = i;
    while i < pattern.len() && !is_placeholder(pattern[i]) {
        i += 1;
    }
    (
        u16::try_from(contains_start).unwrap_or(u16::MAX),
        u8::try_from(i - contains_start).unwrap_or(u8::MAX),
        i,
    )
}

/// `browscap_convert_pattern`: the `browser_name_regex` value.
#[must_use]
pub fn convert_pattern(pattern: &[u8]) -> Vec<u8> {
    let mut t = Vec::with_capacity(pattern.len() * 2 + 4);
    t.extend_from_slice(b"~^");
    for &c in pattern {
        match c {
            b'?' => t.push(b'.'),
            b'*' => t.extend_from_slice(b".*"),
            b'.' | b'\\' | b'(' | b')' | b'~' | b'+' => {
                t.push(b'\\');
                t.push(c);
            }
            _ => t.push(c.to_ascii_lowercase()),
        }
    }
    t.extend_from_slice(b"$~");
    t
}

/// `browscap_compute_regex_len`: exact output length of `browser_name_regex`.
#[inline]
fn regex_len(pattern_lc: &[u8]) -> usize {
    let mut len = pattern_lc.len() + 4;
    for &c in pattern_lc {
        if matches!(c, b'*' | b'.' | b'\\' | b'(' | b')' | b'~' | b'+') {
            len += 1;
        }
    }
    len
}

/// `browscap_convert_pattern` writing straight into a [`ZStr`] from an already
/// lower-cased pattern (zero intermediate `Vec<u8>`).
fn convert_pattern_zstr(pattern_lc: &[u8]) -> ZStr {
    let len = regex_len(pattern_lc);
    ZStr::build(len, |dst| {
        dst[0] = b'~';
        dst[1] = b'^';
        let mut j = 2;
        for &c in pattern_lc {
            match c {
                b'?' => {
                    dst[j] = b'.';
                    j += 1;
                }
                b'*' => {
                    dst[j] = b'.';
                    dst[j + 1] = b'*';
                    j += 2;
                }
                b'.' | b'\\' | b'(' | b')' | b'~' | b'+' => {
                    dst[j] = b'\\';
                    dst[j + 1] = c;
                    j += 2;
                }
                _ => {
                    dst[j] = c;
                    j += 1;
                }
            }
        }
        dst[j] = b'$';
        dst[j + 1] = b'~';
        debug_assert_eq!(j + 2, len);
    })
}

/// The value stored for an INI value: booleans become `"1"` / `""`.
fn normalize_value(v: Vec<u8>) -> Box<[u8]> {
    let eq = |s: &str| v.eq_ignore_ascii_case(s.as_bytes());
    if eq("on") || eq("yes") || eq("true") {
        Box::from(&b"1"[..])
    } else if eq("no") || eq("off") || eq("none") || eq("false") {
        Box::from(&b""[..])
    } else {
        v.into_boxed_slice()
    }
}

/// `browscap_match_string_wildcard`: `*` matches any run, `?` any byte.
/// Both `s` and `pattern_lc` are already ASCII-lowercased.
fn match_wildcard_lc(s: &[u8], pattern_lc: &[u8]) -> bool {
    let (mut p, mut si) = (0usize, 0usize);
    // (pattern position after the `*`, subject position it skipped to).
    let mut restore: Option<(usize, usize)> = None;
    while si < s.len() {
        let pc = pattern_lc.get(p).copied();
        if pc == Some(b'*') {
            p += 1;
            while p < pattern_lc.len() && pattern_lc[p] == b'*' {
                p += 1;
            }
            if p == pattern_lc.len() {
                return true;
            }
            if pattern_lc[p] != b'?' {
                let want = pattern_lc[p];
                let Some(off) = sys::memchr(&s[si..], want) else {
                    return false;
                };
                si += off;
            }
            restore = Some((p, si));
            continue;
        } else if pc == Some(s[si]) || pc == Some(b'?') {
            p += 1;
            si += 1;
            if p != pattern_lc.len() {
                continue;
            }
            if si == s.len() {
                return true;
            }
        }
        // Mismatch: let the last `*` swallow one more byte.
        match restore.as_mut() {
            Some((rp, rs)) => {
                p = *rp;
                *rs += 1;
                si = *rs;
            }
            None => return false,
        }
    }
    while p < pattern_lc.len() && pattern_lc[p] == b'*' {
        p += 1;
    }
    p == pattern_lc.len()
}

/// `zend_memnstr` from `from` over pre-lowercased slices: uses `memchr` for
/// the first byte and checks the last byte before comparing the interior.
#[inline]
fn find_from_lc(hay: &[u8], from: usize, needle_lc: &[u8]) -> Option<usize> {
    let rest = hay.get(from..)?;
    let n = needle_lc.len();
    if n == 0 {
        return Some(from);
    }
    if n > rest.len() {
        return None;
    }
    if n == 1 {
        return sys::memchr(rest, needle_lc[0]).map(|at| from + at);
    }
    let first = needle_lc[0];
    let last_byte = needle_lc[n - 1];
    let max_start = rest.len() - n;
    let mut i = 0;
    while i <= max_start {
        let off = sys::memchr(&rest[i..=max_start], first)?;
        let at = i + off;
        if rest[at + n - 1] == last_byte && rest[at + 1..at + n - 1] == needle_lc[1..n - 1] {
            return Some(from + at);
        }
        i = at + 1;
    }
    None
}

impl Browscap {
    /// An empty table.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
            exact_lc: HashMap::new(),
            by_first: Box::new(std::array::from_fn(|_| Vec::new())),
            wildcard_start: Vec::new(),
            kv: Vec::new(),
            current: None,
            diagnostics: Vec::new(),
        }
    }

    /// Number of sections.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no section was read.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `ZEND_INI_PARSER_SECTION`: starts the entry for `pattern`.
    pub fn section(&mut self, pattern: &[u8]) {
        if pattern.len() > usize::from(u16::MAX) {
            self.diagnostics
                .push(LoadDiagnostic::LongPattern(pattern.len()));
            return;
        }
        let prefix_len = compute_prefix_len(pattern);
        let prefix = usize::from(prefix_len);
        let has_wildcard = prefix < pattern.len();
        let mut non_star = prefix;
        let mut literal = prefix;
        for &c in &pattern[prefix..] {
            if c != b'*' {
                non_star += 1;
                if c != b'?' {
                    literal += 1;
                }
            }
        }
        let min_len = u16::try_from(non_star).unwrap_or(u16::MAX);
        let literal_len = u16::try_from(literal).unwrap_or(u16::MAX);
        let mut pos = prefix;
        let mut contains_start = [0u16; NUM_CONTAINS];
        let mut contains_len = [0u8; NUM_CONTAINS];
        if has_wildcard {
            for (start, len) in contains_start.iter_mut().zip(contains_len.iter_mut()) {
                let (s, l, next) = compute_contains(pattern, pos);
                *start = s;
                *len = l;
                pos = next;
            }
        }
        let has_upper = pattern.iter().any(u8::is_ascii_uppercase);
        let pattern: Rc<[u8]> = Rc::from(pattern);
        let pattern_lc: Rc<[u8]> = if has_upper {
            let mut lc = pattern.to_vec();
            lc.make_ascii_lowercase();
            Rc::from(lc)
        } else {
            Rc::clone(&pattern)
        };
        let entry = Entry {
            pattern: Rc::clone(&pattern),
            pattern_lc: Rc::clone(&pattern_lc),
            parent: None,
            kv_start: self.kv.len(),
            kv_end: self.kv.len(),
            contains_start,
            contains_len,
            prefix_len,
            min_len,
            literal_len,
        };
        let (idx, is_redef) = if let Some(&i) = self.index.get(&*pattern) {
            self.entries[i] = entry;
            (i, true)
        } else {
            let i = self.entries.len();
            self.index.insert(pattern, i);
            self.entries.push(entry);
            (i, false)
        };
        if has_upper {
            // Among mixed-case sections, the first in INI order wins.
            self.exact_lc.entry(pattern_lc).or_insert(idx);
        } else {
            // An all-lowercase section matches C's upfront
            // `zend_hash_find_ptr(htab, lookup_lc)` ahead of any earlier
            // mixed-case section with the same lower-case spelling.
            self.exact_lc.insert(pattern_lc, idx);
        }
        if !is_redef && has_wildcard {
            if let Ok(raw_idx) = u32::try_from(idx) {
                if prefix_len > 0 {
                    let first_lc = self.entries[idx].pattern_lc[0];
                    self.by_first[usize::from(first_lc)].push(raw_idx);
                } else {
                    self.wildcard_start.push(raw_idx);
                }
            }
        }
        self.current = Some(idx);
    }

    /// `ZEND_INI_PARSER_ENTRY` with a value: a capability (key lower-cased)
    /// or the `Parent` of the current section.
    pub fn entry(&mut self, key: &[u8], value: &[u8]) {
        self.entry_owned(key, value.to_vec());
    }

    /// [`Self::entry`] of a value the caller gives up.
    pub fn entry_owned(&mut self, key: &[u8], value: Vec<u8>) {
        let Some(cur) = self.current else {
            return;
        };
        if key.eq_ignore_ascii_case(b"parent") {
            // A section that is its own parent would loop forever.
            if self.entries[cur].pattern.eq_ignore_ascii_case(&value) {
                let name = self.entries[cur].pattern.to_vec();
                self.diagnostics.push(LoadDiagnostic::SelfParent(name));
                return;
            }
            self.entries[cur].parent = Some(normalize_value(value));
        } else {
            self.kv.push((
                key.to_ascii_lowercase().into_boxed_slice(),
                normalize_value(value),
            ));
            self.entries[cur].kv_end = self.kv.len();
        }
    }

    /// Checks `contains` runs and wildcard match for one pre-lowercased entry.
    #[inline]
    fn match_entry(entry: &Entry, ua_lc: &[u8], prefix: usize) -> bool {
        let pattern_lc = &*entry.pattern_lc;
        let mut cur = prefix;
        for (&start, &len) in entry.contains_start.iter().zip(&entry.contains_len) {
            let len = usize::from(len);
            if len == 0 {
                break;
            }
            let start = usize::from(start);
            let Some(at) = find_from_lc(ua_lc, cur, &pattern_lc[start..start + len]) else {
                return false;
            };
            cur = at + len;
        }
        match_wildcard_lc(&ua_lc[prefix..], &pattern_lc[prefix..])
    }

    /// Scans one candidate bucket (ascending INI order) updating `best` as
    /// `Some((best_literal_len, best_entry_idx))`.
    fn scan_candidates(
        &self,
        candidates: &[u32],
        ua_lc: &[u8],
        first_byte_matched: bool,
        best: &mut Option<(u16, usize)>,
    ) {
        let ua_len = ua_lc.len();
        for &raw_idx in candidates {
            let idx = raw_idx as usize;
            let entry = &self.entries[idx];
            if let Some((best_lit, best_idx)) = *best {
                if entry.literal_len < best_lit
                    || (entry.literal_len == best_lit && idx >= best_idx)
                {
                    continue;
                }
            }
            if ua_len < usize::from(entry.min_len) {
                continue;
            }
            let prefix = usize::from(entry.prefix_len);
            if first_byte_matched {
                if prefix > 1 && ua_lc[1..prefix] != entry.pattern_lc[1..prefix] {
                    continue;
                }
            } else if prefix > 0 && ua_lc[..prefix] != entry.pattern_lc[..prefix] {
                continue;
            }
            if Self::match_entry(entry, ua_lc, prefix) {
                *best = Some((entry.literal_len, idx));
            }
        }
    }

    /// Resolves the winning section index for `agent`: exact match first, then
    /// best wildcard match (most literal characters, earliest INI entry on a
    /// tie), then `DEFAULT_SECTION_NAME`.
    fn lookup_entry(&self, agent: &[u8]) -> Option<usize> {
        let mut ua_stack = [0u8; UA_STACK_CAP];
        let ua_heap: Vec<u8>;
        let ua_lc: &[u8] = if agent.len() <= UA_STACK_CAP {
            for (dst, &b) in ua_stack.iter_mut().zip(agent) {
                *dst = b.to_ascii_lowercase();
            }
            &ua_stack[..agent.len()]
        } else {
            ua_heap = agent.to_ascii_lowercase();
            &ua_heap
        };

        if let Some(&i) = self.exact_lc.get(ua_lc) {
            return Some(i);
        }

        let mut best: Option<(u16, usize)> = None;
        if let Some(&first) = ua_lc.first() {
            self.scan_candidates(&self.by_first[usize::from(first)], ua_lc, true, &mut best);
        }
        self.scan_candidates(&self.wildcard_start, ua_lc, false, &mut best);

        match best {
            Some((_, i)) => Some(i),
            None => self.index.get(DEFAULT_SECTION_NAME).copied(),
        }
    }

    /// `browscap_entry_add_kv_to_existing_array` (`zend_hash_add`): inserts
    /// capabilities into `table` without overwriting existing keys.
    #[inline]
    fn add_kv_to_table(&self, entry: &Entry, table: &mut HashTable) {
        for (k, v) in &self.kv[entry.kv_start..entry.kv_end] {
            let (k, v): (&[u8], &[u8]) = (k, v);
            if table.get_str(k).is_none() {
                table.add_new_str(ZStr::new(k), Value::Str(ZStr::new(v)));
            }
        }
    }

    /// `get_browser()` materialized directly into a pre-sized raw-string-keyed
    /// [`HashTable`] (zero intermediate `Vec<(Vec<u8>, Vec<u8>)>` and O(1)
    /// duplicate suppression via hash probe). Ready to wrap in `ZArray` or
    /// attach directly to `stdClass`'s `ObjectData.dynamic`.
    #[must_use]
    pub fn lookup_table(&self, agent: &[u8]) -> Option<HashTable> {
        let found = self.lookup_entry(agent)?;
        let entry = &self.entries[found];
        let own = 2 + usize::from(entry.parent.is_some()) + (entry.kv_end - entry.kv_start);
        let cap = if entry.parent.is_some() {
            own.max(40)
        } else {
            own
        };
        let mut table = HashTable::with_capacity_mixed(cap);
        table.add_new_str(
            ZStr::new(b"browser_name_regex"),
            Value::Str(convert_pattern_zstr(&entry.pattern_lc)),
        );
        let pat: &[u8] = &entry.pattern;
        table.add_new_str(
            ZStr::new(b"browser_name_pattern"),
            Value::Str(ZStr::new(pat)),
        );
        if let Some(p) = &entry.parent {
            let p: &[u8] = p;
            table.add_new_str(ZStr::new(b"parent"), Value::Str(ZStr::new(p)));
        }
        self.add_kv_to_table(entry, &mut table);
        let mut cur_entry = entry;
        // At most one visit per section: a parent cycle ends the walk.
        for _ in 0..self.entries.len() {
            let Some(parent) = &cur_entry.parent else {
                break;
            };
            let parent: &[u8] = parent;
            let Some(&i) = self.index.get(parent) else {
                break;
            };
            cur_entry = &self.entries[i];
            self.add_kv_to_table(cur_entry, &mut table);
        }
        Some(table)
    }

    /// `get_browser()` for `agent`: the entry's `browser_name_regex`,
    /// `browser_name_pattern`, `parent` and capabilities, then those of
    /// its parents (first definition wins). `None` when nothing matches
    /// and there is no default section.
    #[must_use]
    pub fn lookup(&self, agent: &[u8]) -> Option<Vec<(Vec<u8>, Vec<u8>)>> {
        let table = self.lookup_table(agent)?;
        let mut out = Vec::with_capacity(table.len());
        for (k, v) in &table {
            let key = match k.kind() {
                KeyRef::Str(s) => s.as_bytes().to_vec(),
                KeyRef::Int(_) => unreachable!("browscap keys are strings"),
            };
            let val = match v.kind() {
                Kind::Str(s) => s.as_bytes().to_vec(),
                _ => unreachable!("browscap values are strings"),
            };
            out.push((key, val));
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Browscap {
        let mut b = Browscap::new();
        b.section(b"DefaultProperties");
        b.entry(b"Browser", b"DefaultProperties");
        b.entry(b"Frames", b"false");
        b.entry(b"Tables", b"true");
        b.section(b"Opera 7.1");
        b.entry(b"Parent", b"DefaultProperties");
        b.entry(b"Browser", b"Opera");
        b.entry(b"Frames", b"on");
        b.section(b"Opera/7.1* (Windows NT 5.1; ?)*");
        b.entry(b"Parent", b"Opera 7.1");
        b.entry(b"Platform", b"WinXP");
        b.section(b"*");
        b.entry(b"Browser", b"Default Browser");
        b
    }

    fn get<'a>(r: &'a [(Vec<u8>, Vec<u8>)], k: &str) -> Option<&'a [u8]> {
        r.iter()
            .find(|(key, _)| key == k.as_bytes())
            .map(|(_, v)| v.as_slice())
    }

    #[test]
    fn pattern_match_and_parent_chain() {
        let b = table();
        let r = b
            .lookup(b"Opera/7.11 (Windows NT 5.1; U) [en]")
            .expect("match");
        assert_eq!(
            get(&r, "browser_name_regex"),
            Some(&b"~^opera/7\\.1.* \\(windows nt 5\\.1; .\\).*$~"[..])
        );
        assert_eq!(get(&r, "parent"), Some(&b"Opera 7.1"[..]));
        assert_eq!(get(&r, "platform"), Some(&b"WinXP"[..]));
        assert_eq!(get(&r, "browser"), Some(&b"Opera"[..]));
        // The nearer definition wins; booleans are normalized.
        assert_eq!(get(&r, "frames"), Some(&b"1"[..]));
        assert_eq!(get(&r, "tables"), Some(&b"1"[..]));
        let keys: Vec<&[u8]> = r.iter().map(|(k, _)| k.as_slice()).collect();
        assert_eq!(
            keys,
            [
                &b"browser_name_regex"[..],
                b"browser_name_pattern",
                b"parent",
                b"platform",
                b"browser",
                b"frames",
                b"tables"
            ]
        );
    }

    #[test]
    fn catch_all_and_default_section() {
        let b = table();
        let r = b
            .lookup(b"")
            .expect("the * section matches the empty agent");
        assert_eq!(get(&r, "browser_name_pattern"), Some(&b"*"[..]));
        assert_eq!(get(&r, "browser_name_regex"), Some(&b"~^.*$~"[..]));
        let mut d = Browscap::new();
        d.section(b"Firefox");
        d.entry(b"Browser", b"Firefox");
        assert!(d.lookup(b"").is_none());
        d.section(DEFAULT_SECTION_NAME);
        d.entry(b"Browser", b"Default");
        let r = d.lookup(b"x").expect("default section");
        assert_eq!(get(&r, "browser"), Some(&b"Default"[..]));
    }

    #[test]
    fn wildcards() {
        assert!(match_wildcard_lc(b"abc", b"a*c"));
        assert!(match_wildcard_lc(b"abbbc", b"a*bc"));
        assert!(match_wildcard_lc(b"abc", b"a?c"));
        assert!(!match_wildcard_lc(b"abd", b"a*c"));
        assert!(match_wildcard_lc(b"", b"**"));
        assert!(!match_wildcard_lc(b"x", b""));
        assert!(match_wildcard_lc(b"mozilla/5.0 x", b"*x"));
        assert!(!match_wildcard_lc(b"mozilla/5.0 y", b"*x"));
        assert!(match_wildcard_lc(b"abac", b"*a*c"));
    }

    #[test]
    fn patterns_match_lower_cased() {
        let mut b = Browscap::new();
        b.section(b"Mozilla/5.0 (*Linux*) Firefox/*");
        b.entry(b"Browser", b"Firefox");
        b.section(b"Mozilla/5.0 (*Linux*) FIREFOX/1?.0");
        b.entry(b"Browser", b"Firefox 1x");
        let r = b
            .lookup(b"MOZILLA/5.0 (X11; Linux x86_64) Firefox/120.0")
            .expect("match");
        assert_eq!(get(&r, "browser"), Some(&b"Firefox"[..]));
        assert_eq!(
            get(&r, "browser_name_pattern"),
            Some(&b"Mozilla/5.0 (*Linux*) Firefox/*"[..])
        );
        // The pattern keeping more literal characters wins.
        let r = b
            .lookup(b"Mozilla/5.0 (X11; Linux) firefox/12.0")
            .expect("match");
        assert_eq!(get(&r, "browser"), Some(&b"Firefox 1x"[..]));
        assert_eq!(
            get(&r, "browser_name_pattern"),
            Some(&b"Mozilla/5.0 (*Linux*) FIREFOX/1?.0"[..])
        );
        assert_eq!(
            get(&r, "browser_name_regex"),
            Some(&b"~^mozilla/5\\.0 \\(.*linux.*\\) firefox/1.\\.0$~"[..])
        );
        assert!(b.lookup(b"Mozilla/5.0 (Windows) Firefox/1").is_none());
        // An exact (all lower-case) pattern is found by its name.
        let mut e = Browscap::new();
        e.section(b"*");
        e.entry(b"Browser", b"Any");
        e.section(b"lynx");
        e.entry(b"Browser", b"Lynx");
        let r = e.lookup(b"LYNX").expect("match");
        assert_eq!(get(&r, "browser"), Some(&b"Lynx"[..]));
    }

    #[test]
    fn find_from_lc_matches_pre_lowercased_needles() {
        assert_eq!(find_from_lc(b"abcabc", 1, b"bc"), Some(1));
        assert_eq!(find_from_lc(b"abcabc", 2, b"bc"), Some(4));
        assert_eq!(find_from_lc(b"abcabc", 5, b"bc"), None);
        assert_eq!(find_from_lc(b"abcabc", 6, b""), Some(6));
        assert_eq!(find_from_lc(b"abcabc", 7, b""), None);
        assert_eq!(find_from_lc(b"ab", 0, b"abc"), None);
        assert_eq!(find_from_lc(b"aab", 0, b"ab"), Some(1));
        assert_eq!(find_from_lc(b"aab", 0, b"b"), Some(2));
        assert_eq!(find_from_lc(b"aab", 0, b"z"), None);
    }

    #[test]
    fn self_parent_is_rejected() {
        let mut b = Browscap::new();
        b.section(b"Loop");
        b.entry(b"Parent", b"loop");
        assert_eq!(
            b.diagnostics,
            [LoadDiagnostic::SelfParent(b"Loop".to_vec())]
        );
        assert!(b
            .lookup(b"Loop")
            .is_some_and(|r| get(&r, "parent").is_none()));
    }

    #[test]
    fn exact_vs_wildcard_and_case_precedence() {
        // Exact match beats an earlier wildcard with equal literal length.
        let mut b = Browscap::new();
        b.section(b"*Lynx");
        b.entry(b"Browser", b"WildcardLynx");
        b.section(b"Lynx");
        b.entry(b"Browser", b"ExactLynx");
        let r = b.lookup(b"LYNX").expect("exact wins");
        assert_eq!(get(&r, "browser"), Some(&b"ExactLynx"[..]));
        assert_eq!(get(&r, "browser_name_pattern"), Some(&b"Lynx"[..]));

        // All-lowercase section hits upfront hash lookup ahead of an earlier
        // mixed-case section (matching C's `zend_hash_find_ptr(htab, lookup_lc)`).
        let mut c = Browscap::new();
        c.section(b"Lynx");
        c.entry(b"Browser", b"MixedLynx");
        c.section(b"lynx");
        c.entry(b"Browser", b"LowerLynx");
        let r = c.lookup(b"LYNX").expect("lowercase exact wins");
        assert_eq!(get(&r, "browser"), Some(&b"LowerLynx"[..]));

        // Two mixed-case exact sections: first in INI order wins.
        let mut m = Browscap::new();
        m.section(b"Lynx");
        m.entry(b"Browser", b"FirstMixed");
        m.section(b"LYNX");
        m.entry(b"Browser", b"SecondMixed");
        let r = m.lookup(b"lynx").expect("first mixed wins");
        assert_eq!(get(&r, "browser"), Some(&b"FirstMixed"[..]));
        assert_eq!(get(&r, "browser_name_pattern"), Some(&b"Lynx"[..]));
    }

    #[test]
    fn tie_break_preserves_ini_order_across_buckets() {
        // Case 1: wildcard_start entry appears BEFORE by_first entry (same literal_len = 3).
        let mut a = Browscap::new();
        a.section(b"*bar");
        a.entry(b"Browser", b"WildcardFirst");
        a.section(b"foo*");
        a.entry(b"Browser", b"PrefixSecond");
        let r = a.lookup(b"foobar").expect("tie-break");
        assert_eq!(get(&r, "browser"), Some(&b"WildcardFirst"[..]));

        // Case 2: by_first entry appears BEFORE wildcard_start entry (same literal_len = 3).
        let mut b = Browscap::new();
        b.section(b"foo*");
        b.entry(b"Browser", b"PrefixFirst");
        b.section(b"*bar");
        b.entry(b"Browser", b"WildcardSecond");
        let r = b.lookup(b"foobar").expect("tie-break");
        assert_eq!(get(&r, "browser"), Some(&b"PrefixFirst"[..]));

        // Case 3: ties within the same by_first bucket pick the earlier entry.
        let mut c = Browscap::new();
        c.section(b"Fo?*");
        c.entry(b"Browser", b"FirstInBucket");
        c.section(b"fo*?");
        c.entry(b"Browser", b"SecondInBucket");
        let r = c.lookup(b"FOOBAR").expect("tie-break");
        assert_eq!(get(&r, "browser"), Some(&b"FirstInBucket"[..]));
        assert_eq!(get(&r, "browser_name_pattern"), Some(&b"Fo?*"[..]));
    }

    #[test]
    fn parent_cycle_guard_and_redefinition_and_long_inputs() {
        // 2-node parent cycle terminates cleanly and keeps child-overrides-parent order.
        let mut b = Browscap::new();
        b.section(b"A");
        b.entry(b"Parent", b"B");
        b.entry(b"Browser", b"FromA");
        b.entry(b"OnlyA", b"1");
        b.section(b"B");
        b.entry(b"Parent", b"A");
        b.entry(b"Browser", b"FromB");
        b.entry(b"OnlyB", b"yes");
        let r = b.lookup(b"A").expect("cycle terminates");
        assert_eq!(get(&r, "browser"), Some(&b"FromA"[..]));
        assert_eq!(get(&r, "onlya"), Some(&b"1"[..]));
        assert_eq!(get(&r, "onlyb"), Some(&b"1"[..]));

        // Redefining a section preserves its INI order and does not duplicate index slots.
        let mut rdef = Browscap::new();
        rdef.section(b"Foo*");
        rdef.entry(b"Browser", b"OldFoo");
        rdef.section(b"*Bar");
        rdef.entry(b"Browser", b"Bar");
        rdef.section(b"Foo*");
        rdef.entry(b"Browser", b"NewFoo");
        assert_eq!(rdef.by_first[usize::from(b'f')].len(), 1);
        let r = rdef.lookup(b"FooBar").expect("redef");
        assert_eq!(get(&r, "browser"), Some(&b"NewFoo"[..]));

        // Agent > 256 bytes exercises heap lowercasing path; numeric capability keys stay strings.
        let mut long_b = Browscap::new();
        long_b.section(b"LongAgent/*");
        long_b.entry(b"0", b"zero_val");
        long_b.entry(b"Browser", b"Long");
        let mut ua = b"LONGAGENT/".to_vec();
        ua.extend(std::iter::repeat_n(b'X', 300));
        let ht = long_b.lookup_table(&ua).expect("long match");
        assert_eq!(
            ht.get_str(b"0").and_then(|v| match v.kind() {
                Kind::Str(s) => Some(s.as_bytes()),
                _ => None,
            }),
            Some(&b"zero_val"[..])
        );
        assert_eq!(
            ht.get_str(b"browser_name_pattern")
                .and_then(|v| match v.kind() {
                    Kind::Str(s) => Some(s.as_bytes()),
                    _ => None,
                }),
            Some(&b"LongAgent/*"[..])
        );

        // Excessively long pattern (> u16::MAX) emits LoadDiagnostic::LongPattern.
        let mut huge = Browscap::new();
        let pat = vec![b'a'; usize::from(u16::MAX) + 1];
        huge.section(&pat);
        assert_eq!(
            huge.diagnostics,
            [LoadDiagnostic::LongPattern(usize::from(u16::MAX) + 1)]
        );
        assert!(huge.is_empty());
    }
}
