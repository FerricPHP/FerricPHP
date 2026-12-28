// Derived from libxslt 1.1.45 extensions.c, extra.c and transform.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_xslt_ext.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI exports for libxslt.so.1 — the "ext" family (§16, Phase 8).
//!
//! The extension-module registry (`xsltRegisterExtModule*`,
//! `xsltUnregisterExtModule*`, the `xsltExtModule*Lookup` queries) and the
//! per-context/per-style extension data accessors (`xsltGetExtData`,
//! `xsltStyleGetExtData`, `xsltGetExtInfo`), plus the EXSLT registration
//! entry points (`xsltRegisterAllFunctions`, `xsltRegisterAllElement`,
//! `xsltRegisterAllExtras`, `xsltRegisterExtras`).
//!
//! Semantics follow upstream libxslt 1.1.45 (`archaeology/libxslt-git/
//! libxslt/extensions.c`, `extra.c`). The candidate keeps the module
//! registry in process-lifetime `RwLock<HashMap>` tables (upstream uses
//! global xmlHashTable instances) with the same observable contracts:
//! registrations return 0 on success / -1 on failure and lookups resolve
//! by (name, URI) case-sensitively.
//!
//! # Upstream contract
//!
//! Parity target is upstream libxslt 1.1.45 `extensions.c` and `extra.c` with
//! the upstream headers; R-000165 (11.1-O) closed the extension registration
//! gaps (the per-module EXSLT registration entry points).
//!
//! # Conceptual behavior
//!
//! This module implements the extension-module registry ABI: the
//! `xsltRegisterExtModule*`/`xsltUnregisterExtModule*` lifecycle, the
//! `xsltExtModule*Lookup` queries, per-context/per-style extension data
//! accessors (`xsltGetExtData`, `xsltStyleGetExtData`, `xsltGetExtInfo`) and
//! the EXSLT registration entry points. The registry lives in
//! process-lifetime RwLock tables with the same observable contracts as
//! upstreams global hash tables (0 success / -1 failure, case-sensitive
//! (name, URI) lookups).
//!
//! # Ownership & safety invariants
//!
//! Extension module data is owned by the context/style that registered it and
//! released in the documented order: `xsltShutdownCtxtExts` (callbacks)
//! before `xsltFreeCtxtExts` (storage) per OWNERSHIP_ATLAS section 7. Module
//! function pointers are caller-kept; the registry stores and returns them
//! verbatim.
//!
//! # Historical quirks & epochs
//!
//! The extension mechanism matured with EXSLT in the 1.1 era (2004+, HISTORY.md
//! 2.5) and is part of the frozen E-008 transform epoch; R-000165 added the
//! missing per-module registration exports (exsltMathRegister et al.) so the
//! oracle export set is complete.
//!
//! # Deliberate oddities
//!
//! The RwLock-backed registry instead of upstreams xmlHashTable is a
//! deliberate internal substitution with identical observable behavior — the
//! ABI never exposes the registry object itself.
//!
//! # Proving courts
//!
//! The EXSLT court family, the DSO-LOADER and HEADER-COMPILE
//! courts and the callback-family probes (CALLBACK-001) cover this module;
//! the extension unit tests run under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to make registrations case-insensitive for
//! convenience — upstream resolves (name, URI) case-sensitively, so a
//! downstream module registered under a different case would silently stop
//! resolving. Another shortcut, freeing extension data when the module
//! unregisters, would break the shutdown-before-free ordering the OWNERSHIP
//! courts check.

#![allow(non_snake_case)]
#![allow(unused_variables)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

// SAFETY-SCOPE: EXPORT-XSLT_EXT-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use core::ptr;
use std::collections::HashMap;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_void};

use parking_lot::RwLock;

use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;

// ── Registry types (upstream _xsltExtModule, extensions.c) ────────────────



/// `_xsltExtElement` entry: name + URI + precompute + transform handlers.
/// `_xsltExtElement` entry: name + URI + precompute + transform handlers.
/// The fn pointers are stored as `usize` so the registry is Send + Sync
/// (they are cast back to raw pointers at lookup time).
#[derive(Clone, Copy)]
struct ExtElement {
    precomp: usize,   // xsltPreComputeFunction
    transform: usize, // xsltTransformFunction
}

/// Registry key: "name\0URI\0" (upstream hashes the QName via xmlDictQLookup).
fn ext_key(name: *const xmlChar, uri: *const xmlChar) -> Option<Vec<u8>> {
    if name.is_null() || uri.is_null() {
        return None;
    }
    let n = unsafe { CStr::from_ptr(name as *const c_char).to_bytes() };
    let u = unsafe { CStr::from_ptr(uri as *const c_char).to_bytes() };
    let mut k = Vec::with_capacity(n.len() + 1 + u.len());
    k.extend_from_slice(n);
    k.push(0);
    k.extend_from_slice(u);
    Some(k)
}

