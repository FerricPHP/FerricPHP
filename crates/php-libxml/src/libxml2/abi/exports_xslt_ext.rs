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

use crate::libxml2::abi::allocator::{xmlFreeImpl, xmlMallocImpl};
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;

// ── Registry types (upstream _xsltExtModule, extensions.c) ────────────────

/// `xsltExtInitFunction`: called when a stylesheet first uses the module.
pub type xsltExtInitFunction =
    unsafe extern "C" fn(ctxt: *mut _xsltTransformContext, URI: *const xmlChar) -> *mut c_void;
/// `xsltExtShutdownFunction`: called when the context is freed.
pub type xsltExtShutdownFunction =
    unsafe extern "C" fn(ctxt: *mut _xsltTransformContext, URI: *const xmlChar, data: *mut c_void);
/// `xsltStyleExtInitFunction`: called at stylesheet compile time.
pub type xsltStyleExtInitFunction =
    unsafe extern "C" fn(style: *mut _xsltStylesheet, URI: *const xmlChar) -> *mut c_void;
/// `xsltStyleExtShutdownFunction`: called when the stylesheet is freed.
pub type xsltStyleExtShutdownFunction =
    unsafe extern "C" fn(style: *mut _xsltStylesheet, URI: *const xmlChar, data: *mut c_void);
/// `xsltTopLevelFunction`: handles a top-level extension element.
pub type xsltTopLevelFunction =
    unsafe extern "C" fn(style: *mut _xsltStylesheet, node: *mut _xmlNode, data: *mut c_void);

#[derive(Clone, Copy)]
struct ExtModule {
    init_func: Option<xsltExtInitFunction>,
    shutdown_func: Option<xsltExtShutdownFunction>,
    style_init_func: Option<xsltStyleExtInitFunction>,
    #[allow(dead_code)]
    style_shutdown_func: Option<xsltStyleExtShutdownFunction>,
}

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

/// Global extension-module registry (upstream `xsltExtModules` hash).
static EXT_MODULES: once_cell::sync::Lazy<RwLock<HashMap<Vec<u8>, ExtModule>>> =
    once_cell::sync::Lazy::new(|| RwLock::new(HashMap::new()));
/// Global extension-element registry (upstream `xsltExtElements` hash).
/// Fn pointers stored as `usize` (Send + Sync).
static EXT_ELEMENTS: once_cell::sync::Lazy<RwLock<HashMap<Vec<u8>, ExtElement>>> =
    once_cell::sync::Lazy::new(|| RwLock::new(HashMap::new()));
/// Global extension-function registry (upstream `xsltExtFunctions` hash).
static EXT_FUNCTIONS: once_cell::sync::Lazy<RwLock<HashMap<Vec<u8>, usize>>> =
    once_cell::sync::Lazy::new(|| RwLock::new(HashMap::new()));
/// Global top-level-element registry (upstream `xsltExtTopLevels` hash).
static EXT_TOPLEVELS: once_cell::sync::Lazy<RwLock<HashMap<Vec<u8>, usize>>> =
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

/// `xsltRegisterExtModule` (extensions.c): register a module by URI.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltRegisterExtModule(const xmlChar *URI,
///                           xsltExtInitFunction initFunc,
///                           xsltExtShutdownFunction shutdownFunc);
/// ```
///
/// Returns 0 on success, -1 on error.
#[no_mangle]
pub unsafe extern "C" fn xsltRegisterExtModule(
    URI: *const xmlChar,
    initFunc: Option<xsltExtInitFunction>,
    shutdownFunc: Option<xsltExtShutdownFunction>,
) -> c_int {
    // Upstream xsltRegisterExtModuleFull: NULL URI or NULL initFunc -> -1.
    if URI.is_null() || initFunc.is_none() {
        return -1;
    }
    registry_first_use(Registry::Modules);
    let key = unsafe { CStr::from_ptr(URI as *const c_char).to_bytes().to_vec() };
    EXT_MODULES.write().insert(
        key,
        ExtModule {
            init_func: initFunc,
            shutdown_func: shutdownFunc,
            style_init_func: None,
            style_shutdown_func: None,
        },
    );
    0
}

