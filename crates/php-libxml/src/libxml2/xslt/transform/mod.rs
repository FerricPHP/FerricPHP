// Derived from libxslt 1.1.45 transform.c, through libxml-rs 0.1.0-alpha.60 src/xslt/transform/mod.rs. Similarity metric to original: 29%
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT transformation engine (§33, §85 Phase 8).
//!
//! # Upstream contract
//!
//! Parity target: upstream libxslt `transform.c` (1.1.45;
//! `SRC-LIBXSLT-1.1.42-TRANSFORM-C` under oracle/historical/src). Subsystem
//! census: xslt-transform-ctxt, xslt-transform-exec, xslt-output,
//! xslt-errors, xslt-exports. ABI surface: `xsltNewTransformContext`/
//! `xsltFreeTransformContext`, `xsltApplyStylesheet` and variants,
//! `xsltApplyStylesheetUser`/`Stacked`, the `xsltMaxDepth`/`xsltMaxVars`
//! globals, and `xsltSetXIncludeDefault`/`xsltGetXIncludeDefault`.
//!
//! # Conceptual behavior
//!
//! `xsltApplyStylesheet` creates (or reuses) a transform context, seeds
//! the XPath context, initializes global variables and key tables,
//! applies the root template, and drives instruction execution: each
//! instruction builds the result tree through the context `insert`
//! pointer, with `node`/`nodeList` tracking the source node and
//! `contextSize`/`proximityPosition` tracking the XPath context.
//! `XSLT_MAX_DEPTH`/`xsltMaxDepth` bound recursion; the context state
//! (OK/ERROR/STOPPED) gates every loop.
//!
//! # Ownership & safety invariants
//!
//! - Source document: borrowed (caller keeps it).
//! - Result document: fresh, caller-owned (`xmlFreeDoc`;
//!   `xsltFreeTransformResult` alias); version/encoding strings are
//!   heap-copied (R-000104) so `free_doc` never frees borrowed literals.
//! - RVT documents: owned by the context doc lists (variables/documents
//!   modules), freed at teardown after the XPath context (R-000109).
//! - The variable stack is context-owned; `process_call_template` pops
//!   back to the saved depth, never a fixed count (R-000158).
//! - All entry points are `unsafe`; pointers must come from the matching
//!   constructor/owner (atlas/OWNERSHIP_ATLAS.md section 4).
//!
//! # Historical quirks & epochs
//!
//! E-008 (atlas/SEMANTIC_EPOCHS.md): xsltproc basic/num/empty output is
//! byte-identical from libxslt 1.1.26 (2009) through 1.1.45 — the engine
//! targets a fully frozen epoch. Residual fixes anchored here: R-000104
//! (result version/encoding double-free), R-000107 (XPath core functions
//! registration), R-000108 (AVT evaluation), R-000113 (boolean
//! conversion), R-000115 (sort wiring), R-000158 (with-param snapshot),
//! R-000159 (position() context), R-000162 (callback bridge), R-000167
//! (version symbol types).
//!
//! # Deliberate oddities
//!
//! - The default parser options for loaded documents are exactly
//!   XSLT_PARSE_OPTIONS (NOENT|DTDLOAD|DTDATTR|NOCDATA = 16398),
//!   matching transform.c `xsltNewTransformContext`.
//! - The per-context depth/vars limits are copied from the process-wide
//!   `xsltMaxDepth`/`xsltMaxVars` globals at context creation, matching
//!   upstream.
//! - Context position/size state is maintained on both the C ABI
//!   `_xmlXPathContext` and the internal Rust XPathContext (`extra`
//!   slot) — a dual-bookkeeping bridge (R-000159).
//!
//! # Proving courts
//!
//! CLI-XSLTPROC-0001..0057 (differential xsltproc corpus, byte-identical
//! receipts), XSLT-001 (xslt-family probe), DSO-LOADER, HIST-EPOCH-0001..
//! 0008 (E-008), and the in-crate `cargo test` suites.
//!
//! # Tempting simplifications that would break parity
//!
//! - Fixed-count variable pops instead of pop-to-saved-depth break
//!   xsl:call-template with defaulted parameters (R-000158).
//! - Treating position() as a function of the node alone breaks
//!   `//book[position() <= 2]` (R-000159); the predicate loops must set
//!   and restore proximity position.
//! - Evaluating AVTs once at compile time breaks context-dependent
//!   attribute values (R-000108).
//! - Iterating with-param lists while pushing variables corrupts the
//!   list (xsltPushVariable rewires `next`); snapshot first (R-000158).
//!
//! Executes compiled stylesheets against source documents:
//! - `xsltNewTransformContext` / `xsltFreeTransformContext`
//! - `xsltApplyStylesheet` and variants
//! - Template application and instruction execution
//! - Result tree construction
//! - Current node / context position / context size management
//! - Recursion depth limiting
//!
//! # UPSTREAM-PARITY
//!
//! Upstream libxslt (transform.c) drives the transformation from
//! `xsltApplyStylesheet`:
//!
//! 1. Create a transform context (or reuse a user-supplied one).
//! 2. Initialize global variables and key tables.
//! 3. Apply the template matching the root node of the source document.
//! 4. Execute the template's instructions, building the result tree.
//! 5. Return the result document.
//!
//! The `insert` pointer in the context tracks the current insertion point
//! in the result tree; the `node` / `nodeList` fields track the current
//! source node and node list; `contextSize` / `proximityPosition` track
//! the XPath context.

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::exports_xml2::*;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::xmlXPathObjectType;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::tree::*;
use std::ffi::c_void;
use std::os::raw::{c_char, c_int, c_long};
use std::ptr;

use super::compiler::{get_element_name, get_element_ns, is_xslt_element, is_xslt_namespace};

/// Maximum template recursion depth (matches upstream XSLT_MAX_DEPTH).
pub const XSLT_MAX_DEPTH: c_int = 3000;

/// Maximum insert depth.
pub const XSLT_MAX_INSERT_DEPTH: c_int = 50;

/// State flags for the transform context.
pub const XSLT_STATE_OK: c_int = 0;
/// The transform context is in an error state after a fatal error.
pub const XSLT_STATE_ERROR: c_int = 1;

/// The transformation was stopped (e.g. xsl:message terminate="yes").
pub const XSLT_STATE_STOPPED: c_int = 2;

/// Static type cells used as `_xsltStackElem.comp` markers so the debug
/// dump (upstream extra.c `xsltDebug`, which reads `cur->comp->type`) can
/// classify pushed variables/params. Values mirror the XSLT_FUNC_* enum
/// used by exports_xslt_exec.rs (PARAM/VARIABLE get a prefix in the dump;
/// with-param prints the bare name).
pub(crate) static XSLT_COMP_TYPE_PARAM: c_int = 19;
pub(crate) static XSLT_COMP_TYPE_VARIABLE: c_int = 20;
pub(crate) static XSLT_COMP_TYPE_WITHPARAM: c_int = 24;

/// Maximum template recursion depth (upstream `xsltMaxDepth`, transform.c).
/// Default 3000 (upstream transform.c `int xsltMaxDepth = 3000`).
#[no_mangle]
pub static mut xsltMaxDepth: c_int = 3000;

/// Maximum number of variables/params (upstream `xsltMaxVars`, transform.c).
#[no_mangle]
pub static mut xsltMaxVars: c_int = 15000;

/// Whether XInclude processing is enabled by default for documents loaded
/// by the transform (upstream `xsltDoXIncludeDefault`, transform.c).
static mut XSLT_XINCLUDE_DEFAULT: c_int = 0;

/// Set whether XInclude processing is done on documents loaded by the
/// transformation (upstream `xsltSetXIncludeDefault`).
///
/// # SAFETY
///
/// - The value is a process-wide setting, matching upstream's global.
#[no_mangle]
pub unsafe extern "C" fn xsltSetXIncludeDefault(xinclude: c_int) {
    crate::libxml2::c_heap(|| {
        unsafe { XSLT_XINCLUDE_DEFAULT = if xinclude != 0 { 1 } else { 0 } };
    })
}

/// Get the current XInclude default (upstream `xsltGetXIncludeDefault`).
///
/// # SAFETY
///
/// The function touches crate-global state only; it is safe
/// as long as the caller respects the library's global
/// initialization/cleanup ordering (xmlInitParser before use,
/// xmlCleanupParser only after all users are done).
///
/// Violating the global lifecycle ordering, or calling this after
/// teardown or from a signal handler, is undefined behavior.
#[no_mangle]
pub unsafe extern "C" fn xsltGetXIncludeDefault() -> c_int {
    crate::libxml2::c_heap(|| unsafe { XSLT_XINCLUDE_DEFAULT })
}

/// Create a new transform context.
///
/// # SAFETY
///
/// - `style` must be a valid compiled `_xsltStylesheet`.
/// - `doc` must be a valid source document (may be NULL).
#[no_mangle]
pub unsafe extern "C" fn xsltNewTransformContext(
    style: *mut _xsltStylesheet,
    doc: *mut _xmlDoc,
) -> *mut _xsltTransformContext {
    crate::libxml2::c_heap(|| {
        if style.is_null() {
            return ptr::null_mut();
        }
        let ctxt = libc::calloc(1, core::mem::size_of::<_xsltTransformContext>())
            as *mut _xsltTransformContext;
        if ctxt.is_null() {
            return ptr::null_mut();
        }
        (*ctxt).style = style;
        (*ctxt).state = XSLT_STATE_OK;
        // UPSTREAM-PARITY: the default parser options (XSLT_PARSE_OPTIONS =
        // XML_PARSE_NOENT|DTDLOAD|DTDATTR|NOCDATA = 2+4+8+16384 = 16398),
        // exactly as transform.c xsltNewTransformContext sets it.
        (*ctxt).parserOptions = 2 | 4 | 8 | 16384;
        // UPSTREAM-PARITY: the per-context depth/vars limits come from the
        // process-wide xsltMaxDepth/xsltMaxVars globals (adjustable via
        // xsltproc --maxdepth/--maxvars).
        (*ctxt).maxTemplateDepth = unsafe { xsltMaxDepth };
        (*ctxt).maxTemplateVars = unsafe { xsltMaxVars };
        // transform.c: the locale handlers xsl:sort's lang uses.
        {
            use crate::libxml2::abi::exports_xslt_compile::{
                xsltFreeLocaleFunc, xsltGenSortKeyFunc, xsltNewLocaleFunc,
            };
            use crate::libxml2::abi::exports_xslt_util::{
                xsltFreeLocale, xsltNewLocale, xsltStrxfrm,
            };
            (*ctxt).newLocale = (xsltNewLocale as xsltNewLocaleFunc) as *mut c_void;
            (*ctxt).freeLocale = (xsltFreeLocale as xsltFreeLocaleFunc) as *mut c_void;
            (*ctxt).genSortKey = (xsltStrxfrm as xsltGenSortKeyFunc) as *mut c_void;
        }

        // libxslt 1.1.39: `cur->dict = xmlDictCreateSub(style->dict)`, which
        // draws from __xmlRandom; the XPath context below draws too.
        crate::libxml2::xml::dictionary::xml_random();
        // Create the XPath context.
        let xpath_ctxt = xmlXPathNewContext(doc);
        // XSLT_REGISTER_VARIABLE_LOOKUP's xsltRegisterAllElement creates
        // ctxt->extElements, and xsltInitCtxtExts initialises the
        // stylesheets' extension modules.
        crate::libxml2::xml::dictionary::xml_random();
        crate::libxml2::xslt::stylesheet::transform_ext_draws(ctxt as *const c_void, style);
        if !xpath_ctxt.is_null() {
            (*ctxt).xpathCtxt = xpath_ctxt;
            // Stash this transform context in the XPath context's opaque slot so
            // XSLT XPath functions (e.g. key()) can reach the key tables.
            let internal =
                (*xpath_ctxt).extra as *mut crate::libxml2::xml::xpath::context::XPathContext;
            if !internal.is_null() {
                (*internal).func_lookup_data = ctxt as *mut c_void;
                (*internal).xslt_ctxt = ctxt as *mut c_void;
            }
            // Register the standard XSLT extension functions and variable
            // lookup for XSLT evaluation. UPSTREAM-PARITY: transform.c
            // xsltNewTransformContext runs XSLT_REGISTER_VARIABLE_LOOKUP, which
            // calls xsltRegisterAllFunctions(xpathCtxt) — registering the C
            // XPath functions (format-number, key, document, ...) on the
            // context and re-registering the internal Rust implementations.
            crate::libxml2::abi::exports_xslt_functions::xsltRegisterAllFunctions(xpath_ctxt);
        }

        // Security preferences: upstream xsltNewTransformContext binds the
        // process-wide default (transform.c 1.1.42); there is no per-stylesheet
        // security slot.
        (*ctxt).sec = crate::libxml2::xslt::security::xsltGetDefaultSecurityPrefs();

        // UPSTREAM-PARITY: wrap the source document in an _xsltDocument
        // (docu->main = 1, transform.c) so ctxt->document is a proper document
        // wrapper; key tables and loaded documents hang off it.
        if !doc.is_null() {
            let docu = libc::calloc(1, core::mem::size_of::<_xsltDocument>()) as *mut _xsltDocument;
            if !docu.is_null() {
                (*docu).main = 1;
                (*docu).doc = doc;
                (*ctxt).document = docu;
                (*ctxt).docList = docu;
            }
            // Upstream xsltApplyStylesheetInternal records the initial context
            // here (transform.c); xsltEvalGlobalVariable evaluates global
            // variables against it (variables.c).
            (*ctxt).initialContextDoc = doc;
            (*ctxt).initialContextNode = doc as *mut _xmlNode;
        }
        ctxt
    })
}

/// Free a transform context.
///
/// # SAFETY
///
/// - `ctxt` must be a valid `_xsltTransformContext` allocated by
///   `xsltNewTransformContext`, or NULL.
#[no_mangle]
pub unsafe extern "C" fn xsltFreeTransformContext(ctxt: *mut _xsltTransformContext) {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return;
        }
        crate::libxml2::xslt::stylesheet::forget_tables(ctxt as *const c_void);
        // The node-sets of direct-mode patterns (pattern.c runtime extras).
        crate::libxml2::xslt::patterns::free_direct_lists(ctxt);
        // Free the XPath context.
        if !(*ctxt).xpathCtxt.is_null() {
            xmlXPathFreeContext((*ctxt).xpathCtxt);
        }
        // NOTE: the result document is owned by the caller of
        // xsltApplyStylesheet (upstream xsltFreeTransformContext does not free
        // ctxt->output / resultDoc); freeing it here would double-free the
        // result when the caller releases it.
        // Free global variables.
        crate::libxml2::xslt::variables::xsltFreeGlobalVariables(ctxt);
        // Free the document infos and their key tables (documents.c
        // xsltFreeDocuments); the documents belong to the caller and to the
        // document cache.
        let mut docu = (*ctxt).docList;
        (*ctxt).docList = ptr::null_mut();
        while !docu.is_null() {
            let next = (*docu).next;
            crate::libxml2::xslt::keys::xsltFreeDocumentKeys(docu);
            libc::free(docu.cast::<libc::c_void>());
            docu = next;
        }
        (*ctxt).document = ptr::null_mut();
        // Free the document cache.
        crate::libxml2::xslt::documents::xsltFreeDocCache(ctxt);
        // Free extension registrations.
        crate::libxml2::xslt::extensions::xsltFreeExts(ctxt);
        // Free the variable table itself.
        if !(*ctxt).varsTab.is_null() {
            libc::free((*ctxt).varsTab as *mut libc::c_void);
        }
        if !(*ctxt).templTab.is_null() {
            libc::free((*ctxt).templTab as *mut libc::c_void);
        }
        if !(*ctxt).profTab.is_null() {
            libc::free((*ctxt).profTab.cast::<libc::c_void>());
        }
        libc::free(ctxt as *mut libc::c_void);
    })
}

/// Apply a stylesheet to a document.
///
/// `params` is a NULL-terminated array of `name=value` strings.
/// Returns the result document (caller frees with `xmlFreeDoc`).
///
/// # SAFETY
///
/// - `style` must be a valid compiled stylesheet.
/// - `doc` must be a valid source document.
#[no_mangle]
pub unsafe extern "C" fn xsltApplyStylesheet(
    style: *mut _xsltStylesheet,
    doc: *mut _xmlDoc,
    params: *mut *const c_char,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        xsltApplyStylesheetUser(
            style,
            doc,
            params,
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
        )
    })
}

/// Apply a stylesheet with user control.
///
/// # SAFETY
///
/// - All pointers must be valid or NULL where permitted.
#[no_mangle]
pub unsafe extern "C" fn xsltApplyStylesheetUser(
    style: *mut _xsltStylesheet,
    doc: *mut _xmlDoc,
    params: *mut *const c_char,
    _output: *const c_char,
    profile: *mut c_void,
    userCtxt: *mut _xsltTransformContext,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| {
        if style.is_null() || doc.is_null() {
            return ptr::null_mut();
        }

        // Use the user-provided context or create a new one.
        let mut ctxt = userCtxt;
        let mut own_ctxt = false;
        if ctxt.is_null() {
            ctxt = xsltNewTransformContext(style, doc);
            if ctxt.is_null() {
                return ptr::null_mut();
            }
            own_ctxt = true;
        }
        // libxslt 1.1.39 xsltApplyStylesheetInternal: the output settings
        // of the first stylesheet in import order that has each.
        let method = import_ptr(style, |st| st.method);
        let doctype_public = import_ptr(style, |st| st.doctypePublic);
        let doctype_system = import_ptr(style, |st| st.doctypeSystem);
        let version = import_ptr(style, |st| st.version);
        let encoding = import_ptr(style, |st| st.encoding);
        let output_type = match cbytes_of(method) {
            None | Some(b"xml") => XSLT_OUTPUT_XML,
            Some(b"html") => XSLT_OUTPUT_HTML,
            Some(b"xhtml") => {
                crate::libxml2::xslt::errors::transform_error_msg(
                    ctxt,
                    ptr::null_mut(),
                    doc as *mut _xmlNode,
                    b"xsltApplyStylesheetInternal: unsupported method xhtml, using html\n",
                );
                XSLT_OUTPUT_HTML
            }
            Some(b"text") => XSLT_OUTPUT_TEXT,
            Some(other) => {
                let mut msg = b"xsltApplyStylesheetInternal: unsupported method (".to_vec();
                msg.extend_from_slice(other);
                msg.extend_from_slice(b")\n");
                crate::libxml2::xslt::errors::transform_error_msg(
                    ctxt,
                    ptr::null_mut(),
                    doc as *mut _xmlNode,
                    &msg,
                );
                if own_ctxt {
                    xsltFreeTransformContext(ctxt);
                }
                return ptr::null_mut();
            }
        };
        let result = new_result_doc(
            style,
            output_type,
            method,
            doctype_public,
            doctype_system,
            version,
        );
        if result.is_null() {
            if own_ctxt {
                xsltFreeTransformContext(ctxt);
            }
            return ptr::null_mut();
        }
        if !encoding.is_null() {
            (*result).encoding = crate::libxml2::xml::string::xml_strdup(encoding);
        }

        // UPSTREAM-PARITY: xsltApplyStylesheetInternal records the initial
        // context here (transform.c 1.1.42); global variable evaluation uses it.
        (*ctxt).initialContextDoc = doc;
        (*ctxt).initialContextNode = doc as *mut _xmlNode;
        // transform.c xsltApplyStylesheetInternal: a profile FILE turns
        // profiling on.
        if !profile.is_null() {
            (*ctxt).profile = 1;
        }
        (*ctxt).node = doc as *mut _xmlNode;
        (*ctxt).output = result;
        (*ctxt).type_ = output_type;

        // UPSTREAM-PARITY (transform.c xsltApplyStylesheetInternal): the
        // context list is the root node alone before the parameters and
        // globals are evaluated (xmlXPathNewContext left it unset).
        if !(*ctxt).xpathCtxt.is_null() {
            (*(*ctxt).xpathCtxt).contextSize = 1;
            (*(*ctxt).xpathCtxt).proximityPosition = 1;
        }

        // The source tree is stripped before the parameters and the
        // globals see it.
        crate::libxml2::xslt::whitespace::xsltApplyStripSpaces(style, doc);

        // libxslt 1.1.39 xsltApplyStylesheetInternal: ctxt->globalVars,
        // then the user's parameters, the keys (counted before the globals
        // and computed on demand) and the stylesheet's globals.
        crate::libxml2::xslt::variables::runtime::ensure_global_pool(ctxt);
        if !params.is_null() {
            crate::libxml2::xslt::parameters::xslt_eval_user_params(ctxt, style, params);
        }
        crate::libxml2::xslt::keys::xslt_count_keys(ctxt);
        crate::libxml2::xslt::variables::xsltInitGlobalVariables(ctxt);

        (*ctxt).insert = result as *mut _xmlNode;
        (*ctxt).varsBase = (*ctxt).varsNr - 1;

        // Apply the root template: XSLT 1.0 §5.1 applies the template
        // matching "/" to the document node (the root of the source tree).
        // The document node is the doc cast to a node; its parent is null.
        (*ctxt).node = doc as *mut _xmlNode;
        if !(*ctxt).xpathCtxt.is_null() {
            (*(*ctxt).xpathCtxt).node = doc as *mut _xmlNode;
            (*(*ctxt).xpathCtxt).doc = doc;
            (*(*ctxt).xpathCtxt).contextSize = 1;
            (*(*ctxt).xpathCtxt).proximityPosition = 1;
        }
        let result_code = apply_templates_to_node(ctxt, doc as *mut _xmlNode);
        let _ = result_code;
        // Remove all remaining variables from the stack.
        crate::libxml2::xslt::variables::runtime::local_variable_pop(ctxt, 0, -2);

        // transform.c xsltApplyStylesheetInternal: the DOCTYPE, and an html
        // root making the result HTML when no method is set.
        finish_result_doc(
            ctxt,
            result,
            method,
            doctype_public,
            doctype_system,
            version,
        );

        // transform.c xsltApplyStylesheetInternal: the profile is written
        // before the state is checked, so a stopped transformation has one.
        if !profile.is_null() {
            crate::libxml2::abi::exports_xslt_util::xsltSaveProfiling(ctxt, profile.cast());
        }

        // UPSTREAM-PARITY: a transformation whose context is no longer in the
        // OK state produces no result (xsltApplyStylesheetInternal frees the
        // result and returns NULL when ctxt->state != XSLT_STATE_OK).
        let final_result = if (*ctxt).state == XSLT_STATE_OK {
            result
        } else {
            free_doc(result);
            ptr::null_mut()
        };

        // transform.c xsltApplyStylesheetInternal: the flags and psvi
        // fields the transformation put on the source tree go.
        if (*ctxt).sourceDocDirty != 0 {
            crate::libxml2::abi::exports_xslt_functions::cleanup_source_doc(doc);
        }

        if own_ctxt {
            // Detach the result document from the context before freeing.
            (*ctxt).output = ptr::null_mut();
            xsltFreeTransformContext(ctxt);
        }
        final_result
    })
}

/// Apply a stylesheet with a parameter stack.
///
/// # SAFETY
///
/// - All pointers must be valid or NULL where permitted.
#[no_mangle]
pub unsafe extern "C" fn xsltApplyStylesheetStacked(
    style: *mut _xsltStylesheet,
    doc: *mut _xmlDoc,
    params: *mut *const c_char,
    _stack: *mut c_void,
) -> *mut _xmlDoc {
    crate::libxml2::c_heap(|| xsltApplyStylesheet(style, doc, params))
}

/// Free the result of a transformation.
///
/// # SAFETY
///
/// - `result` must be a document returned by `xsltApplyStylesheet` or NULL.
#[no_mangle]
pub unsafe extern "C" fn xsltFreeTransformResult(result: *mut _xmlDoc) {
    crate::libxml2::c_heap(|| {
        if !result.is_null() {
            free_doc(result);
        }
    })
}

/// Apply a stylesheet and write the result to an output channel.
///
/// # UPSTREAM-PARITY
///
/// Mirrors `xsltRunStylesheetUser` (transform.c 1.1.45): applies the
/// stylesheet and saves to `output` (a filename) or `IObuf`. The SAX
/// callback mode is not implemented by upstream either (it returns -1).
///
/// # SAFETY
///
/// - All pointers must be valid or NULL where permitted.
#[no_mangle]
pub unsafe extern "C" fn xsltRunStylesheetUser(
    style: *mut _xsltStylesheet,
    doc: *mut _xmlDoc,
    params: *mut *const c_char,
    output: *const c_char,
    SAX: *mut crate::libxml2::abi::structs::_xmlSAXHandler,
    IObuf: *mut crate::libxml2::abi::structs::_xmlOutputBuffer,
    profile: *mut c_void,
    userCtxt: *mut _xsltTransformContext,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if output.is_null() && SAX.is_null() && IObuf.is_null() {
            return -1;
        }
        if !SAX.is_null() && !IObuf.is_null() {
            return -1;
        }
        // SAX output mode is unsupported upstream as well.
        if !SAX.is_null() {
            return -1;
        }
        let tmp = xsltApplyStylesheetUser(style, doc, params, output, profile, userCtxt);
        if tmp.is_null() {
            eprintln!("xsltRunStylesheet : run failed");
            return -1;
        }
        let ret = if !IObuf.is_null() {
            let mut txt: *mut xmlChar = ptr::null_mut();
            let mut len: c_int = 0;
            let r = crate::libxml2::xslt::serialization::xsltSaveResultToString(
                &mut txt, &mut len, tmp, style,
            );
            if r != 0 || txt.is_null() {
                -1
            } else {
                let written =
                    crate::libxml2::xml::io::output_buffer_write(IObuf, len, txt as *const c_char);
                crate::libxml2::abi::allocator::xmlFreeImpl(txt as *mut c_void);
                written
            }
        } else {
            crate::libxml2::xslt::serialization::xsltSaveResultToFilename(output, tmp, style, 0)
        };
        free_doc(tmp);
        ret
    })
}

