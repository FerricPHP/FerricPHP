// Derived from ICU 74.2 icu4c/source/common/propname.cpp
//   © 2016 and later: Unicode, Inc. and others.
//   Copyright (c) 2002-2014, International Business Machines Corporation and others.
//   All Rights Reserved. Author: Alan Liu.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Unicode-3.0
//! Property and property value names (`u_getPropertyName`,
//! `u_getPropertyEnum`, `u_getPropertyValueName`, `u_getPropertyValueEnum`)
//! over the names `gen/gen_uchar.c` dumps.

use super::props;

/// The name list of `which`'s entry in a table sorted by `which`.
fn entry<T: Copy>(table: &[(i32, T)], which: i32) -> Option<T> {
    table
        .binary_search_by_key(&which, |e| e.0)
        .ok()
        .map(|i| table[i].1)
}

/// The name a choice picks (`U_SHORT_PROPERTY_NAME` 0, `U_LONG_PROPERTY_NAME`
/// 1, then the other aliases), or `None` when there is none.
fn pick(names: &[&'static str], choice: i32) -> Option<&'static str> {
    usize::try_from(choice)
        .ok()
        .and_then(|k| names.get(k))
        .copied()
        .filter(|n| !n.is_empty())
}

/// `u_getPropertyName(which, choice)`.
#[must_use]
pub fn property_name(which: i32, choice: i32) -> Option<&'static str> {
    pick(entry(props::PROPERTY_NAMES, which)?, choice)
}

/// `u_getPropertyValueName(which, value, choice)`.
#[must_use]
pub fn property_value_name(which: i32, value: i32, choice: i32) -> Option<&'static str> {
    pick(entry(entry(props::VALUE_NAMES, which)?, value)?, choice)
}

/// A name byte as ICU's `containsName` compares it: ASCII letters in
/// lower case, `None` for the delimiters it skips (`-`, `_`, space and
/// ASCII white space).
fn folded(b: u8) -> Option<u8> {
    match b {
        b'-' | b'_' | b' ' | 0x09..=0x0D => None,
        _ => Some(b.to_ascii_lowercase()),
    }
}

/// Whether `input`, up to its first NUL (it reaches ICU as a C string),
/// names `alias` loosely.
fn same_name(input: &[u8], alias: &str) -> bool {
    let end = input.iter().position(|&b| b == 0).unwrap_or(input.len());
    input[..end]
        .iter()
        .filter_map(|&b| folded(b))
        .eq(alias.bytes().filter_map(folded))
}

/// `u_getPropertyEnum(alias)`: the property `alias` names, or
/// `UCHAR_INVALID_CODE` (-1).
#[must_use]
pub fn property_enum(alias: &[u8]) -> i32 {
    props::PROPERTY_NAMES
        .iter()
        .find(|(_, names)| names.iter().any(|n| !n.is_empty() && same_name(alias, n)))
        .map_or(-1, |e| e.0)
}

/// `u_getPropertyValueEnum(which, alias)`: the value of property `which`
/// that `alias` names, or `UCHAR_INVALID_CODE` (-1).
#[must_use]
pub fn property_value_enum(which: i32, alias: &[u8]) -> i32 {
    entry(props::VALUE_NAMES, which)
        .and_then(|values| {
            values
                .iter()
                .find(|(_, names)| names.iter().any(|n| !n.is_empty() && same_name(alias, n)))
        })
        .map_or(-1, |e| e.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::uchar;

    /// Every property number's names, every value's names and every name's
    /// lookup are ICU's, with the alias spelt as given, in other cases,
    /// with delimiters, and cut by a NUL.
    #[test]
    fn names_match_icu() {
        let choices = [-1, 0, 1, 2, 3, 4, 5, 16, i32::MIN, i32::MAX];
        let mut whiches: Vec<i32> = (-3..0x120)
            .chain(0x0FFF..0x1030)
            .chain(0x1FFF..0x2003)
            .chain(0x2FFF..0x3003)
            .chain(0x3FFF..0x4020)
            .chain(0x6FFF..0x7003)
            .collect();
        whiches.extend([i32::MIN, i32::MAX]);
        let mut aliases = Vec::new();
        for &w in &whiches {
            for c in choices {
                let ours = property_name(w, c);
                assert_eq!(
                    ours.map(str::to_owned),
                    uchar::property_name(w, c),
                    "{w:#X}/{c}"
                );
                aliases.extend(ours.map(|n| (None, n)));
            }
            let values: Vec<i32> = if w == 0x2000 {
                (0..31).map(|i| 1 << i).chain([0, 3, 62, 63, -1]).collect()
            } else {
                (-6..1010).collect()
            };
            for v in values {
                for c in choices {
                    let ours = property_value_name(w, v, c);
                    assert_eq!(
                        ours.map(str::to_owned),
                        uchar::property_value_name(w, v, c),
                        "{w:#X}={v}/{c}"
                    );
                    aliases.extend(ours.map(|n| (Some(w), n)));
                }
            }
        }
        // Group names of the general category mask.
        for g in ["L", "LC", "M", "N", "Z", "C", "P", "S", "Letter", "Other"] {
            aliases.push((Some(0x2000), g));
        }
        assert!(aliases.len() > 3000, "{}", aliases.len());
        for (k, (w, alias)) in aliases.into_iter().enumerate() {
            let forms = [
                alias.to_owned(),
                alias.to_uppercase(),
                alias.to_lowercase(),
                format!(" {}\t", alias.replace('_', "-")),
                alias.replace('_', ""),
                format!("{alias}x"),
                alias[1..].to_owned(),
                format!("{alias}\0junk"),
                format!("{alias}\u{e9}"),
            ];
            for f in forms.iter().map(String::as_bytes) {
                let Some(w) = w else {
                    assert_eq!(property_enum(f), uchar::property_enum(f), "{f:?}");
                    continue;
                };
                let others: &[i32] = if k % 64 == 0 {
                    &[0x1005, 0x2000, 0, 0x100A, 0x3000, -1]
                } else {
                    &[0x1005]
                };
                for &which in [w].iter().chain(others) {
                    assert_eq!(
                        property_value_enum(which, f),
                        uchar::property_value_enum(which, f),
                        "{which:#X} {f:?}"
                    );
                }
            }
        }
        for f in [&b""[..], b"-", b"_ \t", b"\0Alpha", b"\xC3\xA9"] {
            assert_eq!(property_enum(f), uchar::property_enum(f));
            assert_eq!(property_value_enum(0, f), uchar::property_value_enum(0, f));
        }
    }
}