/// `xsltRegisterExtModuleFull` (extensions.c): register a module including
/// the stylesheet-level init/shutdown hooks.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltRegisterExtModuleFull(const xmlChar *URI,
///                               xsltExtInitFunction initFunc,
///                               xsltExtShutdownFunction shutdownFunc,
///                               xsltStyleExtInitFunction styleInitFunc,
///                               xsltStyleExtShutdownFunction styleShutdownFunc);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltRegisterExtModuleFull(
    URI: *const xmlChar,
    initFunc: Option<xsltExtInitFunction>,
    shutdownFunc: Option<xsltExtShutdownFunction>,
    styleInitFunc: Option<xsltStyleExtInitFunction>,
    styleShutdownFunc: Option<xsltStyleExtShutdownFunction>,
) -> c_int {
    if URI.is_null() || initFunc.is_none() {
        return -1;
    }
    registry_first_use(Registry::Modules);
    let key = unsafe { CStr::from_ptr(URI as *const c_char).to_bytes().to_vec() };
    EXT_MODULES.write().insert(
        key,
        ExtModule {
            init_func: initFunc,
            shutdown_func: shutdownFunc,
            style_init_func: styleInitFunc,
            style_shutdown_func: styleShutdownFunc,
        },
    );
    0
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
#[no_mangle]
pub unsafe extern "C" fn xsltRegisterExtModuleElement(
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
#[no_mangle]
pub unsafe extern "C" fn xsltRegisterExtModuleFunction(
    name: *const xmlChar,
    URI: *const xmlChar,
    function: Option<crate::libxml2::abi::exports_xslt_compile::xmlXPathFunction>,
) -> c_int {
    let Some(key) = ext_key(name, URI) else {
        return -1;
    };
    if function.is_none() {
        return -1;
    }
    registry_first_use(Registry::Functions);
    EXT_FUNCTIONS
        .write()
        .insert(key, function.map_or(0, |f| f as usize));
    0
}

/// `xsltRegisterExtModuleTopLevel` (extensions.c): register a top-level
/// extension element handler.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltRegisterExtModuleTopLevel(const xmlChar *name, const xmlChar *URI,
///                                   xsltTopLevelFunction function);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltRegisterExtModuleTopLevel(
    name: *const xmlChar,
    URI: *const xmlChar,
    function: Option<xsltTopLevelFunction>,
) -> c_int {
    let Some(key) = ext_key(name, URI) else {
        return -1;
    };
    if function.is_none() {
        return -1;
    }
    registry_first_use(Registry::TopLevels);
    EXT_TOPLEVELS
        .write()
        .insert(key, function.map_or(0, |f| f as usize));
    0
}

/// `xsltUnregisterExtModule` (extensions.c): unregister a module and all of
/// its elements/functions/top-levels.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltUnregisterExtModule(const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltUnregisterExtModule(URI: *const xmlChar) -> c_int {
    if URI.is_null() {
        return -1;
    }
    let uri_bytes = unsafe { CStr::from_ptr(URI as *const c_char).to_bytes().to_vec() };
    let mut mods = EXT_MODULES.write();
    if mods.remove(&uri_bytes).is_none() {
        return -1;
    }
    drop(mods);
    // Remove every element/function/top-level belonging to the URI.
    let mut elems = EXT_ELEMENTS.write();
    let mut funcs = EXT_FUNCTIONS.write();
    let mut tops = EXT_TOPLEVELS.write();
    let suffix: Vec<u8> = {
        let mut s = vec![0];
        s.extend_from_slice(&uri_bytes);
        s
    };
    elems.retain(|k, _| !k.ends_with(&suffix));
    funcs.retain(|k, _| !k.ends_with(&suffix));
    tops.retain(|k, _| !k.ends_with(&suffix));
    0
}

/// `xsltUnregisterExtModuleElement` (extensions.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltUnregisterExtModuleElement(const xmlChar *name, const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltUnregisterExtModuleElement(
    name: *const xmlChar,
    URI: *const xmlChar,
) -> c_int {
    let Some(key) = ext_key(name, URI) else {
        return -1;
    };
    if EXT_ELEMENTS.write().remove(&key).is_some() {
        0
    } else {
        -1
    }
}

