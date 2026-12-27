// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! libxml2 2.9.14, the version CI's Ubuntu ships, ported to safe Rust one
//! module at a time: only the parts PHP can reach through the functions
//! our crates call. Each port is checked against the linked C library in
//! its tests; once the last C function a caller needs has a port, that
//! caller stops calling libxml2.
//!
//! * [`uri`] — `uri.c`: RFC 3986 parsing, serialization, escaping and
//!   reference resolution.
//! * [`xmlstring`] — `xmlstring.c`: the UTF-8 string helpers.
//! * [`chvalid`] — `chvalid.c`: the XML character classes.
//! * [`encoding`] — `encoding.c`: `xmlParseCharEncoding`.
//! * [`entities`] — `entities.c`: `xmlEncodeEntitiesReentrant`.
//! * [`htmltree`] — `HTMLtree.c`: `htmlGetMetaEncoding`.
//! * [`tree`] — `tree.c`: name validation and `QName` splitting.

pub mod chvalid;
pub mod encoding;
pub mod entities;
pub mod htmltree;
pub mod tree;
pub mod uri;
pub mod xmlstring;
