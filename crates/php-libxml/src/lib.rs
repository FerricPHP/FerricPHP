// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! PHP's libxml-based extensions on the system libxml2.
//!
//! * [`error`] / [`io`] — `ext/libxml`: the `libxml_*()` functions, the
//!   `LibXMLError` list, external entity loader and stream hooks.
//! * [`tree`] — a safe, reference-counted document/node layer (the shared
//!   base for DOM, `SimpleXML`, `XMLReader` and XSL). Trees shared between
//!   two object models (`simplexml_import_dom()`, `dom_import_simplexml()`,
//!   `XSLTProcessor::transformToDoc()`) use [`tree::SharedDocument`]:
//!   reference-counted co-ownership mirroring
//!   `php_libxml_node_decrement_resource` / `php_libxml_node_free_list`.
//! * [`xml`] — `ext/xml`: the expat-compatible SAX parser.
//! * [`xmlwriter`] — `ext/xmlwriter`: the `XMLWriter` class.
//! * [`constants`] — the `LIBXML_*` constants.
//! * [`port`] — parts of libxml2 itself, ported to safe Rust.
//!
//! All `unsafe` code is confined to [`ffi`] (declarations) and [`raw`]
//! (sound wrappers); see their module documentation.

pub mod constants;
pub mod error;
pub mod ffi;
mod ffi_bridge;
pub mod io;
// Vendored libxml2/libxslt C-ABI port (under active Phase 2/3 unsafe removal).
#[allow(clippy::undocumented_unsafe_blocks)]
pub(crate) mod libxml2;

/// Runs `f`, a callback from libxml2 into PHP (a SAX handler, an I/O
/// callback, the entity loader, an error handler, a PHP function called
/// from `XPath` or XSLT), with its allocations counted against
/// `memory_limit`: in C it allocates from the Zend heap, while the
/// libxml2 code around it allocates from `malloc` (`libxml2::c_heap`).
pub fn php_heap<R>(f: impl FnOnce() -> R) -> R {
    php_memlimit::counted(f)
}
pub mod port;
pub mod raw;
pub mod reader;
pub mod tree;
pub mod xml;
pub mod xmlwriter;
pub mod xslt;