/// `xsltUnregisterExtModuleFunction` (extensions.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltUnregisterExtModuleFunction(const xmlChar *name, const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltUnregisterExtModuleFunction(
    name: *const xmlChar,
    URI: *const xmlChar,
) -> c_int {
    let Some(key) = ext_key(name, URI) else {
        return -1;
    };
    if EXT_FUNCTIONS.write().remove(&key).is_some() {
        0
    } else {
        -1
    }
}

/// `xsltUnregisterExtModuleTopLevel` (extensions.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltUnregisterExtModuleTopLevel(const xmlChar *name, const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltUnregisterExtModuleTopLevel(
    name: *const xmlChar,
    URI: *const xmlChar,
) -> c_int {
    let Some(key) = ext_key(name, URI) else {
        return -1;
    };
    if EXT_TOPLEVELS.write().remove(&key).is_some() {
        0
    } else {
        -1
    }
}

/// `xsltRegisterExtPrefix` (extensions.c): register a prefix→URI mapping on
/// the stylesheet so `xsltCheckExtPrefix` recognises it as an extension.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltRegisterExtPrefix(xsltStylesheetPtr style,
///                           const xmlChar *prefix, const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltRegisterExtPrefix(
    style: *mut _xsltStylesheet,
    prefix: *const xmlChar,
    URI: *const xmlChar,
) -> c_int {
    if style.is_null() || prefix.is_null() || URI.is_null() {
        return -1;
    }
    // The candidate carries registered extension prefixes as a growable
    // linked list in the stylesheet (upstream uses style->extInfos hash).
    let mut cur = (*style).extInfos as *mut ExtPrefixEntry;
    while !cur.is_null() {
        if !(*cur).prefix.is_null()
            && libc::strcmp((*cur).prefix as *const c_char, prefix as *const c_char) == 0
        {
            // Re-registration with a different URI updates the mapping.
            let new_uri = crate::libxml2::abi::allocator::xmlMemStrdupImpl(URI as *const c_char)
                as *mut c_char;
            if new_uri.is_null() {
                return -1;
            }
            xmlFreeImpl((*cur).uri as *mut c_void);
            (*cur).uri = new_uri;
            return 0;
        }
        cur = (*cur).next;
    }
    let entry = xmlMallocImpl(size_of::<ExtPrefixEntry>()) as *mut ExtPrefixEntry;
    if entry.is_null() {
        return -1;
    }
    let p =
        crate::libxml2::abi::allocator::xmlMemStrdupImpl(prefix as *const c_char) as *mut c_char;
    let u = crate::libxml2::abi::allocator::xmlMemStrdupImpl(URI as *const c_char) as *mut c_char;
    if p.is_null() || u.is_null() {
        if !p.is_null() {
            xmlFreeImpl(p as *mut c_void);
        }
        if !u.is_null() {
            xmlFreeImpl(u as *mut c_void);
        }
        xmlFreeImpl(entry as *mut c_void);
        return -1;
    }
    ptr::write(
        entry,
        ExtPrefixEntry {
            next: (*style).extInfos as *mut ExtPrefixEntry,
            prefix: p,
            uri: u,
        },
    );
    (*style).extInfos = entry as *mut c_void;
    0
}

/// `xsltCheckExtPrefix` (extensions.c): 1 if `prefix` is registered as an
/// extension prefix on the stylesheet (or is a literal-result element
/// prefix), 0 otherwise.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltCheckExtPrefix(xsltStylesheetPtr style, const xmlChar *prefix);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltCheckExtPrefix(
    style: *mut _xsltStylesheet,
    prefix: *const xmlChar,
) -> c_int {
    if style.is_null() || prefix.is_null() {
        return 0;
    }
    let mut cur = (*style).extInfos as *mut ExtPrefixEntry;
    while !cur.is_null() {
        if !(*cur).prefix.is_null()
            && libc::strcmp((*cur).prefix as *const c_char, prefix as *const c_char) == 0
        {
            return 1;
        }
        cur = (*cur).next;
    }
    0
}