/// Apply a stylesheet and write the result to an output channel.
///
/// # SAFETY
///
/// - All pointers must be valid or NULL where permitted.
#[no_mangle]
pub unsafe extern "C" fn xsltRunStylesheet(
    style: *mut _xsltStylesheet,
    doc: *mut _xmlDoc,
    params: *mut *const c_char,
    output: *const c_char,
    SAX: *mut crate::libxml2::abi::structs::_xmlSAXHandler,
    IObuf: *mut crate::libxml2::abi::structs::_xmlOutputBuffer,
) -> c_int {
    crate::libxml2::c_heap(|| {
        xsltRunStylesheetUser(
            style,
            doc,
            params,
            output,
            SAX,
            IObuf,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    })
}

/// Push a template onto the transform context's template stack (upstream
/// xsltApplyXSLTTemplate pushes the template into `ctxt->templTab` before
/// instantiating it; extra.c `xsltDebug` dumps the last 15 entries).
///
/// # SAFETY
///
/// - `ctxt` and `templ` must be valid pointers.
unsafe fn template_stack_push(ctxt: *mut _xsltTransformContext, templ: *mut _xsltTemplate) {
    unsafe {
        let nr = (*ctxt).templNr;
        if nr >= (*ctxt).templMax {
            let new_max = if (*ctxt).templMax == 0 {
                32
            } else {
                (*ctxt).templMax * 2
            };
            let new_tab = libc::realloc(
                (*ctxt).templTab as *mut libc::c_void,
                (new_max as usize) * core::mem::size_of::<*mut _xsltTemplate>(),
            ) as *mut *mut _xsltTemplate;
            if new_tab.is_null() {
                return;
            }
            (*ctxt).templTab = new_tab;
            (*ctxt).templMax = new_max;
        }
        *(*ctxt).templTab.add(nr as usize) = templ;
        (*ctxt).templNr = nr + 1;
    }
}

/// Pop a template from the transform context's template stack.
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer.
unsafe fn template_stack_pop(ctxt: *mut _xsltTransformContext) {
    unsafe {
        if (*ctxt).templNr > 0 {
            (*ctxt).templNr -= 1;
            *(*ctxt).templTab.add((*ctxt).templNr as usize) = ptr::null_mut();
        }
    }
}

/// Report a template-recursion guard (upstream transform.c
/// xsltApplySequenceConstructor / xsltApplyXSLTTemplate): the context line
/// and the two-line diagnostic through xsltTransformError, the
/// Templates:/Variables: debug dump (extra.c xsltDebug), then
/// XSLT_STATE_STOPPED — the transformation ends with no further output
/// (php bug71571_a / bug71571_b).
///
/// `depth_guard` selects the message (maxTemplateDepth vs maxTemplateVars);
/// `node` is the stylesheet node attributed to the error (the current
/// instruction for the depth guard, the instantiated template's first
/// content node for the variable guard).
///
/// # SAFETY
///
/// - `ctxt` and `node` must be valid pointers.
unsafe fn report_template_recursion(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    depth_guard: bool,
) {
    unsafe {
        let limit = if depth_guard {
            (*ctxt).maxTemplateDepth
        } else {
            (*ctxt).maxTemplateVars
        };
        let text = if depth_guard {
            format!(
                "xsltApplySequenceConstructor: A potential infinite template recursion was detected.\nYou can adjust xsltMaxDepth (--maxdepth) in order to raise the maximum number of nested template calls and variables/params (currently set to {}).\n",
                limit
            )
        } else {
            format!(
                "xsltApplyXSLTTemplate: A potential infinite template recursion was detected.\nYou can adjust maxTemplateVars (--maxvars) in order to raise the maximum number of variables/params (currently set to {}).\n",
                limit
            )
        };
        let Ok(msg) = std::ffi::CString::new(text) else {
            return;
        };
        crate::libxml2::xslt::errors::xsltTransformError(ctxt, ptr::null_mut(), node, msg.as_ptr());
        crate::libxml2::abi::exports_xslt_exec::xsltDebug(
            ctxt,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
        (*ctxt).state = XSLT_STATE_STOPPED;
    }
}

/// The built-in template rules (XSLT 1.0 §5.8, transform.c
/// xsltDefaultProcessOneNode): the children of a document or element are
/// processed in the current mode, the text of a text or attribute node is
/// copied, and nothing is done for the rest.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn default_process_one_node(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
) {
    default_process_one_node_with(ctxt, node, &[]);
}

/// [`default_process_one_node`] with the caller's `xsl:with-param`
/// elements, which the built-in rules pass on to the templates of the
/// children.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn default_process_one_node_with(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    params: &[*mut _xsltStackElem],
) {
    let typ = (*node).type_;
    if typ == XML_TEXT_NODE as c_int || typ == XML_CDATA_SECTION_NODE as c_int {
        copy_text(ctxt, node);
    } else if typ == XML_ATTRIBUTE_NODE as c_int {
        // xsltDefaultProcessOneNode copies the first text child of the
        // attribute.
        let mut cur = (*node).children;
        while !cur.is_null() && (*cur).type_ != XML_TEXT_NODE as c_int {
            cur = (*cur).next;
        }
        if cur.is_null() {
            crate::libxml2::xslt::errors::xsltTransformError(
                ctxt,
                ptr::null_mut(),
                node,
                c"xsltDefaultProcessOneNode: no text for attribute\n".as_ptr(),
            );
        } else {
            copy_text(ctxt, cur);
        }
    } else if typ == XML_ELEMENT_NODE as c_int
        || typ == XML_DOCUMENT_NODE as c_int
        || typ == XML_HTML_DOCUMENT_NODE as c_int
    {
        apply_templates_to_children_with(ctxt, node, params);
    }
}

/// Apply templates to a single node in the current mode, `ctxt->mode` and
/// `ctxt->modeURI` (transform.c xsltProcessOneNode).
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn apply_templates_to_node(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
) -> c_int {
    apply_templates_to_node_with(ctxt, node, &[])
}

/// [`apply_templates_to_node`] with the caller's `xsl:with-param`
/// elements (transform.c xsltProcessOneNode's `withParams`).
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn apply_templates_to_node_with(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    params: &[*mut _xsltStackElem],
) -> c_int {
    let style = (*ctxt).style;
    if style.is_null() {
        return -1;
    }
    let templ = crate::libxml2::xslt::patterns::xsltGetTemplate(ctxt, node, ptr::null_mut());
    if templ.is_null() {
        default_process_one_node_with(ctxt, node, params);
        return 0;
    }
    // The template is the current template rule while it runs.
    let old_rule = (*ctxt).currentTemplateRule;
    (*ctxt).currentTemplateRule = templ;
    apply_xslt_template(ctxt, node, templ, params);
    (*ctxt).currentTemplateRule = old_rule;
    0
}

/// Instantiate `templ` for `node` (transform.c xsltApplyXSLTTemplate).
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn apply_xslt_template(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    templ: *mut _xsltTemplate,
    params: &[*mut _xsltStackElem],
) {
    // transform.c xsltApplyXSLTTemplate: an empty template does nothing;
    // the variables are counted before the template is pushed (the
    // recursion dump lists the templates entered), and the depth is the
    // sequence constructor's (execute_content).
    let list = (*templ).content;
    if list.is_null() || (*ctxt).state == XSLT_STATE_STOPPED {
        return;
    }
    if (*ctxt).varsNr >= (*ctxt).maxTemplateVars {
        report_template_recursion(ctxt, list, false);
        return;
    }
    // transform.c xsltApplyXSLTTemplate (WITH_PROFILER): the call is
    // counted, timed and recorded against its caller, `ctxt->templ`.
    let mut prof_start: c_long = 0;
    if (*ctxt).profile != 0 {
        (*templ).nbCalls += 1;
        prof_start = crate::libxml2::abi::exports_xslt_util::xsltTimestamp();
        prof_push(ctxt, 0);
        prof_callgraph_add(templ, (*ctxt).templ);
    }
    template_stack_push(ctxt, templ);
    let saved_templ = (*ctxt).templ;
    (*ctxt).templ = templ;
    (*ctxt).node = node;
    // transform.c xsltApplyXSLTTemplate: the template's params and
    // variables are a scope of their own, which hides the caller's.
    let old_vars_base = (*ctxt).varsBase;
    (*ctxt).varsBase = (*ctxt).varsNr;
    let body = push_template_params(ctxt, (*templ).content, params);
    // UPSTREAM-PARITY (transform.c xsltApplyXSLTTemplate): the template body
    // runs with the caller's context list, so position() and last() are the
    // node's place in the list xsl:apply-templates selected.
    execute_content(ctxt, body);
    if (*ctxt).varsNr > (*ctxt).varsBase {
        crate::libxml2::xslt::variables::runtime::template_params_cleanup(ctxt);
    }
    (*ctxt).varsBase = old_vars_base;
    template_stack_pop(ctxt);
    (*ctxt).templ = saved_templ;
    if (*ctxt).profile != 0 {
        // The time spent in the template less its callees', which their
        // own calls added to its slot of the profiling stack.
        let end = crate::libxml2::abi::exports_xslt_util::xsltTimestamp();
        let child = prof_pop(ctxt);
        let total = end - prof_start;
        let mut spent = total - child;
        if spent <= 0 {
            // Not possible unless the calibration failed: corrected on the
            // fly, as C does.
            crate::libxml2::abi::exports_xslt_util::xsltCalibrateAdjust(spent);
            spent = 0;
        }
        (*templ).time = (*templ).time.wrapping_add(spent.unsigned_abs());
        if (*ctxt).profNr > 0 {
            let top = (*ctxt).profTab.add(((*ctxt).profNr - 1) as usize);
            *top += total;
        }
    }
}

/// `profPush` (transform.c): pushes `value` on the profiling stack.
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer.
unsafe fn prof_push(ctxt: *mut _xsltTransformContext, value: c_long) {
    let max = if (*ctxt).profMax == 0 {
        4
    } else if (*ctxt).profNr >= (*ctxt).profMax {
        (*ctxt).profMax * 2
    } else {
        (*ctxt).profMax
    };
    if max != (*ctxt).profMax || (*ctxt).profTab.is_null() {
        let tab = libc::realloc(
            (*ctxt).profTab.cast::<libc::c_void>(),
            max as usize * core::mem::size_of::<c_long>(),
        )
        .cast::<c_long>();
        if tab.is_null() {
            return;
        }
        (*ctxt).profTab = tab;
        (*ctxt).profMax = max;
    }
    *(*ctxt).profTab.add((*ctxt).profNr as usize) = value;
    (*ctxt).prof = value;
    (*ctxt).profNr += 1;
}

/// `profPop` (transform.c): pops the profiling stack's top value.
///
/// # SAFETY
///
/// - `ctxt` must be a valid pointer.
unsafe fn prof_pop(ctxt: *mut _xsltTransformContext) -> c_long {
    if (*ctxt).profNr <= 0 {
        return 0;
    }
    (*ctxt).profNr -= 1;
    (*ctxt).prof = if (*ctxt).profNr > 0 {
        *(*ctxt).profTab.add(((*ctxt).profNr - 1) as usize)
    } else {
        0
    };
    let slot = (*ctxt).profTab.add((*ctxt).profNr as usize);
    let ret = *slot;
    *slot = 0;
    ret
}

/// `profCallgraphAdd` (transform.c): counts a call of `templ` from
/// `parent` (NULL for the transformation itself).
///
/// # SAFETY
///
/// - `templ` must be a valid template, `parent` one or NULL.
unsafe fn prof_callgraph_add(templ: *mut _xsltTemplate, parent: *mut _xsltTemplate) {
    let nr = (*templ).templNr;
    if (*templ).templMax == 0 || nr >= (*templ).templMax {
        let max = if (*templ).templMax == 0 {
            4
        } else {
            (*templ).templMax * 2
        };
        let called = libc::realloc(
            (*templ).templCalledTab.cast::<libc::c_void>(),
            max as usize * core::mem::size_of::<*mut _xsltTemplate>(),
        )
        .cast::<*mut _xsltTemplate>();
        if called.is_null() {
            return;
        }
        (*templ).templCalledTab = called;
        let counts = libc::realloc(
            (*templ).templCountTab.cast::<libc::c_void>(),
            max as usize * core::mem::size_of::<c_int>(),
        )
        .cast::<c_int>();
        if counts.is_null() {
            return;
        }
        (*templ).templCountTab = counts;
        (*templ).templMax = max;
    }
    for i in 0..nr as usize {
        if *(*templ).templCalledTab.add(i) == parent {
            *(*templ).templCountTab.add(i) += 1;
            return;
        }
    }
    *(*templ).templCalledTab.add(nr as usize) = parent;
    *(*templ).templCountTab.add(nr as usize) = 1;
    (*templ).templNr = nr + 1;
}

/// The leading `xsl:param` elements of a template (transform.c
/// xsltApplyXSLTTemplate): each takes the caller's `xsl:with-param` of
/// its expanded name, the last one given when there are several, or else
/// its own value. Returns the content after them.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn push_template_params(
    ctxt: *mut _xsltTransformContext,
    content: *mut _xmlNode,
    params: &[*mut _xsltStackElem],
) -> *mut _xmlNode {
    use crate::libxml2::xslt::variables::runtime;
    let mut list = content;
    let mut cur = content;
    while !cur.is_null() {
        if (*cur).type_ == XML_TEXT_NODE as c_int {
            cur = (*cur).next;
            continue;
        }
        if !is_xslt_element(cur, "param") {
            break;
        }
        list = (*cur).next;
        let passed = variable_name(cur).and_then(|(local, uri)| {
            params
                .iter()
                .rev()
                .copied()
                .find(|p| runtime_named(*p, &local, uri.as_deref()))
        });
        match passed {
            Some(p) => {
                runtime::local_variable_push(ctxt, p, runtime::WITH_PARAM_LEVEL);
            }
            None => process_param(ctxt, cur),
        }
        cur = (*cur).next;
    }
    list
}

/// Whether the stack element `p` has the expanded name (`local`, `uri`).
///
/// # SAFETY
///
/// - `p` must be a live stack element.
unsafe fn runtime_named(p: *mut _xsltStackElem, local: &[u8], uri: Option<&[u8]>) -> bool {
    let b = |s: *const xmlChar| {
        (!s.is_null()).then(|| std::ffi::CStr::from_ptr(s.cast::<libc::c_char>()).to_bytes())
    };
    b((*p).name) == Some(local) && b((*p).nameURI) == uri
}

/// The expanded name of the `name` attribute of a variable, param or
/// with-param element (its QName resolved on the element).
///
/// # SAFETY
///
/// - `inst` must be a valid element.
unsafe fn variable_name(inst: *mut _xmlNode) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let raw = get_prop(inst, c"name".as_ptr() as *const xmlChar);
    if raw.is_null() {
        return None;
    }
    let qname = std::ffi::CStr::from_ptr(raw.cast::<libc::c_char>())
        .to_bytes()
        .to_vec();
    libc::free(raw as *mut libc::c_void);
    Some(crate::libxml2::xslt::variables::runtime::expanded_name(
        inst, &qname,
    ))
}

/// Apply templates to all children of a node.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn apply_templates_to_children(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
) -> c_int {
    apply_templates_to_children_with(ctxt, node, &[])
}

/// [`apply_templates_to_children`] with the caller's `xsl:with-param`
/// elements.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn apply_templates_to_children_with(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    params: &[*mut _xsltStackElem],
) -> c_int {
    // Collect the children in document order.
    let mut children: Vec<*mut _xmlNode> = Vec::new();
    let mut child = (*node).children;
    while !child.is_null() {
        children.push(child);
        child = (*child).next;
    }
    // Sort if xsl:sort children are present on the apply-templates
    // instruction (handled by the caller via sort handling).
    let size = children.len();
    if !(*ctxt).xpathCtxt.is_null() {
        (*(*ctxt).xpathCtxt).contextSize = size as c_int;
    }
    for (i, node) in children.iter().enumerate() {
        (*ctxt).node = *node;
        if !(*ctxt).xpathCtxt.is_null() {
            (*(*ctxt).xpathCtxt).proximityPosition = (i + 1) as c_int;
        }
        // transform.c xsltDefaultProcessOneNode: an element child is
        // processed one level deeper.
        let typ = (**node).type_;
        if typ == XML_ELEMENT_NODE as c_int
            || typ == XML_DOCUMENT_NODE as c_int
            || typ == XML_HTML_DOCUMENT_NODE as c_int
        {
            if (*ctxt).depth >= (*ctxt).maxTemplateDepth {
                let m = format!(
                    "xsltDefaultProcessOneNode: Maximum template depth exceeded.\nYou can adjust xsltMaxDepth (--maxdepth) in order to raise the maximum number of nested template calls and variables/params (currently set to {}).\n",
                    (*ctxt).maxTemplateDepth
                );
                crate::libxml2::xslt::errors::transform_error_msg(
                    ctxt,
                    ptr::null_mut(),
                    *node,
                    m.as_bytes(),
                );
                (*ctxt).state = XSLT_STATE_STOPPED;
                return 0;
            }
            (*ctxt).depth += 1;
            apply_templates_to_node_with(ctxt, *node, params);
            (*ctxt).depth -= 1;
        } else {
            apply_templates_to_node_with(ctxt, *node, params);
        }
    }
    0
}

/// Execute a sequence constructor (transform.c
/// xsltApplySequenceConstructor): nothing for an empty one or a stopped
/// transformation; past `maxTemplateDepth` nested ones, the recursion is
/// reported at its first node and the transformation stops.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub unsafe fn execute_content(ctxt: *mut _xsltTransformContext, content: *mut _xmlNode) -> c_int {
    if content.is_null() {
        return 0;
    }
    if (*ctxt).state == XSLT_STATE_STOPPED {
        return -1;
    }
    if (*ctxt).depth >= (*ctxt).maxTemplateDepth {
        report_template_recursion(ctxt, content, true);
        return -1;
    }
    (*ctxt).depth += 1;
    let ret = execute_sequence(ctxt, content);
    (*ctxt).depth -= 1;
    ret
}

/// The instructions of a sequence constructor, and the end of the
/// variables they declared; a literal result element's content runs here
/// directly, at the depth of the sequence it is in.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn execute_sequence(ctxt: *mut _xsltTransformContext, content: *mut _xmlNode) -> c_int {
    let old_vars_nr = (*ctxt).varsNr;
    let mut ret = 0;
    let mut cur = content;
    while !cur.is_null() {
        // transform.c xsltApplySequenceConstructor: CHECK_STOPPED, and the
        // check after each instruction. An error (XSLT_STATE_ERROR) does not
        // stop the transformation; it only discards its result.
        if (*ctxt).state == XSLT_STATE_STOPPED {
            ret = -1;
            break;
        }
        let next = (*cur).next;
        xsltProcessInstruction(ctxt, cur);
        cur = next;
    }
    // The variables the sequence declared end with it (xsltLocalVariablePop).
    if (*ctxt).varsNr > old_vars_nr {
        crate::libxml2::xslt::variables::runtime::local_variable_pop(ctxt, old_vars_nr, -1);
    }
    ret
}

/// Process a single instruction node.
///
/// # SAFETY
///
/// - `ctxt` must be a valid transform context.
/// - `inst` must be a valid instruction node.
pub unsafe fn xsltProcessInstruction(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
) -> c_int {
    if ctxt.is_null() || inst.is_null() {
        return -1;
    }
    let typ = (*inst).type_;
    // UPSTREAM-PARITY: the transform context tracks the current instruction
    // (transform.c xsltProcessOneNode); XPath evaluation and error reporting
    // use it for namespace scope and diagnostics.
    (*ctxt).inst = inst;
    match typ {
        t if t == XML_TEXT_NODE as c_int || t == XML_CDATA_SECTION_NODE as c_int => {
            // Literal text: copy to the result.
            copy_text(ctxt, inst);
            0
        }
        // xsltApplySequenceConstructor skips comments and processing
        // instructions: those of an xsl:text stay in the template.
        t if t == XML_ELEMENT_NODE as c_int => {
            if is_xslt_namespace(inst) {
                process_xslt_instruction(ctxt, inst);
            } else if !(*inst).ns.is_null() && !(*inst).psvi.is_null() {
                // An element the compile flagged as an extension element:
                // its prefix is an extension prefix of its stylesheet.
                process_extension_element(ctxt, inst);
            } else {
                // Literal result element: create the element and process
                // its content.
                process_literal_element(ctxt, inst);
            }
            0
        }
        _ => 0,
    }
}

/// The extension-element case of transform.c
/// xsltApplySequenceConstructor: the function comes from the element's
/// precomputed data, or, for an element only flagged as one, from the
/// context's and then the modules' registrations; with none, the
/// element's `xsl:fallback` children run, or it is an error.
///
/// # SAFETY
///
/// - `ctxt` and `inst` must be valid, `inst->psvi` its precomp or
///   `xsltExtMarker`.
unsafe fn process_extension_element(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let psvi = (*inst).psvi;
    // xsltApplySequenceConstructor: an extension may add text through
    // xmlAddChild, which frees the buffer `lasttext` points to (libxslt bug
    // #777432).
    (*ctxt).lasttext = ptr::null();
    let func = if crate::libxml2::abi::exports_xslt_compile::is_ext_marker(psvi) {
        crate::libxml2::abi::exports_xslt_ext::xsltExtElementLookup(
            ctxt,
            (*inst).name,
            (*(*inst).ns).href,
        )
    } else {
        (*psvi.cast::<crate::libxml2::abi::exports_xslt_compile::_xsltElemPreComp>()).func
    };
    let Some(func) = func else {
        let mut found = false;
        let mut child = (*inst).children;
        while !child.is_null() {
            if is_xslt_element(child, "fallback") {
                found = true;
                execute_content(ctxt, (*child).children);
            }
            child = (*child).next;
        }
        if !found {
            let mut msg = b"xsltApplySequenceConstructor: failed to find extension ".to_vec();
            msg.extend_from_slice(
                crate::libxml2::abi::versioning::c_str_to_bytes((*inst).name as *const c_char)
                    .unwrap_or_default(),
            );
            msg.push(b'\n');
            crate::libxml2::xslt::errors::transform_error_msg(ctxt, ptr::null_mut(), inst, &msg);
        }
        return;
    };
    func(ctxt, (*ctxt).node, inst, psvi);
}

/// Process an XSLT instruction element.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_xslt_instruction(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
) -> c_int {
    let name = get_element_name(inst);
    match name.as_deref() {
        Some("apply-templates") => {
            process_apply_templates(ctxt, inst);
        }
        Some("call-template") => {
            process_call_template(ctxt, inst);
        }
        Some("apply-imports") => {
            process_apply_imports(ctxt, inst);
        }
        Some("for-each") => {
            process_for_each(ctxt, inst);
        }
        Some("value-of") => {
            process_value_of(ctxt, inst);
        }
        Some("copy-of") => {
            process_copy_of(ctxt, inst);
        }
        Some("copy") => {
            process_copy(ctxt, inst);
        }
        Some("element") => {
            process_element(ctxt, inst);
        }
        Some("attribute") => {
            process_attribute(ctxt, inst);
        }
        Some("text") => {
            process_text(ctxt, inst);
        }
        Some("comment") => {
            process_comment(ctxt, inst);
        }
        Some("processing-instruction") => {
            process_pi(ctxt, inst);
        }
        Some("number") => {
            process_number(ctxt, inst);
        }
        Some("choose") => {
            process_choose(ctxt, inst);
        }
        Some("when") | Some("otherwise") => {
            // Only valid inside xsl:choose; ignored here.
        }
        Some("if") => {
            process_if(ctxt, inst);
        }
        Some("variable") => {
            process_variable(ctxt, inst);
        }
        Some("param") => {
            process_param(ctxt, inst);
        }
        Some("with-param") => {
            // Only valid inside call-template/apply-templates; ignored.
        }
        Some("sort") => {
            // transform.c xsltSort: one that xsl:for-each did not take as
            // its key is an error.
            crate::libxml2::abi::exports_xslt_exec::xsltSort(
                ctxt,
                (*ctxt).node,
                inst,
                (*inst).psvi,
            );
        }
        Some("message") => {
            process_message(ctxt, inst);
        }
        Some("document") => {
            // The abandoned XSLT 1.1 draft's xsl:document, which libxslt
            // keeps: its precomp's function, xsltDocumentElem.
            crate::libxml2::abi::exports_xslt_exec::xsltDocumentElem(
                ctxt,
                (*ctxt).node,
                inst,
                (*inst).psvi,
            );
        }
        Some("fallback") => {
            // Only used when an extension element is unavailable.
        }
        Some("output")
        | Some("decimal-format")
        | Some("namespace-alias")
        | Some("attribute-set")
        | Some("key")
        | Some("strip-space")
        | Some("preserve-space")
        | Some("import")
        | Some("include")
        | Some("stylesheet")
        | Some("transform") => {
            // Top-level elements: not instructions, ignored in content.
        }
        _ => {
            // Unknown element: may be an EXSLT extension element or a
            // registered extension element.
            let ns = get_element_ns(inst);
            if let Some(ns_uri) = ns {
                // Check for a registered extension element.
                let name_ptr = (*inst).name;
                let ns_cstr = str_to_cstr(&ns_uri);
                let found = crate::libxml2::xslt::extensions::xsltFindExtElement(
                    ctxt,
                    name_ptr,
                    ns_cstr.as_ptr() as *const xmlChar,
                );
                if !found.is_null() {
                    // UPSTREAM-PARITY: dispatch a registered extension element
                    // (this branch is reached for non-XSLT-namespace unknown
                    // elements routed through process_xslt_instruction).
                    let func: crate::libxml2::abi::exports_xslt_compile::xsltTransformFunction =
                        core::mem::transmute(found);
                    func(ctxt, (*ctxt).node, inst, ptr::null_mut());
                    return 0;
                }
            }
            // Unknown instruction: process fallback children or ignore.
        }
    }
    0
}

/// Convert a Rust string to a NUL-terminated byte vec.
fn str_to_cstr(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

/// Evaluate an XPath expression in the current context.
/// Returns an XPath object (caller frees) or NULL on error.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn eval_xpath(
    ctxt: *mut _xsltTransformContext,
    expr: *const xmlChar,
) -> *mut _xmlXPathObject {
    if expr.is_null() {
        return ptr::null_mut();
    }
    eval_in_context(ctxt, |xpath_ctxt| {
        crate::libxml2::abi::exports_xml2::xslt_eval_expression(expr, xpath_ctxt)
    })
}

/// [`eval_xpath`] for an expression compiled already (an
/// `xmlXPathCompile` handle, which the caller keeps).
///
/// # SAFETY
///
/// - `ctxt` must be valid; `comp` NULL or a live compiled expression.
pub(crate) unsafe fn eval_compiled_xpath(
    ctxt: *mut _xsltTransformContext,
    comp: *mut c_void,
) -> *mut _xmlXPathObject {
    if comp.is_null() {
        return ptr::null_mut();
    }
    eval_in_context(ctxt, |xpath_ctxt| {
        crate::libxml2::xml::xpath::exports::xmlXPathCompiledEval(comp, xpath_ctxt)
    })
}

/// Run `eval` on the transformation's XPath context, set up for the
/// current node and instruction.
///
/// # SAFETY
///
/// - `ctxt` must be NULL or valid.
unsafe fn eval_in_context(
    ctxt: *mut _xsltTransformContext,
    eval: impl FnOnce(*mut _xmlXPathContext) -> *mut _xmlXPathObject,
) -> *mut _xmlXPathObject {
    if ctxt.is_null() {
        return ptr::null_mut();
    }
    let xpath_ctxt = (*ctxt).xpathCtxt;
    if xpath_ctxt.is_null() {
        return ptr::null_mut();
    }
    // Set the context node and position on both the C ABI struct and the
    // internal Rust XPathContext (which is what the evaluator actually
    // reads via the `extra` field). contextSize/proximityPosition live on
    // the XPath context (UPSTREAM-PARITY: libxml2 xpath.h), so the mirror
    // copies from there.
    (*xpath_ctxt).node = (*ctxt).node;
    // UPSTREAM-PARITY (transform.c xsltApplyTemplates / xsltForEach): the
    // XPath context's document follows the current source node and is set by
    // the caller (`xpctxt->doc = cur->doc`), NOT forced back to the
    // transform's principal document. Forcing it here made an extension
    // function evaluated on a node from a document() result observe
    // `node->doc != xpathCtxt->doc` (lxml reports "document-external context
    // nodes are not supported"). The initial document node is installed by
    // xsltApplyStylesheet and xmlXPathEvalExpression mirrors `ctxt->doc`.
    let internal = (*xpath_ctxt).extra as *mut crate::libxml2::xml::xpath::context::XPathContext;
    if !internal.is_null() {
        (*internal).context_node = (*ctxt).node;
        (*internal).context_size = (*xpath_ctxt).contextSize;
        (*internal).context_position = (*xpath_ctxt).proximityPosition;
        (*internal).proximity_position = (*xpath_ctxt).proximityPosition;
    }
    with_in_scope_ns(ctxt, (*ctxt).inst, || eval(xpath_ctxt))
}

/// Run `eval` with the XPath context's namespaces as libxslt 1.1.39 sets
/// them for an instruction: `xpathCtxt->namespaces` is the instruction's
/// `comp->nsList` (xmlGetNsList: the declarations in scope at `node`, the
/// innermost first), which xmlXPathNsLookup reads before the namespaces
/// registered on the context. The map in force before the call comes back
/// afterwards, so one instruction's declarations never reach another.
///
/// # SAFETY
///
/// - `ctxt` must be a valid transform context; `node` NULL or a valid node.
pub(crate) unsafe fn with_in_scope_ns<R>(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    eval: impl FnOnce() -> R,
) -> R {
    let xpath_ctxt = if ctxt.is_null() {
        ptr::null_mut()
    } else {
        (*ctxt).xpathCtxt
    };
    let internal = if xpath_ctxt.is_null() {
        ptr::null_mut()
    } else {
        (*xpath_ctxt).extra as *mut crate::libxml2::xml::xpath::context::XPathContext
    };
    if internal.is_null() || node.is_null() {
        return eval();
    }
    let current = std::mem::take(&mut (*internal).namespaces);
    // Outside any instruction the map holds only the registered namespaces;
    // inside one (a key table built by key(), a variable computed on first
    // use) the registered ones are those the outermost scope found, not the
    // enclosing instruction's declarations.
    let key = internal as usize;
    let registered = NS_SCOPES.with(|s| {
        s.borrow()
            .iter()
            .rev()
            .find(|(k, _)| *k == key)
            .map(|(_, m)| m.clone())
    });
    let registered = registered.unwrap_or_else(|| current.clone());
    register_in_scope_ns(internal, node);
    for (prefix, uri) in &registered {
        (*internal)
            .namespaces
            .entry(prefix.clone())
            .or_insert_with(|| uri.clone());
    }
    NS_SCOPES.with(|s| s.borrow_mut().push((key, registered)));
    let ret = eval();
    NS_SCOPES.with(|s| s.borrow_mut().pop());
    (*internal).namespaces = current;
    ret
}

thread_local! {
    /// The registered namespaces of each XPath context (by address) whose
    /// evaluation is under way, innermost last; see with_in_scope_ns.
    static NS_SCOPES: core::cell::RefCell<Vec<(usize, std::collections::HashMap<String, String>)>> =
        const { core::cell::RefCell::new(Vec::new()) };
}

