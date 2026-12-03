// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The scanners' DFAs, built ahead of time.
//!
//! re2c turns timelib's rules into C code when php-src is built; here
//! `regex::Scanner::determinize` turns them into tables, which the
//! `*.dfa` files beside this one hold (each module's
//! `dfa_tables_are_current` test checks them against the rules, and
//! rewrites them with `PHP_DATE_REGEN_DFA=1`). Building the scanner at
//! run time cost ~2M instructions on a process's first date parse.
//! The tables are generated from timelib's rules (`parse_date.re`,
//! `parse_iso_intervals.re`), as the modules holding them are.
//!
//! Layout, little-endian `u16`s: the number of byte classes, the number
//! of states, then the class of each of the 256 bytes (one byte each),
//! the rule each state accepts (`u16::MAX`: none), and the transitions,
//! `next[state * classes + class]` (`u16::MAX`: no match goes on).

const DEAD: u16 = u16::MAX;
const HEAD: usize = 4 + 256;

/// A table-driven scanner over one `*.dfa` file.
pub(crate) struct Dfa {
    bytes: &'static [u8],
    nclass: usize,
    next_at: usize,
}

impl Dfa {
    pub(crate) fn new(bytes: &'static [u8]) -> Self {
        let nclass = usize::from(u16_at(bytes, 0));
        let nstates = usize::from(u16_at(bytes, 2));
        Self {
            bytes,
            nclass,
            next_at: HEAD + 2 * nstates,
        }
    }

    fn accept(&self, state: usize) -> Option<usize> {
        match u16_at(self.bytes, HEAD + 2 * state) {
            DEAD => None,
            r => Some(usize::from(r)),
        }
    }

    /// Longest match at `start`: `(length, rule index)`, the rule listed
    /// first winning a tie. Bytes past the end of `input` read as NUL
    /// (re2c's padded buffer).
    pub(crate) fn longest_match(&self, input: &[u8], start: usize) -> Option<(usize, usize)> {
        let mut d = 0usize;
        let mut best = self.accept(0).map(|r| (0, r));
        let mut pos = start;
        while pos <= input.len() + 64 {
            let b = input.get(pos).copied().unwrap_or(0);
            let class = usize::from(self.bytes.get(4 + usize::from(b)).copied().unwrap_or(0));
            let n = u16_at(self.bytes, self.next_at + 2 * (d * self.nclass + class));
            if n == DEAD {
                break;
            }
            d = usize::from(n);
            pos += 1;
            if let Some(r) = self.accept(d) {
                best = Some((pos - start, r));
            }
        }
        best
    }
}

/// The `u16` at `at` (`u16::MAX` past the end: a malformed table matches
/// nothing rather than panicking).
#[inline]
fn u16_at(bytes: &[u8], at: usize) -> u16 {
    match bytes.get(at..at + 2) {
        Some(&[lo, hi]) => u16::from_le_bytes([lo, hi]),
        _ => DEAD,
    }
}