/// `xsltCheckExtURI` (extensions.c): 1 if `URI` is registered as an
/// extension namespace on the stylesheet, 0 otherwise.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltCheckExtURI(xsltStylesheetPtr style, const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltCheckExtURI(
    style: *mut _xsltStylesheet,
    URI: *const xmlChar,
) -> c_int {
    if style.is_null() || URI.is_null() {
        return 0;
    }
    let mut cur = (*style).extInfos as *mut ExtPrefixEntry;
    while !cur.is_null() {
        if !(*cur).uri.is_null()
            && libc::strcmp((*cur).uri as *const c_char, URI as *const c_char) == 0
        {
            return 1;
        }
        cur = (*cur).next;
    }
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
unsafe extern "C" fn xslt_message_wrapper(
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
#[no_mangle]
pub unsafe extern "C" fn xsltExtElementLookup(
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
#[no_mangle]
pub unsafe extern "C" fn xsltExtModuleElementLookup(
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

/// `xsltExtModuleFunctionLookup` (extensions.c): global function lookup.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlXPathFunction xsltExtModuleFunctionLookup(const xmlChar *name,
///                                              const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltExtModuleFunctionLookup(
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

/// `xsltExtModuleElementPreComputeLookup` (extensions.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xsltPreComputeFunction xsltExtModuleElementPreComputeLookup(
///     const xmlChar *name, const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltExtModuleElementPreComputeLookup(
    name: *const xmlChar,
    URI: *const xmlChar,
) -> Option<crate::libxml2::abi::exports_xslt_compile::xsltPreComputeFunction> {
    let key = ext_key(name, URI)?;
    EXT_ELEMENTS.read().get(&key).and_then(|e| {
        if e.precomp == 0 {
            None
        } else {
            Some(unsafe {
                core::mem::transmute::<
                    usize,
                    crate::libxml2::abi::exports_xslt_compile::xsltPreComputeFunction,
                >(e.precomp)
            })
        }
    })
}

/// `xsltExtModuleTopLevelLookup` (extensions.c).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xsltTopLevelFunction xsltExtModuleTopLevelLookup(const xmlChar *name,
///                                                  const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltExtModuleTopLevelLookup(
    name: *const xmlChar,
    URI: *const xmlChar,
) -> Option<xsltTopLevelFunction> {
    let key = ext_key(name, URI)?;
    EXT_TOPLEVELS.read().get(&key).copied().and_then(|p| {
        if p == 0 {
            None
        } else {
            Some(unsafe { core::mem::transmute::<usize, xsltTopLevelFunction>(p) })
        }
    })
}

/// `xsltInitCtxtExts` (extensions.c): call the init function of every module
/// whose URI the stylesheet uses (registered extension prefixes).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltInitCtxtExts(xsltTransformContextPtr ctxt);
/// ```
///
/// Returns 0 on success, -1 on error.
#[no_mangle]
pub unsafe extern "C" fn xsltInitCtxtExts(ctxt: *mut _xsltTransformContext) -> c_int {
    if ctxt.is_null() || (*ctxt).style.is_null() {
        return 0;
    }
    let style = (*ctxt).style;
    let mut cur = (*style).extInfos as *mut ExtPrefixEntry;
    while !cur.is_null() {
        if !(*cur).uri.is_null() {
            let key = CStr::from_ptr((*cur).uri as *const c_char)
                .to_bytes()
                .to_vec();
            if let Some(module) = EXT_MODULES.read().get(&key).copied() {
                if let Some(init) = module.init_func {
                    let data = init(ctxt, (*cur).uri as *const xmlChar);
                    if data.is_null() {
                        return -1;
                    }
                    // Record (URI -> data) in the context's extInfos list.
                    let entry = xmlMallocImpl(size_of::<ExtDataEntry>()) as *mut ExtDataEntry;
                    if entry.is_null() {
                        return -1;
                    }
                    let u = crate::libxml2::abi::allocator::xmlMemStrdupImpl(
                        (*cur).uri as *const c_char,
                    ) as *mut c_char;
                    if u.is_null() {
                        xmlFreeImpl(entry as *mut c_void);
                        return -1;
                    }
                    ptr::write(
                        entry,
                        ExtDataEntry {
                            next: (*ctxt).extInfos as *mut ExtDataEntry,
                            uri: u,
                            data,
                        },
                    );
                    (*ctxt).extInfos = entry as *mut c_void;
                }
            }
        }
        cur = (*cur).next;
    }
    0
}

/// `xsltShutdownCtxtExts` (extensions.c): call the shutdown function of
/// every initialised module on the context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltShutdownCtxtExts(xsltTransformContextPtr ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltShutdownCtxtExts(ctxt: *mut _xsltTransformContext) {
    if ctxt.is_null() {
        return;
    }
    let mut cur = (*ctxt).extInfos as *mut ExtDataEntry;
    while !cur.is_null() {
        if !(*cur).uri.is_null() {
            let key = CStr::from_ptr((*cur).uri as *const c_char)
                .to_bytes()
                .to_vec();
            if let Some(module) = EXT_MODULES.read().get(&key).copied() {
                if let Some(shutdown) = module.shutdown_func {
                    shutdown(ctxt, (*cur).uri as *const xmlChar, (*cur).data);
                }
            }
        }
        cur = (*cur).next;
    }
}

/// `xsltFreeCtxtExts` (extensions.c): free the context's extension data.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltFreeCtxtExts(xsltTransformContextPtr ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltFreeCtxtExts(ctxt: *mut _xsltTransformContext) {
    if ctxt.is_null() {
        return;
    }
    let mut cur = (*ctxt).extInfos as *mut ExtDataEntry;
    (*ctxt).extInfos = ptr::null_mut();
    while !cur.is_null() {
        let next = (*cur).next;
        if !(*cur).uri.is_null() {
            xmlFreeImpl((*cur).uri as *mut c_void);
        }
        xmlFreeImpl(cur as *mut c_void);
        cur = next;
    }
}