/// Register the in-scope namespace declarations of `node` (its own nsDef
/// chain plus every ancestor's) on the internal XPath context.
///
/// # SAFETY
///
/// - `internal` must be a valid XPathContext pointer.
/// - `node` must be a valid node pointer.
pub(crate) unsafe fn register_in_scope_ns(
    internal: *mut crate::libxml2::xml::xpath::context::XPathContext,
    node: *mut _xmlNode,
) {
    unsafe {
        // libxml2 2.9.14 xmlGetNsList: the nsDef lists of `node`'s element
        // ancestors, the innermost declaration of a prefix winning.
        let mut cur = node;
        while !cur.is_null() {
            if (*cur).type_ == XML_ELEMENT_NODE as c_int {
                let mut ns = (*cur).nsDef;
                while !ns.is_null() {
                    if !(*ns).href.is_null() {
                        let prefix = if (*ns).prefix.is_null() {
                            String::new()
                        } else {
                            let l = libc::strlen((*ns).prefix as *const libc::c_char);
                            String::from_utf8_lossy(core::slice::from_raw_parts((*ns).prefix, l))
                                .into_owned()
                        };
                        (*internal).namespaces.entry(prefix).or_insert_with(|| {
                            let l = libc::strlen((*ns).href as *const libc::c_char);
                            String::from_utf8_lossy(core::slice::from_raw_parts((*ns).href, l))
                                .into_owned()
                        });
                    }
                    ns = (*ns).next;
                }
            }
            cur = (*cur).parent;
        }
    }
}

/// Report an XPath evaluation failure the way upstream xsltproc does and
/// fail the transformation (the caller's stylesheet yields no result and
/// xsltproc exits 10).
///
/// ```text
/// XPath error : Unregistered function: str:upper-case
/// runtime error: file exsl.xsl line 17 element value-of
/// XPath evaluation returned no result.
/// ```
///
/// # SAFETY
///
/// - `ctxt` / `inst` must be valid pointers.
pub(crate) unsafe fn report_xpath_eval_failure(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
    elem_name: &str,
) {
    unsafe {
        // UPSTREAM-PARITY (transform.c xsltValueOf / xsltCopyOf): an XPath
        // evaluation failure is reported through xsltTransformError — the
        // context line ("runtime error: file ... element value-of") and the
        // message are emitted as SEPARATE handler calls, so library
        // consumers (lxml's _receiveXSLTError error_log) record the
        // "runtime error, element '...'" entry before "XPath evaluation
        // returned no result.". The XPath diagnostic itself was already
        // delivered by the evaluation path (raise_xpath_error → the XPath
        // context's error handler / generic channel), so it is not repeated
        // here. The transformation stops (XSLT_STATE_STOPPED, not ERROR —
        // xsltproc exits 10). The element name for the context line comes
        // from the instruction node itself (upstream xsltPrintErrorContext).
        let _ = elem_name;
        let style = if ctxt.is_null() {
            ptr::null_mut()
        } else {
            (*ctxt).style
        };
        crate::libxml2::xslt::errors::xsltTransformError(
            ctxt,
            style,
            inst,
            c"XPath evaluation returned no result.\n".as_ptr() as *const c_char,
        );
        (*ctxt).state = XSLT_STATE_STOPPED;
    }
}

/// Process `xsl:apply-templates`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_apply_templates(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
) {
    // transform.c xsltApplyTemplates: the nodes are processed in the mode
    // of the instruction, its QName split as preproc.c
    // xsltApplyTemplatesComp splits it (a prefix bound to nothing leaves
    // the mode without a URI).
    let (mode, mode_uri) = split_mode_qname(inst);
    let old_mode = (*ctxt).mode;
    let old_mode_uri = (*ctxt).modeURI;
    (*ctxt).mode = mode.as_ref().map_or(ptr::null(), |m| m.as_ptr());
    (*ctxt).modeURI = mode_uri.as_ref().map_or(ptr::null(), |m| m.as_ptr());
    apply_templates_in_mode(ctxt, inst);
    (*ctxt).mode = old_mode;
    (*ctxt).modeURI = old_mode_uri;
}

/// The `mode` of an `xsl:apply-templates`, as its local part and the URI
/// its prefix is bound to, each NUL-terminated.
///
/// # SAFETY
///
/// - `inst` must be a valid element.
unsafe fn split_mode_qname(inst: *mut _xmlNode) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    split_qname_prop(inst, c"mode")
}

/// A QName attribute of `inst` as its local part and the URI its prefix
/// is bound to, each NUL-terminated (the compiler has reported a value
/// that is no QName or has an unbound prefix: qname_property).
///
/// # SAFETY
///
/// - `inst` must be a valid element.
unsafe fn split_qname_prop(
    inst: *mut _xmlNode,
    attr: &std::ffi::CStr,
) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let mode = get_prop(inst, attr.as_ptr() as *const xmlChar);
    if mode.is_null() {
        return (None, None);
    }
    let bytes = std::ffi::CStr::from_ptr(mode as *const c_char)
        .to_bytes()
        .to_vec();
    libc::free(mode as *mut libc::c_void);
    let nul = |b: &[u8]| {
        let mut v = b.to_vec();
        v.push(0);
        v
    };
    match bytes.iter().position(|&c| c == b':') {
        None => (Some(nul(&bytes)), None),
        Some(pos) => {
            let prefix = nul(&bytes[..pos]);
            let ns = xmlSearchNs((*inst).doc, inst, prefix.as_ptr());
            let uri = if ns.is_null() || (*ns).href.is_null() {
                None
            } else {
                Some(nul(
                    std::ffi::CStr::from_ptr((*ns).href as *const c_char).to_bytes()
                ))
            };
            (Some(nul(&bytes[pos + 1..])), uri)
        }
    }
}

/// [`process_apply_templates`] once the mode is set.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn apply_templates_in_mode(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    // with-param children.
    let params = collect_with_params(ctxt, inst);
    apply_templates_in_mode_with(ctxt, inst, &params);
    free_with_params(params);
}

/// [`apply_templates_in_mode`] with the `xsl:with-param` elements
/// evaluated.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn apply_templates_in_mode_with(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
    params: &[*mut _xsltStackElem],
) {
    // select attribute (default: all children).
    let select = get_prop(inst, c"select".as_ptr() as *const xmlChar);

    let obj = if !select.is_null() {
        eval_xpath(ctxt, select)
    } else {
        // Default select: "node()" — all children.
        // Build a node-set from children.
        build_child_node_set(ctxt)
    };
    if !select.is_null() {
        libc::free(select as *mut libc::c_void);
    }
    // transform.c xsltApplyTemplates (1.1.39): a select that fails, or
    // gives no node-set, is an error that stops the transformation.
    if obj.is_null() {
        crate::libxml2::xslt::errors::xsltTransformError(
            ctxt,
            ptr::null_mut(),
            inst,
            c"Failed to evaluate the 'select' expression.\n".as_ptr(),
        );
        (*ctxt).state = XSLT_STATE_STOPPED;
        return;
    }
    if (*obj).type_ != xmlXPathObjectType::XPATH_NODESET as c_int {
        crate::libxml2::xslt::errors::xsltTransformError(
            ctxt,
            ptr::null_mut(),
            inst,
            c"The 'select' expression did not evaluate to a node set.\n".as_ptr(),
        );
        (*ctxt).state = XSLT_STATE_STOPPED;
        xmlXPathFreeObject(obj);
        return;
    }

    // Extract the node-set.
    let nodes = if (*obj).type_ == xmlXPathObjectType::XPATH_NODESET as c_int {
        (*obj).nodesetval as *mut _xmlNodeSet
    } else {
        ptr::null_mut()
    };

    if !nodes.is_null() && (*nodes).nodeNr > 0 {
        // UPSTREAM-PARITY (transform.c xsltApplyTemplates): save the context
        // node/size/position and restore them before returning. Without this,
        // an apply-templates leaves ctxt->node pointing at the last processed
        // node, so a following instruction (e.g. the skeleton's
        // `apply-templates select="*[not(self::iso:ns)]"` after handle-root)
        // evaluates its select against the wrong context and emits nothing.
        let saved_node = (*ctxt).node;
        let saved_context_size = if !(*ctxt).xpathCtxt.is_null() {
            (*(*ctxt).xpathCtxt).contextSize
        } else {
            0
        };
        let saved_proximity = if !(*ctxt).xpathCtxt.is_null() {
            (*(*ctxt).xpathCtxt).proximityPosition
        } else {
            0
        };
        let saved_xp_doc = if !(*ctxt).xpathCtxt.is_null() {
            (*(*ctxt).xpathCtxt).doc
        } else {
            ptr::null_mut()
        };
        // Check for xsl:sort children.
        let sort = find_sort_children(ctxt, inst, false).unwrap_or(ptr::null_mut());
        let mut node_ptrs: Vec<*mut _xmlNode> = Vec::new();
        let mut i = 0;
        while i < (*nodes).nodeNr {
            let n = *(*nodes).nodeTab.offset(i as isize);
            if !n.is_null() {
                node_ptrs.push(n);
            }
            i += 1;
        }
        // Sort if requested.
        if !sort.is_null() {
            let sorted = libc::calloc(1, core::mem::size_of::<_xmlNodeSet>()) as *mut _xmlNodeSet;
            if !sorted.is_null() {
                (*sorted).nodeNr = node_ptrs.len() as c_int;
                (*sorted).nodeMax = node_ptrs.len() as c_int;
                let tab = libc::malloc(node_ptrs.len() * core::mem::size_of::<*mut _xmlNode>())
                    as *mut *mut _xmlNode;
                (*sorted).nodeTab = tab;
                for (idx, n) in node_ptrs.iter().enumerate() {
                    if !tab.is_null() {
                        *tab.add(idx) = *n;
                    }
                }
                crate::libxml2::xslt::sorting::xsltSortNodeSet(ctxt, sorted, sort);
                // Apply templates in sorted order.
                let mut k = 0;
                while k < (*sorted).nodeNr {
                    // The STOPPED check of the template each node runs.
                    if (*ctxt).state == XSLT_STATE_STOPPED {
                        break;
                    }
                    let n = *(*sorted).nodeTab.offset(k as isize);
                    if !n.is_null() {
                        (*ctxt).node = n;
                        if !(*ctxt).xpathCtxt.is_null() {
                            (*(*ctxt).xpathCtxt).contextSize = (*sorted).nodeNr;
                            (*(*ctxt).xpathCtxt).proximityPosition = k + 1;
                            // UPSTREAM-PARITY (transform.c xsltApplyTemplates):
                            // `xpctxt->doc = cur->doc` — an apply-templates can
                            // change the current context document (nodes from a
                            // document() result).
                            if (*n).type_ != XML_NAMESPACE_DECL as c_int && !(*n).doc.is_null() {
                                (*(*ctxt).xpathCtxt).doc = (*n).doc;
                            }
                        }
                        apply_templates_to_node_with(ctxt, n, params);
                    }
                    k += 1;
                }
                libc::free((*sorted).nodeTab as *mut libc::c_void);
                libc::free(sorted as *mut libc::c_void);
            }
            crate::libxml2::xslt::sorting::xsltFreeSortList(sort);
        } else {
            if !(*ctxt).xpathCtxt.is_null() {
                (*(*ctxt).xpathCtxt).contextSize = node_ptrs.len() as c_int;
            }
            for (i, n) in node_ptrs.iter().enumerate() {
                // The STOPPED check of the template each node runs.
                if (*ctxt).state == XSLT_STATE_STOPPED {
                    break;
                }
                if !n.is_null() {
                    (*ctxt).node = *n;
                    if !(*ctxt).xpathCtxt.is_null() {
                        (*(*ctxt).xpathCtxt).proximityPosition = (i + 1) as c_int;
                        if (**n).type_ != XML_NAMESPACE_DECL as c_int && !(**n).doc.is_null() {
                            (*(*ctxt).xpathCtxt).doc = (**n).doc;
                        }
                    }
                    apply_templates_to_node_with(ctxt, *n, params);
                }
            }
        }
        (*ctxt).node = saved_node;
        if !(*ctxt).xpathCtxt.is_null() {
            (*(*ctxt).xpathCtxt).contextSize = saved_context_size;
            (*(*ctxt).xpathCtxt).proximityPosition = saved_proximity;
            (*(*ctxt).xpathCtxt).doc = saved_xp_doc;
        }
    }

    xmlXPathFreeObject(obj);
}

/// Apply templates to a node, passing parameters.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn apply_templates_with_params(
    ctxt: *mut _xsltTransformContext,
    node: *mut _xmlNode,
    params: *mut _xsltStackElem,
) {
    let mut list = Vec::new();
    let mut p = params;
    while !p.is_null() {
        list.push(p);
        p = (*p).next;
    }
    apply_templates_to_node_with(ctxt, node, &list);
}

/// Build a node-set from the children of the current node.
///
/// # SAFETY
///
/// - `ctxt` must be valid.
pub(crate) unsafe fn build_child_node_set(
    ctxt: *mut _xsltTransformContext,
) -> *mut _xmlXPathObject {
    let ns = xmlXPathNodeSetCreate(ptr::null_mut());
    if ns.is_null() {
        return ptr::null_mut();
    }
    let obj = xmlMalloc_zero_obj();
    if obj.is_null() {
        libc::free(ns as *mut libc::c_void);
        return ptr::null_mut();
    }
    (*obj).type_ = xmlXPathObjectType::XPATH_NODESET as c_int;
    (*obj).nodesetval = ns as *mut c_void;
    let node = (*ctxt).node;
    if !node.is_null() {
        let mut child = (*node).children;
        while !child.is_null() {
            append_to_node_set(ns, child);
            child = (*child).next;
        }
    }
    obj
}

/// Allocate a zeroed XPath object.
unsafe fn xmlMalloc_zero_obj() -> *mut _xmlXPathObject {
    libc::calloc(1, core::mem::size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject
}

/// Append a node to a node-set.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn append_to_node_set(ns: *mut _xmlNodeSet, node: *mut _xmlNode) {
    if ns.is_null() || node.is_null() {
        return;
    }
    // Deduplicate.
    let mut i = 0;
    while i < (*ns).nodeNr {
        if *(*ns).nodeTab.offset(i as isize) == node {
            return;
        }
        i += 1;
    }
    if (*ns).nodeNr >= (*ns).nodeMax {
        let new_max = if (*ns).nodeMax == 0 {
            8
        } else {
            (*ns).nodeMax * 2
        };
        let new_tab = libc::realloc(
            (*ns).nodeTab as *mut libc::c_void,
            (new_max as usize) * core::mem::size_of::<*mut _xmlNode>(),
        ) as *mut *mut _xmlNode;
        if new_tab.is_null() {
            return;
        }
        (*ns).nodeTab = new_tab;
        (*ns).nodeMax = new_max;
    }
    *(*ns).nodeTab.offset((*ns).nodeNr as isize) = node;
    (*ns).nodeNr += 1;
}

/// Collect the `xsl:with-param` children of an instruction.
///
/// Returns a linked list of evaluated parameter stack elements.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn collect_with_params(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
) -> Vec<*mut _xsltStackElem> {
    let mut params = Vec::new();
    let mut child = (*inst).children;
    while !child.is_null() {
        let next = (*child).next;
        if is_xslt_element(child, "with-param") {
            let param = evaluate_with_param(ctxt, child);
            if !param.is_null() {
                (*param).next = ptr::null_mut();
                params.push(param);
            }
        }
        child = next;
    }
    params
}

/// Free the `xsl:with-param` elements of an instruction once the
/// templates it applied are done (xsltFreeStackElemList(withParams)).
///
/// # SAFETY
///
/// - Nothing on the stack refers to the elements any more.
pub(crate) unsafe fn free_with_params(params: Vec<*mut _xsltStackElem>) {
    for p in params {
        crate::libxml2::xslt::variables::xsltFreeStackElem(p);
    }
}

/// Evaluate a single `xsl:with-param` element.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn evaluate_with_param(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
) -> *mut _xsltStackElem {
    // variables.c xsltParseStylesheetCallerParam: built as a variable is,
    // its value computed in the caller's scope.
    let Some((local, uri)) = variable_name(inst) else {
        return ptr::null_mut();
    };
    // comp type marker for the xsltDebug variable dump (extra.c reads
    // cur->comp->type): a with-param prints its bare name.
    build_variable(
        ctxt,
        inst,
        &local,
        uri.as_deref(),
        &XSLT_COMP_TYPE_WITHPARAM,
        2,
    )
}

/// variables.c xsltBuildVariable and xsltEvalVariable: a stack element
/// named (`local`, `uri`) for `inst`, its value its `select` evaluated on
/// the current node with the namespaces in scope at `inst`, else its
/// content as a result tree fragment, else the empty string. A select
/// that fails is "Failed to evaluate the expression of variable '%s'.",
/// which stops the transformation, and leaves the value NULL.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn build_variable(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
    local: &[u8],
    uri: Option<&[u8]>,
    comp: &'static c_int,
    flags: c_int,
) -> *mut _xsltStackElem {
    let var = libc::calloc(1, core::mem::size_of::<_xsltStackElem>()) as *mut _xsltStackElem;
    if var.is_null() {
        return var;
    }
    (*var).name = crate::libxml2::xslt::variables::runtime::dup(local);
    (*var).nameURI = uri.map_or(ptr::null(), |u| {
        crate::libxml2::xslt::variables::runtime::dup(u).cast_const()
    });
    (*var).flags = flags | 4; // INTERNAL: the stack owns the strings.
    (*var).comp = comp as *const c_int as *mut c_void;
    (*var).computed = 1;
    let select = get_prop(inst, c"select".as_ptr() as *const xmlChar);
    if !select.is_null() {
        (*var).select = select;
        let saved_inst = (*ctxt).inst;
        (*ctxt).inst = inst;
        let obj = eval_xpath(ctxt, select);
        (*ctxt).inst = saved_inst;
        if obj.is_null() {
            let mut m = b"Failed to evaluate the expression of variable '".to_vec();
            m.extend_from_slice(local);
            m.extend_from_slice(b"'.\n");
            crate::libxml2::xslt::errors::transform_error_msg(ctxt, ptr::null_mut(), inst, &m);
            (*ctxt).state = XSLT_STATE_STOPPED;
        }
        (*var).value = obj;
    } else if (*inst).children.is_null() {
        (*var).value = crate::libxml2::abi::exports_xml2::xmlXPathNewCString(c"".as_ptr().cast());
    } else {
        (*var).value = eval_content_fragment(ctxt, (*inst).children);
    }
    var
}

/// Evaluate inline content into a result tree fragment object.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn eval_content_fragment(
    ctxt: *mut _xsltTransformContext,
    content: *mut _xmlNode,
) -> *mut _xmlXPathObject {
    let frag = libc::calloc(1, core::mem::size_of::<_xmlDoc>()) as *mut _xmlDoc;
    if frag.is_null() {
        return ptr::null_mut();
    }
    (*frag).type_ = XML_DOCUMENT_NODE as c_int;
    (*frag).doc = frag;
    // Save the insert point and redirect into the fragment.
    let saved_insert = (*ctxt).insert;
    let saved_output = (*ctxt).output;
    (*ctxt).insert = frag as *mut _xmlNode;
    (*ctxt).output = frag;
    execute_content(ctxt, content);
    (*ctxt).insert = saved_insert;
    (*ctxt).output = saved_output;

    let obj = xmlMalloc_zero_obj();
    if obj.is_null() {
        free_doc(frag);
        return ptr::null_mut();
    }
    (*obj).type_ = xmlXPathObjectType::XPATH_XSLT_TREE as c_int;
    (*obj).nodesetval = frag as *mut c_void;
    obj
}

/// Process `xsl:call-template`.
///
/// # SAFETY
///
/// - All pointers must be valid.
#[allow(clippy::while_immutable_condition)]
pub(crate) unsafe fn process_call_template(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    // xsltCallTemplate: the template named by the QName, in import
    // precedence.
    let (Some(name), uri) = split_qname_prop(inst, c"name") else {
        return;
    };
    let templ = crate::libxml2::abi::exports_xslt_apply::xsltFindTemplate(
        ctxt,
        name.as_ptr(),
        uri.as_ref().map_or(ptr::null(), |u| u.as_ptr()),
    );
    if templ.is_null() {
        let local = &name[..name.len() - 1];
        let mut m = b"The called template '".to_vec();
        if let Some(uri) = &uri {
            m.push(b'{');
            m.extend_from_slice(&uri[..uri.len() - 1]);
            m.push(b'}');
        }
        m.extend_from_slice(local);
        m.extend_from_slice(b"' was not found.\n");
        crate::libxml2::xslt::errors::transform_error_msg(ctxt, ptr::null_mut(), inst, &m);
        return;
    }
    // transform.c xsltCallTemplate: the with-params are evaluated in the
    // caller's scope, then the template is applied with them.
    let params = collect_with_params(ctxt, inst);
    let node = (*ctxt).node;
    apply_xslt_template(ctxt, node, templ, &params);
    free_with_params(params);
}

/// Process `xsl:apply-imports` (transform.c xsltApplyImports): the node
/// is processed with the templates of the stylesheets that the current
/// template rule's stylesheet imports, or the built-in rules.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_apply_imports(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let node = (*ctxt).node;
    if node.is_null() || inst.is_null() {
        return;
    }
    let rule = (*ctxt).currentTemplateRule;
    if rule.is_null() {
        crate::libxml2::xslt::errors::transform_error_msg(
            ctxt,
            ptr::null_mut(),
            inst,
            b"It is an error to call 'apply-imports' when there's no current template rule.\n",
        );
        return;
    }
    let templ = crate::libxml2::xslt::patterns::xsltGetTemplate(ctxt, node, (*rule).style);
    if templ.is_null() {
        default_process_one_node(ctxt, node);
        return;
    }
    (*ctxt).currentTemplateRule = templ;
    apply_xslt_template(ctxt, node, templ, &[]);
    (*ctxt).currentTemplateRule = rule;
}

/// Process `xsl:for-each`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_for_each(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let select = get_prop(inst, c"select".as_ptr() as *const xmlChar);
    if select.is_null() {
        return;
    }
    let obj = eval_xpath(ctxt, select);
    libc::free(select as *mut libc::c_void);
    // transform.c xsltForEach (1.1.39): a select that fails, or gives no
    // node-set, is a transformation error; the failure also stops it.
    if obj.is_null() {
        crate::libxml2::xslt::errors::xsltTransformError(
            ctxt,
            ptr::null_mut(),
            inst,
            c"Failed to evaluate the 'select' expression.\n".as_ptr(),
        );
        (*ctxt).state = XSLT_STATE_STOPPED;
        return;
    }
    if (*obj).type_ != xmlXPathObjectType::XPATH_NODESET as c_int {
        crate::libxml2::xslt::errors::xsltTransformError(
            ctxt,
            ptr::null_mut(),
            inst,
            c"The 'select' expression does not evaluate to a node set.\n".as_ptr(),
        );
        xmlXPathFreeObject(obj);
        return;
    }
    let nodes = (*obj).nodesetval as *mut _xmlNodeSet;
    if nodes.is_null() || (*nodes).nodeNr == 0 {
        xmlXPathFreeObject(obj);
        return;
    }
    // transform.c xsltForEach: there is no current template rule in the
    // body (xsl:apply-imports there is an error).
    let saved_rule = (*ctxt).currentTemplateRule;
    (*ctxt).currentTemplateRule = ptr::null_mut();
    // The leading xsl:sort children; too many is an error and nothing
    // runs (transform.c xsltForEach's `goto error`).
    let Some(sort) = find_sort_children(ctxt, inst, true) else {
        (*ctxt).currentTemplateRule = saved_rule;
        xmlXPathFreeObject(obj);
        return;
    };
    // The sequence constructor starts after them.
    let mut content = (*inst).children;
    while is_xslt_element(content, "sort") {
        content = (*content).next;
    }
    // Save the current node list state (contextSize/proximityPosition live
    // on the XPath context; UPSTREAM-PARITY: xpath.h).
    let saved_node = (*ctxt).node;
    let xpath_ctxt = (*ctxt).xpathCtxt;
    let (saved_size, saved_pos) = if xpath_ctxt.is_null() {
        (0, 0)
    } else {
        ((*xpath_ctxt).contextSize, (*xpath_ctxt).proximityPosition)
    };
    let saved_xp_doc = if xpath_ctxt.is_null() {
        ptr::null_mut()
    } else {
        (*xpath_ctxt).doc
    };

    let mut node_ptrs: Vec<*mut _xmlNode> = Vec::new();
    let mut i = 0;
    while i < (*nodes).nodeNr {
        let n = *(*nodes).nodeTab.offset(i as isize);
        if !n.is_null() {
            node_ptrs.push(n);
        }
        i += 1;
    }

    if !sort.is_null() {
        // Build a temporary node-set and sort it.
        let sorted = libc::calloc(1, core::mem::size_of::<_xmlNodeSet>()) as *mut _xmlNodeSet;
        if !sorted.is_null() {
            (*sorted).nodeNr = node_ptrs.len() as c_int;
            (*sorted).nodeMax = node_ptrs.len() as c_int;
            let tab = libc::malloc(node_ptrs.len() * core::mem::size_of::<*mut _xmlNode>())
                as *mut *mut _xmlNode;
            (*sorted).nodeTab = tab;
            for (idx, n) in node_ptrs.iter().enumerate() {
                if !tab.is_null() {
                    *tab.add(idx) = *n;
                }
            }
            crate::libxml2::xslt::sorting::xsltSortNodeSet(ctxt, sorted, sort);
            if !xpath_ctxt.is_null() {
                (*xpath_ctxt).contextSize = (*sorted).nodeNr;
            }
            let mut k = 0;
            while k < (*sorted).nodeNr {
                // The STOPPED check of the sequence constructor each node
                // runs.
                if (*ctxt).state == XSLT_STATE_STOPPED {
                    break;
                }
                let n = *(*sorted).nodeTab.offset(k as isize);
                if !n.is_null() {
                    (*ctxt).node = n;
                    if !xpath_ctxt.is_null() {
                        (*xpath_ctxt).proximityPosition = k + 1;
                        // UPSTREAM-PARITY (transform.c xsltForEach):
                        // `xpctxt->doc = cur->doc`.
                        if (*n).type_ != XML_NAMESPACE_DECL as c_int && !(*n).doc.is_null() {
                            (*xpath_ctxt).doc = (*n).doc;
                        }
                    }
                    execute_content(ctxt, content);
                }
                k += 1;
            }
            libc::free((*sorted).nodeTab as *mut libc::c_void);
            libc::free(sorted as *mut libc::c_void);
        }
        crate::libxml2::xslt::sorting::xsltFreeSortList(sort);
    } else {
        if !xpath_ctxt.is_null() {
            (*xpath_ctxt).contextSize = node_ptrs.len() as c_int;
        }
        for (i, n) in node_ptrs.iter().enumerate() {
            // The STOPPED check of the sequence constructor each node
            // runs.
            if (*ctxt).state == XSLT_STATE_STOPPED {
                break;
            }
            if !n.is_null() {
                (*ctxt).node = *n;
                if !xpath_ctxt.is_null() {
                    (*xpath_ctxt).proximityPosition = (i + 1) as c_int;
                    if (**n).type_ != XML_NAMESPACE_DECL as c_int && !(**n).doc.is_null() {
                        (*xpath_ctxt).doc = (**n).doc;
                    }
                }
                execute_content(ctxt, content);
            }
        }
    }

    // Restore the current node state.
    (*ctxt).currentTemplateRule = saved_rule;
    (*ctxt).node = saved_node;
    if !xpath_ctxt.is_null() {
        (*xpath_ctxt).contextSize = saved_size;
        (*xpath_ctxt).proximityPosition = saved_pos;
        (*xpath_ctxt).doc = saved_xp_doc;
    }
    xmlXPathFreeObject(obj);
}

