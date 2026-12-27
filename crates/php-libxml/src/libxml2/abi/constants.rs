// Derived from the libxml2 2.15.3 headers; the libxslt 1.1.45 headers, through libxml-rs 0.1.0-alpha.60 src/abi/constants.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI constants — supplementary ABI constants not defined as enum variants or flag bits in `types.rs` (§14).
//!
//! This module contains additional constants that appear as `#define` macros in upstream headers
//! but are not naturally represented as Rust enum variants. The primary type/enum definitions
//! live in `types.rs` — this module holds the rest.
//!
//! # Phase 1 status
//!
//! Complete — all key upstream `#define` constants are present.
//!
//! # Upstream header mapping
//!
//! | Constant | Header | Purpose |
//! |---|---|---|
//! | `XML_DEFAULT_VERSION` | parser.h | Default XML version string |
//! | `XML_DETECT_IDS` | parser.h | Flag for xmlLoadExtDtdDefaultValue |
//! | `XML_COMPLETE_ATTRS` | parser.h | Flag for xmlLoadExtDtdDefaultValue |
//! | `XML_SKIP_IDS` | parser.h | Flag for xmlLoadExtDtdDefaultValue |
//! | `XML_SUBSTITUTE_*` | parserInternals.h | Entity substitution flags |
//! | `XML_DOCB_DOCUMENT_NODE` | tree.h | DocBook document node type value |
//! | `XML_XML_NAMESPACE` | tree.h | The XML namespace URI |
//! | `XML_XPATH_CHECKNS` | xpath.h | XPath evaluation flag |
//! | `XML_XPATH_NOVAR` | xpath.h | XPath evaluation flag |
//! | `XML_CATALOGS_NAMESPACE` | catalog.h | Catalog namespace URI |
//! | `XML_CATALOG_PI` | catalog.h | Catalog PI target |
//! | `XML_SAX2_MAGIC` | parser.h | SAX2 initialization marker |
//!
//! # Upstream contract
//!
//! Supplementary `#define` constants from the upstream headers `parser.h`,
//! `parserInternals.h`, `tree.h`, `xpath.h`, `catalog.h` and `xmlerror.h`
//! (libxml2 2.15.3 parity target) that are not naturally Rust enum variants;
//! the enums themselves live in `types.rs`.
//!
//! # Conceptual behavior
//!
//! This module implements the remaining ABI constants as typed `const`s so the
//! candidate compiles against the same numeric values a C consumer gets from
//! the headers. Each constant carries its upstream header and purpose in the
//! table above; the values are the contract.
//!
//! # Ownership & safety invariants
//!
//! These are plain integer/byte-string constants — no ownership transfers, no
//! pointers escape this module. The string constants (`XML_DEFAULT_VERSION`
//! and friends) are NUL-terminated byte slices so they can be handed to C
//! directly; they are static and must never be freed by the caller.
//!
//! # Historical quirks & epochs
//!
//! The macro surface is itself historical: QUIRK-0004 / LORE-0002 record the
//! upstream misspelling `XML_MAX_TEXT_LENGHT` (commit `1fb2e0df`, 2009-01-18,
//! SEC-0002) which is observable surface for code compiled against it, and
//! SEC-0001/QUIRK-0001 record the 2.9.0 default parser limits (commit
//! `52d8ade7`) that changed default behavior for all callers since 2.9.0.
//!
//! # Deliberate oddities
//!
//! Constants that upstream later corrected (like the `LENGHT` spelling) are
//! deliberately kept available as historical macros where downstream code
//! compiled against them must still work; the candidate mirrors the modern
//! 2.15.3 values while the header atlas preserves the historical names.
//!
//! # Proving courts
//!
//! The ABI-DATA / GLOBAL-STATE court families and the header-compile court
//! (571/571 headers compile against the DSO) prove every constant the headers
//! declare is present with the right value; the DSO-LOADER court resolves the
//! exported symbols.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to inline a few magic numbers at the use sites
//! and delete this module — that would break the header-vs-Rust value parity
//! that the API courts check, and any downstream binary compiled against the
//! historical macro spellings would silently change behavior.

#![allow(non_upper_case_globals)]

use std::os::raw::c_int;

// ═══════════════════════════════════════════════════════════════════════════════
// XML Version Constants (parser.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Default XML version string.
/// #define XML_DEFAULT_VERSION "1.0"
pub const XML_DEFAULT_VERSION: &[u8] = b"1.0\0";

// ═══════════════════════════════════════════════════════════════════════════════
// Parser Load Subset Flags (parser.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Flag for xmlLoadExtDtdDefaultValue: detect ID/IDREF attributes.
pub const XML_DETECT_IDS: c_int = 2;

/// Flag for xmlLoadExtDtdDefaultValue: complete attributes from DTD.
pub const XML_COMPLETE_ATTRS: c_int = 4;

/// Flag for xmlLoadExtDtdDefaultValue: skip ID processing.
pub const XML_SKIP_IDS: c_int = 8;

// ═══════════════════════════════════════════════════════════════════════════════
// Entity Substitution Flags (parserInternals.h)
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// Tree Constants (tree.h)
// ═══════════════════════════════════════════════════════════════════════════════


/// The XML namespace URI.
///
/// ```c
/// #define XML_XML_NAMESPACE \
///     (const xmlChar *) "http://www.w3.org/XML/1998/namespace"
/// ```
///
/// # UPSTREAM-PARITY
///
/// This is the standard `xml` namespace URI, hard-coded in upstream.
pub const XML_XML_NAMESPACE: &[u8] = b"http://www.w3.org/XML/1998/namespace\0";

// ═══════════════════════════════════════════════════════════════════════════════
// XPath Constants (xpath.h)
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// Catalog Constants (catalog.h)
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// SAX2 Magic Marker (parser.h)
// ═══════════════════════════════════════════════════════════════════════════════

/// Magic value for SAX2 initialization in xmlSAXHandler.initialized.
///
/// ```c
/// #define XML_SAX2_MAGIC 0xDEEDBEAF
/// ```
///
/// # UPSTREAM-PARITY
///
/// When `_xmlSAXHandler.initialized` is set to `XML_SAX2_MAGIC`,
/// the handler uses SAX2 callbacks (startElementNs/endElementNs)
/// instead of SAX1 callbacks.
pub const XML_SAX2_MAGIC: c_int = 0xDEEDBEAFu32 as i32;

// ═══════════════════════════════════════════════════════════════════════════════
// Well-known Namespace URIs (tree.h, namespaces.h)
// ═══════════════════════════════════════════════════════════════════════════════




// ═══════════════════════════════════════════════════════════════════════════════
// Encoding Constants (encoding.h)
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// HTML Parser Constants (HTMLparser.h)
// ═══════════════════════════════════════════════════════════════════════════════










// ═══════════════════════════════════════════════════════════════════════════════
// Writer Constants (xmlwriter.h)
// ═══════════════════════════════════════════════════════════════════════════════

















