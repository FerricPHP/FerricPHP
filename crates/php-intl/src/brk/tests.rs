// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The grapheme cluster iterator against ICU's `UBRK_CHARACTER` one.

use std::sync::Arc;

use super::*;
use crate::sys::ubrk::{self, BreakIterator};

/// Characters of every class the rules name, and their neighbours.
const PIECES: &[u32] = &[
    0x61,
    0x41,
    0x20,
    0x0D,
    0x0A,
    0x09,
    0x00,
    0x7F,
    0x85,
    0xAD,
    0x200B,
    0x2028,
    0x1100,
    0x1161,
    0x11A8,
    0xAC00,
    0xAC01,
    0xD7A3,
    0x115F,
    0xA960,
    0xD7B0,
    0xD7CB,
    0x300,
    0x301,
    0x308,
    0x20DD,
    0x200C,
    0x200D,
    0xFE0F,
    0x1F3FB,
    0xE0020,
    0x1F600,
    0x1F468,
    0x1F469,
    0x2764,
    0x00A9,
    0x1F1E6,
    0x1F1FA,
    0x1F1F8,
    0x0600,
    0x0605,
    0x06DD,
    0x110BD,
    0x0D4E,
    0x0903,
    0x093E,
    0x0915,
    0x0924,
    0x094D,
    0x093C,
    0x0995,
    0x09CD,
    0x0A95,
    0x0ACD,
    0x0B15,
    0x0B4D,
    0x0C15,
    0x0C4D,
    0x0D15,
    0x0D4D,
    0x0BAA,
    0x0BCD,
    0x1780,
    0x17D2,
    0x0E01,
    0x0E33,
    0x0E40,
    0x05D0,
    0x0627,
    0x064B,
    0xD800,
    0xDC00,
    0xDBFF,
    0xFFFD,
    0x10000,
    0x0010_FFFF,
    0x1D165,
    0x1D16D,
    0xE01EF,
    0x0F40,
    0x0F7F,
    0xFF9E,
];

/// Random strings of `PIECES`, as code points (lone surrogates allowed).
fn strings(count: usize) -> Vec<Vec<u32>> {
    let mut seed: u64 = 1234;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from((seed >> 33) % n as u64).unwrap_or(0)
    };
    (0..count)
        .map(|k| {
            let len = if k % 100 == 0 { 200 } else { 1 + next(14) };
            (0..len).map(|_| PIECES[next(PIECES.len())]).collect()
        })
        .collect()
}

fn utf16(cps: &[u32]) -> Vec<u16> {
    let mut out = Vec::new();
    for &c in cps {
        match char::from_u32(c) {
            Some(ch) => out.extend_from_slice(ch.encode_utf16(&mut [0; 2])),
            None => out.push(u16::try_from(c).unwrap_or(0xFFFD)),
        }
    }
    out
}

fn icu_bounds(bi: &mut BreakIterator) -> Vec<i32> {
    let mut b = vec![bi.first()];
    loop {
        let p = bi.next_boundary();
        if p == ubrk::DONE {
            return b;
        }
        b.push(p);
    }
}

fn our_bounds(g: &mut Graphemes) -> Vec<i32> {
    let mut b = vec![g.first()];
    loop {
        let p = g.next_boundary();
        if p == DONE {
            return b;
        }
        b.push(p);
    }
}

#[test]
fn boundaries_match_icu() {
    let mut bi = BreakIterator::open_default(0).expect("ubrk_open");
    let mut clusters = 0;
    for cps in strings(40_000) {
        let u = utf16(&cps);
        bi.set_text_u16(Arc::from(u.as_slice()))
            .expect("ubrk_setText");
        let want = icu_bounds(&mut bi);
        assert_eq!(
            our_bounds(&mut Graphemes::new_utf16(&u)),
            want,
            "UTF-16 {cps:X?}"
        );
        clusters += want.len();
    }
    assert!(clusters > 200_000);
}

#[test]
fn utf8_boundaries_match_icu() {
    let mut bi = BreakIterator::open_default(0).expect("ubrk_open");
    let bad: [&[u8]; 6] = [
        b"\xFF",
        b"\xC3",
        b"\xE2\x80",
        b"\xF0\x9F\x98",
        b"\xED\xA0\x80",
        b"\x80",
    ];
    for (k, cps) in strings(20_000).iter().enumerate() {
        let s: String = cps
            .iter()
            .map(|&c| char::from_u32(c).unwrap_or('\u{FFFD}'))
            .collect();
        let mut bytes = s.into_bytes();
        if k % 3 == 0 {
            let at = k % (bytes.len() + 1);
            let at = (0..=at)
                .rev()
                .find(|&i| i == bytes.len() || bytes[i] & 0xC0 != 0x80)
                .unwrap_or(0);
            bytes.splice(at..at, bad[k % bad.len()].iter().copied());
        }
        bi.set_text(Arc::from(bytes.as_slice()))
            .expect("UTF-8 text");
        let want = icu_bounds(&mut bi);
        assert_eq!(
            our_bounds(&mut Graphemes::new_utf8(&bytes)),
            want,
            "UTF-8 {bytes:X?}"
        );
    }
}

/// Random `next`, `previous`, `first` and `last` calls, running off both
/// ends: each result and the position after it are ICU's, and `count` is
/// the number of `next` steps from the start.
#[test]
fn navigation_matches_icu() {
    let mut bi = BreakIterator::open_default(0).expect("ubrk_open");
    let mut seed: u64 = 77;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from((seed >> 33) % n as u64).unwrap_or(0)
    };
    for cps in strings(5_000) {
        let u = utf16(&cps);
        bi.set_text_u16(Arc::from(u.as_slice()))
            .expect("ubrk_setText");
        let mut g = Graphemes::new_utf16(&u);
        let mut history = Vec::new();
        let mut before_start = false;
        for _ in 0..40 {
            // Mostly steps, so walks reach both ends; never `next` right
            // after `previous` ran off the start (see `Graphemes`).
            let op = match next(10) {
                0 => 2,
                1 => 3,
                n if n < 6 || before_start => 1,
                _ => 0,
            };
            let (ours, icu) = match op {
                0 => (g.next_boundary(), bi.next_boundary()),
                1 => (g.previous(), bi.previous()),
                2 => (g.first(), bi.first()),
                _ => (g.last(), bi.last()),
            };
            before_start = op == 1 && icu == DONE;
            history.push(format!(
                "{}={icu}",
                ["next", "previous", "first", "last"][op]
            ));
            assert_eq!(ours, icu, "{history:?} in {cps:X?}");
            assert_eq!(
                g.current(),
                bi.current(),
                "position after {history:?} in {cps:X?}"
            );
        }
        g.first();
        let mut n = 0;
        while g.next_boundary() != DONE {
            n += 1;
        }
        assert_eq!(n, g.count(), "{cps:X?}");
    }
}
