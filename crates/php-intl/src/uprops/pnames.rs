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