/// The `xsl:sort` children of an instruction, compiled in order into one
/// chain (first = primary key), as transform.c collects them: for
/// xsl:for-each the leading ones (xsltForEach), for xsl:apply-templates
/// those among its leading XSLT elements, text skipped, until the
/// transformation stops (xsltApplyTemplates). One more than XSLT_MAX_SORT
/// is an error: xsl:for-each then runs nothing (None), and
/// xsl:apply-templates stops the transformation, with the chain
/// collected, which xsltSortNodeSet leaves unsorted, as
/// xsltDefaultSortFunction does. The caller frees the chain with
/// `xsltFreeSortList`.
///
/// # SAFETY
///
/// - `ctxt` must be a valid transform context.
/// - `inst` must be a valid node.
unsafe fn find_sort_children(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
    for_each: bool,
) -> Option<*mut _xsltSort> {
    use crate::libxml2::xslt::sorting::{xsltCompileSort, xsltFreeSortList, XSLT_MAX_SORT};
    if ctxt.is_null() || inst.is_null() {
        return Some(ptr::null_mut());
    }
    let mut head: *mut _xsltSort = ptr::null_mut();
    let mut tail: *mut _xsltSort = ptr::null_mut();
    let mut count = 0;
    let mut child = (*inst).children;
    while !child.is_null() {
        if for_each {
            if !is_xslt_element(child, "sort") {
                break;
            }
        } else {
            if (*ctxt).state == XSLT_STATE_STOPPED {
                break;
            }
            if (*child).type_ == XML_TEXT_NODE as c_int {
                child = (*child).next;
                continue;
            }
            if !is_xslt_namespace(child) {
                break;
            }
            if !is_xslt_element(child, "sort") {
                child = (*child).next;
                continue;
            }
        }
        if count >= XSLT_MAX_SORT {
            if for_each {
                let msg = format!(
                    "The number of xsl:sort instructions exceeds the maximum ({XSLT_MAX_SORT}) allowed by this processor.\n"
                );
                crate::libxml2::xslt::errors::transform_error_msg(
                    ctxt,
                    ptr::null_mut(),
                    child,
                    msg.as_bytes(),
                );
                xsltFreeSortList(head);
                return None;
            }
            let msg = format!(
                "The number ({count}) of xsl:sort instructions exceeds the maximum allowed by this processor's settings.\n"
            );
            crate::libxml2::xslt::errors::transform_error_msg(
                ctxt,
                ptr::null_mut(),
                child,
                msg.as_bytes(),
            );
            (*ctxt).state = XSLT_STATE_STOPPED;
            break;
        }
        let sort = xsltCompileSort((*ctxt).style, child);
        if !sort.is_null() {
            if tail.is_null() {
                head = sort;
            } else {
                (*tail).next = sort;
            }
            tail = sort;
        }
        count += 1;
        child = (*child).next;
    }
    Some(head)
}

/// Process `xsl:value-of`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_value_of(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let select = get_prop(inst, c"select".as_ptr() as *const xmlChar);
    if select.is_null() {
        return;
    }
    let obj = eval_xpath(ctxt, select);
    libc::free(select as *mut libc::c_void);
    if obj.is_null() {
        // UPSTREAM-PARITY: an XPath evaluation failure in xsl:value-of is a
        // fatal transform error (xsltValueOf -> "XPath evaluation returned
        // no result.", exit 10).
        report_xpath_eval_failure(ctxt, inst, "value-of");
        return;
    }
    let strv = xmlXPathCastToString(obj);
    xmlXPathFreeObject(obj);
    if !strv.is_null() {
        // UPSTREAM-PARITY (transform.c xsltValueOf 1.1.45): the string value
        // is copied into the result only when it is non-empty
        // (`if (value[0] != 0)`); an empty value-of must NOT create an empty
        // text node, otherwise an otherwise-empty element would serialize
        // as `<out></out>` instead of the oracle's `<out/>`.
        if *strv != 0 {
            // preproc.c xsltValueOfComp: disable-output-escaping, read as
            // xsltGetCNsProp reads it.
            let noescape = super::compiler::xslt_cns_prop(inst, c"disable-output-escaping")
                .is_some_and(|v| v == b"yes");
            copy_text_string(ctxt, strv, noescape);
        }
        libc::free(strv as *mut libc::c_void);
    }
}

/// Process `xsl:copy-of`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_copy_of(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let select = get_prop(inst, c"select".as_ptr() as *const xmlChar);
    if select.is_null() {
        return;
    }
    let obj = eval_xpath(ctxt, select);
    libc::free(select as *mut libc::c_void);
    if obj.is_null() {
        report_xpath_eval_failure(ctxt, inst, "copy-of");
        return;
    }
    if (*obj).type_ == xmlXPathObjectType::XPATH_NODESET as c_int {
        let nodes = (*obj).nodesetval as *mut _xmlNodeSet;
        if !nodes.is_null() {
            let mut i = 0;
            while i < (*nodes).nodeNr {
                let n = *(*nodes).nodeTab.offset(i as isize);
                if !n.is_null() {
                    copy_node_deep(ctxt, n);
                }
                i += 1;
            }
        }
    } else if (*obj).type_ == xmlXPathObjectType::XPATH_XSLT_TREE as c_int {
        // Result tree fragment: copy the fragment's children.
        let frag = (*obj).nodesetval as *mut _xmlDoc;
        if !frag.is_null() {
            let mut child = (*frag).children;
            while !child.is_null() {
                let next = (*child).next;
                copy_node_deep(ctxt, child);
                child = next;
            }
        }
    } else {
        // Atomic value: copy as text. UPSTREAM-PARITY (transform.c
        // xsltCopyOf 1.1.45): the cast string is appended only when
        // non-empty (`if (value[0] != 0)`); an empty atomic copy-of must
        // not create an empty text node (same rule as xsltValueOf).
        let strv = xmlXPathCastToString(obj);
        if !strv.is_null() {
            if *strv != 0 {
                append_text_node(ctxt, strv);
            }
            libc::free(strv as *mut libc::c_void);
        }
    }
    xmlXPathFreeObject(obj);
}

/// Deep-copy a source node into the result tree.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn copy_node_deep(ctxt: *mut _xsltTransformContext, node: *mut _xmlNode) {
    if node.is_null() {
        return;
    }
    let typ = (*node).type_;
    if typ == XML_TEXT_NODE as c_int {
        // xsltCopyTreeInternal keeps a text node's disable-output-escaping
        // mark.
        copy_text_string(ctxt, (*node).content, is_noenc_text(node));
    } else if typ == XML_CDATA_SECTION_NODE as c_int {
        copy_text_string(ctxt, (*node).content, false);
    } else if typ == XML_COMMENT_NODE as c_int {
        if !(*node).content.is_null() {
            append_comment_node(ctxt, (*node).content);
        }
    } else if typ == XML_PI_NODE as c_int {
        if !(*node).name.is_null() {
            append_pi_node(ctxt, (*node).name, (*node).content);
        }
    } else if typ == XML_NAMESPACE_DECL as c_int {
        // UPSTREAM-PARITY (transform.c xsltCopyOf -> xsltCopyNamespace):
        // copying a namespace node declares it on the current insertion
        // element. The Schematron skeleton copies the namespace axis of a
        // synthetic element (`exsl:node-set($ns-dummy-elements)/*/
        // namespace::*[local-name()='xsi']`) onto the generated
        // `<axsl:stylesheet>`; without this arm the declaration was dropped and
        // every `@xsi:...` expression in the validator failed as
        // "Undefined namespace prefix: xsi".
        let target = (*ctxt).insert;
        if !target.is_null() && (*target).type_ == XML_ELEMENT_NODE as c_int {
            let ns = node as *mut _xmlNs;
            let href = (*ns).href;
            let prefix = (*ns).prefix;
            if !href.is_null() {
                let existing =
                    crate::libxml2::abi::exports_xml2::xmlSearchNs((*target).doc, target, prefix);
                let same = !existing.is_null()
                    && !(*existing).href.is_null()
                    && crate::libxml2::abi::exports_xml2::xmlStrEqual((*existing).href, href) != 0;
                if !same {
                    new_ns(target, href, prefix);
                }
            }
        }
    } else if typ == XML_ATTRIBUTE_NODE as c_int {
        // UPSTREAM-PARITY (transform.c xsltCopyOf -> xsltCopyNode): an
        // attribute in the copied node-set is added to the current insertion
        // element with namespace fixup, exactly as `xsl:copy` of an attribute
        // does. Before this arm existed, `xsl:copy-of select="@*"` silently
        // dropped EVERY attribute (the `node()`-copy templates in
        // iso_dsdl_include.xsl lost name/id/context/test and the result no
        // longer matched the oracle).
        let target = (*ctxt).insert;
        if !target.is_null()
            && (*target).type_ == XML_ELEMENT_NODE as c_int
            && (*target).children.is_null()
        {
            let attr = node as *mut _xmlAttr;
            let val = node_get_content((*attr).children);
            let ns = if (*attr).ns.is_null() {
                ptr::null_mut()
            } else {
                crate::libxml2::abi::exports_xslt_avt::xsltGetSpecialNamespace(
                    ctxt,
                    ptr::null_mut(),
                    (*(*attr).ns).href,
                    (*(*attr).ns).prefix,
                    target,
                )
            };
            crate::libxml2::abi::exports_xml2::xmlSetNsProp(target, ns, (*attr).name, val);
            if !val.is_null() {
                libc::free(val as *mut libc::c_void);
            }
        }
    } else if typ == XML_ELEMENT_NODE as c_int {
        // Create the element.
        let name = (*node).name;
        let new_elem = new_element_node(ctxt, name, (*node).ns);
        if new_elem.is_null() {
            return;
        }
        // Copy attributes.
        let mut prop = (*node).properties;
        while !prop.is_null() {
            let attr_name = (*prop).name;
            let attr_val = node_get_content((*prop).children);
            if !attr_name.is_null() && !attr_val.is_null() {
                set_prop(new_elem, attr_name, attr_val);
                libc::free(attr_val as *mut libc::c_void);
            }
            prop = (*prop).next;
        }
        // Recurse into children.
        let saved_insert = (*ctxt).insert;
        (*ctxt).insert = new_elem;
        let mut child = (*node).children;
        while !child.is_null() {
            let next = (*child).next;
            copy_node_deep(ctxt, child);
            child = next;
        }
        (*ctxt).insert = saved_insert;
    } else if typ == XML_DOCUMENT_NODE as c_int || typ == XML_HTML_DOCUMENT_NODE as c_int {
        // Document node: copy its children (the root element and any
        // top-level nodes). `xsl:copy-of select="document('')"` must emit
        // the stylesheet's root element (lxml test_xslt_document_*).
        let mut child = (*node).children;
        while !child.is_null() {
            let next = (*child).next;
            copy_node_deep(ctxt, child);
            child = next;
        }
    }
}

/// Create an element node in the result tree.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn new_element_node(
    ctxt: *mut _xsltTransformContext,
    name: *const xmlChar,
    ns: *mut _xmlNs,
) -> *mut _xmlNode {
    let elem = new_node(ns, name);
    if elem.is_null() {
        return ptr::null_mut();
    }
    append_to_result(ctxt, elem);
    elem
}

/// Append a node to the result tree at the current insertion point.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn append_to_result(ctxt: *mut _xsltTransformContext, node: *mut _xmlNode) {
    let insert = (*ctxt).insert;
    if insert.is_null() {
        return;
    }
    // If the insert point is a document, add as a child.
    add_child(insert, node);
    // Fix up the document pointer.
    let doc = if (*insert).type_ == XML_DOCUMENT_NODE as c_int {
        insert as *mut _xmlDoc
    } else {
        (*insert).doc
    };
    if !doc.is_null() {
        set_node_doc(node, doc);
    }
}

/// Recursively set the doc pointer of a subtree.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn set_node_doc(node: *mut _xmlNode, doc: *mut _xmlDoc) {
    if node.is_null() {
        return;
    }
    (*node).doc = doc;
    let mut prop = (*node).properties;
    while !prop.is_null() {
        (*prop).doc = doc;
        prop = (*prop).next;
    }
    let mut child = (*node).children;
    while !child.is_null() {
        set_node_doc(child, doc);
        child = (*child).next;
    }
}

/// `xsltOutputType` (libxslt xsltInternals.h): XML, HTML and text.
pub(crate) const XSLT_OUTPUT_XML: c_int = 0;
pub(crate) const XSLT_OUTPUT_HTML: c_int = 1;
pub(crate) const XSLT_OUTPUT_TEXT: c_int = 2;

/// `XSLT_GET_IMPORT_PTR` (xsltInternals.h): the field of the first
/// stylesheet, in import order (xsltNextImport), that has it.
///
/// # SAFETY
///
/// - `style` must be a valid stylesheet whose import lists are valid.
pub(crate) unsafe fn import_ptr(
    style: *mut _xsltStylesheet,
    get: fn(&_xsltStylesheet) -> *mut xmlChar,
) -> *const xmlChar {
    let mut st = style;
    while !st.is_null() {
        let v = get(&*st);
        if !v.is_null() {
            return v;
        }
        st = crate::libxml2::abi::exports_xslt_apply::xsltNextImport(st);
    }
    ptr::null()
}

/// The bytes of a NUL-terminated string, or None for NULL.
///
/// # SAFETY
///
/// - `s` must be NULL or a NUL-terminated string that outlives the use.
unsafe fn cbytes_of<'a>(s: *const xmlChar) -> Option<&'a [u8]> {
    if s.is_null() {
        None
    } else {
        Some(std::ffi::CStr::from_ptr(s.cast()).to_bytes())
    }
}

/// An HTML version's name, public identifier and system identifier.
type HtmlVersion = (
    &'static [u8],
    Option<&'static std::ffi::CStr>,
    Option<&'static std::ffi::CStr>,
);

/// transform.c xsltHTMLVersions: the HTML versions an xsl:output version
/// can name.
const HTML_VERSIONS: &[HtmlVersion] = &[
    (b"5", None, Some(c"about:legacy-compat")),
    (
        b"4.01frame",
        Some(c"-//W3C//DTD HTML 4.01 Frameset//EN"),
        Some(c"http://www.w3.org/TR/1999/REC-html401-19991224/frameset.dtd"),
    ),
    (
        b"4.01strict",
        Some(c"-//W3C//DTD HTML 4.01//EN"),
        Some(c"http://www.w3.org/TR/1999/REC-html401-19991224/strict.dtd"),
    ),
    (
        b"4.01trans",
        Some(c"-//W3C//DTD HTML 4.01 Transitional//EN"),
        Some(c"http://www.w3.org/TR/1999/REC-html401-19991224/loose.dtd"),
    ),
    (
        b"4.01",
        Some(c"-//W3C//DTD HTML 4.01 Transitional//EN"),
        Some(c"http://www.w3.org/TR/1999/REC-html401-19991224/loose.dtd"),
    ),
    (
        b"4.0strict",
        Some(c"-//W3C//DTD HTML 4.01//EN"),
        Some(c"http://www.w3.org/TR/html4/strict.dtd"),
    ),
    (
        b"4.0trans",
        Some(c"-//W3C//DTD HTML 4.01 Transitional//EN"),
        Some(c"http://www.w3.org/TR/html4/loose.dtd"),
    ),
    (
        b"4.0frame",
        Some(c"-//W3C//DTD HTML 4.01 Frameset//EN"),
        Some(c"http://www.w3.org/TR/html4/frameset.dtd"),
    ),
    (
        b"4.0",
        Some(c"-//W3C//DTD HTML 4.01 Transitional//EN"),
        Some(c"http://www.w3.org/TR/html4/loose.dtd"),
    ),
    (b"3.2", Some(c"-//W3C//DTD HTML 3.2//EN"), None),
];

/// transform.c xsltGetHTMLIDs: the public and system identifiers of the
/// HTML version `version` names, compared without case; None when it names
/// none.
///
/// # SAFETY
///
/// - `version` must be NULL or a NUL-terminated string.
unsafe fn html_ids(version: *const xmlChar) -> Option<(*const xmlChar, *const xmlChar)> {
    let v = cbytes_of(version)?;
    let id = |s: Option<&std::ffi::CStr>| s.map_or(ptr::null(), |c| c.as_ptr().cast::<xmlChar>());
    HTML_VERSIONS
        .iter()
        .find(|(name, _, _)| v.eq_ignore_ascii_case(name))
        .map(|&(_, public, system)| (id(public), id(system)))
}

/// The result document of transform.c xsltApplyStylesheetInternal: for
/// HTML output htmlNewDoc's, with the DOCTYPE the doctype attributes give,
/// or else the version's (HTML 4.0 Transitional's for a version not in
/// xsltHTMLVersions, none without a version); for XML and text output
/// xmlNewDoc's, of the stylesheet's own version. NULL when out of memory.
///
/// # SAFETY
///
/// - `style` must be a valid stylesheet; the strings NULL or
///   NUL-terminated.
unsafe fn new_result_doc(
    style: *mut _xsltStylesheet,
    output_type: c_int,
    method: *const xmlChar,
    doctype_public: *const xmlChar,
    doctype_system: *const xmlChar,
    version: *const xmlChar,
) -> *mut _xmlDoc {
    use crate::libxml2::abi::types::xmlDocProperties::{XML_DOC_HTML, XML_DOC_USERBUILT};
    let result = libc::calloc(1, core::mem::size_of::<_xmlDoc>()) as *mut _xmlDoc;
    if result.is_null() {
        return result;
    }
    (*result).doc = result;
    (*result).charset =
        crate::libxml2::abi::types::xmlCharEncoding::XML_CHAR_ENCODING_UTF8 as c_int;
    if output_type != XSLT_OUTPUT_HTML {
        // tree.c xmlNewDoc: standalone and compression undeclared.
        (*result).type_ = XML_DOCUMENT_NODE as c_int;
        (*result).standalone = -1;
        (*result).compression = -1;
        (*result).properties = XML_DOC_USERBUILT as c_int;
        let own = (*style).version;
        (*result).version = crate::libxml2::xml::string::xml_strdup(if own.is_null() {
            c"1.0".as_ptr().cast::<xmlChar>()
        } else {
            own
        });
        return result;
    }
    // HTMLparser.c htmlNewDocNoDtD: standalone, no version.
    (*result).type_ = XML_HTML_DOCUMENT_NODE as c_int;
    (*result).standalone = 1;
    (*result).properties = XML_DOC_HTML as c_int | XML_DOC_USERBUILT as c_int;
    let ids = if !doctype_public.is_null() || !doctype_system.is_null() {
        Some((doctype_public, doctype_system))
    } else if cbytes_of(method) == Some(b"xhtml") || !version.is_null() {
        // htmlNewDoc(NULL, NULL) gives HTML 4.0 Transitional's DOCTYPE.
        let (public, system) = if version.is_null() {
            (ptr::null(), ptr::null())
        } else {
            html_ids(version).unwrap_or((ptr::null(), ptr::null()))
        };
        if public.is_null() && system.is_null() {
            Some((
                c"-//W3C//DTD HTML 4.0 Transitional//EN"
                    .as_ptr()
                    .cast::<xmlChar>(),
                c"http://www.w3.org/TR/REC-html40/loose.dtd"
                    .as_ptr()
                    .cast::<xmlChar>(),
            ))
        } else {
            Some((public, system))
        }
    } else {
        None
    };
    if let Some((public, system)) = ids {
        let dtd = crate::libxml2::xml::dtd::create_int_subset(
            result,
            c"html".as_ptr().cast::<xmlChar>(),
            public,
            system,
        );
        if dtd.is_null() {
            free_doc(result);
            return ptr::null_mut();
        }
    }
    result
}

/// transform.c xsltApplyStylesheetInternal after the transformation: with
/// no method, a result whose root is an html element in no namespace, after
/// nothing but blank text and comments, is HTML, with the DOCTYPE the
/// doctype attributes or the version give; an XML result gets the DOCTYPE
/// the doctype attributes give, first, named after the root.
///
/// # SAFETY
///
/// - `ctxt` must be a valid context; `result` NULL or a valid document;
///   the strings NULL or NUL-terminated.
unsafe fn finish_result_doc(
    ctxt: *mut _xsltTransformContext,
    result: *mut _xmlDoc,
    method: *const xmlChar,
    doctype_public: *const xmlChar,
    doctype_system: *const xmlChar,
    version: *const xmlChar,
) {
    if result.is_null() {
        return;
    }
    let root = doc_get_root_element(result);
    if root.is_null() {
        return;
    }
    let mut doctype = Vec::new();
    if !(*root).ns.is_null() {
        if let Some(prefix) = cbytes_of((*(*root).ns).prefix) {
            doctype.extend_from_slice(prefix);
            doctype.push(b':');
        }
    }
    doctype.extend_from_slice(cbytes_of((*root).name).unwrap_or_default());
    doctype.push(0);
    let doctype = doctype.as_ptr();
    let declared = !doctype_public.is_null() || !doctype_system.is_null();

    if method.is_null()
        && (*root).ns.is_null()
        && xmlStrcasecmp((*root).name, c"html".as_ptr().cast::<xmlChar>()) == 0
    {
        let mut tmp = (*result).children;
        while !tmp.is_null() && tmp != root {
            if (*tmp).type_ == XML_ELEMENT_NODE as c_int
                || ((*tmp).type_ == XML_TEXT_NODE as c_int
                    && crate::libxml2::xml::chvalid::xmlIsBlankNode(tmp) == 0)
            {
                break;
            }
            tmp = (*tmp).next;
        }
        if tmp == root {
            (*ctxt).type_ = XSLT_OUTPUT_HTML;
            (*result).type_ = XML_HTML_DOCUMENT_NODE as c_int;
            let ids = if declared {
                Some((doctype_public, doctype_system))
            } else {
                html_ids(version).filter(|(public, system)| !public.is_null() || !system.is_null())
            };
            if let Some((public, system)) = ids {
                crate::libxml2::xml::dtd::create_int_subset(result, doctype, public, system);
            }
        }
    }
    if (*ctxt).type_ == XSLT_OUTPUT_XML && declared {
        // The DOCTYPE goes first, before any comment.
        let first = (*result).children;
        let last = (*result).last;
        (*result).children = ptr::null_mut();
        (*result).last = ptr::null_mut();
        crate::libxml2::xml::dtd::create_int_subset(
            result,
            doctype,
            doctype_public,
            doctype_system,
        );
        let dtd = (*result).children;
        if dtd.is_null() {
            (*result).children = first;
        } else {
            (*dtd).next = first;
            (*first).prev = dtd;
        }
        (*result).last = last;
    }
}

/// Whether text written into `target` becomes a CDATA section
/// (transform.c xsltCopyTextString and xsltCopyText): XML output, and an
/// element the main stylesheet's cdata-section-elements names, by local
/// name and namespace.
///
/// # SAFETY
///
/// - `ctxt` must be a valid context; `target` a valid node.
unsafe fn is_cdata_target(ctxt: *mut _xsltTransformContext, target: *mut _xmlNode) -> bool {
    if (*ctxt).type_ != XSLT_OUTPUT_XML
        || (*ctxt).style.is_null()
        || (*(*ctxt).style).cdataSection.is_null()
        || (*target).type_ != XML_ELEMENT_NODE as c_int
    {
        return false;
    }
    let href = if (*target).ns.is_null() {
        ptr::null()
    } else {
        (*(*target).ns).href
    };
    !xmlHashLookup2((*(*ctxt).style).cdataSection, (*target).name, href).is_null()
}

/// Append a text node to the result tree, as transform.c
/// xsltCopyTextString(ctxt, ctxt->insert, content, 0) does.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn append_text_node(ctxt: *mut _xsltTransformContext, content: *const xmlChar) {
    copy_text_string(ctxt, content, false);
}

/// transform.c xsltCopyTextString (libxslt 1.1.39) at the insertion
/// point: the string joins the text node the insertion point ends with
/// when that node escapes as `noescape` says (the CDATA section, for a
/// cdata-section-elements element), or makes a new one.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn copy_text_string(
    ctxt: *mut _xsltTransformContext,
    content: *const xmlChar,
    noescape: bool,
) {
    let insert = (*ctxt).insert;
    if insert.is_null() || content.is_null() {
        return;
    }
    let copy = crate::libxml2::abi::exports_xslt_avt::xsltCopyTextString(
        ctxt,
        insert,
        content,
        c_int::from(noescape),
    );
    if !copy.is_null() && (*copy).doc.is_null() {
        (*copy).doc = result_doc(insert);
    }
}

/// The document a result node belongs to.
///
/// # SAFETY
///
/// - `node` must be valid.
unsafe fn result_doc(node: *mut _xmlNode) -> *mut _xmlDoc {
    if (*node).type_ == XML_DOCUMENT_NODE as c_int
        || (*node).type_ == XML_HTML_DOCUMENT_NODE as c_int
    {
        node.cast()
    } else {
        (*node).doc
    }
}

/// Whether two text nodes carry the same name: libxml2 compares the
/// xmlStringText and xmlStringTextNoenc markers by address, this tree
/// by their bytes.
///
/// # SAFETY
///
/// - Both pointers must be valid nodes.
unsafe fn same_text_name(a: *mut _xmlNode, b: *mut _xmlNode) -> bool {
    let (x, y) = ((*a).name, (*b).name);
    !x.is_null() && !y.is_null() && xmlStrEqual(x, y) != 0
}

/// transform.c xsltCopyText (libxslt 1.1.39): copy the text or CDATA
/// node `cur` at the insertion point. It joins the CDATA section a
/// cdata-section-elements element ends with, or the text node the
/// insertion point ends with when both escape alike (an unescaped one
/// also joins a CDATA section); else a new node keeps `cur`'s
/// disable-output-escaping mark, and xmlAddChild merges it with a text
/// node of the same name before it (the copy of a CDATA section).
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn copy_text(ctxt: *mut _xsltTransformContext, cur: *mut _xmlNode) {
    use crate::libxml2::abi::exports_xslt_avt::xslt_add_text_string;
    let typ = (*cur).type_;
    if (typ != XML_TEXT_NODE as c_int && typ != XML_CDATA_SECTION_NODE as c_int)
        || (*cur).content.is_null()
    {
        return;
    }
    let target = (*ctxt).insert;
    // Play safe and reset the merging mechanism for every new target node.
    if target.is_null() || (*target).children.is_null() {
        (*ctxt).lasttext = ptr::null();
    }
    if target.is_null() {
        return;
    }
    let content = (*cur).content;
    let len = xmlStrlen(content);
    let cur_noenc = typ == XML_TEXT_NODE as c_int && is_noenc_text(cur);
    let last = (*target).last;
    let copy = if is_cdata_target(ctxt, target) {
        // Process "cdata-section-elements".
        if !last.is_null() && (*last).type_ == XML_CDATA_SECTION_NODE as c_int {
            xslt_add_text_string(ctxt, last, content, len);
            return;
        }
        new_cdata_block((*ctxt).output, content, len)
    } else if !last.is_null()
        && (((*last).type_ == XML_TEXT_NODE as c_int
            && typ == XML_TEXT_NODE as c_int
            && same_text_name(last, cur))
            || ((*last).type_ == XML_CDATA_SECTION_NODE as c_int && cur_noenc))
    {
        // Both escaped or both non-escaped text nodes, or non-escaped text
        // after a CDATA section.
        xslt_add_text_string(ctxt, last, content, len);
        return;
    } else {
        let copy = new_text(content);
        if !copy.is_null() && cur_noenc {
            let name = (*copy).name;
            if !name.is_null() && !is_static_node_name(name) {
                xmlFreeImpl(name.cast_mut().cast());
            }
            (*copy).name = crate::libxml2::abi::data_globals::xmlStringTextNoenc.as_ptr();
        }
        copy
    };
    if copy.is_null() {
        crate::libxml2::xslt::errors::xsltTransformError(
            ctxt,
            ptr::null_mut(),
            target,
            c"xsltCopyText: text copy failed\n".as_ptr(),
        );
        return;
    }
    (*ctxt).lasttext = (*copy).content;
    (*ctxt).lasttsize = len;
    (*ctxt).lasttuse = len;
    // xsltAddChild: xmlAddChild merges a text node into a last text node of
    // the same name.
    if (*copy).type_ == XML_TEXT_NODE as c_int
        && !last.is_null()
        && (*last).type_ == XML_TEXT_NODE as c_int
        && same_text_name(last, copy)
    {
        text_concat(last, (*copy).content, len);
        free_node(copy);
        (*ctxt).lasttext = ptr::null();
        return;
    }
    (*copy).doc = result_doc(target);
    add_child(target, copy);
}

/// Append a comment node to the result tree.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn append_comment_node(
    ctxt: *mut _xsltTransformContext,
    content: *const xmlChar,
) {
    let insert = (*ctxt).insert;
    if insert.is_null() || content.is_null() {
        return;
    }
    let comment = new_comment(content);
    if comment.is_null() {
        return;
    }
    append_to_result(ctxt, comment);
}

/// Append a PI node to the result tree.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn append_pi_node(
    ctxt: *mut _xsltTransformContext,
    name: *const xmlChar,
    content: *const xmlChar,
) {
    let insert = (*ctxt).insert;
    if insert.is_null() || name.is_null() {
        return;
    }
    let pi = new_pi(name, content);
    if pi.is_null() {
        return;
    }
    append_to_result(ctxt, pi);
}