/// Global extension-element registry (upstream `xsltExtElements` hash).
/// Fn pointers stored as `usize` (Send + Sync).
static EXT_ELEMENTS: once_cell::sync::Lazy<RwLock<HashMap<Vec<u8>, ExtElement>>> =
    once_cell::sync::Lazy::new(|| RwLock::new(HashMap::new()));
/// Global extension-function registry (upstream `xsltExtFunctions` hash).
static EXT_FUNCTIONS: once_cell::sync::Lazy<RwLock<HashMap<Vec<u8>, usize>>> =
    once_cell::sync::Lazy::new(|| RwLock::new(HashMap::new()));

/// Which of libxslt's global extension registries ([`registry_first_use`]).
#[derive(Clone, Copy)]
enum Registry {
    Modules,
    Elements,
    Functions,
    TopLevels,
}

/// Whether each registry has had its first use.
static REGISTRY_USED: [core::sync::atomic::AtomicBool; 4] =
    [const { core::sync::atomic::AtomicBool::new(false) }; 4];

/// libxslt 1.1.39 creates each global registry (`xsltExtensionsHash`,
/// `xsltElementsHash`, `xsltFunctionsHash`, `xsltTopLevelsHash`) with
/// `xmlHashCreate(10)` on first use, and that draws from `__xmlRandom`.
/// The registries here are Rust maps, but their first use draws all the
/// same, so the sequence later tables are seeded from is C's: with ext/xsl
/// loaded, PHP's startup makes these four draws. (Nothing here empties the
/// registries, so they are never created twice.)
/// The four draws of PHP's ext/xsl startup: its `exsltRegisterAll` makes
/// the first use of the function, element, module and top-level registries,
/// in that order. Registration itself waits for the first stylesheet here
/// (`php-xsl`'s `ensure_init`), so the library's start makes the draws.
pub(crate) fn startup_registry_draws() {
    for r in [
        Registry::Functions,
        Registry::Elements,
        Registry::Modules,
        Registry::TopLevels,
    ] {
        registry_first_use(r);
    }
}

fn registry_first_use(which: Registry) {
    if !REGISTRY_USED[which as usize].swap(true, core::sync::atomic::Ordering::Relaxed) {
        crate::libxml2::xml::dictionary::xml_random();
    }
}



/// `xsltRegisterExtModuleElement` (extensions.c): register an extension
/// element (name in a module URI) with precompute + transform handlers.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltRegisterExtModuleElement(const xmlChar *name, const xmlChar *URI,
///                                  xsltPreComputeFunction precomp,
///                                  xsltTransformFunction transform);
/// ```
pub unsafe fn xsltRegisterExtModuleElement(
    name: *const xmlChar,
    URI: *const xmlChar,
    precomp: Option<crate::libxml2::abi::exports_xslt_compile::xsltPreComputeFunction>,
    transform: Option<crate::libxml2::abi::exports_xslt_compile::xsltTransformFunction>,
) -> c_int {
    let Some(key) = ext_key(name, URI) else {
        return -1;
    };
    if transform.is_none() {
        return -1;
    }
    registry_first_use(Registry::Elements);
    EXT_ELEMENTS.write().insert(
        key,
        ExtElement {
            precomp: precomp.map_or(0, |f| f as usize),
            transform: transform.map_or(0, |f| f as usize),
        },
    );
    0
}

/// `xsltRegisterExtModuleFunction` (extensions.c): register an XPath
/// extension function (name in a module URI).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltRegisterExtModuleFunction(const xmlChar *name, const xmlChar *URI,
///                                   xmlXPathFunction function);
/// ```
pub unsafe fn xsltRegisterExtModuleFunction(
    name: *const xmlChar,
    URI: *const xmlChar,
    function: Option<crate::libxml2::abi::exports_xslt_compile::xmlXPathFunction>,
) -> c_int {
    unsafe { register_ext_module_function_addr(name, URI, function.map_or(0, |f| f as usize)) }
}

/// Register an extension module function by its raw function address.
///
/// # Safety
/// `name` and `uri` must be valid NUL-terminated C strings; `addr` must be a
/// valid `xmlXPathFunction` address when non-zero.
pub(crate) unsafe fn register_ext_module_function_addr(
    name: *const xmlChar,
    uri: *const xmlChar,
    addr: usize,
) -> c_int {
    let Some(key) = ext_key(name, uri) else {
        return -1;
    };
    if addr == 0 {
        return -1;
    }
    registry_first_use(Registry::Functions);
    EXT_FUNCTIONS.write().insert(key, addr);
    0
}