/// `xsltGetExtData` (extensions.c): the per-context data of a module.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xsltGetExtData(xsltTransformContextPtr ctxt, const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltGetExtData(
    ctxt: *mut _xsltTransformContext,
    URI: *const xmlChar,
) -> *mut c_void {
    if ctxt.is_null() || URI.is_null() {
        return ptr::null_mut();
    }
    let mut cur = (*ctxt).extInfos as *mut ExtDataEntry;
    while !cur.is_null() {
        if !(*cur).uri.is_null()
            && libc::strcmp((*cur).uri as *const c_char, URI as *const c_char) == 0
        {
            return (*cur).data;
        }
        cur = (*cur).next;
    }
    ptr::null_mut()
}

/// `xsltStyleGetExtData` (extensions.c): the per-stylesheet data of a
/// module, initialising it on first use via the style init hook.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xsltStyleGetExtData(xsltStylesheetPtr style, const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltStyleGetExtData(
    style: *mut _xsltStylesheet,
    URI: *const xmlChar,
) -> *mut c_void {
    if style.is_null() || URI.is_null() {
        return ptr::null_mut();
    }
    let mut cur = (*style).extInfos as *mut ExtDataEntry;
    while !cur.is_null() {
        if !(*cur).uri.is_null()
            && libc::strcmp((*cur).uri as *const c_char, URI as *const c_char) == 0
        {
            return (*cur).data;
        }
        cur = (*cur).next;
    }
    let key = CStr::from_ptr(URI as *const c_char).to_bytes().to_vec();
    let module = EXT_MODULES.read().get(&key).copied();
    let data = match module {
        Some(m) => match m.style_init_func {
            Some(init) => init(style, URI),
            None => ptr::null_mut(),
        },
        None => ptr::null_mut(),
    };
    let entry = xmlMallocImpl(size_of::<ExtDataEntry>()) as *mut ExtDataEntry;
    if entry.is_null() {
        return ptr::null_mut();
    }
    let u = crate::libxml2::abi::allocator::xmlMemStrdupImpl(URI as *const c_char) as *mut c_char;
    if u.is_null() {
        xmlFreeImpl(entry as *mut c_void);
        return ptr::null_mut();
    }
    ptr::write(
        entry,
        ExtDataEntry {
            next: (*style).extInfos as *mut ExtDataEntry,
            uri: u,
            data,
        },
    );
    (*style).extInfos = entry as *mut c_void;
    data
}

