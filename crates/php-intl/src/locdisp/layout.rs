// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The layout of the resource trees `resbund::Tree` reads where they lie;
//! `writer.rs` writes it.
//!
//! A tree is two pieces, both constant data of the program, so that all
//! its processes share them and nothing is parsed or allocated:
//!
//! - its strings: each distinct one once, ended by a newline, and [`HEAD`]
//!   newlines after the last.  The tables' keys come first, in byte order,
//!   so that their offsets fit two bytes and a search in a table stays in a
//!   few pages; then the bundles' names, then the texts in the order the
//!   bundles have them.
//! - its nodes, little-endian and without padding.  A number of items and
//!   the offset of a key take two bytes ([`SHORT`]), any other offset and a
//!   resource three ([`LONG`]).  First the number of bundles, the offset of
//!   what comes next for the bundle `root`, and of each bundle, in the byte
//!   order of the names, the offsets of its name, its alias and its parent
//!   in the strings ([`NONE`] without one) and its root table's
//!   resource.  A resource has its kind in the low two bits and an offset
//!   above them: of the text in the strings ([`STRING`], [`ALIAS`]), or of
//!   the container in the nodes.  An [`ARRAY`] is its number of items and
//!   their resources; a [`TABLE`] the offset of its list of keys and the
//!   items' resources in the same order.  A list of keys is their number and
//!   their offsets, in the keys' byte order.  What has the same bytes is
//!   there once: many tables have the same keys.

/// The kinds of a resource.
pub const STRING: usize = 0;
pub const TABLE: usize = 1;
pub const ARRAY: usize = 2;
pub const ALIAS: usize = 3;

/// The bytes of a number of items or a key's offset.
pub const SHORT: usize = 2;
/// The bytes of an offset or a resource.
pub const LONG: usize = 3;

/// The bytes that can be read at the offset of any string.
pub const HEAD: usize = 8;

/// No alias, no parent.
pub const NONE: usize = 0xFF_FFFF;