/// Process `xsl:copy`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_copy(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let node = (*ctxt).node;
    if node.is_null() {
        return;
    }
    let typ = (*node).type_;
    let saved_insert = (*ctxt).insert;
    if typ == XML_ELEMENT_NODE as c_int {
        // UPSTREAM-PARITY (transform.c xsltCopy -> xsltShallowCopyElem,
        // non-LRE): shallow-copy the element into the result tree, declare
        // the source element's namespace declarations on the copy, and
        // re-bind the element namespace with xsltGetSpecialNamespace
        // (namespace fixup). The pre-fix code only carried the source ns
        // pointer over without declaring it, so copied elements lost their
        // in-scope declarations (gh21357_2 / namespaced identity copies).
        let name = (*node).name;
        if name.is_null() {
            return;
        }
        // New element with NO namespace yet; append BEFORE the fixups so the
        // namespace search can see the ancestor chain (upstream order).
        let new_elem = crate::libxml2::xml::tree::new_node(ptr::null_mut(), name);
        if new_elem.is_null() {
            return;
        }
        append_to_result(ctxt, new_elem);
        // Declare the copied element's namespace declarations (upstream
        // xsltCopyNamespaceListInternal — plain copies, no aliasing).
        let mut nsdef = (*node).nsDef;
        while !nsdef.is_null() {
            unsafe {
                if !(*nsdef).href.is_null() {
                    crate::libxml2::xml::tree::new_ns(new_elem, (*nsdef).href, (*nsdef).prefix);
                }
            }
            nsdef = unsafe { (*nsdef).next };
        }
        if !(*node).ns.is_null() {
            let src_ns = &*(*node).ns;
            if src_ns.href.is_null() || *src_ns.href == 0 {
                // Source element's namespace is a disabled/empty decl.
                (*new_elem).ns = ptr::null_mut();
            } else {
                let fixed = crate::libxml2::abi::exports_xslt_avt::xsltGetSpecialNamespace(
                    ctxt,
                    inst,
                    src_ns.href,
                    src_ns.prefix,
                    new_elem,
                );
                (*new_elem).ns = fixed;
            }
        } else if !saved_insert.is_null()
            && (*saved_insert).type_ == XML_ELEMENT_NODE as c_int
            && !(*saved_insert).ns.is_null()
        {
            // "Undeclare" the default namespace (upstream).
            crate::libxml2::abi::exports_xslt_avt::xsltGetSpecialNamespace(
                ctxt,
                inst,
                ptr::null(),
                ptr::null(),
                new_elem,
            );
        }
        (*ctxt).insert = new_elem;
        // transform.c xsltCopy: the element's use-attribute-sets, as
        // preproc.c xsltCopyComp reads it (no attribute value template).
        let use_sets = crate::libxml2::abi::exports_xslt_avt::xsltGetNsProp(
            inst,
            c"use-attribute-sets".as_ptr() as *const xmlChar,
            c"http://www.w3.org/1999/XSL/Transform".as_ptr() as *const xmlChar,
        );
        if !use_sets.is_null() {
            crate::libxml2::xslt::attributes::xslt_apply_attribute_set(ctxt, node, inst, use_sets);
            xmlFreeImpl(use_sets as *mut c_void);
        }
    } else if typ == XML_TEXT_NODE as c_int || typ == XML_CDATA_SECTION_NODE as c_int {
        copy_text(ctxt, node);
    } else if typ == XML_COMMENT_NODE as c_int {
        if !(*node).content.is_null() {
            append_comment_node(ctxt, (*node).content);
        }
    } else if typ == XML_PI_NODE as c_int {
        if !(*node).name.is_null() {
            append_pi_node(ctxt, (*node).name, (*node).content);
        }
    } else if typ == XML_ATTRIBUTE_NODE as c_int {
        // UPSTREAM-PARITY (transform.c xsltCopy -> xsltShallowCopyAttr): an
        // xsl:copy of an attribute node creates an ATTRIBUTE copy on the
        // current result element — namespace fixup through
        // xsltGetSpecialNamespace + xmlSetNsProp — never a text node.
        // Modern DOM documents expose xmlns declarations as attributes in
        // the xmlns namespace (php_dom_ns_compat_mark_attribute_list);
        // copying such an attribute must reproduce the declaration literally
        // (gh21357_2: ns_1:xmlns="..."), not splat its value as text.
        let target = (*ctxt).insert;
        let copy_ok = if target.is_null() || (*target).type_ != XML_ELEMENT_NODE as c_int {
            crate::libxml2::xslt::errors::xsltTransformError(
                ctxt,
                ptr::null_mut(),
                inst,
                c"Cannot add an attribute node to a non-element node.\n"
                    .as_ptr()
                    .cast::<libc::c_char>(),
            );
            false
        } else if !(*target).children.is_null() {
            crate::libxml2::xslt::errors::xsltTransformError(
                ctxt,
                ptr::null_mut(),
                inst,
                c"Attribute nodes must be added before any child nodes to an element.\n"
                    .as_ptr()
                    .cast::<libc::c_char>()
                    .add(0),
            );
            false
        } else {
            let val = node_get_content((*node).children);
            let attr = node as *mut _xmlAttr;
            let attr_ref = &*attr;
            let ns = if attr_ref.ns.is_null() {
                ptr::null_mut()
            } else {
                crate::libxml2::abi::exports_xslt_avt::xsltGetSpecialNamespace(
                    ctxt,
                    inst,
                    (*attr_ref.ns).href,
                    (*attr_ref.ns).prefix,
                    target,
                )
            };
            // xmlSetNsProp(target, ns, attr->name, value): duplicates are
            // replaced and the namespace is assigned even to a duplicate
            // (upstream note). NULL value is tolerated (xmlSetNsProp with
            // NULL content creates an empty attribute).
            crate::libxml2::abi::exports_xml2::xmlSetNsProp(target, ns, attr_ref.name, val);
            if !val.is_null() {
                libc::free(val as *mut libc::c_void);
            }
            true
        };
        let _ = copy_ok;
    }
    // Process children (attributes and content).
    execute_content(ctxt, (*inst).children);
    (*ctxt).insert = saved_insert;
}

/// Process `xsl:element`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_element(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let name_attr = get_prop(inst, c"name".as_ptr() as *const xmlChar);
    if name_attr.is_null() {
        return;
    }
    // preproc.c xsltElementComp: a static QName whose prefix begins with
    // "xml", in any case, marks the instruction to be skipped, content and
    // all.
    {
        let name = core::slice::from_raw_parts(name_attr, libc::strlen(name_attr as *const c_char));
        if !name.contains(&b'{')
            && crate::libxml2::xml::validation::validate_qname(name_attr, 0) == 0
        {
            if let Some(colon) = name.iter().position(|&b| b == b':') {
                if colon > 0
                    && name.len() >= 3
                    && name[..3].eq_ignore_ascii_case(b"xml")
                    && colon >= 3
                {
                    libc::free(name_attr as *mut libc::c_void);
                    return;
                }
            }
        }
    }
    // Evaluate the name attribute (it may be an AVT).
    let name_str = eval_avt(ctxt, name_attr);
    libc::free(name_attr as *mut libc::c_void);
    if name_str.is_null() {
        return;
    }
    // Check for the namespace attribute.
    let ns_attr = get_prop(inst, c"namespace".as_ptr() as *const xmlChar);
    let had_ns_attr = !ns_attr.is_null();
    let ns_str = if !ns_attr.is_null() {
        let v = eval_avt(ctxt, ns_attr);
        libc::free(ns_attr as *mut libc::c_void);
        v
    } else {
        ptr::null_mut()
    };
    // Resolve the namespace name (upstream xsltElement): the `namespace`
    // attribute (AVT, may be empty = no namespace); when ABSENT, the QName
    // is expanded using the namespace declarations in effect for the
    // xsl:element element, INCLUDING any default namespace declaration
    // (`xmlSearchNs(inst->doc, inst, NULL)`). gh21357_2's
    // `<xsl:element ... xmlns="http://something/new/">` relies on the
    // default-ns case: the created element is in the instruction's default
    // namespace.
    //
    // Borrowed pointers into the stylesheet when no namespace attribute is
    // present; `ns_str` (owned) when the attribute supplied a value. The
    // binding below copies the href/prefix before `ns_str` is freed.
    // Split an explicit prefix from the QName. Upstream xsltElement expands
    // the QName and passes its prefix to xsltGetSpecialNamespace; dropping it
    // declared the namespace with a NULL prefix, so `local-name()` on the
    // resulting namespace node was empty and the Schematron skeleton's
    // `namespace::*[local-name()='xsi']` selected nothing.
    //
    // `name_str` (an AVT result) is treated as READ-ONLY: it may alias an
    // interned stylesheet-dictionary string, and NUL-terminating the ':' in
    // place corrupted the dictionary (a later HTML parse produced `<bodyID>`
    // instead of `<body>`). The local name is the already-NUL-terminated tail;
    // the prefix gets its own buffer, freed once the binding no longer needs it.
    let mut elem_name: *const xmlChar = name_str;
    let mut qname_prefix: *const xmlChar = ptr::null();
    let mut qname_prefix_owned: *mut xmlChar = ptr::null_mut();
    {
        let mut i = 0usize;
        while *name_str.add(i) != 0 && *name_str.add(i) != b':' as xmlChar {
            i += 1;
        }
        if *name_str.add(i) == b':' as xmlChar {
            let buf = libc::malloc(i + 1) as *mut xmlChar;
            if !buf.is_null() {
                ptr::copy_nonoverlapping(name_str, buf, i);
                *buf.add(i) = 0;
                qname_prefix = buf;
                qname_prefix_owned = buf;
                elem_name = name_str.add(i + 1);
            }
        }
    }
    let mut borrowed_href: *const xmlChar = ptr::null();
    let mut borrowed_prefix: *const xmlChar = qname_prefix;
    if !ns_str.is_null() && *ns_str != 0 {
        borrowed_href = ns_str;
    } else if ns_str.is_null() && !had_ns_attr {
        if !qname_prefix.is_null() {
            // Resolve the QName prefix in the instruction's namespace scope.
            let ns =
                crate::libxml2::abi::exports_xml2::xmlSearchNs((*inst).doc, inst, qname_prefix);
            if !ns.is_null() && !(*ns).href.is_null() && *(*ns).href != 0 {
                borrowed_href = (*ns).href;
            }
        } else {
            // No prefix: in-scope default namespace of the instruction.
            let def =
                crate::libxml2::abi::exports_xml2::xmlSearchNs((*inst).doc, inst, ptr::null());
            if !def.is_null() && !(*def).href.is_null() && *(*def).href != 0 {
                borrowed_href = (*def).href;
                borrowed_prefix = (*def).prefix;
            }
        }
    }
    let elem = crate::libxml2::xml::tree::new_node(ptr::null_mut(), elem_name);
    if elem.is_null() {
        libc::free(name_str as *mut libc::c_void);
        if !ns_str.is_null() {
            libc::free(ns_str as *mut libc::c_void);
        }
        if !qname_prefix_owned.is_null() {
            libc::free(qname_prefix_owned as *mut libc::c_void);
        }
        return;
    }
    append_to_result(ctxt, elem);
    if !borrowed_href.is_null() && *borrowed_href != 0 {
        // Bind: find or declare the namespace on the element
        // (xsltGetSpecialNamespace — declares a default decl when the
        // prefix is free; mints ns_1.. when the default is taken).
        // NOTE: `name_str` must stay alive until here because qname_prefix
        // points into it.
        // A prefix of "xmlns" is not used: "ns_1" instead.
        let prefix = if !borrowed_prefix.is_null()
            && libc::strcmp(borrowed_prefix as *const c_char, c"xmlns".as_ptr()) == 0
        {
            c"ns_1".as_ptr() as *const xmlChar
        } else {
            borrowed_prefix
        };
        let bound = crate::libxml2::abi::exports_xslt_avt::xsltGetSpecialNamespace(
            ctxt,
            inst,
            borrowed_href,
            prefix,
            elem,
        );
        (*elem).ns = bound;
    } else if !(*elem).parent.is_null()
        && (*(*elem).parent).type_ == XML_ELEMENT_NODE as c_int
        && !(*(*elem).parent).ns.is_null()
    {
        // transform.c xsltElement: "undeclare" the default namespace.
        crate::libxml2::abi::exports_xslt_avt::xsltGetSpecialNamespace(
            ctxt,
            inst,
            ptr::null(),
            ptr::null(),
            elem,
        );
    }
    libc::free(name_str as *mut libc::c_void);
    if !ns_str.is_null() {
        libc::free(ns_str as *mut libc::c_void);
    }
    if !qname_prefix_owned.is_null() {
        libc::free(qname_prefix_owned as *mut libc::c_void);
    }
    let saved_insert = (*ctxt).insert;
    (*ctxt).insert = elem;
    // transform.c xsltElement: the use-attribute-sets first (an attribute
    // value template, as preproc.c xsltElementComp reads it), then the
    // content.
    let use_sets = get_prop(inst, c"use-attribute-sets".as_ptr() as *const xmlChar);
    if !use_sets.is_null() {
        let has_brace = !libc::strchr(use_sets as *const libc::c_char, b'{' as c_int).is_null();
        let value = if has_brace {
            eval_avt(ctxt, use_sets)
        } else {
            use_sets
        };
        if !value.is_null() {
            crate::libxml2::xslt::attributes::xslt_apply_attribute_set(
                ctxt,
                (*ctxt).node,
                inst,
                value,
            );
            if has_brace {
                xmlFreeImpl(value as *mut c_void);
            }
        }
        libc::free(use_sets as *mut libc::c_void);
    }
    execute_content(ctxt, (*inst).children);
    (*ctxt).insert = saved_insert;
}

/// Process `xsl:attribute` (attributes.c xsltAttribute, for the current
/// node).
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_attribute(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    crate::libxml2::xslt::attributes::xslt_attribute(ctxt, (*ctxt).node, inst, (*inst).psvi);
}

/// Process `xsl:text`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_text(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    // transform.c xsltText (libxslt 1.1.39), for an xsl:text the compile
    // left in place: each text child is copied unescaped, whatever its
    // disable-output-escaping, and each CDATA section escaped.
    let insert = (*ctxt).insert;
    let mut text = (*inst).children;
    while !text.is_null() {
        let typ = (*text).type_;
        if typ != XML_TEXT_NODE as c_int && typ != XML_CDATA_SECTION_NODE as c_int {
            crate::libxml2::xslt::errors::xsltTransformError(
                ctxt,
                ptr::null_mut(),
                inst,
                c"xsl:text content problem\n".as_ptr(),
            );
            break;
        }
        let copy = new_text((*text).content);
        if !copy.is_null() && !insert.is_null() {
            if typ != XML_CDATA_SECTION_NODE as c_int {
                let name = (*copy).name;
                if !name.is_null() && !is_static_node_name(name) {
                    xmlFreeImpl(name.cast_mut().cast());
                }
                (*copy).name = crate::libxml2::abi::data_globals::xmlStringTextNoenc.as_ptr();
            }
            // xsltAddChild: xmlAddChild merges with a last text node of the
            // same name.
            let last = (*insert).last;
            if !last.is_null()
                && (*last).type_ == XML_TEXT_NODE as c_int
                && same_text_name(last, copy)
            {
                text_concat(last, (*copy).content, xmlStrlen((*copy).content));
                free_node(copy);
                (*ctxt).lasttext = ptr::null();
            } else {
                (*copy).doc = result_doc(insert);
                add_child(insert, copy);
            }
        } else if !copy.is_null() {
            free_node(copy);
        }
        text = (*text).next;
    }
}

/// Evaluate the sequence constructor of an instruction into a string.
///
/// # UPSTREAM-PARITY
///
/// Port of templates.c `xsltEvalTemplateString`: a temporary DETACHED
/// `fake` element is created (its `doc` is `ctxt->output`, but it is not
/// linked into the result tree), the sequence constructor `inst->children`
/// is instantiated into it, and the element's string value
/// (`xmlNodeGetContent`) is returned.
///
/// `xsl:comment` and `xsl:processing-instruction` use this to build their
/// content, so every instruction child (in particular `xsl:value-of`)
/// contributes. Taking `xmlNodeGetContent` of the instruction's first
/// child instead — as this code once did — silently drops everything after
/// the first text run (lxml test_isoschematron / iso_abstract_expand emits
/// `<!--Start pattern based on abstract <value-of .../>-->`).
///
/// Returns a newly allocated string, or NULL when the instruction has no
/// children / on allocation failure. The caller owns the result.
///
/// # SAFETY
///
/// - `ctxt` and `inst` must be valid pointers.
pub(crate) unsafe fn eval_template_string(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
) -> *mut xmlChar {
    if ctxt.is_null() || inst.is_null() || (*inst).children.is_null() {
        return ptr::null_mut();
    }
    // xmlNewDocNode(ctxt->output, NULL, "fake", NULL)
    let fake = new_node(ptr::null_mut(), c"fake".as_ptr() as *const xmlChar);
    if fake.is_null() {
        return ptr::null_mut();
    }
    (*fake).doc = (*ctxt).output;
    let saved_insert = (*ctxt).insert;
    // xsltEvalTemplateString keeps the text-merging state of the caller.
    let (lasttext, lasttsize, lasttuse) = ((*ctxt).lasttext, (*ctxt).lasttsize, (*ctxt).lasttuse);
    (*ctxt).insert = fake;
    execute_content(ctxt, (*inst).children);
    (*ctxt).insert = saved_insert;
    (*ctxt).lasttext = lasttext;
    (*ctxt).lasttsize = lasttsize;
    (*ctxt).lasttuse = lasttuse;
    let ret = node_get_content(fake);
    free_node(fake);
    ret
}

/// Process `xsl:comment`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_comment(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    // UPSTREAM-PARITY (transform.c xsltComment): the content is the string
    // value of the instantiated sequence constructor, and a comment node is
    // ALWAYS added — even when the result is empty (xmlNewComment(NULL)).
    let value = eval_template_string(ctxt, inst);
    let node = new_comment(value as *const xmlChar);
    if !value.is_null() {
        libc::free(value as *mut libc::c_void);
    }
    if !node.is_null() {
        append_to_result(ctxt, node);
    }
}

/// Process `xsl:processing-instruction`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_pi(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let name_attr = get_prop(inst, c"name".as_ptr() as *const xmlChar);
    if name_attr.is_null() {
        return;
    }
    // The name attribute may be an AVT (XSLT 1.0 §7.6.2).
    let name_str = eval_avt(ctxt, name_attr);
    libc::free(name_attr as *mut libc::c_void);
    if name_str.is_null() {
        return;
    }
    let content = eval_template_string(ctxt, inst);
    append_pi_node(ctxt, name_str, content);
    if !content.is_null() {
        libc::free(content as *mut libc::c_void);
    }
    xmlFreeImpl(name_str as *mut c_void);
}

/// Process `xsl:number` on the current node (transform.c xsltNumber).
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_number(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    crate::libxml2::xslt::numbering::comp::xslt_number(ctxt, (*ctxt).node, inst);
}

/// XPath 1.0 boolean conversion (§4.3) of a C ABI XPath object.
///
/// - node-set → true iff non-empty
/// - number → true iff non-zero and not NaN
/// - string → true iff non-empty
/// - boolean → itself
unsafe fn xpath_obj_boolean(obj: *mut _xmlXPathObject) -> bool {
    if obj.is_null() {
        return false;
    }
    let typ = (*obj).type_;
    if typ == xmlXPathObjectType::XPATH_BOOLEAN as c_int {
        return (*obj).boolval != 0;
    }
    if typ == xmlXPathObjectType::XPATH_NUMBER as c_int {
        let n = (*obj).floatval;
        return n != 0.0 && !n.is_nan();
    }
    if typ == xmlXPathObjectType::XPATH_STRING as c_int {
        return !(*obj).stringval.is_null() && *(*obj).stringval != 0;
    }
    if typ == xmlXPathObjectType::XPATH_NODESET as c_int {
        let ns = (*obj).nodesetval as *mut _xmlNodeSet;
        return !ns.is_null() && (*ns).nodeNr > 0;
    }
    false
}

/// Process `xsl:choose`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_choose(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let mut child = (*inst).children;
    let mut executed = false;
    while !child.is_null() {
        let next = (*child).next;
        if is_xslt_element(child, "when") {
            let test = get_prop(child, c"test".as_ptr() as *const xmlChar);
            if !test.is_null() {
                let obj = eval_xpath(ctxt, test);
                libc::free(test as *mut libc::c_void);
                if obj.is_null() {
                    report_xpath_eval_failure(ctxt, child, "when");
                    return;
                }
                let truthy = xpath_obj_boolean(obj);
                xmlXPathFreeObject(obj);
                if truthy {
                    execute_content(ctxt, (*child).children);
                    executed = true;
                    break;
                }
            }
        } else if is_xslt_element(child, "otherwise") && !executed {
            execute_content(ctxt, (*child).children);
            executed = true;
        }
        child = next;
    }
}

/// Process `xsl:if`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_if(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    let test = get_prop(inst, c"test".as_ptr() as *const xmlChar);
    if test.is_null() {
        return;
    }
    let obj = eval_xpath(ctxt, test);
    libc::free(test as *mut libc::c_void);
    if obj.is_null() {
        report_xpath_eval_failure(ctxt, inst, "if");
        return;
    }
    // XPath 1.0 boolean conversion (§4.3): the test may be a node-set
    // (e.g. `test="author"`), number, or string — `boolval` alone is only
    // valid for boolean objects.
    let truthy = xpath_obj_boolean(obj);
    xmlXPathFreeObject(obj);
    if truthy {
        execute_content(ctxt, (*inst).children);
    }
}

/// Process `xsl:variable` (local variable).
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_variable(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    use crate::libxml2::xslt::variables::runtime;
    // variables.c xsltRegisterVariable: a variable may not share its name
    // with one in scope in the template, except a caller's parameter.
    let Some((local, uri)) = variable_name(inst) else {
        return;
    };
    let present = runtime::check_stack_elem(ctxt, &local, uri.as_deref());
    if present != 0 && present != 3 {
        let mut m = b"XSLT-variable: Redefinition of variable '".to_vec();
        m.extend_from_slice(&local);
        m.extend_from_slice(b"'.\n");
        crate::libxml2::xslt::errors::transform_error_msg(ctxt, ptr::null_mut(), inst, &m);
        return;
    }
    // comp type marker for the xsltDebug variable dump: an xsl:variable
    // prints "var".
    let var = build_variable(
        ctxt,
        inst,
        &local,
        uri.as_deref(),
        &XSLT_COMP_TYPE_VARIABLE,
        0,
    );
    if !var.is_null() {
        runtime::local_variable_push(ctxt, var, 0);
    }
}

/// Process `xsl:param` (variables.c xsltParseStylesheetParam): a
/// template's parameter that no `xsl:with-param` gave takes its own value.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_param(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    use crate::libxml2::xslt::variables::runtime;
    let Some((local, uri)) = variable_name(inst) else {
        return;
    };
    let present = runtime::check_stack_elem(ctxt, &local, uri.as_deref());
    if present != 0 {
        if present == 1 || present == 2 {
            let mut m = b"XSLT-param: Redefinition of parameter '".to_vec();
            m.extend_from_slice(&local);
            m.extend_from_slice(b"'.\n");
            crate::libxml2::xslt::errors::transform_error_msg(ctxt, ptr::null_mut(), inst, &m);
        }
        return;
    }
    // comp type marker for the xsltDebug variable dump: an xsl:param prints
    // "param".
    let var = build_variable(ctxt, inst, &local, uri.as_deref(), &XSLT_COMP_TYPE_PARAM, 2);
    if !var.is_null() {
        runtime::local_variable_push(ctxt, var, 0);
    }
}

/// Process `xsl:message`.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_message(ctxt: *mut _xsltTransformContext, inst: *mut _xmlNode) {
    // xsltutils.c xsltMessage.
    let mut terminate = false;
    let prop = get_prop(inst, c"terminate".as_ptr() as *const xmlChar);
    if !prop.is_null() {
        match crate::libxml2::abi::versioning::c_str_to_bytes(prop as *const c_char) {
            Some(b"yes") => terminate = true,
            Some(b"no") => {}
            _ => crate::libxml2::xslt::errors::transform_error_msg(
                ctxt,
                ptr::null_mut(),
                inst,
                b"xsl:message : terminate expecting 'yes' or 'no'\n",
            ),
        }
        libc::free(prop as *mut libc::c_void);
    }
    let message = eval_template_string(ctxt, inst);
    if !message.is_null() {
        let len = libc::strlen(message as *const libc::c_char);
        let bytes = core::slice::from_raw_parts(message as *const u8, len);
        // The message through ctxt->error or the generic channel, and a
        // newline after it when it has none, which is what makes PHP's
        // handler emit the buffered text.
        crate::libxml2::xslt::errors::xsltEmitMessage(ctxt, bytes);
        if bytes.last().is_some_and(|&b| b != b'\n') {
            crate::libxml2::xslt::errors::xsltEmitMessage(ctxt, b"\n");
        }
        #[cfg(test)]
        crate::libxml2::xslt::errors::captured(bytes);
        libc::free(message as *mut libc::c_void);
    }
    if terminate {
        (*ctxt).state = XSLT_STATE_STOPPED;
    }
}

/// Evaluate an attribute value template (AVT) per XSLT 1.0 §7.6.2.
///
/// - `{{` and `}}` escape to literal `{` / `}`.
/// - `{expr}` evaluates `expr` as an XPath expression and substitutes its
///   string value.
/// - An unmatched `{` is copied literally (upstream `xsltEvalAttrValueTemplate`
///   keeps malformed templates verbatim).
///
/// # SAFETY
///
/// - `ctxt` must be a valid transform context.
/// - `value` must be NULL or a valid NUL-terminated C string.
///
/// Returns a heap-allocated NUL-terminated string; the caller frees it with
/// `xmlFree`. Returns NULL only on allocation failure.
pub(crate) unsafe fn eval_avt(
    ctxt: *mut _xsltTransformContext,
    value: *const xmlChar,
) -> *mut xmlChar {
    if value.is_null() {
        return ptr::null_mut();
    }
    let len = libc::strlen(value as *const libc::c_char);
    let bytes = core::slice::from_raw_parts(value, len);
    let mut out: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'{' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                out.push(b'{');
                i += 2;
                continue;
            }
            // Find the closing brace of the embedded XPath expression.
            if let Some(rel) = bytes[i + 1..].iter().position(|c| *c == b'}') {
                let close = i + 1 + rel;
                let expr_bytes = &bytes[i + 1..close];
                let expr_c = crate::libxml2::xml::string::bytes_to_xmlstr(expr_bytes);
                if !expr_c.is_null() {
                    let obj = eval_xpath(ctxt, expr_c);
                    xmlFreeImpl(expr_c as *mut c_void);
                    if !obj.is_null() {
                        let strv = xmlXPathCastToString(obj);
                        xmlXPathFreeObject(obj);
                        if !strv.is_null() {
                            let slen = libc::strlen(strv as *const libc::c_char);
                            out.extend_from_slice(core::slice::from_raw_parts(strv, slen));
                            xmlFreeImpl(strv as *mut c_void);
                        }
                    } else {
                        report_xpath_eval_failure(ctxt, (*ctxt).inst, "attribute-value-template");
                        return ptr::null_mut();
                    }
                }
                i = close + 1;
                continue;
            }
            // No closing brace: literal '{'.
            out.push(b'{');
            i += 1;
            continue;
        }
        if b == b'}' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                out.push(b'}');
                i += 2;
                continue;
            }
            out.push(b'}');
            i += 1;
            continue;
        }
        out.push(b);
        i += 1;
    }
    crate::libxml2::xml::string::bytes_to_xmlstr(&out)
}