/// `xsltStyleStylesheetLevelGetExtData` (extensions.c): the stylesheet-level
/// extension data of a module — the same lookup/init-on-first-use logic as
/// `xsltStyleGetExtData` (which upstream defines as a thin wrapper of this
/// function).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xsltStyleStylesheetLevelGetExtData(xsltStylesheetPtr style,
///                                          const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltStyleStylesheetLevelGetExtData(
    style: *mut _xsltStylesheet,
    URI: *const xmlChar,
) -> *mut c_void {
    unsafe { xsltStyleGetExtData(style, URI) }
}

/// `xsltGetExtInfo` (extensions.c): the stylesheet's extension-data list
/// head (upstream returns the `style->extInfos` hash pointer).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlHashTablePtr xsltGetExtInfo(xsltStylesheetPtr style, const xmlChar *URI);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltGetExtInfo(
    style: *mut _xsltStylesheet,
    _URI: *const xmlChar,
) -> *mut c_void {
    if style.is_null() {
        return ptr::null_mut();
    }
    (*style).extInfos
}

/// xsltFunctionNodeSet with the registry's `xmlXPathFunction` signature.
unsafe extern "C" fn xslt_function_node_set(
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
#[no_mangle]
pub unsafe extern "C" fn xsltRegisterAllExtras() {
    use crate::libxml2::abi::exports_xslt_compile::{
        xsltPreComputeFunction, xsltTransformFunction, xslt_document_comp_fn,
    };
    use crate::libxml2::abi::exports_xslt_exec::{xsltDebug, xsltDocumentElem};
    let document = (
        xslt_document_comp_fn as xsltPreComputeFunction,
        xsltDocumentElem as xsltTransformFunction,
    );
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

/// `xsltRegisterExtras` (extra.c): register the EXSLT functions into the
/// context's XPath context (upstream calls xsltRegisterAllFunctions).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltRegisterExtras(xsltTransformContextPtr ctxt);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltRegisterExtras(ctxt: *mut _xsltTransformContext) {
    if ctxt.is_null() || (*ctxt).xpathCtxt.is_null() {
        return;
    }
    crate::libxml2::abi::exports_xslt_functions::xsltRegisterAllFunctions((*ctxt).xpathCtxt);
}

/// `xsltRegisterAllElement` (transform.c): register the 24 XSLT
/// instructions on the context as elements of the XSLT namespace. The
/// static table [`xsltExtElementLookup`] consults after the context's own
/// registrations holds them for every context, so there is nothing to add.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltRegisterAllElement(xsltTransformContextPtr ctxt);
/// ```
#[no_mangle]
pub const unsafe extern "C" fn xsltRegisterAllElement(_ctxt: *mut _xsltTransformContext) {}

/// `xsltRegisterTestModule` (extensions.c): register the libxslt self-test
/// extension module (a no-op surface in the candidate).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltRegisterTestModule(void);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltRegisterTestModule() {
    xsltRegisterExtModule(
        c"http://xmlsoft.org/XSLT/".as_ptr() as *const xmlChar,
        None,
        None,
    );
}

// ── Internal helper structures (not part of the ABI) ───────────────────────

/// Stylesheet extension-prefix registration (upstream style->extInfos hash
/// entries; the candidate uses a linked list).
#[derive(Debug)]
#[repr(C)]
pub struct ExtPrefixEntry {
    /// Next entry in the linked list.
    pub next: *mut ExtPrefixEntry,
    /// The extension prefix mapped to `uri`.
    pub prefix: *mut c_char,
    /// The namespace URI the prefix is registered for.
    pub uri: *mut c_char,
}

/// Per-context / per-style extension data record (URI -> init data).
#[derive(Debug)]
#[repr(C)]
pub struct ExtDataEntry {
    /// Next entry in the linked list.
    pub next: *mut ExtDataEntry,
    /// The namespace URI of the extension module.
    pub uri: *mut c_char,
    /// Module-specific initialization data.
    pub data: *mut c_void,
}
