// Derived from ICU 74.2 icu4c/source/common/unames.cpp
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (C) 1999-2014, International Business Machines Corporation and others.
//   All Rights Reserved. Created by Markus W. Scherer.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! Character names (`u_charName`, `u_charFromName`, `u_enumCharNames`)
//! over the names `gen/gen_uchar.c names` dumps, with the hex-numbered
//! ranges and the Hangul syllables named by rule.

use super::names;
use crate::error::UErrorCode;

/// `U_UNICODE_CHAR_NAME`
const UNICODE: i32 = 0;
/// `U_EXTENDED_CHAR_NAME`
const EXTENDED: i32 = 2;
/// `U_CHAR_NAME_ALIAS`
const ALIAS: i32 = 3;
/// `U_CHAR_NAME_CHOICE_COUNT`: a choice at or past it is an illegal
/// argument; a negative one is compared as signed, so it is legal and
/// names nothing (ICU reads the Unicode 1.0 name field, empty since ICU 49).
const CHOICE_COUNT: i32 = 4;

/// The first and last Hangul syllable.
const HANGUL: (u32, u32) = (0xAC00, 0xD7A3);
const JAMO_L: [&str; 19] = [
    "G", "GG", "N", "D", "DD", "R", "M", "B", "BB", "S", "SS", "", "J", "JJ", "C", "K", "T", "P",
    "H",
];
const JAMO_V: [&str; 21] = [
    "A", "AE", "YA", "YAE", "EO", "E", "YEO", "YE", "O", "WA", "WAE", "OE", "YO", "U", "WEO", "WE",
    "WI", "YU", "EU", "YI", "I",
];
const JAMO_T: [&str; 28] = [
    "", "G", "GG", "GS", "N", "NJ", "NH", "D", "L", "LG", "LM", "LB", "LS", "LT", "LP", "LH", "M",
    "B", "BS", "S", "SS", "NG", "J", "C", "K", "T", "P", "H",
];

/// `charCatNames`, by `getCharCat`'s extended category.
const CATEGORY_NAMES: [&str; 33] = [
    "unassigned",
    "uppercase letter",
    "lowercase letter",
    "titlecase letter",
    "modifier letter",
    "other letter",
    "non spacing mark",
    "enclosing mark",
    "combining spacing mark",
    "decimal digit number",
    "letter number",
    "other number",
    "space separator",
    "line separator",
    "paragraph separator",
    "control",
    "format",
    "private use area",
    "surrogate",
    "dash punctuation",
    "start punctuation",
    "end punctuation",
    "connector punctuation",
    "other punctuation",
    "math symbol",
    "currency symbol",
    "modifier symbol",
    "other symbol",
    "initial punctuation",
    "final punctuation",
    "noncharacter",
    "lead surrogate",
    "trail surrogate",
];

/// `getCharCat`: the general category, with noncharacters and lead and
/// trail surrogates told apart.
fn char_cat(c: u32) -> usize {
    if (0xFDD0..=0xFDEF).contains(&c) || c & 0xFFFE == 0xFFFE {
        return 30;
    }
    match super::char_type(c) {
        18 if c & 0xFFFF_FC00 == 0xD800 => 31,
        18 => 32,
        t => usize::from(t),
    }
}

/// `getExtName`: `<category-HHHH>`.
fn ext_name(c: u32) -> String {
    format!("<{}-{c:04X}>", CATEGORY_NAMES[char_cat(c)])
}

/// The name of an algorithmic code point: a hex-numbered one or a Hangul
/// syllable.
fn algorithmic(c: u32) -> Option<String> {
    if (HANGUL.0..=HANGUL.1).contains(&c) {
        let s = usize::try_from(c - HANGUL.0).unwrap_or(0);
        return Some(format!(
            "HANGUL SYLLABLE {}{}{}",
            JAMO_L[s / 588],
            JAMO_V[s % 588 / 28],
            JAMO_T[s % 28]
        ));
    }
    let r = names::HEX_RANGES
        .iter()
        .find(|r| (r.0..=r.1).contains(&c))?;
    Some(format!("{}{c:0w$X}", r.2, w = hex_digits(r.0)))
}

/// The number of hex digits a range's names use (its `variant`).
fn hex_digits(first: u32) -> usize {
    if first > 0xFFFF {
        5
    } else {
        4
    }
}

/// The explicit name with index `i` in `NAMES`.
fn nth_name(i: usize) -> &'static str {
    let start = usize::try_from(names::NAME_MARKS[i / 64]).unwrap_or(0);
    names::NAMES[start..].split('\n').nth(i % 64).unwrap_or("")
}