/// Process a literal result element, as the literal result element branch
/// of libxslt 1.1.39 xsltApplySequenceConstructor does.
///
/// xsltShallowCopyElem copies the element's name alone, then its namespace
/// declarations through xsltCopyNamespaceList (the XSLT namespace dropped,
/// aliases applied, declarations already in scope skipped), and gives it
/// its namespace through xsltGetNamespace, which applies
/// `xsl:namespace-alias`; an element in no namespace under one in a
/// namespace undeclares the default. A first-level element of a template
/// also declares the template's inherited namespaces. The attributes go
/// through xsltAttrListTemplateProcess: `xsl:use-attribute-sets` is
/// applied, the other XSLT attributes are dropped, and the rest keep their
/// namespaces, aliased, with attribute value templates evaluated.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn process_literal_element(
    ctxt: *mut _xsltTransformContext,
    inst: *mut _xmlNode,
) {
    use crate::libxml2::abi::exports_xslt_avt as avt;
    let insert = (*ctxt).insert;
    let elem = new_node(ptr::null_mut(), (*inst).name);
    if elem.is_null() {
        return;
    }
    append_to_result(ctxt, elem);
    if !(*inst).nsDef.is_null() {
        avt::xsltCopyNamespaceList(ctxt, elem, (*inst).nsDef);
    }
    if !(*inst).ns.is_null() {
        (*elem).ns = avt::xsltGetNamespace(ctxt, inst, (*inst).ns, elem);
    } else if !insert.is_null()
        && (*insert).type_ == XML_ELEMENT_NODE as c_int
        && !(*insert).ns.is_null()
    {
        avt::xsltGetSpecialNamespace(ctxt, inst, ptr::null(), ptr::null(), elem);
    }
    let templ = (*ctxt).templ;
    if !templ.is_null()
        && !(*templ).elem.is_null()
        && (*inst).parent == (*templ).elem
        && !(*templ).inheritedNs.is_null()
    {
        for i in 0..(*templ).inheritedNsNr.max(0) as usize {
            let ns = *(*templ).inheritedNs.add(i);
            let mut uri = avt::alias_of(ctxt, (*ns).href);
            if avt::is_undefined_alias(uri) {
                continue;
            }
            if uri.is_null() {
                uri = (*ns).href;
            }
            let ret = search_ns((*elem).doc, elem, (*ns).prefix);
            if ret.is_null() || xmlStrEqual((*ret).href, uri) == 0 {
                new_ns(elem, uri, (*ns).prefix);
            }
        }
        if !(*elem).ns.is_null() {
            (*elem).ns = avt::xsltGetNamespace(ctxt, inst, (*elem).ns, elem);
        }
    }
    if !(*inst).properties.is_null() {
        avt::xsltAttrListTemplateProcess(ctxt, elem, (*inst).properties);
    }
    // Process the content, inside the sequence the element is in.
    let saved_insert = (*ctxt).insert;
    (*ctxt).insert = elem;
    execute_sequence(ctxt, (*inst).children);
    (*ctxt).insert = saved_insert;
}

/// Register the XSLT-specific XPath functions: document(), key(),
/// generate-id(), system-property(), element-available(),
/// function-available(), and current().
///
/// # SAFETY
///
/// - `ctxt` must be a valid transform context.
///
/// Emit a transform error through the XSLT error machinery with the given
///
/// transform context (so the context line carries the current instruction's
///
/// file/line/element, matching upstream xsltTransformError(ctxt, ...)).
///
/// # SAFETY
///
/// - `tctxt` may be NULL; `msg` must not contain interior NUL bytes.
unsafe fn emit_transform_error_with_ctxt(tctxt: *mut _xsltTransformContext, msg: &[u8]) {
    {
        let mut buf = msg.to_vec();
        buf.push(0);
        crate::libxml2::xslt::errors::xsltTransformError(
            tctxt,
            ptr::null_mut(),
            ptr::null_mut(),
            buf.as_ptr() as *const std::os::raw::c_char,
        );
    }
}

/// Register the XPath 1.0 core, XSLT, EXSLT, and extension functions on the
/// transform context's XPath context.
///
/// # Safety
///
/// - `ctxt` must be a non-NULL pointer to a valid, live
///   `_xsltTransformContext` whose `xpathCtxt` field is NULL or a pointer to a
///   valid XPath context, and whose `extra` field is NULL or a pointer to the
///   internal `XPathContext` struct used here; that internal context is
///   mutably borrowed for the whole call, so no other code may access it
///   concurrently. When `ctxt->style` is non-NULL, the style and its `doc`
///   node tree must stay alive as long as the registered closures can run,
///   because the `key` and `format-number` closures and the
///   extension-function lookup dereference `tctxt`, `style`, `inst`,
///   namespace nodes, and `style.doc` through raw pointers.
pub(crate) unsafe fn register_xslt_functions(ctxt: *mut _xsltTransformContext) {
    let xpath_ctxt = (*ctxt).xpathCtxt;
    if xpath_ctxt.is_null() {
        return;
    }
    let internal = (*xpath_ctxt).extra as *mut crate::libxml2::xml::xpath::context::XPathContext;
    if internal.is_null() {
        return;
    }
    let internal = &mut *internal;

    use crate::libxml2::xml::xpath::context::XPathContext;
    use crate::libxml2::xml::xpath::types::{NodeSet, XPathValue};

    // The XPath 1.0 core function library (count, string, substring, concat,
    // …) is served by the static lookup_core_function table (Phase 16.5.9);
    // only the XSLT/EXSLT additions below are registered into the context map.

    // document() — loads an external document (first argument) and returns
    // its root node-set.
    //
    // UPSTREAM-PARITY (functions.c xsltDocumentFunction): a NODE-SET argument
    // resolves document() against each node's string value; an EMPTY node-set
    // yields an empty node-set and must not fall back to `document('')` (the
    // stylesheet itself). Treating an empty node-set's string value as `''`
    // made RNG2Schtrn's `$schemas | document(<no-includes>)` pull the
    // stylesheet into `$schemas`.
    /// Load one `document()` URI target (the string form of the argument).
    unsafe fn xslt_document_load(
        tctxt: *mut _xsltTransformContext,
        value: &str,
    ) -> Result<XPathValue, String> {
        // UPSTREAM-PARITY (functions.c xsltDocumentFunction): `document('')`
        // resolves through `xmlBuildURI("", base)` to the stylesheet's own URL,
        // so upstream's `xsltLoadDocument` security check runs against that
        // URL BEFORE the "stylesheet's doc itself" fallback selects it. The
        // read_file/read_network denial that lxml's XSLTAccessControl tests
        // exercise must therefore fire here too.
        if value.is_empty() {
            unsafe {
                let style = (*tctxt).style;
                if !style.is_null() && !(*style).doc.is_null() {
                    let url = (*(*style).doc).URL;
                    if !url.is_null() && !(*tctxt).sec.is_null() {
                        let allowed = crate::libxml2::abi::exports_xslt_util::xsltCheckRead(
                            (*tctxt).sec,
                            tctxt,
                            url,
                        );
                        if allowed == 0 {
                            let mut m: Vec<u8> = Vec::new();
                            m.extend_from_slice(b"xsltLoadDocument: read rights for ");
                            m.extend_from_slice(core::slice::from_raw_parts(
                                url,
                                libc::strlen(url as *const libc::c_char),
                            ));
                            m.extend_from_slice(b" denied\n");
                            m.push(0);
                            crate::libxml2::xslt::errors::xsltTransformError(
                                tctxt,
                                ptr::null_mut(),
                                ptr::null_mut(),
                                m.as_ptr() as *const c_char,
                            );
                            return Ok(XPathValue::NodeSet(NodeSet::new()));
                        }
                    }
                    let mut ns = NodeSet::new();
                    ns.push((*style).doc as *mut _xmlNode);
                    return Ok(XPathValue::NodeSet(ns));
                }
            }
            return Ok(XPathValue::NodeSet(NodeSet::new()));
        }
        unsafe {
            // UPSTREAM-PARITY (functions.c xsltDocumentFunction): the URI is
            // resolved against the current instruction's document (the
            // stylesheet) with xmlBuildURI, then loaded through the
            // transform's document loader (xsltLoadDocument), which invokes
            // the registered xsltDocLoaderFunc — lxml's loader records
            // resolver failures so XSLTApplyError("Cannot resolve URI ...")
            // surfaces after the run, exactly like the oracle.
            let mut base: *mut xmlChar = ptr::null_mut();
            let inst = (*tctxt).inst;
            if !inst.is_null() {
                base = crate::libxml2::abi::exports_tree::xmlNodeGetBase((*inst).doc, inst);
            } else if !(*tctxt).style.is_null() && !(*(*tctxt).style).doc.is_null() {
                base = crate::libxml2::abi::exports_tree::xmlNodeGetBase(
                    (*(*tctxt).style).doc,
                    (*(*tctxt).style).doc as *mut _xmlNode,
                );
            }
            let value_c = crate::libxml2::xml::string::bytes_to_xmlstr(value.as_bytes());
            let resolved = crate::libxml2::abi::exports_uri::xmlBuildURI(
                value_c as *const c_char,
                base as *const c_char,
            );
            if !base.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(base as *mut c_void);
            }
            if !value_c.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(value_c as *mut c_void);
            }
            let load_uri: Vec<u8> = if resolved.is_null() {
                value.as_bytes().to_vec()
            } else {
                let l = libc::strlen(resolved as *const libc::c_char);
                core::slice::from_raw_parts(resolved as *const u8, l).to_vec()
            };
            if !resolved.is_null() {
                crate::libxml2::abi::allocator::xmlFreeImpl(resolved as *mut c_void);
            }
            let mut load_c = load_uri;
            load_c.push(0);
            let doc = crate::libxml2::xslt::documents::xsltLoadDocument(
                tctxt,
                load_c.as_ptr() as *const xmlChar,
            );
            if doc.is_null() {
                // UPSTREAM-PARITY: a failed load selects the stylesheet doc
                // only for the special URIs (handled by the load failure
                // fallback in xsltDocumentFunctionLoadDocument); otherwise an
                // empty node-set is pushed and the transform continues — the
                // loader's recorded exception surfaces at the end.
                return Ok(XPathValue::NodeSet(NodeSet::new()));
            }
            // The node-set contains the DOCUMENT node (upstream pushes
            // xmlXPathNewNodeSet((xmlNodePtr) doc)); child steps like
            // document('x')/r/v navigate from it.
            let mut ns = NodeSet::new();
            ns.push(doc as *mut _xmlNode);
            Ok(XPathValue::NodeSet(ns))
        }
    }

    internal.register_function("document", |ctx, args| {
        let arg = match args.first() {
            Some(v) => v.clone(),
            None => return Err("document() requires an argument".to_string()),
        };
        let tctxt = ctx.func_lookup_data as *mut _xsltTransformContext;
        if tctxt.is_null() {
            return Ok(XPathValue::NodeSet(NodeSet::new()));
        }
        // A node-set argument contributes one URI per node (each node's string
        // value). An EMPTY node-set contributes NONE — the result is the empty
        // node-set, never document('').
        let uris: Vec<String> = match &arg {
            XPathValue::NodeSet(ns) => {
                if ns.iter().count() == 0 {
                    return Ok(XPathValue::NodeSet(NodeSet::new()));
                }
                ns.iter()
                    .map(|n| crate::libxml2::xml::xpath::types::node_string_value(n))
                    .collect()
            }
            other => vec![other.as_string()],
        };
        let mut out = NodeSet::new();
        for uri in uris {
            if let Ok(XPathValue::NodeSet(ns)) = unsafe { xslt_document_load(tctxt, &uri) } {
                for n in ns.iter() {
                    out.push(n);
                }
            }
        }
        Ok(XPathValue::NodeSet(out))
    });

    // key() (functions.c xsltKeyFunction): the key's document is the
    // context node's; a node-set value looks up each node's string value.
    // The transform context is reached through the XPath context's opaque
    // func_lookup_data slot, which is set below.
    internal.register_function("key", |ctx, args| {
        let tctxt = ctx.func_lookup_data as *mut _xsltTransformContext;
        if tctxt.is_null() {
            return Ok(XPathValue::NodeSet(NodeSet::new()));
        }
        if args.len() != 2 {
            crate::libxml2::xslt::errors::transform_error_msg(
                tctxt,
                ptr::null_mut(),
                ptr::null_mut(),
                b"key() : expects two arguments\n",
            );
            return Err(crate::libxml2::abi::exports_xml2::XPATH_FAILED_SILENTLY.to_string());
        }
        // Everything read from the XPath context is read before the first
        // lookup, which may evaluate the key's expressions on it.
        let qname = args[0].as_string();
        let (local, uri, unbound) =
            crate::libxml2::xslt::keys::key_function_name(qname.as_bytes(), |p| {
                let p = std::str::from_utf8(p).ok()?;
                ctx.namespaces.get(p).map(|u| u.as_bytes().to_vec())
            });
        let context_node = ctx.context_node;
        let values: Vec<String> = match &args[1] {
            XPathValue::NodeSet(ns) => ns
                .iter()
                .map(crate::libxml2::xml::xpath::types::node_string_value)
                .collect(),
            v => vec![v.as_string()],
        };
        let nul = |b: &[u8]| {
            let mut v = Vec::with_capacity(b.len() + 1);
            v.extend_from_slice(b);
            v.push(0);
            v
        };
        let local_c = nul(&local);
        let uri_c = uri.as_deref().map(nul);
        let mut out: Vec<*mut _xmlNode> = Vec::new();
        for value in values {
            let value_c = nul(value.as_bytes());
            // SAFETY: tctxt is the live transform context; the strings are
            // NUL-terminated and outlive the call.
            unsafe {
                if let Some(prefix) = &unbound {
                    crate::libxml2::xslt::keys::report_unbound_key_prefix(tctxt, prefix);
                }
                let _ = crate::libxml2::xslt::keys::key_function_lookup(
                    tctxt,
                    context_node,
                    local_c.as_ptr(),
                    uri_c.as_ref().map_or(ptr::null(), |u| u.as_ptr()),
                    value_c.as_ptr(),
                    &mut out,
                );
            }
        }
        let mut set = NodeSet::new();
        for n in out {
            set.push(n);
        }
        Ok(XPathValue::NodeSet(set))
    });

    // generate-id() — returns a unique ID for the first node of the
    // node-set argument (or the context node).
    internal.register_function("generate-id", |ctx, args| {
        let node = match args.first() {
            Some(XPathValue::NodeSet(ns)) => ns.first().unwrap_or(ctx.context_node),
            _ => ctx.context_node,
        };
        if node.is_null() {
            return Ok(XPathValue::String(String::new()));
        }
        // SAFETY: node must be valid.
        let id = { format!("id{:p}", node) };
        Ok(XPathValue::String(id))
    });

    // format-number() — formats a number with an XSLT decimal-format
    // picture (numbers.c xsltFormatNumberConversion). Two or three
    // arguments: (number, picture [, decimal-format-name]). Faithful to
    // upstream functions.c xsltFormatNumberFunction:
    //
    // - without a third argument the default format (chain head) is used;
    // - an unresolvable QName prefix reports
    //   "format-number : No namespace found for QName 'p:l'" and falls
    //   back to the default format;
    // - an undeclared format reports
    //   "format-number() : undeclared decimal format 'name'" and pushes no
    //   result, which surfaces as an XPath "Stack usage error".
    internal.register_function("format-number", |ctx, args| {
        if args.len() < 2 || args.len() > 3 {
            return Err("format-number() requires 2 or 3 arguments".to_string());
        }
        let number = args[0].as_number();
        let picture = args[1].as_string();
        let tctxt = ctx.func_lookup_data as *mut _xsltTransformContext;
        // Upstream starts from the default format (sheet->decimalFormat).
        let mut fmt: *mut _xsltDecimalFormat = if tctxt.is_null() {
            ptr::null_mut()
        } else {
            unsafe { (*(*tctxt).style).decimalFormat }
        };
        if args.len() == 3 {
            let qname = args[2].as_string();
            let (prefix, local) = match qname.split_once(':') {
                Some((p, l)) => (Some(p), l),
                None => (None, qname.as_str()),
            };
            let mut ns_uri: *const xmlChar = ptr::null();
            let mut ncname_ok = true;
            if let Some(p) = prefix {
                let inst = unsafe { (*tctxt).inst };
                if inst.is_null() {
                    ncname_ok = false;
                } else {
                    let prefix_c = crate::libxml2::xml::string::bytes_to_xmlstr(p.as_bytes());
                    let ns = unsafe {
                        crate::libxml2::abi::exports_xml2::xmlSearchNs((*inst).doc, inst, prefix_c)
                    };
                    if !prefix_c.is_null() {
                        crate::libxml2::abi::allocator::xmlFreeImpl(prefix_c as *mut c_void);
                    }
                    if ns.is_null() {
                        // UPSTREAM-PARITY: unresolvable prefix — report and
                        // fall back to the default format.
                        let msg = format!(
                            "format-number : No namespace found for QName '{}:{}'\n",
                            p, local
                        );
                        emit_transform_error_with_ctxt(tctxt, msg.as_bytes());
                        unsafe {
                            (*(*tctxt).style).errors += 1;
                        }
                        ncname_ok = false;
                    } else {
                        ns_uri = unsafe { (*ns).href };
                    }
                }
            }
            if ncname_ok {
                let local_c = crate::libxml2::xml::string::bytes_to_xmlstr(local.as_bytes());
                let style = unsafe { (*tctxt).style };
                fmt = crate::libxml2::xslt::numbering::decimal_format_by_qname(
                    style, ns_uri, local_c,
                );
                if !local_c.is_null() {
                    crate::libxml2::abi::allocator::xmlFreeImpl(local_c as *mut c_void);
                }
                if fmt.is_null() {
                    // UPSTREAM-PARITY: undeclared format — report and push
                    // nothing (the value-of then reports a stack error).
                    let msg = format!("format-number() : undeclared decimal format '{}'\n", qname);
                    emit_transform_error_with_ctxt(tctxt, msg.as_bytes());
                    return Err("Stack usage error".to_string());
                }
            }
        }
        let picture_c = crate::libxml2::xml::string::bytes_to_xmlstr(picture.as_bytes());
        let mut result: *mut xmlChar = ptr::null_mut();
        let status = unsafe {
            crate::libxml2::xslt::numbering::xslt_format_number_conversion(
                fmt,
                picture_c,
                number,
                &mut result,
            )
        };
        if !picture_c.is_null() {
            crate::libxml2::abi::allocator::xmlFreeImpl(picture_c as *mut c_void);
        }
        let _ = status;
        let s = if result.is_null() {
            String::new()
        } else {
            unsafe {
                std::ffi::CStr::from_ptr(result as *const std::os::raw::c_char)
                    .to_string_lossy()
                    .into_owned()
            }
        };
        if !result.is_null() {
            crate::libxml2::abi::allocator::xmlFreeImpl(result as *mut c_void);
        }
        Ok(XPathValue::String(s))
    });

    // system-property() (functions.c xsltSystemPropertyFunction): one
    // string argument, a QName whose prefix resolves as a call's does; only
    // the XSLT namespace has properties.
    internal.register_function("system-property", |ctx, args| {
        let tctxt = ctx.func_lookup_data as *mut _xsltTransformContext;
        if args.len() != 1 {
            return Err(availability_error(
                tctxt,
                b"system-property() : expects one string arg\n",
            ));
        }
        let XPathValue::String(qname) = &args[0] else {
            return Err(availability_error(
                tctxt,
                b"system-property() : invalid arg expecting a string\n",
            ));
        };
        let (local, uri) = match split_qname2(qname) {
            None => (qname.as_str(), None),
            Some((prefix, local)) => (
                local,
                qname_prefix_uri(ctx, tctxt, "system-property", prefix),
            ),
        };
        let value = if uri.as_deref() == Some(XSLT_NAMESPACE_STR) {
            match local {
                // SAFETY: tctxt is NULL or the live transform context.
                "vendor" => unsafe { docbook_vendor(tctxt) },
                "version" => "1.0",
                "vendor-url" => "http://xmlsoft.org/XSLT/",
                _ => "",
            }
        } else {
            ""
        };
        Ok(XPathValue::String(value.to_string()))
    });

    // element-available() (functions.c xsltElementAvailableFunction): the
    // argument as a string, a QName whose unprefixed form takes the
    // instruction's default namespace, answered by the element registry
    // (the context's, which holds the XSLT instructions, then the modules').
    internal.register_function("element-available", |ctx, args| {
        let tctxt = ctx.func_lookup_data as *mut _xsltTransformContext;
        if args.len() != 1 {
            return Err(availability_error(
                tctxt,
                b"element-available() : expects one string arg\n",
            ));
        }
        let qname = args[0].as_string();
        // SAFETY: tctxt is NULL or the live transform context, whose inst
        // is NULL or the instruction being run.
        let inst = if tctxt.is_null() {
            ptr::null_mut()
        } else {
            unsafe { (*tctxt).inst }
        };
        if inst.is_null() {
            availability_error(
                tctxt,
                b"element-available() : internal error tctxt == NULL\n",
            );
            return Ok(XPathValue::Boolean(false));
        }
        let (local, uri) = match split_qname2(&qname) {
            None => {
                // SAFETY: inst is a live node of the stylesheet.
                let ns =
                    unsafe { crate::libxml2::xml::tree::search_ns((*inst).doc, inst, ptr::null()) };
                // SAFETY: a namespace found has a NUL-terminated href.
                let uri = (!ns.is_null() && unsafe { !(*ns).href.is_null() }).then(|| unsafe {
                    String::from_utf8_lossy(std::ffi::CStr::from_ptr((*ns).href.cast()).to_bytes())
                        .into_owned()
                });
                (qname.as_str(), uri)
            }
            Some((prefix, local)) => (
                local,
                qname_prefix_uri(ctx, tctxt, "element-available", prefix),
            ),
        };
        let available = uri.is_some_and(|uri| {
            let (local_c, uri_c) = (nul_terminated(local), nul_terminated(&uri));
            // SAFETY: both strings are NUL-terminated and outlive the call.
            unsafe {
                crate::libxml2::abi::exports_xslt_ext::xsltExtElementLookup(
                    tctxt,
                    local_c.as_ptr(),
                    uri_c.as_ptr(),
                )
            }
            .is_some()
        });
        Ok(XPathValue::Boolean(available))
    });

    // function-available() (functions.c xsltFunctionAvailableFunction): the
    // argument as a string, a QName looked up as xmlXPathFunctionLookupNS
    // would find a call to it: unprefixed, the core and XSLT functions;
    // prefixed, the context's functions, then the module registry.
    internal.register_function("function-available", |ctx, args| {
        let tctxt = ctx.func_lookup_data as *mut _xsltTransformContext;
        if args.len() != 1 {
            return Err(availability_error(
                tctxt,
                b"function-available() : expects one string arg\n",
            ));
        }
        let qname = args[0].as_string();
        let available = match split_qname2(&qname) {
            None => {
                ctx.functions.contains_key(qname.as_str())
                    || crate::libxml2::xml::xpath::functions::lookup_core_function(&qname).is_some()
            }
            Some((prefix, local)) => {
                match qname_prefix_uri(ctx, tctxt, "function-available", prefix) {
                    // An unbound prefix looks the local part up with no
                    // namespace, as xmlXPathFunctionLookupNS(name, NULL) does.
                    None => {
                        ctx.functions.contains_key(local)
                            || crate::libxml2::xml::xpath::functions::lookup_core_function(local)
                                .is_some()
                    }
                    Some(uri) => {
                        let (local_c, uri_c) = (nul_terminated(local), nul_terminated(&uri));
                        ctx.functions.contains_key(&format!("{{{uri}}}{local}"))
                        // SAFETY: both strings are NUL-terminated and
                        // outlive the calls; tctxt is NULL or live.
                        || (!tctxt.is_null()
                            && unsafe {
                                !crate::libxml2::xslt::extensions::xsltFindExtFunction(
                                    tctxt,
                                    local_c.as_ptr(),
                                    uri_c.as_ptr(),
                                )
                                .is_null()
                            })
                        || unsafe {
                            crate::libxml2::abi::exports_xslt_ext::xsltExtModuleFunctionLookup(
                                local_c.as_ptr(),
                                uri_c.as_ptr(),
                            )
                        }
                        .is_some()
                    }
                }
            }
        };
        Ok(XPathValue::Boolean(available))
    });

    // current() — returns the TRANSFORM context's current node (upstream
    // functions.c xsltCurrentFunction pushes `tctxt->node`). It is NOT the
    // XPath context node: inside a predicate the XPath context node is the
    // predicate's node, while `current()` keeps returning the node the
    // enclosing instruction was applied to. Using `ctx.context_node` made
    // `active[@pattern=current()/@id]` compare against the `active` node
    // (empty `@id`) instead of the matched pattern node, so ISO Schematron
    // phase selection silently deactivated every pattern.
    internal.register_function("current", |ctx, _args| {
        let tctxt = ctx.func_lookup_data as *mut _xsltTransformContext;
        let node = if tctxt.is_null() {
            ctx.context_node
        } else {
            (*tctxt).node
        };
        if node.is_null() {
            return Ok(XPathValue::NodeSet(NodeSet::new()));
        }
        let mut ns = NodeSet::new();
        ns.push(node);
        Ok(XPathValue::NodeSet(ns))
    });

    // ── EXSLT functions (§35) ────────────────────────────────────────────
    //
    // Upstream requires an explicit exsltRegisterAll() before EXSLT
    // functions become available; xsltproc calls it at startup. We mirror
    // that: copy the process-wide EXSLT registry into this context.
    // libexslt registers each module function under its namespace, so the
    // context gets them as `{uri}local`, the key a prefixed call resolves to
    // through the instruction's in-scope declarations.
    for (name, f) in crate::libxml2::exslt::iter_functions() {
        match name
            .split_once(':')
            .and_then(|(prefix, local)| Some((crate::libxml2::exslt::module_uri(prefix)?, local)))
        {
            Some((uri, local)) => internal.register_function(&format!("{{{uri}}}{local}"), f),
            None => internal.register_function(&name, f),
        }
    }
    // Register <func:function> definitions found in the stylesheet.
    crate::libxml2::exslt::functions::register_stylesheet_functions(
        internal,
        (*ctxt)
            .style
            .as_ref()
            .map_or(std::ptr::null_mut(), |s| s.doc),
    );

    // Extension functions: `prefix:local(...)` resolves the prefix against
    // the stylesheet's namespace declarations and dispatches to the
    // transform context's registered extension functions (upstream
    // XSLT_REGISTER_FUNCTION_LOOKUP -> xsltXPathFunctionLookup,
    // extensions.c). The C callback runs through the same synthesized
    // parser-context bridge used by xmlXPathRegisterFunc.
    internal.function_lookup = Some(Box::new(|ctx: &XPathContext, name: &str| {
        let (prefix, local) = name.split_once(':')?;
        let tctxt = ctx.func_lookup_data as *mut _xsltTransformContext;
        if tctxt.is_null() {
            return None;
        }
        // libxml2 2.9.14 xmlXPathCompOpEval (XPATH_OP_FUNCTION): the prefix
        // resolves through xmlXPathNsLookup, that is the evaluating
        // instruction's in-scope declarations (see with_in_scope_ns), then
        // the context's registered namespaces.
        let href_str = if prefix == "xml" {
            "http://www.w3.org/XML/1998/namespace".to_string()
        } else {
            ctx.namespaces.get(prefix)?.clone()
        };
        let local_c = crate::libxml2::xml::string::bytes_to_xmlstr(local.as_bytes());
        let href_c = crate::libxml2::xml::string::bytes_to_xmlstr(href_str.as_bytes());
        let mut fnptr = unsafe {
            crate::libxml2::xslt::extensions::xsltFindExtFunction(tctxt, local_c, href_c)
        };
        if fnptr.is_null() {
            // UPSTREAM-PARITY (functions.c xsltXPathFunctionLookup): when the
            // per-context registry misses, fall back to the process-wide
            // extension-module registry (extensions.c xsltExtModuleFunction
            // Lookup). php registers its php:function / php:functionString
            // dispatchers there at MINIT via xsltRegisterExtModuleFunction.
            if let Some(modfn) = unsafe {
                crate::libxml2::abi::exports_xslt_ext::xsltExtModuleFunctionLookup(local_c, href_c)
            } {
                fnptr = modfn as usize as *mut c_void;
            }
        }
        if !local_c.is_null() {
            crate::libxml2::abi::allocator::xmlFreeImpl(local_c as *mut c_void);
        }
        if !href_c.is_null() {
            crate::libxml2::abi::allocator::xmlFreeImpl(href_c as *mut c_void);
        }
        if fnptr.is_null() {
            return None;
        }
        // SAFETY: fnptr was stored by xsltRegisterExtFunction as the C
        // xmlXPathFunction callback.
        let f: Option<unsafe extern "C" fn(*mut c_void, c_int)> =
            unsafe { std::mem::transmute(fnptr) };
        let tctxt_addr = tctxt as usize;
        let local_owned = local.to_string();
        let href_owned = href_str.clone();
        Some(Box::new(
            move |_ctx: &mut XPathContext, args: &[XPathValue]| {
                let t = tctxt_addr as *mut _xsltTransformContext;
                let xpath_ctxt = unsafe { (*t).xpathCtxt };
                if xpath_ctxt.is_null() {
                    return Err("XSLT: null XPath context".to_string());
                }
                unsafe {
                    // The mirror bridge exposes an upstream-layout context
                    // (extra = transform context) to the C callback, which
                    // php's xsl handlers require (xsl_proxy_factory reads
                    // ctxt->context->extra directly).
                    crate::libxml2::abi::exports_xml2::call_xslt_ext_function(
                        f,
                        t,
                        xpath_ctxt,
                        &local_owned,
                        Some(&href_owned),
                        args,
                    )
                }
            },
        ))
    }));
}

