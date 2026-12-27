// Derived from libxslt 1.1.45 variables.c, transform.c, keys.c and preproc.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_xslt_vars.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI exports for libxslt.so.1 — the "vars" family (§16, Phase 8).
//!
//! Variable/parameter stack management (`xsltVariableLookup`,
//! `xsltEvalGlobalVariables`, the user-parameter evaluators,
//! `xsltLocalVariablePush/Pop`, `xsltAddStackElemList`,
//! `xsltFreeStackElemList`, the global-variable parsers), result-tree
//! fragments (`xsltCreateRVT`, the `xsltRegister*RVT` / `xsltReleaseRVT` /
//! `xsltFlagRVTs` / `xsltFreeRVTs` family), key management (`xsltAddKey`,
//! `xsltInitCtxtKey(s)`, `xsltInitAllDocKeys`, `xsltGetKey`,
//! `xsltFreeKeys`, `xsltFreeDocumentKeys`), precomputation allocation
//! (`xsltNewElemPreComp`, `xsltInitElemPreComp`), the per-stylesheet /
//! per-context extra slots (`xsltAllocateExtra(Ctxt)`) and the extension
//! result bookkeeping (`xsltExtensionInstructionResultRegister`,
//! `xsltExtensionInstructionResultFinalize`).
//!
//! Semantics follow upstream libxslt 1.1.45 (`archaeology/libxslt-git/`).
//!
//! # Upstream contract
//!
//! Parity target is upstream libxslt 1.1.45 `variables.c` and `params.c` with
//! the upstream headers; R-000160 (11.1-I) dispositioned
//! `xsltExtensionInstructionResultRegister` (upstream body returns 0).
//!
//! # Conceptual behavior
//!
//! This module implements the variable/parameter ABI: the stack management
//! (`xsltVariableLookup`, `xsltLocalVariablePush/Pop`, `xsltAddStackElemList`,
//! `xsltFreeStackElemList`), the global/user parameter evaluators, the
//! result-tree-fragment lifecycle (`xsltCreateRVT`, `xsltRegister*RVT`,
//! `xsltReleaseRVT`, `xsltFlagRVTs`, `xsltFreeRVTs`), key management and the
//! extension-result bookkeeping.
//!
//! # Ownership & safety invariants
//!
//! RVT objects are owned by the context RVT lists and freed with
//! `xsltReleaseRVT` (local/tmp) or `xsltFreeRVTs` (persist) per OWNERSHIP_ATLAS
//! section 4; key tables are owned by the document wrapper (`idoc->keys`) and
//! freed with `xsltFreeDocumentKeys`; stack elements are caller-owned lists
//! (`xsltFreeStackElemList`); caller parameter strings are copied at eval time
//! (upstream copies values).
//!
//! # Historical quirks & epochs
//!
//! The variables subsystem matured in the 1.1 era and feeds the frozen E-008
//! transform epoch; R-000160 records that
//! `xsltExtensionInstructionResultRegister` returns 0 with upstreams trivial
//! body; R-000109 (Phase 9) fixed the RTF double-free and exsl:node-set
//! support that this modules RVT lifecycle protects.
//!
//! # Deliberate oddities
//!
//! `xsltExtensionInstructionResultRegister` returns 0 unconditionally
//! (upstream 1.1.45 body) — a deliberate no-op, not a stub; `xsltQuoteUserParams`
//! reproduces upstreams quoting of user params including its single-quote
//! doubling.
//!
//! # Proving courts
//!
//! The CLI-XSLTPROC court cases (parameter passing, the R-000111-era name=value
//! parsing), the XSLT court family and DSO-LOADER/HEADER-COMPILE cover this
//! module; the variables unit tests run under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to free RVTs eagerly when the transform
//! context is freed — the callers result tree may still reference them, and
//! OWNERSHIP_ATLAS records the RVT lists as the owning structure (R-000109
//! double-free class). Another shortcut, evaluating user parameters without
//! the quote/unquote round-trip, would break the parameter values the
//! CLI-XSLTPROC cases pass.

#![allow(non_snake_case)]
#![allow(unused_variables)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::CStr;
use std::os::raw::{c_char, c_int};

use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;



// ═══════════════════════════════════════════════════════════════════════════════
// Variable stack (variables.c, transform.c)
// ═══════════════════════════════════════════════════════════════════════════════





/// xsltProcessUserParamInternal's NULL checks.
///
/// # SAFETY
///
/// - `name` and `value` are NULL or NUL-terminated strings.
unsafe fn user_param(
    ctxt: *mut _xsltTransformContext,
    name: *const xmlChar,
    value: *const xmlChar,
    eval: bool,
) -> c_int {
    if ctxt.is_null() {
        return -1;
    }
    if name.is_null() || value.is_null() {
        return 0;
    }
    crate::libxml2::xslt::variables::runtime::process_user_param(
        ctxt,
        CStr::from_ptr(name.cast::<c_char>()).to_bytes(),
        CStr::from_ptr(value.cast::<c_char>()).to_bytes(),
        eval,
    )
}



/// `xsltQuoteOneUserParam` (variables.c): register one parameter whose value
/// is treated LITERALLY (no XPath evaluation).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltQuoteOneUserParam(xsltTransformContextPtr ctxt,
///                           const xmlChar *name, const xmlChar *value);
/// ```
///
/// Upstream (variables.c xsltProcessUserParamInternal, eval=0) splits the
/// QName, skips when a stylesheet TOP-LEVEL `xsl:variable` owns the name
/// (only `xsl:param` defaults may be overridden), then stores a COMPUTED
/// literal-string stack element in the context's global pool.
#[no_mangle]
pub unsafe extern "C" fn xsltQuoteOneUserParam(
    ctxt: *mut _xsltTransformContext,
    name: *const xmlChar,
    value: *const xmlChar,
) -> c_int {
    user_param(ctxt, name, value, false)
}









// ═══════════════════════════════════════════════════════════════════════════════
// Result tree fragments (transform.c)
// ═══════════════════════════════════════════════════════════════════════════════









// ═══════════════════════════════════════════════════════════════════════════════
// Keys (keys.c)
// ═══════════════════════════════════════════════════════════════════════════════








// ═══════════════════════════════════════════════════════════════════════════════
// Precomputation (preproc.c)
// ═══════════════════════════════════════════════════════════════════════════════



// ═══════════════════════════════════════════════════════════════════════════════
// Extra slots (transform.c)
// ═══════════════════════════════════════════════════════════════════════════════




// ═══════════════════════════════════════════════════════════════════════════════
// Extension instruction results (transform.c)
// ═══════════════════════════════════════════════════════════════════════════════