/// `c`'s explicit modern name, if it has one.
fn explicit(c: u32) -> Option<&'static str> {
    let runs = names::NAME_RUNS;
    let k = runs.partition_point(|r| r.0 <= c).checked_sub(1)?;
    let (first, last, at) = runs[k];
    (c <= last).then(|| nth_name(usize::try_from(at + c - first).unwrap_or(0)))
}

/// `c`'s correction alias, if it has one.
fn alias(c: u32) -> Option<&'static str> {
    let a = names::ALIASES;
    a.binary_search_by_key(&c, |e| e.0).ok().map(|i| a[i].1)
}

/// Whether a choice is one `u_charName` accepts.
fn valid(choice: i32) -> bool {
    choice < CHOICE_COUNT
}

/// The name `u_charName` gives `c` (a valid choice, `c` in range), `""`
/// for none.
fn name(c: u32, choice: i32) -> String {
    if let Some(n) = algorithmic(c) {
        return if choice == UNICODE || choice == EXTENDED {
            n
        } else {
            String::new()
        };
    }
    match choice {
        UNICODE => explicit(c).unwrap_or("").to_owned(),
        EXTENDED => explicit(c).map_or_else(|| ext_name(c), str::to_owned),
        ALIAS => alias(c).unwrap_or("").to_owned(),
        _ => String::new(),
    }
}

/// `u_charName(c, choice)`: `U_ILLEGAL_ARGUMENT_ERROR` for a choice past
/// the last, the empty name for a code point out of range.
///
/// # Errors
/// `U_ILLEGAL_ARGUMENT_ERROR` for an invalid choice.
pub fn char_name(c: i32, choice: i32) -> Result<Vec<u8>, UErrorCode> {
    if !valid(choice) {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    Ok(u32::try_from(c)
        .ok()
        .filter(|&c| c <= 0x10_FFFF)
        .map(|c| name(c, choice).into_bytes())
        .unwrap_or_default())
}

/// `<category-HHHH>` read back, for `U_EXTENDED_CHAR_NAME`: `lower` is the
/// name in lower case.
fn from_ext_name(lower: &[u8]) -> Option<u32> {
    let inner = lower.strip_prefix(b"<")?.strip_suffix(b">")?;
    // The last '-' at index 2 or later of the whole name (`i >= 2`).
    let dash = inner.iter().rposition(|&b| b == b'-').filter(|&d| d >= 1)?;
    let hex = &inner[dash + 1..];
    if hex.is_empty() || hex.len() > 8 {
        return None;
    }
    let mut cp = 0u32;
    for &b in hex {
        // `lower` is in lower case, so this takes 0-9 and a-f as ICU does.
        cp = (cp << 4) + char::from(b).to_digit(16)?;
        if cp > 0x10_FFFF {
            return None;
        }
    }
    let cat = std::str::from_utf8(&inner[..dash]).ok()?;
    let k = CATEGORY_NAMES.iter().position(|n| *n == cat)?;
    (k == char_cat(cp)).then_some(cp)
}

/// An algorithmic name read back (`findAlgName`): `upper` is the name in
/// upper case.
fn from_algorithmic(upper: &[u8]) -> Option<u32> {
    for r in names::HEX_RANGES {
        let Some(hex) = upper.strip_prefix(r.2.as_bytes()) else {
            continue;
        };
        if hex.len() != hex_digits(r.0)
            || !hex
                .iter()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(b))
        {
            continue;
        }
        let code = u32::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
        if (r.0..=r.1).contains(&code) {
            return Some(code);
        }
    }
    let rest = upper.strip_prefix(b"HANGUL SYLLABLE ")?;
    // Syllable names are unique, so the one whose jamo spell `rest`
    // exactly is the first ICU's enumeration would find.
    for (l, jl) in (0u32..).zip(JAMO_L) {
        let Some(r1) = rest.strip_prefix(jl.as_bytes()) else {
            continue;
        };
        for (v, jv) in (0u32..).zip(JAMO_V) {
            let Some(r2) = r1.strip_prefix(jv.as_bytes()) else {
                continue;
            };
            if let Some(t) = JAMO_T.iter().position(|jt| jt.as_bytes() == r2) {
                return Some(HANGUL.0 + (l * 21 + v) * 28 + u32::try_from(t).unwrap_or(0));
            }
        }
    }
    None
}