/// The XSLT instructions `xsltRegisterAllElement` (transform.c) registers
/// on every transform context, in the XSLT namespace, with the function
/// each runs. The last seven have no entry point of their own and run
/// `xsltDebug`, as there.
static XSLT_INSTRUCTIONS: [(
    &CStr,
    crate::libxml2::abi::exports_xslt_compile::xsltTransformFunction,
); 24] = {
    use crate::libxml2::abi::exports_xslt_apply::{
        xsltApplyImports, xsltApplyTemplates, xsltCallTemplate,
    };
    use crate::libxml2::abi::exports_xslt_exec::{
        xsltAttribute, xsltChoose, xsltComment, xsltCopy, xsltCopyOf, xsltDebug, xsltElement,
        xsltForEach, xsltIf, xsltNumber, xsltProcessingInstruction, xsltSort, xsltText,
        xsltValueOf,
    };
    [
        (c"apply-templates", xsltApplyTemplates),
        (c"apply-imports", xsltApplyImports),
        (c"call-template", xsltCallTemplate),
        (c"element", xsltElement),
        (c"attribute", xsltAttribute),
        (c"text", xsltText),
        (c"processing-instruction", xsltProcessingInstruction),
        (c"comment", xsltComment),
        (c"copy", xsltCopy),
        (c"value-of", xsltValueOf),
        (c"number", xsltNumber),
        (c"for-each", xsltForEach),
        (c"if", xsltIf),
        (c"choose", xsltChoose),
        (c"sort", xsltSort),
        (c"copy-of", xsltCopyOf),
        (c"message", xslt_message_wrapper),
        (c"variable", xsltDebug),
        (c"param", xsltDebug),
        (c"with-param", xsltDebug),
        (c"decimal-format", xsltDebug),
        (c"when", xsltDebug),
        (c"otherwise", xsltDebug),
        (c"fallback", xsltDebug),
    ]
};

/// `xsltMessageWrapper` (transform.c, static): xsltMessage with the
/// transform-function signature.
unsafe fn xslt_message_wrapper(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    inst: *mut _xmlNode,
    _comp: *mut c_void,
) {
    crate::libxml2::abi::exports_xslt_exec::xsltMessage(ctxt, node, inst);
}

/// The instruction `xsltRegisterAllElement` registered as `{URI}name`.
///
/// # Safety
///
/// `name` and `URI` must be non-NULL, NUL-terminated strings.
unsafe fn xslt_instruction(
    name: *const xmlChar,
    URI: *const xmlChar,
) -> Option<crate::libxml2::abi::exports_xslt_compile::xsltTransformFunction> {
    if CStr::from_ptr(URI.cast()).to_bytes() != b"http://www.w3.org/1999/XSL/Transform" {
        return None;
    }
    let name = CStr::from_ptr(name.cast());
    XSLT_INSTRUCTIONS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, f)| *f)
}

/// `xsltExtElementLookup` (extensions.c): resolve an extension element's
/// transform function: the context's registrations, then the module
/// registry.
///
/// Every context's registrations hold the 24 XSLT instructions
/// (`xsltRegisterAllElement`, through XSLT_REGISTER_VARIABLE_LOOKUP in
/// xsltNewTransformContext); here the static [`XSLT_INSTRUCTIONS`] table,
/// consulted right after the context's own list, stands in for them, so no
/// context allocates them.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xsltTransformFunction xsltExtElementLookup(xsltTransformContextPtr ctxt,
///                                            const xmlChar *name,
///                                            const xmlChar *URI);
/// ```
pub unsafe fn xsltExtElementLookup(
    ctxt: *mut _xsltTransformContext,
    name: *const xmlChar,
    URI: *const xmlChar,
) -> Option<crate::libxml2::abi::exports_xslt_compile::xsltTransformFunction> {
    if name.is_null() || URI.is_null() {
        return None;
    }
    if !ctxt.is_null() {
        // Per-context registrations (xsltRegisterExtElement).
        let found = crate::libxml2::xslt::extensions::xsltFindExtElement(ctxt, name, URI);
        if !found.is_null() {
            return Some(unsafe {
                core::mem::transmute::<
                    *mut c_void,
                    crate::libxml2::abi::exports_xslt_compile::xsltTransformFunction,
                >(found)
            });
        }
        if let Some(f) = xslt_instruction(name, URI) {
            return Some(f);
        }
    }
    xsltExtModuleElementLookup(name, URI)
}

/// `xsltExtModuleElementLookup` (extensions.c): global element lookup.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xsltTransformFunction xsltExtModuleElementLookup(const xmlChar *name,
///                                                  const xmlChar *URI);
/// ```
pub unsafe fn xsltExtModuleElementLookup(
    name: *const xmlChar,
    URI: *const xmlChar,
) -> Option<crate::libxml2::abi::exports_xslt_compile::xsltTransformFunction> {
    let key = ext_key(name, URI)?;
    EXT_ELEMENTS.read().get(&key).and_then(|e| {
        if e.transform == 0 {
            None
        } else {
            Some(unsafe {
                core::mem::transmute::<
                    usize,
                    crate::libxml2::abi::exports_xslt_compile::xsltTransformFunction,
                >(e.transform)
            })
        }
    })
}