/// The XSLT namespace, as `system-property()` compares it.
const XSLT_NAMESPACE_STR: &str = "http://www.w3.org/1999/XSL/Transform";

/// `xmlSplitQName2` over a string: the prefix and the rest when the name
/// has a colon that does not start it, else `None`.
fn split_qname2(qname: &str) -> Option<(&str, &str)> {
    if qname.starts_with(':') {
        return None;
    }
    qname.split_once(':')
}

/// The bytes of `s` with a terminating NUL, for the C-shaped registries.
fn nul_terminated(s: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(s.len() + 1);
    v.extend_from_slice(s.as_bytes());
    v.push(0);
    v
}

/// Report `msg` as xsltTransformError does, and the XPath error the
/// function sets (XPATH_INVALID_ARITY or XPATH_INVALID_TYPE), which ends
/// the evaluation with no result and no message of its own.
fn availability_error(tctxt: *mut _xsltTransformContext, msg: &[u8]) -> String {
    crate::libxml2::xslt::errors::transform_error_msg(tctxt, ptr::null_mut(), ptr::null_mut(), msg);
    crate::libxml2::abi::exports_xml2::XPATH_FAILED_SILENTLY.to_string()
}

/// The namespace of a QName argument's prefix, by `xmlXPathNsLookup`: the
/// xml prefix, then the evaluating instruction's in-scope declarations. An
/// unbound prefix is reported as functions.c does, and gives `None`.
fn qname_prefix_uri(
    ctx: &crate::libxml2::xml::xpath::context::XPathContext,
    tctxt: *mut _xsltTransformContext,
    fname: &str,
    prefix: &str,
) -> Option<String> {
    if prefix == "xml" {
        return Some("http://www.w3.org/XML/1998/namespace".to_string());
    }
    let uri = ctx.namespaces.get(prefix).cloned();
    if uri.is_none() {
        let msg = format!("{fname}() : prefix {prefix} is not bound\n");
        crate::libxml2::xslt::errors::transform_error_msg(
            tctxt,
            ptr::null_mut(),
            ptr::null_mut(),
            msg.as_bytes(),
        );
    }
    uri
}

/// `system-property('xsl:vendor')` under functions.c's DOCBOOK_XSL_HACK,
/// which libxslt builds with: "libxslt (SAXON 6.2 compatible)" in an
/// `xsl:variable` directly inside an `xsl:template` of a stylesheet whose
/// URL contains "chunk", else "libxslt".
///
/// # Safety
///
/// `tctxt` must be NULL or a live transform context.
unsafe fn docbook_vendor(tctxt: *mut _xsltTransformContext) -> &'static str {
    let named = |node: *mut _xmlNode, name: &[u8]| {
        !node.is_null()
            && !(*node).name.is_null()
            && std::ffi::CStr::from_ptr((*node).name.cast()).to_bytes() == name
    };
    if tctxt.is_null()
        || !named((*tctxt).inst, b"variable")
        || !named((*(*tctxt).inst).parent, b"template")
    {
        return "libxslt";
    }
    let style = (*tctxt).style;
    if style.is_null() || (*style).doc.is_null() || (*(*style).doc).URL.is_null() {
        return "libxslt";
    }
    let url = std::ffi::CStr::from_ptr((*(*style).doc).URL.cast()).to_bytes();
    if url.windows(5).any(|w| w == b"chunk") {
        "libxslt (SAXON 6.2 compatible)"
    } else {
        "libxslt"
    }
}

#[cfg(test)]
mod availability_tests;
#[cfg(test)]
mod cdata_tests;
#[cfg(test)]
mod doe_tests;

#[cfg(test)]
mod extension_tests;
#[cfg(test)]
mod output_tests;

