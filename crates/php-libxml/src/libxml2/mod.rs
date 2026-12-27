// Derived from libxml-rs 0.1.0-alpha.60 src/lib.rs.
//   Copyright (c) 2026 libxml-rs Contributors. Licensed MIT OR Apache-2.0.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT OR Apache-2.0
//! libxml2 2.15.3 and libxslt 1.1.45 (with libexslt) in Rust, exporting their
//! C ABI: the library PHP's XML extensions run on.
//!
//! This tree is our own derived copy of libxml-rs 0.1.0-alpha.60
//! (<https://github.com/infinityabundance/libxml-rs>, MIT OR Apache-2.0), a
//! Rust reimplementation of libxml2 and libxslt that follows their C sources
//! closely; each file names the upstream libxml2/libxslt files it derives
//! from and keeps their notices (see `THIRD_PARTY.md` and `LICENSES/`).
//!
//! * [`abi`] — the C ABI: struct layouts, constants, globals and the
//!   `#[no_mangle] extern "C"` functions the bindings in `crate::ffi` and the
//!   other XML crates declare and call, linked statically into `php`.
//! * [`xml`] — libxml2: parser, SAX2, tree, entities, DTDs and validation,
//!   XMLReader, XMLWriter, encodings, I/O, URI, XPath, XPointer, XInclude,
//!   RelaxNG, XML Schema, Schematron, C14N, HTML, regexps, dictionary, hash.
//! * [`xslt`] and [`exslt`] — libxslt and libexslt. They live in this crate,
//!   not in php-xsl, because the ABI layer exports both libraries' functions
//!   from shared modules.
//!
//! `unsafe` is the C ABI's: the exported functions take and return the raw
//! pointers of libxml2's C structs, which the bindings and C glue walk.

// Lint policy for the vendored tree, kept from libxml-rs: it mirrors a C
// library's ABI, so raw-pointer plumbing, C integer casts, C names and
// NULL-initialised out-parameters are deliberate. Pedantic lints are not
// gated here (they would flag almost every line of the ABI layer); the C
// names (`xmlNodePtr`, `pubID`) are the exported API. libxml-rs is written
// for edition 2021's default, where an `unsafe fn` body is an unsafe
// context; the workspace denies that (`unsafe_op_in_unsafe_fn`), and the
// tree's unsafe fns are the C ABI's pointer walkers, so it is allowed here.
#![allow(
    unsafe_op_in_unsafe_fn,
    unused_assignments,
    clippy::all,
    clippy::pedantic,
    clippy::upper_case_acronyms,
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    missing_debug_implementations,
    missing_docs,
    dead_code
)]

// Public ABI compatibility layer
pub mod abi;

// libxml2 implementation
pub mod xml;

// libxslt implementation
pub mod xslt;

// EXSLT implementation
pub mod exslt;

// Compatibility profiles and historical behavior
pub mod compatibility;

// Phase 0: ABI re-exports will be populated when types are defined.
// The `allow(unused_imports)` is intentional — these will be used in Phase 1+.
#[allow(unused_imports)]
use abi::allocator::*;
#[allow(unused_imports)]
use abi::callbacks::*;
#[allow(unused_imports)]
use abi::constants::*;
#[allow(unused_imports)]
use abi::ownership::*;
#[allow(unused_imports)]
use abi::structs::*;
#[allow(unused_imports)]
use abi::types::*;
#[allow(unused_imports)]
use abi::versioning::*;

// Internal modules (not part of public C ABI)
mod internal;

/// Runs `f` with the huge blocks (over 2 MiB) the libxml2 code allocates
/// left out of `memory_limit` for their whole lifetime. In C, libxml2 takes
/// its memory from the system `malloc` (php-src's ext/libxml never calls
/// `xmlMemSetup`), which the Zend heap does not count; here its Rust
/// collections come from PHP's counting global allocator. The parse,
/// read and serialise drivers run inside this scope, so a large document
/// meets the same limit as under C: only the PHP strings and arrays made
/// from it count.
#[inline]
pub(crate) fn c_heap<R>(f: impl FnOnce() -> R) -> R {
    php_memlimit::uncounted(f)
}

/// The full version string of the libxml-rs crate (from Cargo.toml).
pub const LIBXML_RS_VERSION: &str = "0.1.0-alpha.60";

/// Major version number of libxml-rs.
pub const LIBXML_RS_VERSION_MAJOR: u32 = 0;

/// Minor version number of libxml-rs.
pub const LIBXML_RS_VERSION_MINOR: u32 = 1;

/// Micro version (patch) number of libxml-rs.
pub const LIBXML_RS_VERSION_MICRO: u32 = 0;