/// `xsltPreComputeExtModuleElement` (extensions.c): what the element's own
/// compiler makes of `inst`. NULL when the element has none or it failed;
/// the element's function is looked up when it runs then.
pub(crate) unsafe fn xsltPreComputeExtModuleElement(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    uri: *const xmlChar,
) -> *mut c_void {
    let Some(key) = ext_key((*inst).name, uri) else {
        return ptr::null_mut();
    };
    let found = EXT_ELEMENTS
        .read()
        .get(&key)
        .map(|e| (e.precomp, e.transform));
    let Some((precomp, transform)) = found.filter(|(precomp, _)| *precomp != 0) else {
        return ptr::null_mut();
    };
    // SAFETY: xsltRegisterExtModuleElement stored functions of these two
    // types; 0 is None.
    let (precomp, transform) = unsafe {
        (
            core::mem::transmute::<
                usize,
                crate::libxml2::abi::exports_xslt_compile::xsltPreComputeFunction,
            >(precomp),
            core::mem::transmute::<
                usize,
                Option<crate::libxml2::abi::exports_xslt_compile::xsltTransformFunction>,
            >(transform),
        )
    };
    precomp(style, inst, transform).cast()
}

/// `xsltExtModuleFunctionLookup` (extensions.c): global function lookup.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathFunction xsltExtModuleFunctionLookup(const xmlChar *name,
///                                              const xmlChar *URI);
/// ```
pub unsafe fn xsltExtModuleFunctionLookup(
    name: *const xmlChar,
    URI: *const xmlChar,
) -> Option<crate::libxml2::abi::exports_xslt_compile::xmlXPathFunction> {
    let key = ext_key(name, URI)?;
    EXT_FUNCTIONS.read().get(&key).copied().and_then(|p| {
        if p == 0 {
            None
        } else {
            Some(unsafe {
                core::mem::transmute::<
                    usize,
                    crate::libxml2::abi::exports_xslt_compile::xmlXPathFunction,
                >(p)
            })
        }
    })
}










/// xsltFunctionNodeSet with the registry's `xmlXPathFunction` signature.
unsafe fn xslt_function_node_set(
    ctxt: *mut crate::libxml2::xml::xpath::parser_context::XmlXPathParserContext,
    nargs: c_int,
) -> *mut crate::libxml2::abi::structs::_xmlXPathObject {
    crate::libxml2::abi::exports_xslt_functions::xsltFunctionNodeSet(ctxt.cast(), nargs);
    ptr::null_mut()
}

/// `xsltRegisterAllExtras` (extra.c): the extensions libxslt ships: the
/// node-set() function of the libxslt, saxon and xt namespaces, and the
/// elements, all but `libxslt:debug` running through xsltDocumentElem with
/// xsltDocumentComp as their precomputation, as extra.c registers them.
/// (`exsl:document` is libexslt's, registered by exsltCommonRegister.)
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltRegisterAllExtras(void);
/// ```
pub fn xsltRegisterAllExtras() {
    use crate::libxml2::abi::exports_xslt_compile::{
        xsltPreComputeFunction, xsltTransformFunction, xslt_document_comp_fn,
    };
    use crate::libxml2::abi::exports_xslt_exec::{xsltDebug, xsltDocumentElem};
    let document = (
        xslt_document_comp_fn as xsltPreComputeFunction,
        xsltDocumentElem as xsltTransformFunction,
    );
    unsafe {
        for uri in [
            c"http://xmlsoft.org/XSLT/namespace",
            c"http://icl.com/saxon",
            c"http://www.jclark.com/xt",
        ] {
            xsltRegisterExtModuleFunction(
                c"node-set".as_ptr().cast(),
                uri.as_ptr().cast(),
                Some(xslt_function_node_set),
            );
        }
        xsltRegisterExtModuleElement(
            c"debug".as_ptr().cast(),
            c"http://xmlsoft.org/XSLT/namespace".as_ptr().cast(),
            None,
            Some(xsltDebug as xsltTransformFunction),
        );
        for (name, uri) in [
            (c"output", c"http://icl.com/saxon"),
            (c"write", c"org.apache.xalan.xslt.extensions.Redirect"),
            (c"document", c"http://www.jclark.com/xt"),
            (c"document", c"http://www.w3.org/1999/XSL/Transform"),
        ] {
            xsltRegisterExtModuleElement(
                name.as_ptr().cast(),
                uri.as_ptr().cast(),
                Some(document.0),
                Some(document.1),
            );
        }
    }
}