#[cfg(test)]
mod sort_tests;
#[cfg(test)]
mod stream_tests;
#[cfg(test)]
mod variables_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr;

    #[test]
    /// Tests that `xsltNewTransformContext` returns NULL for a NULL style.
    ///
    /// # Safety
    ///
    /// - `xsltNewTransformContext` tolerates NULL arguments and returns NULL
    ///   without dereferencing them, so passing two null pointers is sound.
    fn test_new_context_null_style() {
        unsafe {
            assert!(xsltNewTransformContext(ptr::null_mut(), ptr::null_mut()).is_null());
        }
    }

    #[test]
    /// Tests that the context and result free functions tolerate NULL.
    ///
    /// # Safety
    ///
    /// - `xsltFreeTransformContext` and `xsltFreeTransformResult` check their
    ///   arguments for NULL and return early without dereferencing them.
    fn test_free_null() {
        unsafe {
            xsltFreeTransformContext(ptr::null_mut());
            xsltFreeTransformResult(ptr::null_mut());
        }
    }

    #[test]
    /// Tests that `xsltApplyStylesheet` returns NULL for NULL inputs.
    ///
    /// # Safety
    ///
    /// - `xsltApplyStylesheet` validates its arguments and returns NULL
    ///   without dereferencing the null style, document, and parameters.
    fn test_apply_stylesheet_null() {
        unsafe {
            assert!(
                xsltApplyStylesheet(ptr::null_mut(), ptr::null_mut(), ptr::null_mut()).is_null()
            );
        }
    }

    #[test]
    /// Tests a full transform with a simplified stylesheet, end to end.
    ///
    /// # Safety
    ///
    /// - `xsl` and `src` are NUL-terminated byte buffers that stay alive
    ///   while `xsltParseStylesheetMemory` and `xmlReadMemory` parse them;
    ///   `style` and `doc` are asserted non-NULL before use; `txt` and `len`
    ///   are live stack pointers passed to `xsltSaveResultToString`, and the
    ///   returned `txt` buffer is valid for `len` bytes when sliced via
    ///   `from_raw_parts` and is freed with `libc::free`; `result`, `doc`,
    ///   and `style` are freed once each after the last use.
    fn test_end_to_end_simplified_stylesheet() {
        unsafe {
            // A simplified stylesheet: a literal <html> element with an
            // implicit template matching "/" (and the required
            // xsl:version attribute).
            let xsl = b"<?xml version=\"1.0\"?><html xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xsl:version=\"1.0\"><body><p>Hello</p></body></html>\0";
            let style = crate::libxml2::xslt::stylesheet::xsltParseStylesheetMemory(
                xsl.as_ptr() as *const c_char,
                (xsl.len() - 1) as c_int,
                ptr::null(),
            );
            assert!(!style.is_null(), "stylesheett parse failed");

            // Source document.
            let src = b"<?xml version=\"1.0\"?><root><item>world</item></root>\0";
            let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                src.as_ptr() as *const c_char,
                (src.len() - 1) as c_int,
                ptr::null(),
                ptr::null(),
                0,
            );
            assert!(!doc.is_null());

            let result = xsltApplyStylesheet(style, doc, ptr::null_mut());
            assert!(!result.is_null(), "apply failed");

            // Serialize the result.
            let mut txt: *mut xmlChar = ptr::null_mut();
            let mut len: c_int = 0;
            let ret = crate::libxml2::xslt::serialization::xsltSaveResultToString(
                &mut txt, &mut len, result, style,
            );
            assert_eq!(ret, 0);
            assert!(!txt.is_null());
            let out = String::from_utf8_lossy(core::slice::from_raw_parts(txt, len as usize));
            assert!(
                out.contains("Hello"),
                "result should contain the literal text, got: {}",
                out
            );

            libc::free(txt as *mut libc::c_void);
            crate::libxml2::xml::tree::free_doc(result);
            crate::libxml2::xml::tree::free_doc(doc);
            crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
        }
    }

    /// Run `xsl` over `src` and serialize the result.
    ///
    /// # Safety
    ///
    /// - Each document is parsed from a live buffer, asserted non-NULL, and
    ///   freed once after its last use; the serialized buffer is copied
    ///   before it is freed.
    unsafe fn transform_text(xsl: &[u8], src: &[u8]) -> String {
        unsafe {
            let style = crate::libxml2::xslt::stylesheet::xsltParseStylesheetMemory(
                xsl.as_ptr() as *const c_char,
                xsl.len() as c_int,
                ptr::null(),
            );
            assert!(!style.is_null(), "stylesheet parse failed");
            let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                src.as_ptr() as *const c_char,
                src.len() as c_int,
                ptr::null(),
                ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            let result = xsltApplyStylesheet(style, doc, ptr::null_mut());
            assert!(!result.is_null(), "apply failed");
            let mut txt: *mut xmlChar = ptr::null_mut();
            let mut len: c_int = 0;
            let ret = crate::libxml2::xslt::serialization::xsltSaveResultToString(
                &mut txt, &mut len, result, style,
            );
            assert_eq!(ret, 0);
            let out = if txt.is_null() {
                String::new()
            } else {
                String::from_utf8_lossy(core::slice::from_raw_parts(txt, len as usize)).into_owned()
            };
            libc::free(txt as *mut libc::c_void);
            crate::libxml2::xml::tree::free_doc(result);
            crate::libxml2::xml::tree::free_doc(doc);
            crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
            out
        }
    }

    #[test]
    /// `xsl:sort` as libxslt (xsltDefaultSortFunction) orders, with the
    /// expected values from php8.5: NaN before every number, byte-wise text,
    /// ties in the original order (also under `descending`), `position()` in
    /// a key the node's index in the unsorted set, and a second key applied
    /// within the ties of the first.
    fn test_sort_matches_libxslt() {
        let src = b"<r><i>3</i><i>x</i><i>1</i><i></i><i>2</i><i>y</i><i>1</i><i>B</i><i>a</i><i>A</i><i>b</i></r>";
        let cases = [
            (
                "number",
                "ascending",
                "x@1,@2,y@3,B@4,a@5,A@6,b@7,1@8,1@9,2@10,3@11,",
            ),
            (
                "number",
                "descending",
                "3@1,2@2,1@3,1@4,x@5,@6,y@7,B@8,a@9,A@10,b@11,",
            ),
            (
                "text",
                "ascending",
                "@1,1@2,1@3,2@4,3@5,A@6,B@7,a@8,b@9,x@10,y@11,",
            ),
            (
                "text",
                "descending",
                "y@1,x@2,b@3,a@4,B@5,A@6,3@7,2@8,1@9,1@10,@11,",
            ),
        ];
        for (data_type, order, want) in cases {
            let xsl = format!(
                "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
                 <xsl:output method=\"text\"/><xsl:template match=\"/\">\
                 <xsl:for-each select=\"//i\"><xsl:sort select=\".\" data-type=\"{data_type}\" order=\"{order}\"/>\
                 <xsl:value-of select=\"concat(., '@', position(), ',')\"/></xsl:for-each>|\
                 <xsl:for-each select=\"//i\"><xsl:sort select=\"position() mod 3\" data-type=\"number\"/>\
                 <xsl:sort select=\".\"/><xsl:value-of select=\".\"/>,</xsl:for-each>\
                 </xsl:template></xsl:stylesheet>"
            );
            let got = unsafe { transform_text(xsl.as_bytes(), src) };
            assert_eq!(
                got,
                format!("{want}|1,a,y,,1,3,A,2,B,b,x,"),
                "{data_type} {order}"
            );
        }
    }

    #[test]
    /// Tests a full transform with an explicit template, end to end.
    ///
    /// # Safety
    ///
    /// - `xsl` and `src` are NUL-terminated byte buffers alive for the parse
    ///   calls; `style` and `doc` are asserted non-NULL before use; `txt` and
    ///   `len` are live stack pointers for `xsltSaveResultToString`, and the
    ///   returned `txt` buffer is valid for `len` bytes when sliced via
    ///   `from_raw_parts` and is freed with `libc::free`; `result`, `doc`,
    ///   and `style` are each freed exactly once after their last use.
    fn test_end_to_end_template_transform() {
        unsafe {
            // A normal stylesheet with an explicit template that emits
            // element and value-of.
            let xsl = b"<?xml version=\"1.0\"?>\n\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\n\
              <xsl:template match=\"/\">\n\
                <out><xsl:value-of select=\"/root/item\"/></out>\n\
              </xsl:template>\n\
            </xsl:stylesheet>\0";
            let style = crate::libxml2::xslt::stylesheet::xsltParseStylesheetMemory(
                xsl.as_ptr() as *const c_char,
                (xsl.len() - 1) as c_int,
                ptr::null(),
            );
            assert!(!style.is_null(), "stylesheet parse failed");

            let src = b"<?xml version=\"1.0\"?><root><item>world</item></root>\0";
            let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                src.as_ptr() as *const c_char,
                (src.len() - 1) as c_int,
                ptr::null(),
                ptr::null(),
                0,
            );
            assert!(!doc.is_null());

            let result = xsltApplyStylesheet(style, doc, ptr::null_mut());
            assert!(!result.is_null(), "apply failed");

            let mut txt: *mut xmlChar = ptr::null_mut();
            let mut len: c_int = 0;
            let ret = crate::libxml2::xslt::serialization::xsltSaveResultToString(
                &mut txt, &mut len, result, style,
            );
            assert_eq!(ret, 0);
            let out = String::from_utf8_lossy(core::slice::from_raw_parts(txt, len as usize));
            assert!(
                out.contains("world"),
                "result should contain the selected value, got: {}",
                out
            );

            libc::free(txt as *mut libc::c_void);
            crate::libxml2::xml::tree::free_doc(result);
            crate::libxml2::xml::tree::free_doc(doc);
            crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
        }
    }

    /// Helper: transform a source document with a stylesheet and return the
    /// serialized result.
    unsafe fn run_transform(xsl: &[u8], src: &[u8]) -> String {
        let style = crate::libxml2::xslt::stylesheet::xsltParseStylesheetMemory(
            xsl.as_ptr() as *const c_char,
            (xsl.len() - 1) as c_int,
            ptr::null(),
        );
        assert!(!style.is_null(), "stylesheet parse failed");
        let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
            src.as_ptr() as *const c_char,
            (src.len() - 1) as c_int,
            ptr::null(),
            ptr::null(),
            0,
        );
        assert!(!doc.is_null());
        let result = xsltApplyStylesheet(style, doc, ptr::null_mut());
        assert!(!result.is_null(), "apply failed");
        let mut txt: *mut xmlChar = ptr::null_mut();
        let mut len: c_int = 0;
        let ret = crate::libxml2::xslt::serialization::xsltSaveResultToString(
            &mut txt, &mut len, result, style,
        );
        assert_eq!(ret, 0);
        let out =
            String::from_utf8_lossy(core::slice::from_raw_parts(txt, len as usize)).into_owned();
        libc::free(txt as *mut libc::c_void);
        crate::libxml2::xml::tree::free_doc(result);
        crate::libxml2::xml::tree::free_doc(doc);
        crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
        out
    }

    #[test]
    /// Tests `xsl:for-each` over the selected nodes.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers that stay
    ///   alive for the whole `run_transform` call, which parses, transforms,
    ///   and serializes them and frees every created document before
    ///   returning.
    fn test_xslt_for_each() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <list><xsl:for-each select=\"/root/item\"><i><xsl:value-of select=\".\"/></i></xsl:for-each></list>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src =
                b"<?xml version=\"1.0\"?><root><item>a</item><item>b</item><item>c</item></root>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<i>a</i>"), "got: {}", out);
            assert!(out.contains("<i>b</i>"), "got: {}", out);
            assert!(out.contains("<i>c</i>"), "got: {}", out);
        }
    }

    #[test]
    /// Tests that the XPath 1.0 core function library is registered on the
    /// transform context.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_core_functions_in_value_of() {
        // UPSTREAM-PARITY: the transform context must register the XPath 1.0
        // core function library (count, string, substring, ...) so that
        // function calls in XPath expressions evaluate correctly. Before the
        // fix, every function call failed with an unknown-function error.
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <out>\
                  <cnt><xsl:value-of select=\"count(library/book)\"/></cnt>\
                  <sub><xsl:value-of select=\"substring('hello',1,2)\"/></sub>\
                  <str><xsl:value-of select=\"string(library/book[1]/title)\"/></str>\
                </out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?>\
            <library>\
              <book><title>Rust</title></book>\
              <book><title>XML</title></book>\
            </library>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<cnt>2</cnt>"), "count() wrong: {}", out);
            assert!(out.contains("<sub>he</sub>"), "substring() wrong: {}", out);
            assert!(out.contains("<str>Rust</str>"), "string() wrong: {}", out);
        }
    }

    #[test]
    /// position() and last() in a template are the node's place in the list
    /// xsl:apply-templates selected (sorted or not, or the built-in rule's
    /// children), named templates and xsl:for-each keep or set theirs, and a
    /// global is evaluated with a list of the root alone. Expected text from
    /// php8.5 (libxslt 1.1.39).
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which frees what it creates.
    fn test_xslt_context_position_and_size() {
        unsafe {
            let xsl = b"<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
<xsl:param name=\"up\" select=\"last()\"/>\
<xsl:variable name=\"g\" select=\"concat(position(), ':', last())\"/>\
<xsl:template match=\"/\"><xsl:value-of select=\"$up\"/>|<xsl:value-of select=\"$g\"/>|\
<xsl:value-of select=\"position()\"/>/<xsl:value-of select=\"last()\"/>|\
<xsl:apply-templates select=\"r/a\"><xsl:sort select=\"@n\"/></xsl:apply-templates>|\
<xsl:apply-templates select=\"r\"/>|\
<xsl:for-each select=\"r/*\"><xsl:value-of select=\"position()\"/><xsl:call-template name=\"t\"/></xsl:for-each>\
</xsl:template>\
<xsl:template match=\"a\">(<xsl:value-of select=\"@n\"/>:<xsl:value-of select=\"position()\"/>/<xsl:value-of select=\"last()\"/><xsl:call-template name=\"t\"/>)</xsl:template>\
<xsl:template match=\"b\">[b<xsl:value-of select=\"position()\"/>/<xsl:value-of select=\"last()\"/>]</xsl:template>\
<xsl:template match=\"r\"><xsl:apply-templates/></xsl:template>\
<xsl:template name=\"t\">~<xsl:value-of select=\"last()\"/></xsl:template>\
</xsl:stylesheet>\0";
            let src = b"<r><a n=\"3\"/><a n=\"1\"/><b/><a n=\"2\"/></r>\0";
            let out = run_transform(xsl, src);
            assert!(
                out.contains(
                    "1|1:1|1/1|(1:1/3~3)(2:2/3~3)(3:3/3~3)|(3:1/4~4)(1:2/4~4)[b3/4](2:4/4~4)|1~42~43~44~4"
                ),
                "position()/last() wrong: {out}"
            );
        }
    }

    /// The `__xmlRandom` draws of compiling `xsl` and of applying the result
    /// to `src`, on this thread.
    ///
    /// # Safety
    ///
    /// `xsl` and `src` are NUL-terminated buffers; everything created here is
    /// freed here.
    unsafe fn draws_of(xsl: &[u8], src: &[u8]) -> (u64, u64) {
        let read = |b: &[u8]| {
            crate::libxml2::abi::exports_xml2::xmlReadMemory(
                b.as_ptr() as *const c_char,
                (b.len() - 1) as c_int,
                ptr::null(),
                ptr::null(),
                0,
            )
        };
        let xsl_doc = read(xsl);
        let doc = read(src);
        assert!(!xsl_doc.is_null() && !doc.is_null());
        let (style, compile) = crate::libxml2::xml::dictionary::draws_in(|| {
            crate::libxml2::xslt::stylesheet::xsltParseStylesheetDoc(xsl_doc)
        });
        assert!(!style.is_null(), "stylesheet parse failed");
        let (result, transform) = crate::libxml2::xml::dictionary::draws_in(|| {
            xsltApplyStylesheet(style, doc, ptr::null_mut())
        });
        if !result.is_null() {
            crate::libxml2::xml::tree::free_doc(result);
        }
        crate::libxml2::xml::tree::free_doc(doc);
        crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
        (compile, transform)
    }

    #[test]
    /// Compiling and applying a stylesheet draw from `__xmlRandom` as often
    /// as libxslt 1.1.39 does over libxml2 2.9.14, each table it creates
    /// drawing once, so the hash tables created after it (the entities PHP
    /// lists in `DOMDocumentType::$entities`) come out in C's order. The
    /// counts are those of gdb on php8.5's `__xmlRandom`.
    ///
    /// # Safety
    ///
    /// - The buffers are NUL-terminated and outlive the calls; `draws_of`
    ///   and the parameter case free all they create.
    fn test_xslt_draws_as_libxslt_1_1_39() {
        unsafe {
            const HEAD: &str =
                r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform""#;
            let cases: [(String, &[u8], (u64, u64)); 4] = [
                // The dictionary and XPath context of the stylesheet; the
                // transform's dictionary, XPath context, extension elements
                // and global variables.
                (
                    format!(
                        r#"{HEAD}><xsl:template match="/"><o><xsl:value-of select="count(//*)"/></o></xsl:template></xsl:stylesheet>"#
                    ),
                    b"<r><a/></r>\0",
                    (2, 4),
                ),
                // A template matching a name: templatesHash.
                (
                    format!(
                        r#"{HEAD}><xsl:template match="r"><o><xsl:apply-templates/></o></xsl:template><xsl:template match="a"><i/></xsl:template><xsl:template match="text()"/></xsl:stylesheet>"#
                    ),
                    b"<r><a/></r>\0",
                    (3, 4),
                ),
                // cdataSection, stripSpaces, attributeSets; a key table.
                (
                    format!(
                        r#"{HEAD}><xsl:output method="xml" cdata-section-elements="c"/><xsl:strip-space elements="*"/><xsl:key name="k" match="a" use="@n"/><xsl:attribute-set name="s"><xsl:attribute name="x">1</xsl:attribute></xsl:attribute-set><xsl:param name="p" select="1"/><xsl:variable name="v" select="2"/><xsl:template match="/"><o xsl:use-attribute-sets="s"><c><xsl:value-of select="count(key('k', 1)) + $p + $v"/></c></o></xsl:template></xsl:stylesheet>"#
                    ),
                    b"<r><a n=\"1\"/> <a n=\"2\"/></r>\0",
                    (5, 5),
                ),
                // The functions module, by prefix and by func:function (its
                // style tables), and nsAliases; on the transform, the
                // function and the module's context data.
                (
                    format!(
                        r#"{HEAD} xmlns:func="http://exslt.org/functions" xmlns:my="urn:my" xmlns:al="urn:al" extension-element-prefixes="func"><xsl:namespace-alias stylesheet-prefix="al" result-prefix="xsl"/><func:function name="my:f"><func:result select="1"/></func:function><xsl:template match="/"><al:o/></xsl:template></xsl:stylesheet>"#
                    ),
                    b"<r/>\0",
                    (5, 6),
                ),
            ];
            for (xsl, src, want) in &cases {
                let mut xsl = xsl.clone().into_bytes();
                xsl.push(0);
                assert_eq!(
                    draws_of(&xsl, src),
                    *want,
                    "{}",
                    String::from_utf8_lossy(&xsl)
                );
            }

            // PHP's path: its own context, then a parameter, which creates
            // the global variables table the transform then reuses.
            let xsl = format!(
                r#"{HEAD}><xsl:param name="p"/><xsl:template match="/"><o><xsl:value-of select="$p"/></o></xsl:template></xsl:stylesheet>"#
            );
            let mut xsl = xsl.into_bytes();
            xsl.push(0);
            let xsl_doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                xsl.as_ptr() as *const c_char,
                (xsl.len() - 1) as c_int,
                ptr::null(),
                ptr::null(),
                0,
            );
            let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                c"<r/>".as_ptr(),
                4,
                ptr::null(),
                ptr::null(),
                0,
            );
            let style = crate::libxml2::xslt::stylesheet::xsltParseStylesheetDoc(xsl_doc);
            assert!(!style.is_null() && !doc.is_null());
            let (result, n) = crate::libxml2::xml::dictionary::draws_in(|| {
                let ctxt = xsltNewTransformContext(style, doc);
                crate::libxml2::abi::exports_xslt_vars::xsltQuoteOneUserParam(
                    ctxt,
                    c"p".as_ptr() as *const xmlChar,
                    c"v".as_ptr() as *const xmlChar,
                );
                let result = xsltApplyStylesheetUser(
                    style,
                    doc,
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null_mut(),
                    ctxt,
                );
                xsltFreeTransformContext(ctxt);
                result
            });
            assert_eq!(n, 4);
            assert!(!result.is_null());
            crate::libxml2::xml::tree::free_doc(result);
            crate::libxml2::xml::tree::free_doc(doc);
            crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
        }
    }

    #[test]
    /// Tests attribute value templates inside literal result element
    /// attributes.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_avt_in_literal_attribute() {
        // UPSTREAM-PARITY: literal result element attributes may contain
        // attribute value templates (XSLT 1.0 §7.6.2): {expr} is evaluated
        // and its string value substituted, {{ and }} are literal braces.
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <out>\
                  <xsl:for-each select=\"library/book\">\
                    <book id=\"{@id}\" label=\"{{literal}}\"/>\
                  </xsl:for-each>\
                </out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?>\
            <library>\
              <book id=\"b1\"/>\
              <book id=\"b2\"/>\
            </library>\0";
            let out = run_transform(xsl, src);
            assert!(
                out.contains("<book id=\"b1\" label=\"{literal}\""),
                "AVT not evaluated: {}",
                out
            );
            assert!(
                out.contains("<book id=\"b2\" label=\"{literal}\""),
                "AVT not evaluated: {}",
                out
            );
        }
    }

    #[test]
    /// Tests that `xsl:element` name is treated as an AVT.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_avt_in_xsl_element_name() {
        // UPSTREAM-PARITY: xsl:element/@name is an AVT.
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <out>\
                  <xsl:element name=\"el-{library/book/@id}\">text</xsl:element>\
                </out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?>\
            <library><book id=\"b1\"/></library>\0";
            let out = run_transform(xsl, src);
            assert!(
                out.contains("<el-b1>"),
                "xsl:element AVT not evaluated: {}",
                out
            );
        }
    }

    #[test]
    /// Tests that a variable with inline content is copied into a result tree
    /// fragment and stringifies to its full descendant text.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_variable_inline_content_rtf() {
        // UPSTREAM-PARITY: a variable with inline content is a result tree
        // fragment. Regression test: the inline content must be copied into
        // a context-owned RVT (not left pointing into the stylesheet doc,
        // which caused a double-free at teardown), and $var must stringify
        // to the full descendant text.
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:variable name=\"rtf\"><nums><n>3</n><n>7</n></nums></xsl:variable>\
              <xsl:template match=\"/\">\
                <out><v><xsl:value-of select=\"$rtf\"/></v></out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root/>\0";
            // Must complete without a double-free and produce the text.
            let out = run_transform(xsl, src);
            assert!(out.contains("<v>37</v>"), "RTF string-value wrong: {}", out);
        }
    }

    #[test]
    /// Tests `exsl:node-set` on a result tree fragment variable.
    ///
    /// # Safety
    ///
    /// - `exslt::register_all` runs before the transform; the `xsl` and `src`
    ///   byte slices are NUL-terminated buffers alive for the whole
    ///   `run_transform` call, which parses, transforms, and serializes them
    ///   and frees every created document before returning.
    fn test_xslt_exsl_node_set_on_rtf() {
        // UPSTREAM-PARITY: exsl:node-set($var) on an RTF variable yields a
        // node-set whose root is the RVT document node, so path navigation
        // and node-set functions work on it (§35).
        unsafe {
            crate::libxml2::exslt::register_all();
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:exsl=\"http://exslt.org/common\" xmlns:math=\"http://exslt.org/math\" extension-element-prefixes=\"exsl math\">\
              <xsl:variable name=\"rtf\"><nums><n>3</n><n>7</n><n>1</n><n>9</n></nums></xsl:variable>\
              <xsl:template match=\"/\">\
                <out>\
                  <max><xsl:value-of select=\"math:max(exsl:node-set($rtf)/nums/n)\"/></max>\
                  <cnt><xsl:value-of select=\"count(exsl:node-set($rtf)/nums/n)\"/></cnt>\
                </out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root/>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<max>9</max>"), "math:max wrong: {}", out);
            assert!(out.contains("<cnt>4</cnt>"), "count wrong: {}", out);
        }
    }

    #[test]
    /// Tests that `extension-element-prefixes` and `exclude-result-prefixes`
    /// namespaces are not copied into the result tree (XSLT 1.0 §14.1 / §7.1.3).
    ///
    /// Regression: the unprefixed forms on `xsl:stylesheet` were missed by the
    /// namespace check, so `xmlns:exsl` leaked into every serialized result.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call.
    fn test_xslt_extension_prefixes_excluded_from_result() {
        unsafe {
            crate::libxml2::exslt::register_all();
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:exsl=\"http://exslt.org/common\" extension-element-prefixes=\"exsl\">\
              <xsl:template match=\"/\">\
                <out><v><xsl:value-of select=\"count(exsl:node-set(/doc/b)/b)\"/></v></out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><doc><b>x</b></doc>\0";
            let out = run_transform(xsl, src);
            assert!(
                !out.contains("xmlns:exsl"),
                "extension-element-prefixes leaked: {}",
                out
            );

            let xsl2 = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xmlns:exsl=\"http://exslt.org/common\" exclude-result-prefixes=\"exsl\">\
              <xsl:template match=\"/\">\
                <out><v><xsl:value-of select=\"count(exsl:node-set(/doc/b)/b)\"/></v></out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let out2 = run_transform(xsl2, src);
            assert!(
                !out2.contains("xmlns:exsl"),
                "exclude-result-prefixes leaked: {}",
                out2
            );
        }
    }

    #[test]
    /// Literal result elements take their namespaces as libxslt 1.1.39
    /// does: declarations through xsltCopyNamespaceList, the element's own
    /// through xsltGetNamespace with `xsl:namespace-alias` applied (the
    /// first alias of a namespace wins), the template's inherited
    /// declarations on its first-level elements only, excluded and
    /// extension prefixes left out, and attribute value templates and
    /// attribute sets in the attributes. The expected outputs are
    /// php8.5's.
    fn test_xslt_literal_result_namespaces_as_libxslt() {
        const H: &str =
            r##"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform""##;
        const D: &str = "<?xml version=\"1.0\"?>\n";
        let cases: &[(String, &str)] = &[
            (
                format!(r##"{H} xmlns="urn:lit" xmlns:o="urn:out"><xsl:namespace-alias stylesheet-prefix="#default" result-prefix="o"/><xsl:template match="/"><r><c/></r></xsl:template></xsl:stylesheet>"##),
                r##"<r xmlns="urn:out" xmlns:o="urn:out"><c/></r>"##,
            ),
            (
                format!(r##"{H} xmlns:a="urn:a"><xsl:namespace-alias stylesheet-prefix="a" result-prefix="#default"/><xsl:template match="/"><a:r><a:c/></a:r></xsl:template></xsl:stylesheet>"##),
                "<r><c/></r>",
            ),
            (
                format!(r##"{H} xmlns:o="urn:out"><xsl:namespace-alias stylesheet-prefix="#default" result-prefix="o"/><xsl:template match="/"><r><c/></r></xsl:template></xsl:stylesheet>"##),
                r##"<o:r xmlns:o="urn:out"><o:c/></o:r>"##,
            ),
            (
                format!(r##"{H}><xsl:namespace-alias stylesheet-prefix="zz" result-prefix="o"/><xsl:template match="/"><r/></xsl:template></xsl:stylesheet>"##),
                "<r/>",
            ),
            (
                format!(r##"{H} xmlns:a="urn:a"><xsl:namespace-alias stylesheet-prefix="a" result-prefix="qq"/><xsl:template match="/"><a:r/></xsl:template></xsl:stylesheet>"##),
                r##"<a:r xmlns:a="urn:a"/>"##,
            ),
            (
                format!(r##"{H} xmlns:a="urn:a" xmlns:o="urn:out"><xsl:namespace-alias stylesheet-prefix="a" result-prefix="o"/><xsl:template match="/"><a:r a:x="1"><a:c/></a:r></xsl:template></xsl:stylesheet>"##),
                r##"<a:r xmlns:a="urn:out" xmlns:o="urn:out" a:x="1"><a:c/></a:r>"##,
            ),
            (
                format!(r##"{H} xmlns:x="urn:x"><xsl:template match="/"><o x:a="1" b="{{1+1}}" xsl:exclude-result-prefixes="x"><p x:c="2"/></o></xsl:template></xsl:stylesheet>"##),
                r##"<o xmlns:x="urn:x" x:a="1" b="2"><p x:c="2"/></o>"##,
            ),
            (
                format!(r##"{H}><xsl:attribute-set name="s"><xsl:attribute name="y">2</xsl:attribute></xsl:attribute-set><xsl:template match="/"><o xsl:use-attribute-sets="s" z="3"/></xsl:template></xsl:stylesheet>"##),
                r##"<o y="2" z="3"/>"##,
            ),
            (
                format!(r##"{H} xmlns:x="urn:x"><xsl:template match="/"><x:o x:a="1" xmlns:q="urn:q" q:b="2"/></xsl:template></xsl:stylesheet>"##),
                r##"<x:o xmlns:q="urn:q" xmlns:x="urn:x" x:a="1" q:b="2"/>"##,
            ),
            (
                format!(r##"{H}><xsl:template match="/"><o xsl:exclude-result-prefixes="x" xmlns:x="urn:x"><p/></o></xsl:template></xsl:stylesheet>"##),
                r##"<o xmlns:x="urn:x"><p/></o>"##,
            ),
            (
                format!(r##"{H} xmlns:x="urn:x" xmlns:y="urn:y" exclude-result-prefixes="x"><xsl:template match="/"><o><p x:a="1"/></o></xsl:template></xsl:stylesheet>"##),
                r##"<o xmlns:y="urn:y"><p xmlns:x="urn:x" x:a="1"/></o>"##,
            ),
            (
                format!(r##"{H} xmlns:x="urn:x"><xsl:template match="/"><xsl:if test="1"><o/></xsl:if><xsl:for-each select="*"><f/></xsl:for-each></xsl:template></xsl:stylesheet>"##),
                "<o/><f/>",
            ),
            (
                format!(r##"{H}><xsl:template match="/"><o xmlns="urn:d"><p xmlns=""/><q/></o></xsl:template></xsl:stylesheet>"##),
                r##"<o xmlns="urn:d"><p xmlns=""/><q/></o>"##,
            ),
            (
                format!(r##"{H} xmlns:exsl="http://exslt.org/common" extension-element-prefixes="exsl"><xsl:template match="/"><o/></xsl:template></xsl:stylesheet>"##),
                "<o/>",
            ),
            (
                format!(r##"{H} xmlns="urn:d" exclude-result-prefixes="#default"><xsl:template match="/"><o/></xsl:template></xsl:stylesheet>"##),
                r##"<o xmlns="urn:d"/>"##,
            ),
            (
                format!(r##"{H} exclude-result-prefixes="nope"><xsl:template match="/"><o/></xsl:template></xsl:stylesheet>"##),
                "<o/>",
            ),
            (
                format!(r##"{H} xmlns:a="urn:a" xmlns:b="urn:b" xmlns:c="urn:c"><xsl:namespace-alias stylesheet-prefix="a" result-prefix="b"/><xsl:namespace-alias stylesheet-prefix="a" result-prefix="c"/><xsl:template match="/"><a:o/></xsl:template></xsl:stylesheet>"##),
                r##"<a:o xmlns:a="urn:b" xmlns:b="urn:b" xmlns:c="urn:c"/>"##,
            ),
            (
                format!(r##"{H} xmlns:x="urn:x"><xsl:template match="/"><xsl:call-template name="n"/></xsl:template><xsl:template name="n"><n x:b="{{1+2}}"/></xsl:template></xsl:stylesheet>"##),
                r##"<n xmlns:x="urn:x" x:b="3"/>"##,
            ),
            (
                r##"<o xsl:version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:x="urn:x" x:a="{1+1}"><xsl:value-of select="1"/></o>"##.to_string(),
                r##"<o xmlns:x="urn:x" x:a="2">1</o>"##,
            ),
        ];
        crate::libxml2::exslt::register_all();
        for (i, (xsl, want)) in cases.iter().enumerate() {
            // SAFETY: both buffers outlive the call, which frees every
            // document it creates.
            let got = unsafe { transform_text(xsl.as_bytes(), b"<x><y/></x>") };
            assert_eq!(got, format!("{D}{want}\n"), "case {i}: {xsl}");
        }
    }

    #[test]
    /// A prefixed XPath name resolves through the evaluating element's
    /// in-scope declarations, as libxslt 1.1.39's comp->nsList: the
    /// instruction's for a select or test, the literal element's for an
    /// attribute value template, the xsl:sort, xsl:key or global
    /// xsl:variable element's for theirs, and nothing an earlier sibling or
    /// a caller declared. EXSLT functions are found by namespace, through
    /// any prefix. The expected outputs are php8.5's; a `None` is a
    /// transformation that fails.
    fn test_xslt_xpath_namespaces_are_the_elements_in_scope_ones() {
        const H: &str =
            r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform""#;
        const S: &str = r#"xmlns:s="http://exslt.org/strings""#;
        let src = br#"<r><i n="3">ab</i><i n="5">ba</i><i n="1">ca</i></r>"#;
        let cases: &[(String, Option<&str>)] = &[
            (
                format!(
                    r#"{H} {S}><xsl:template match="/"><o><xsl:value-of select="s:padding(3, 'g')"/></o></xsl:template></xsl:stylesheet>"#
                ),
                Some(r#"<o xmlns:s="http://exslt.org/strings">ggg</o>"#),
            ),
            (
                format!(
                    r#"{H}><xsl:template match="/"><o><xsl:value-of select="str:padding(3, 'g')"/></o></xsl:template></xsl:stylesheet>"#
                ),
                None,
            ),
            (
                format!(
                    r#"{H} xmlns:str="urn:other"><xsl:template match="/"><o><xsl:value-of select="str:padding(3, 'g')"/></o></xsl:template></xsl:stylesheet>"#
                ),
                None,
            ),
            (
                format!(
                    r#"{H}><xsl:template match="/"><o><xsl:value-of {S} select="s:padding(3, 'g')"/>-<xsl:value-of select="s:padding(3, 'g')"/></o></xsl:template></xsl:stylesheet>"#
                ),
                None,
            ),
            (
                format!(
                    r#"{H}><xsl:key {S} name="k" match="i" use="s:padding(1, .)"/><xsl:variable {S} name="g" select="s:padding(3, 'g')"/><xsl:template match="/"><o><xsl:value-of select="$g"/>:<xsl:value-of select="count(key('k', 'b'))"/>:<xsl:for-each select="r/i"><xsl:sort {S} select="s:padding(1, substring(., 2))"/><xsl:value-of select="."/></xsl:for-each></o></xsl:template></xsl:stylesheet>"#
                ),
                Some("<o>ggg:1:bacaab</o>"),
            ),
            (
                format!(
                    r#"{H}><xsl:template match="/"><o {S} a="{{s:padding(2, 'a')}}"/></xsl:template></xsl:stylesheet>"#
                ),
                Some(r#"<o xmlns:s="http://exslt.org/strings" a="aa"/>"#),
            ),
            (
                format!(
                    r#"{H} xmlns:m="http://exslt.org/math" xmlns:e="http://exslt.org/common"><xsl:template match="/"><o><xsl:value-of select="m:max(r/i/@n)"/>,<xsl:value-of select="e:object-type(1)"/></o></xsl:template></xsl:stylesheet>"#
                ),
                Some(
                    r#"<o xmlns:m="http://exslt.org/math" xmlns:e="http://exslt.org/common">5,number</o>"#,
                ),
            ),
        ];
        crate::libxml2::exslt::register_all();
        for (i, (xsl, want)) in cases.iter().enumerate() {
            // SAFETY: both buffers outlive the calls; every document made
            // here is freed once, after its last use.
            let got = unsafe {
                let style = crate::libxml2::xslt::stylesheet::xsltParseStylesheetMemory(
                    xsl.as_ptr() as *const c_char,
                    xsl.len() as c_int,
                    ptr::null(),
                );
                assert!(!style.is_null(), "case {i}: stylesheet parse failed");
                let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                    src.as_ptr() as *const c_char,
                    src.len() as c_int,
                    ptr::null(),
                    ptr::null(),
                    0,
                );
                assert!(!doc.is_null());
                let result = xsltApplyStylesheet(style, doc, ptr::null_mut());
                let out = if result.is_null() {
                    None
                } else {
                    let mut txt: *mut xmlChar = ptr::null_mut();
                    let mut len: c_int = 0;
                    crate::libxml2::xslt::serialization::xsltSaveResultToString(
                        &mut txt, &mut len, result, style,
                    );
                    let s = String::from_utf8_lossy(core::slice::from_raw_parts(txt, len as usize))
                        .into_owned();
                    libc::free(txt as *mut libc::c_void);
                    crate::libxml2::xml::tree::free_doc(result);
                    Some(s)
                };
                crate::libxml2::xml::tree::free_doc(doc);
                crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
                out
            };
            let want = want.map(|w| format!("<?xml version=\"1.0\"?>\n{w}\n"));
            assert_eq!(got, want, "case {i}: {xsl}");
        }
    }

    #[test]
    /// Tests that `xsl:if` accepts a node-set `test` expression.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_if_node_set_test() {
        // UPSTREAM-PARITY: xsl:if/@test may be a node-set (XPath boolean
        // conversion §4.3). Regression: the transform read only boolval,
        // which is 0 for node-set objects, so test="author" was always
        // false.
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <out>\
                  <xsl:for-each select=\"library/book\">\
                    <b><xsl:if test=\"author\">A</xsl:if><xsl:if test=\"missing\">M</xsl:if></b>\
                  </xsl:for-each>\
                </out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?>\
            <library><book><author>x</author></book><book/></library>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<b>A</b>"), "node-set test false: {}", out);
            assert!(out.contains("<b/>"), "missing-node test true: {}", out);
        }
    }

    #[test]
    /// Tests that attribute string values are used by `string` and
    /// predicates.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_attribute_string_value() {
        // UPSTREAM-PARITY: string(@attr) / @attr='x' predicates use the
        // attribute's string value. Regression: node_string_value treated
        // type 13 (XML_HTML_DOCUMENT_NODE) as attribute and returned empty
        // for real attributes (type 2).
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <out>\
                  <x><xsl:value-of select=\"string(library/book[1]/@id)\"/></x>\
                  <y><xsl:value-of select=\"count(library/book[@id='b2'])\"/></y>\
                </out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?>\
            <library><book id=\"b1\"/><book id=\"b2\"/></library>\0";
            let out = run_transform(xsl, src);
            assert!(
                out.contains("<x>b1</x>"),
                "attr string-value wrong: {}",
                out
            );
            assert!(out.contains("<y>1</y>"), "attr predicate wrong: {}", out);
        }
    }

    #[test]
    /// Tests `xsl:sort` with descending order.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_sort_descending() {
        // UPSTREAM-PARITY: xsl:sort with order="descending" inverts the
        // comparison. Regression: the sort was never compiled (null style)
        // and the sort key evaluated against the wrong context node.
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <out>\
                  <xsl:for-each select=\"library/book\">\
                    <xsl:sort select=\"title\" order=\"descending\"/>\
                    <i><xsl:value-of select=\"title\"/></i>\
                  </xsl:for-each>\
                </out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?>\
            <library><book><title>Alpha</title></book><book><title>Gamma</title></book><book><title>Beta</title></book></library>\0";
            let out = run_transform(xsl, src);
            let gamma = out.find("<i>Gamma</i>").unwrap();
            let beta = out.find("<i>Beta</i>").unwrap();
            let alpha = out.find("<i>Alpha</i>").unwrap();
            assert!(gamma < beta && beta < alpha, "not descending: {}", out);
        }
    }

    #[test]
    /// Tests the `key` function through the stylesheet key tables.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_key_function() {
        // UPSTREAM-PARITY: key(name, value) resolves through the key tables
        // built from xsl:key definitions.
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:key name=\"byAuthor\" match=\"book\" use=\"author\"/>\
              <xsl:template match=\"/\">\
                <out><k><xsl:value-of select=\"key('byAuthor', 'Smith')/title\"/></k></out>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?>\
            <library><book><title>A</title><author>Smith</author></book><book><title>B</title><author>Jones</author></book></library>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<k>A</k>"), "key() wrong: {}", out);
        }
    }

    #[test]
    /// Tests `xsl:call-template` with `xsl:with-param` and `xsl:param`
    /// defaults.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_call_template_with_params() {
        // UPSTREAM-PARITY: xsl:with-param values are visible to $name inside
        // the called template; xsl:param defaults apply when no value is
        // passed. Regression: with-params were never registered in the XPath
        // variable hash.
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <out>\
                  <xsl:call-template name=\"greet\">\
                    <xsl:with-param name=\"who\" select=\"'World'\"/>\
                  </xsl:call-template>\
                </out>\
              </xsl:template>\
              <xsl:template name=\"greet\">\
                <xsl:param name=\"who\" select=\"'nobody'\"/>\
                <g>Hello <xsl:value-of select=\"$who\"/>!</g>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root/>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("Hello World"), "with-param lost: {}", out);
        }
    }

    #[test]
    /// The html output method as libxslt 1.1.39 on libxml2 2.9.14 writes
    /// it (php8.5's XSLTProcessor::transformToXml): htmlSetMetaEncoding
    /// adds a `<meta http-equiv="Content-Type">` first in the head, and
    /// htmlDocContentDumpFormatOutput puts block elements on their own
    /// lines.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_html_method_meta_charset() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:output method=\"html\" indent=\"yes\"/>\
              <xsl:template match=\"/\">\
                <html><head><title>T</title></head><body><p>x</p></body></html>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root/>\0";
            assert_eq!(
                run_transform(xsl, src),
                "<html>\n<head>\n<meta http-equiv=\"Content-Type\" content=\"text/html; charset=UTF-8\">\n<title>T</title>\n</head>\n<body><p>x</p></body>\n</html>\n"
            );
        }
    }

    #[test]
    /// Tests `xsl:if` with string equality tests.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_if() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <xsl:if test=\"/root/item = 'yes'\"><yes/></xsl:if>\
                <xsl:if test=\"/root/item = 'no'\"><no/></xsl:if>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root><item>yes</item></root>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<yes/>"), "got: {}", out);
            assert!(!out.contains("<no/>"), "got: {}", out);
        }
    }

    #[test]
    /// Tests `xsl:choose` with `xsl:when` and `xsl:otherwise` branches.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_choose() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <xsl:choose>\
                  <xsl:when test=\"/root/item = 'a'\"><chosen>a</chosen></xsl:when>\
                  <xsl:when test=\"/root/item = 'b'\"><chosen>b</chosen></xsl:when>\
                  <xsl:otherwise><chosen>other</chosen></xsl:otherwise>\
                </xsl:choose>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root><item>b</item></root>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<chosen>b</chosen>"), "got: {}", out);
        }
    }

    #[test]
    /// Tests variables and `xsl:call-template` together.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_variable_and_call_template() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:variable name=\"greeting\" select=\"'Hello'\"/>\
              <xsl:template match=\"/\">\
                <xsl:call-template name=\"say\"/>\
              </xsl:template>\
              <xsl:template name=\"say\">\
                <msg><xsl:value-of select=\"$greeting\"/> <xsl:value-of select=\"/root/name\"/></msg>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root><name>World</name></root>\0";
            let out = run_transform(xsl, src);
            // UPSTREAM-PARITY: the whitespace-only text node between the two
            // xsl:value-of instructions is stripped at stylesheet
            // preprocessing, exactly as upstream libxslt does; preserving it
            // requires an explicit <xsl:text> </xsl:text>.
            assert!(out.contains("HelloWorld"), "got: {}", out);
        }
    }

    #[test]
    /// Tests that `xsl:text` preserves whitespace verbatim.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_text_preserves_whitespace() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <msg><xsl:value-of select=\"'Hello'\"/><xsl:text> </xsl:text><xsl:value-of select=\"/root/name\"/></msg>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root><name>World</name></root>\0";
            let out = run_transform(xsl, src);
            // UPSTREAM-PARITY: xsl:text content is preserved verbatim.
            assert!(out.contains("Hello World"), "got: {}", out);
        }
    }

    #[test]
    /// Tests `xsl:element` and `xsl:attribute` construction.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_element_and_attribute() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <xsl:element name=\"custom\">\
                  <xsl:attribute name=\"attr\">value</xsl:attribute>\
                  <xsl:value-of select=\"/root/item\"/>\
                </xsl:element>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root><item>data</item></root>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("custom"), "got: {}", out);
            assert!(out.contains("attr=\"value\""), "got: {}", out);
            assert!(out.contains("data"), "got: {}", out);
        }
    }

    #[test]
    /// Tests `xsl:apply-templates` with a `select` expression.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_apply_templates_with_select() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <out><xsl:apply-templates select=\"/root/item\"/></out>\
              </xsl:template>\
              <xsl:template match=\"item\"><item><xsl:value-of select=\".\"/></item></xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root><item>alpha</item><item>beta</item></root>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<item>alpha</item>"), "got: {}", out);
            assert!(out.contains("<item>beta</item>"), "got: {}", out);
        }
    }

    #[test]
    /// An `xsl:template match` pattern with PREDICATES must only match nodes
    /// whose predicates hold. Template selection used to call
    /// `xsltTestPattern` with a NULL transform context, and the matcher
    /// conservatively treated every predicate as satisfied — so `match="*[@hit]"`
    /// captured every element.
    fn test_xslt_match_pattern_predicates_are_honored() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\"><out><xsl:apply-templates/></out></xsl:template>\
              <xsl:template match=\"node()\"><xsl:copy><xsl:copy-of select=\"@*\"/><xsl:apply-templates/></xsl:copy></xsl:template>\
              <xsl:template match=\"*[@hit]\">HIT</xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><a><b hit=\"1\"/><c/></a>\0";
            let out = run_transform(xsl, src);
            assert!(
                out.contains("HIT"),
                "the matching element is replaced: {out}"
            );
            assert!(
                !out.contains("<b"),
                "a failing predicate must not match: {out}"
            );
            assert!(
                out.contains("<a>") && out.contains("<c"),
                "the non-matching elements are copied: {out}"
            );
        }
    }

    #[test]
    /// `xsl:copy-of select="@*"` must copy the selected ATTRIBUTE nodes onto
    /// the current result element. `copy_node_deep` had no attribute arm, so
    /// every attribute was silently dropped.
    fn test_xslt_copy_of_copies_attributes() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\"><out><xsl:apply-templates/></out></xsl:template>\
              <xsl:template match=\"*\"><xsl:copy><xsl:copy-of select=\"@*\"/><xsl:apply-templates/></xsl:copy></xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><a x=\"1\" y=\"2\"><b z=\"3\"/></a>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("x=\"1\""), "attribute x copied: {out}");
            assert!(out.contains("y=\"2\""), "attribute y copied: {out}");
            assert!(out.contains("z=\"3\""), "attribute z copied: {out}");
        }
    }

    #[test]
    /// `xsl:apply-templates` collects its `xsl:with-param` list ONCE and reuses
    /// it for every selected node. `xsltPushVariable` rewires `(*var).next` into
    /// the variable-stack chain, so walking that list while pushing both loses
    /// parameters and can form a cycle (`p.next == p`) that never terminates —
    /// the `iso_abstract_expand.xsl` hang. The list is snapshotted before the
    /// first push.
    fn test_xslt_with_param_list_survives_repeated_apply() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\"><out><xsl:apply-templates select=\"r/a|r/b\">\
                <xsl:with-param name=\"p\" select=\"'V'\"/>\
              </xsl:apply-templates></out></xsl:template>\
              <xsl:template match=\"a|b\"><xsl:param name=\"p\"/><n><xsl:value-of select=\"$p\"/></n></xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><r><a/><b/></r>\0";
            let out = run_transform(xsl, src);
            assert_eq!(
                out.matches("<n>V</n>").count(),
                2,
                "both nodes see the param: {out}"
            );
        }
    }

    #[test]
    /// An inner parameter binding of the same name must SHADOW the outer one
    /// and, on pop, restore it rather than deleting the name. Recursive
    /// templates (e.g. `iso_abstract_expand.xsl`) re-bind `$caller` on every
    /// call; deleting on pop made the outer `$caller` undefined for the next
    /// iteration.
    fn test_xslt_with_param_shadowing_is_restored() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\"><out><xsl:apply-templates select=\"r\"/></out></xsl:template>\
              <xsl:template match=\"r\"><xsl:call-template name=\"outer\">\
                <xsl:with-param name=\"p\" select=\"'outer'\"/>\
              </xsl:call-template></xsl:template>\
              <xsl:template name=\"outer\"><xsl:param name=\"p\"/>\
                <one><xsl:value-of select=\"$p\"/></one>\
                <xsl:call-template name=\"inner\"><xsl:with-param name=\"p\" select=\"'inner'\"/></xsl:call-template>\
                <two><xsl:value-of select=\"$p\"/></two>\
              </xsl:template>\
              <xsl:template name=\"inner\"><xsl:param name=\"p\"/><mid><xsl:value-of select=\"$p\"/></mid></xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><r/>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<one>outer</one>"), "outer value: {out}");
            assert!(out.contains("<mid>inner</mid>"), "inner shadow: {out}");
            assert!(
                out.contains("<two>outer</two>"),
                "outer value restored after the inner call: {out}"
            );
        }
    }

    #[test]
    /// Tests `xsl:text`, `xsl:comment`, and `xsl:processing-instruction`
    /// output.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_text_and_comment_and_pi() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <xsl:text>plain</xsl:text>\
                <xsl:comment>a comment</xsl:comment>\
                <xsl:processing-instruction name=\"target\">pi-data</xsl:processing-instruction>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root/>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("plain"), "got: {}", out);
            assert!(out.contains("<!--a comment-->"), "got: {}", out);
            assert!(out.contains("<?target pi-data?>"), "got: {}", out);
        }
    }

    #[test]
    /// Tests `xsl:copy-of` for node sets and literal strings.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_copy_and_copy_of() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <xsl:copy-of select=\"/root/item\"/>\
                <xsl:copy-of select=\"'literal'\"/>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root><item>copied</item></root>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<item>copied</item>"), "got: {}", out);
            assert!(out.contains("literal"), "got: {}", out);
        }
    }

    #[test]
    /// Tests `xsl:number` with explicit values and formats.
    ///
    /// # Safety
    ///
    /// - The `xsl` and `src` byte slices are NUL-terminated buffers alive for
    ///   the whole `run_transform` call, which parses, transforms, and
    ///   serializes them and frees every created document before returning.
    fn test_xslt_number() {
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\
              <xsl:template match=\"/\">\
                <n><xsl:number value=\"42\"/></n>\
                <r><xsl:number value=\"9\" format=\"I\"/></r>\
              </xsl:template>\
            </xsl:stylesheet>\0";
            let src = b"<?xml version=\"1.0\"?><root/>\0";
            let out = run_transform(xsl, src);
            assert!(out.contains("<n>42</n>"), "got: {}", out);
            assert!(out.contains("<r>IX</r>"), "got: {}", out);
        }
    }

    /// xsl:sort with many equal keys over a 32 KB feed: libxslt's sort is
    /// stable and each row reads its own node. php8.5's output is the 120
    /// of 181 items with n < 60, stable-sorted by n, 8918 bytes; the build before
    /// the libxslt sort port repeated rows (`100#100` four times) there.
    #[test]
    fn test_sort_many_equal_keys_matches_libxslt() {
        let mut src = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rss><channel>\n".to_vec();
        let mut ids = Vec::new();
        let mut i = 0usize;
        while src.len() < 32 * 1024 {
            src.extend_from_slice(
                format!(
                    "<item id=\"{i}\"><title>Item {i} &amp; more</title><link>http://example.com/{i}</link>\
                     <description><![CDATA[Some <b>text</b> number {i}]]> and caf\u{e9} tail</description><n>{}</n></item>\n",
                    i % 97
                )
                .as_bytes(),
            );
            ids.push(i);
            i += 1;
        }
        src.extend_from_slice(b"</channel></rss>\n");
        let xsl = br#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform"><xsl:output method="html"/><xsl:template match="/"><table><xsl:for-each select="//item[n &lt; 60]"><xsl:sort select="n" data-type="number"/><tr><td><xsl:value-of select="title"/></td><td><xsl:value-of select="concat(link, '#', @id)"/></td></tr></xsl:for-each></table></xsl:template></xsl:stylesheet>"#;
        let mut rows: Vec<usize> = ids.into_iter().filter(|i| i % 97 < 60).collect();
        rows.sort_by_key(|i| i % 97);
        let mut want = String::from("<table>\n");
        for i in &rows {
            want.push_str(&format!(
                "<tr>\n<td>Item {i} &amp; more</td>\n<td>http://example.com/{i}#{i}</td>\n</tr>\n"
            ));
        }
        want.push_str("</table>\n");
        assert_eq!(rows.len(), 120);
        assert_eq!(want.len(), 8918);
        let got = unsafe { transform_text(xsl, &src) };
        assert_eq!(got, want);
    }
}