/// The code point whose explicit modern name is `upper`.
fn from_explicit(upper: &[u8]) -> Option<u32> {
    let mut names = names::NAMES.split('\n');
    names::NAME_RUNS.iter().find_map(|&(first, last, _)| {
        (first..=last).find(|_| names.next().is_some_and(|n| n.as_bytes() == upper))
    })
}

/// `u_charFromName(choice, name)`, with `name` read up to its first NUL.
///
/// # Errors
/// `U_ILLEGAL_ARGUMENT_ERROR` for an invalid choice or an empty name,
/// `U_ILLEGAL_CHAR_FOUND` when no character has the name.
pub fn char_from_name(choice: i32, name: &[u8]) -> Result<i32, UErrorCode> {
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    let name = &name[..end];
    if !valid(choice) || name.is_empty() {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    if name.len() >= 120 {
        return Err(UErrorCode::ILLEGAL_CHAR_FOUND);
    }
    let upper = name.to_ascii_uppercase();
    let found = if name[0] == b'<' {
        (choice == EXTENDED)
            .then(|| from_ext_name(&name.to_ascii_lowercase()))
            .flatten()
    } else if choice == UNICODE || choice == EXTENDED {
        from_algorithmic(&upper).or_else(|| from_explicit(&upper))
    } else if choice == ALIAS {
        names::ALIASES
            .iter()
            .find(|a| a.1.as_bytes() == upper)
            .map(|a| a.0)
    } else {
        None
    };
    found
        .map(u32::cast_signed)
        .ok_or(UErrorCode::ILLEGAL_CHAR_FOUND)
}

/// `u_enumCharNames(start, limit, choice)`: `f(code, choice, name)` for
/// each code point from `start` up to `limit` (exclusive) that has a name
/// of that choice, in order, until it returns false.
///
/// # Errors
/// `U_ILLEGAL_ARGUMENT_ERROR` for an invalid choice.
pub fn enum_char_names(
    start: i32,
    limit: i32,
    choice: i32,
    f: &mut dyn FnMut(i32, i32, &[u8]) -> bool,
) -> Result<(), UErrorCode> {
    if !valid(choice) {
        return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
    }
    let limit = limit.cast_unsigned().min(0x11_0000);
    let start = start.cast_unsigned();
    if start >= limit {
        return Ok(());
    }
    for c in start..limit {
        let n = name(c, choice);
        if !n.is_empty() && !f(c.cast_signed(), choice, n.as_bytes()) {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::uchar;

    /// The runs, the names and the marks agree.
    #[test]
    fn tables_agree() {
        let in_runs: u32 = names::NAME_RUNS.iter().map(|r| r.1 - r.0 + 1).sum();
        assert_eq!(usize::try_from(in_runs).ok(), Some(names::NAME_COUNT));
        assert_eq!(names::NAMES.split('\n').count(), names::NAME_COUNT + 1);
        assert_eq!(names::NAME_MARKS.len(), names::NAME_COUNT.div_ceil(64));
        assert_eq!(nth_name(0), "SPACE");
        assert_eq!(nth_name(names::NAME_COUNT - 1), "VARIATION SELECTOR-256");
    }

    /// Every code point's name for every choice is ICU's.
    #[test]
    fn names_match_icu() {
        for c in 0..=0x10_FFFF {
            for choice in [0, 1, 2, 3] {
                assert_eq!(
                    char_name(c, choice),
                    uchar::char_name(c, choice),
                    "U+{c:04X}/{choice}"
                );
            }
        }
        for choice in [-1, 4, 5, i32::MIN, i32::MAX] {
            assert_eq!(char_name(0x41, choice), uchar::char_name(0x41, choice));
        }
        for c in [-1, 0x11_0000, i32::MAX, i32::MIN] {
            assert_eq!(char_name(c, 0), uchar::char_name(c, 0));
        }
    }

    /// Names read back as ICU reads them, in every choice and in other
    /// spellings, and malformed extended names are refused alike.
    #[test]
    fn names_read_back_as_icus() {
        let mut probes: Vec<Vec<u8>> = Vec::new();
        for c in (0..=0x10_FFFF).step_by(97).chain([
            0xAC00, 0xD7A3, 0x3400, 0x2B81D, 0x9, 0xD800, 0xDFFF, 0xFFFF, 0x1A2,
        ]) {
            for choice in [0, 2, 3] {
                let n = uchar::char_name(c, choice).unwrap_or_default();
                if n.is_empty() {
                    continue;
                }
                probes.push(n.to_ascii_lowercase());
                let mut x = n.clone();
                x.push(b' ');
                probes.push(x);
                probes.push(n);
            }
        }
        for (i, (_, _, at)) in names::NAME_RUNS.iter().enumerate() {
            if i % 7 == 0 {
                probes.push(
                    nth_name(usize::try_from(*at).unwrap_or(0))
                        .as_bytes()
                        .to_vec(),
                );
            }
        }
        for a in names::ALIASES {
            probes.push(a.1.as_bytes().to_vec());
        }
        for s in [
            "<control-9>",
            "<control-0009>",
            "<CONTROL-0009>",
            "<control-00009>",
            "<control-000000009>",
            "<control-110000>",
            "<control-10ffff>",
            "<noncharacter-10ffff>",
            "<control-0009",
            "<-0009>",
            "<c-0009>",
            "<control-00g9>",
            "<control->",
            "<control>",
            "<>",
            "<",
            "<unassigned-0378>",
            "<private use area-e000>",
            "<lead surrogate-d800>",
            "<trail surrogate-dc00>",
            "<surrogate-d800>",
            "<noncharacter-fdd0>",
            "<unassigned-fdd0>",
            "<x-y-0041>",
            "<uppercase letter-41>",
            "<uppercase letter-0041>",
            "<lowercase letter-0041>",
            "<-->",
            "CJK UNIFIED IDEOGRAPH-4e00",
            "CJK UNIFIED IDEOGRAPH-04E00",
            "CJK UNIFIED IDEOGRAPH-4E00",
            "CJK UNIFIED IDEOGRAPH-2A6E0",
            "CJK UNIFIED IDEOGRAPH-20000",
            "CJK UNIFIED IDEOGRAPH-",
            "TANGUT IDEOGRAPH-17000",
            "HANGUL SYLLABLE GA",
            "hangul syllable gag",
            "HANGUL SYLLABLE A",
            "HANGUL SYLLABLE",
            "HANGUL SYLLABLE ",
            "LATIN CAPITAL LETTER A",
            "latin capital letter a",
            "LATIN CAPITAL LETTER A\0x",
            "\0LATIN",
            "",
            " ",
            "SPACE",
            "NO SUCH NAME",
        ] {
            probes.push(s.as_bytes().to_vec());
        }
        probes.push(vec![b'A'; 119]);
        probes.push(vec![b'A'; 120]);
        probes.push(b"LATIN CAPITAL LETTER \xC3".to_vec());
        for p in &probes {
            for choice in [-1, 0, 1, 2, 3, 4] {
                assert_eq!(
                    char_from_name(choice, p),
                    uchar::char_from_name(choice, p),
                    "{:?}/{choice}",
                    String::from_utf8_lossy(p)
                );
            }
        }
    }

    /// An enumeration run with a callback.
    type Enumerate<'a> =
        dyn Fn(&mut dyn FnMut(i32, i32, &[u8]) -> bool) -> Result<(), UErrorCode> + 'a;

    /// Enumeration reports what `u_enumCharNames` does, over the whole
    /// range and parts of it, and stops when told to.
    #[test]
    fn enumeration_matches_icu() {
        let collect = |e: &Enumerate<'_>| {
            let mut v = Vec::new();
            let r = e(&mut |c, k, n| {
                v.push((c, k, n.to_vec()));
                v.len() < 50_000_000
            });
            (r, v)
        };
        let ranges = [
            (0, 0x11_0000),
            (0, 0x10_FFFF),
            (0x41, 0x42),
            (0xABF0, 0xAC10),
            (0x3300, 0x3500),
            (0x1F000, 0x20010),
            (0x10, 0x10),
            (0x20, 0x10),
            (-1, 0x10),
            (0xE0000, 0x7FFF_FFFF),
        ];
        for (s, l) in ranges {
            for choice in [-1, 0, 1, 2, 3, 4] {
                let ours = collect(&|f| enum_char_names(s, l, choice, f));
                let icu = collect(&|f| uchar::enum_char_names(s, l, choice, f));
                assert_eq!(ours.0, icu.0, "{s:#X}..{l:#X}/{choice}");
                assert_eq!(ours.1.len(), icu.1.len(), "{s:#X}..{l:#X}/{choice}");
                assert!(ours.1 == icu.1, "{s:#X}..{l:#X}/{choice}");
            }
        }
        let mut n = 0;
        enum_char_names(0, 0x100, 0, &mut |_, _, _| {
            n += 1;
            n < 5
        })
        .unwrap_or(());
        assert_eq!(n, 5);
    }
}
