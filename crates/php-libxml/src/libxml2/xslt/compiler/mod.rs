// Derived from libxslt 1.1.45 xslt.c, preproc.c and imports.c, through libxml-rs 0.1.0-alpha.60 src/xslt/compiler/mod.rs. Similarity metric to original: 20%
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT stylesheet compilation (§32, §85 Phase 8).
//!
//! # Upstream contract
//!
//! Parity target: upstream libxslt `xslt.c` + `preproc.c` (1.1.45;
//! `SRC-LIBXSLT-1.1.42-XSLT-C` and `SRC-LIBXSLT-1.1.42-PREPROC-C` under
//! oracle/historical/src/libxslt-1.1.42/). The subsystem census maps this
//! module to the xslt-lifecycle, xslt-compilation, xslt-includes,
//! xslt-priorities, xslt-sorting, xslt-whitespace, xslt-transform-ctxt,
//! xslt-global-state and xslt-exports subsystems.
//!
//! # Conceptual behavior
//!
//! `xsltParseStylesheetProcess`-style pipeline: preprocess the tree
//! (merge adjacent text runs, strip whitespace-only runs, drop comments
//! and PIs — `xsltParsePreprocessStylesheetTree`, xslt.c 1.1.45), detect
//! normal vs simplified stylesheets, compile top-level elements in import
//! order, and finish with the output definition, decimal formats, and
//! strip/preserve rules. Compilation errors are reported through
//! `xsltTransformError` with a compilation-error context line.
//!
//! # Ownership & safety invariants
//!
//! `compile` takes ownership of the stylesheet document: it is stored in
//! `style->doc` and freed by `xsltFreeStylesheet` (R-000103: instruction
//! content nodes belong to this document and must never be freed by the
//! template/key/attribute-set free paths). Compiled definitions hold
//! borrowed pointers into the stylesheet document (`inst`) plus
//! heap-duplicated strings. On failure the stylesheet is freed; `style`
//! must be a zero-initialized `_xsltStylesheet` (per-ABI layout,
//! R-000140).
//!
//! # Historical quirks & epochs
//!
//! E-008 (atlas/SEMANTIC_EPOCHS.md): xsltproc compilation+transform output
//! is byte-identical from libxslt 1.1.26 (2009) through 1.1.45, so the
//! compile-time decisions (import precedence, template priority, whitespace
//! stripping) are frozen behavior since 2009. R-000109 fixed the RTF
//! variable double-free whose root cause was a compile-time choice
//! (`var->tree = inst->children`); R-000140 fixed the eight Rust
//! `_xslt*` ABI mirrors this module writes through.
//!
//! # Deliberate oddities
//!
//! - Simplified stylesheet support: a non-XSLT root element is wrapped in
//!   an implicit `xsl:template match="/"` (upstream `literal_result`
//!   flag), an intentional compatibility feature.
//! - The preprocess pass is performed even for non-stylesheet roots
//!   (guarded by `is_stylesheet`) to match upstream tree shaping.
//!
//! # Proving courts
//!
//! XSLT, CLI-XSLTPROC (compilation corpus), EXSLT, ORACLE-IDENTITY,
//! PREPROCESSOR-SURFACE, BUILD-CONFIG-SCRIPT, plus the in-crate `cargo
//! test` suites.
//!
//! # Tempting simplifications that would break parity
//!
//! - Skipping the tree preprocess (whitespace merging) breaks literal
//!   text output of stylesheets (upstream xslt.c does it unconditionally).
//! - Sorting templates with a plain sort instead of the insertion-by-
//!   priority-with-import-depth-tiebreak breaks XSLT 1.0 conflict
//!   resolution (see templates module).
//! - Freeing `inst`-derived content at compile time reintroduces the
//!   R-000109/R-000103 double-free; stylesheet-document ownership must be
//!   honored.
//! - Reusing upstream precedence constants without the candidate layout
//!   (`position` carrying import depth) breaks apply-imports (R-000158
//!   lesson on deferred state).
//!
//! Walks the parsed stylesheet document and produces the compiled
//! representation: templates, keys, variables, parameters, attribute
//! sets, namespace aliases, decimal formats, strip/preserve-space rules,
//! and output settings.
//!
//! # UPSTREAM-PARITY
//!
//! Upstream libxslt (xslt.c) compilation phases:
//!
//! 1. `xsltParseStylesheetDoc` → checks the root element:
//!    - `xsl:stylesheet` / `xsl:transform` — normal stylesheet
//!    - otherwise — simplified stylesheet (literal result element with
//!      an implicit `<xsl:template match="/">`)
//! 2. Process `xsl:import` elements first (they must precede all other
//!    top-level elements).
//! 3. Process remaining top-level elements in document order.
//! 4. Compile templates with their match patterns and priorities.
//! 5. Templates are inserted into the stylesheet's ordered list,
//!    sorted by priority (highest first).

use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::xmlElementType::*;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::tree::{doc_get_root_element, get_ns_prop, get_prop, search_ns};
use crate::libxml2::xslt::stylesheet::{draw_for_table, CTable};
use std::ffi::c_void;
use std::os::raw::{c_char, c_int};
use std::ptr;

/// The XSLT namespace URI.
pub const XSLT_NAMESPACE: &str = "http://www.w3.org/1999/XSL/Transform";

/// Compile a stylesheet from a document.
///
/// Takes ownership of the stylesheet lifecycle: the document is stored in
/// `style->doc`; on failure the stylesheet is freed.
///
/// # SAFETY
///
/// - `style` must be a valid zero-initialized `_xsltStylesheet`.
/// - `doc` must be a valid parsed document.
pub unsafe fn compile(style: *mut _xsltStylesheet, doc: *mut _xmlDoc) -> c_int {
    if style.is_null() || doc.is_null() {
        return -1;
    }
    (*style).doc = doc;
    let root = doc_get_root_element(doc);
    if root.is_null() {
        // No root element: not a stylesheet.
        return -1;
    }

    // Determine the namespace of the root element.
    let root_ns = get_element_ns(root);
    let root_name = get_element_name(root);

    // UPSTREAM-PARITY: preprocess the stylesheet tree before compiling
    // (xsltParsePreprocessStylesheetTree, xslt.c 1.1.45): merge adjacent
    // text runs, strip whitespace-only runs, remove comments and PIs.
    let is_stylesheet = matches!(
        (root_ns.as_deref(), root_name.as_deref()),
        (Some(ns), Some(name))
            if ns == XSLT_NAMESPACE && (name == "stylesheet" || name == "transform")
    );
    register_root_prefixes(style, root, is_stylesheet, false);
    preprocess_stylesheet_tree(root, is_stylesheet);
    // C's styleelem is an xsl:stylesheet root only, not xsl:transform.
    move_excluded_declarations(
        style,
        root,
        root,
        if is_xslt_element(root, "stylesheet") {
            root
        } else {
            ptr::null_mut()
        },
    );

    match (root_ns.as_deref(), root_name.as_deref()) {
        (Some(ns), Some(name))
            if ns == XSLT_NAMESPACE && (name == "stylesheet" || name == "transform") =>
        {
            // Normal stylesheet (upstream xsltParseStylesheetProcess
            // clears literal_result).
            (*style).literal_result = 0;
            // Normal stylesheet.
            compile_top_level(style, root, 0);
        }
        _ => {
            // Simplified stylesheet: a literal result element with an
            // implicit template matching "/" (upstream sets
            // literal_result = 1, which disables the preproc parent-context
            // checks).
            (*style).literal_result = 1;
            // UPSTREAM-PARITY (xslt.c xsltParseStylesheetProcess 1.1.42): a
            // simplified stylesheet root must carry an `xsl:version`
            // attribute; without it the document is not a stylesheet.
            let xslt_ns = b"http://www.w3.org/1999/XSL/Transform\0";
            let version_attr = crate::libxml2::xml::tree::has_ns_prop(
                root,
                c"version".as_ptr() as *const xmlChar,
                xslt_ns.as_ptr() as *const xmlChar,
            );
            if version_attr.is_null() {
                crate::libxml2::xslt::errors::xsltTransformError(
                    ptr::null_mut(),
                    style,
                    root,
                    c"xsltParseStylesheetProcess : document is not a stylesheet\n".as_ptr()
                        as *const c_char,
                );
                return -1;
            }
            compile_simplified(style, root);
        }
    }

    // UPSTREAM-PARITY (preproc.c xsltPreCompute): select/test expressions of
    // the select-bearing instructions are compiled at stylesheet-parse time;
    // a failed compile emits "XPath error : Invalid expression", the
    // compilation-error context line and the instruction-specific message,
    // then increments style->errors (xsltproc exits 5). The candidate
    // evaluates XPath at transform time, so this document-order walk
    // validates the same expressions at compile time to reproduce the
    // oracle's diagnostics (R-000166 / malformed-XSLT item).
    validate_content_selects(style, root);
    0
}

/// Precompute the instructions of `node` and its following siblings, and
/// their descendants, in document order, each before its content, as
/// xslt.c xsltParseTemplateContent calls xsltStylePreCompute: the
/// select/test expressions are checked and each `xsl:attribute` gets its
/// precomputed data. The content of a top-level `xsl:attribute-set` is
/// left to attributes.c xsltParseStylesheetAttributeSet, which
/// precomputes it only for a set it accepts.
///
/// # SAFETY
///
/// - `style` and `node` must be valid pointers.
unsafe fn validate_content_selects(style: *mut _xsltStylesheet, node: *mut _xmlNode) {
    precompute_walk(style, node, true, true);
}

/// [`validate_content_selects`], flagging extension elements while
/// `mark_ext` holds: not inside a top-level element of another namespace,
/// whose content libxslt compiles only for the modules that take it
/// (func:function, run by the functions module here). While `content`
/// holds, the walk is in content xsltParseTemplateContent parses: outside
/// top-level elements of another namespace but for func:function, which
/// functions.c exsltFuncFunctionComp parses so; the rest is left alone.
/// Each `xsl:text` gives way to its children.
///
/// # SAFETY
///
/// - `style` and `node` must be valid pointers.
unsafe fn precompute_walk(
    style: *mut _xsltStylesheet,
    node: *mut _xmlNode,
    mark_ext: bool,
    content: bool,
) {
    let mut cur = node;
    while !cur.is_null() {
        unsafe {
            let top_level = is_xslt_element((*cur).parent, "stylesheet")
                || is_xslt_element((*cur).parent, "transform");
            // A template's content is precomputed when it is compiled, a
            // global variable's or parameter's when it is registered.
            if top_level
                && (is_xslt_element(cur, "template")
                    || is_xslt_element(cur, "variable")
                    || is_xslt_element(cur, "param"))
            {
                cur = (*cur).next;
                continue;
            }
            let foreign = (*cur).type_ == XML_ELEMENT_NODE as c_int && !is_xslt_namespace(cur);
            if top_level && foreign && (*cur).ns.is_null() {
                let name = std::ffi::CStr::from_ptr((*cur).name.cast()).to_string_lossy();
                crate::libxml2::xslt::errors::transform_error_msg(
                    ptr::null_mut(),
                    style,
                    cur,
                    format!("Found a top-level element {name} with null namespace URI\n")
                        .as_bytes(),
                );
                (*style).errors += 1;
            }
            let content = content && !(top_level && foreign && !is_exslt_function(cur));
            // xsltParseStylesheetTop leaves the content of other
            // namespaces' top-level elements alone.
            if !content {
                cur = (*cur).next;
                continue;
            }
            // xslt.c xsltParseTemplateContent: an element whose prefix is
            // an extension prefix of the stylesheet is an extension
            // element, precomputed by xsltStylePreCompute.
            if mark_ext
                && !top_level
                && foreign
                && !(*cur).ns.is_null()
                && crate::libxml2::xslt::stylesheet::check_ext_prefix(
                    style,
                    if (*(*cur).ns).prefix.is_null() {
                        None
                    } else {
                        crate::libxml2::abi::versioning::c_str_to_bytes(
                            (*(*cur).ns).prefix as *const c_char,
                        )
                    },
                )
            {
                crate::libxml2::abi::exports_xslt_compile::xsltStylePreCompute(style, cur);
            }
            if mark_ext && !top_level && is_xslt_namespace(cur) && is_template_content(cur) {
                crate::libxml2::abi::exports_xslt_compile::xsltStylePreCompute(style, cur);
            }
            // xsltCallTemplateComp and xsltApplyTemplatesComp take the
            // QName attribute before anything else.
            if is_xslt_element(cur, "call-template") {
                let _ = qname_property(style, cur, c"name", true);
            } else if is_xslt_element(cur, "apply-templates") {
                let _ = qname_property(style, cur, c"mode", false);
            }
            if !top_level && is_template_content(cur) {
                variable_comp(style, cur);
            }
            validate_one_select(style, cur);
            if is_xslt_element(cur, "sort") {
                crate::libxml2::xslt::sorting::xslt_sort_comp_content(style, cur);
            } else if is_xslt_element(cur, "attribute") {
                crate::libxml2::xslt::attributes::xslt_attribute_comp(style, cur);
            } else if is_xslt_element(cur, "number") {
                crate::libxml2::xslt::numbering::comp::xslt_number_comp(style, cur);
            } else if is_xslt_element(cur, "document") {
                crate::libxml2::abi::exports_xslt_compile::xsltStylePreCompute(style, cur);
            } else if is_xslt_element(cur, "text") {
                text_comp(style, cur);
                let next = (*cur).next;
                parse_template_text(style, cur);
                free_subtree(cur);
                cur = next;
                continue;
            }
            let top_level_set = is_xslt_element(cur, "attribute-set")
                && (is_xslt_element((*cur).parent, "stylesheet")
                    || is_xslt_element((*cur).parent, "transform"));
            if !top_level_set {
                precompute_walk(style, (*cur).children, mark_ext, content);
            }
        }
        cur = unsafe { (*cur).next };
    }
}

/// Whether `node` is a child of the `xsl:stylesheet` or `xsl:transform`
/// element.
///
/// # SAFETY
///
/// - `node` must be a valid node.
pub(crate) unsafe fn is_top_level_instruction(node: *mut _xmlNode) -> bool {
    is_xslt_element((*node).parent, "stylesheet") || is_xslt_element((*node).parent, "transform")
}

/// Whether `node` is an EXSLT `func:function` element.
///
/// # SAFETY
///
/// - `node` must be a valid node.
unsafe fn is_exslt_function(node: *mut _xmlNode) -> bool {
    !(*node).ns.is_null()
        && crate::libxml2::abi::versioning::c_str_to_bytes((*(*node).ns).href as *const c_char)
            == Some(crate::libxml2::exslt::functions::FUNC_NS.as_bytes())
        && crate::libxml2::abi::versioning::c_str_to_bytes((*node).name as *const c_char)
            == Some(b"function".as_slice())
}

/// The value of attribute `name` of an XSLT instruction as xsltutils.c
/// xsltGetCNsProp reads it with the XSLT namespace: unprefixed, or in the
/// XSLT namespace, else a default an `xsl:`-prefixed declaration in the
/// DTD gives it.
///
/// # SAFETY
///
/// - `node` must be a valid element node.
pub(crate) unsafe fn xslt_cns_prop(node: *mut _xmlNode, name: &std::ffi::CStr) -> Option<Vec<u8>> {
    use crate::libxml2::abi::exports_xml2::xmlStrEqual;
    let ns_href = XSLT_NAMESPACE_C.as_ptr().cast::<xmlChar>();
    let mut prop = (*node).properties;
    while !prop.is_null() {
        let pns = (*prop).ns;
        let in_ns = (pns.is_null()
            && !(*node).ns.is_null()
            && xmlStrEqual((*(*node).ns).href, ns_href) != 0)
            || (!pns.is_null() && xmlStrEqual((*pns).href, ns_href) != 0);
        if in_ns && xmlStrEqual((*prop).name, name.as_ptr().cast()) != 0 {
            let v = crate::libxml2::abi::exports_treedump::xmlNodeListGetString(
                (*node).doc,
                (*prop).children,
                1,
            );
            if v.is_null() {
                return Some(Vec::new());
            }
            let out = std::ffi::CStr::from_ptr(v.cast()).to_bytes().to_vec();
            crate::libxml2::abi::allocator::xmlFreeImpl(v.cast());
            return Some(out);
        }
        prop = (*prop).next;
    }
    let doc = (*node).doc;
    if doc.is_null() || (*doc).intSubset.is_null() {
        return None;
    }
    let mut decl = crate::libxml2::abi::exports_xml2::xmlGetDtdAttrDesc(
        (*doc).intSubset,
        (*node).name,
        name.as_ptr().cast(),
    );
    if decl.is_null() && !(*doc).extSubset.is_null() {
        decl = crate::libxml2::abi::exports_xml2::xmlGetDtdAttrDesc(
            (*doc).extSubset,
            (*node).name,
            name.as_ptr().cast(),
        );
    }
    if decl.is_null() || (*decl).prefix.is_null() {
        return None;
    }
    let ns = crate::libxml2::abi::exports_xml2::xmlSearchNs(doc, node, (*decl).prefix);
    if ns.is_null() || xmlStrEqual((*ns).href, ns_href) == 0 || (*decl).defaultValue.is_null() {
        return None;
    }
    Some(
        std::ffi::CStr::from_ptr((*decl).defaultValue.cast())
            .to_bytes()
            .to_vec(),
    )
}

/// The XSLT namespace URI, NUL-terminated.
const XSLT_NAMESPACE_C: &std::ffi::CStr = c"http://www.w3.org/1999/XSL/Transform";

/// preproc.c xsltTextComp (libxslt 1.1.39): a `disable-output-escaping`
/// other than yes or no is a warning.
///
/// # SAFETY
///
/// - `style` and `inst` must be valid.
pub(crate) unsafe fn text_comp(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    if let Some(v) = xslt_cns_prop(inst, c"disable-output-escaping") {
        if v != b"yes" && v != b"no" {
            crate::libxml2::xslt::errors::transform_error_msg(
                ptr::null_mut(),
                style,
                inst,
                b"xsl:text: disable-output-escaping allows only yes or no\n",
            );
            (*style).warnings += 1;
        }
    }
}

/// The `xsl:text` part of xslt.c xsltParseTemplateContent (libxslt
/// 1.1.39): with `disable-output-escaping="yes"` its text children (not
/// its CDATA sections) take the xmlStringTextNoenc name, then they take
/// the element's place, comments included; the caller then deletes the
/// element. Another value is a warning; a child other than text, a CDATA
/// section or a comment is an error, and the children stay in the
/// element.
///
/// # SAFETY
///
/// - `style` and `cur` must be valid; `cur` is an `xsl:text` element.
pub(crate) unsafe fn parse_template_text(style: *mut _xsltStylesheet, cur: *mut _xmlNode) {
    use crate::libxml2::xml::tree::unlink_node;
    if !(*cur).children.is_null() {
        let mut noesc = false;
        let prop = get_ns_prop(cur, c"disable-output-escaping".as_ptr().cast(), ptr::null());
        if !prop.is_null() {
            let v = std::ffi::CStr::from_ptr(prop.cast()).to_bytes();
            if v == b"yes" {
                noesc = true;
            } else if v != b"no" {
                crate::libxml2::xslt::errors::transform_error_msg(
                    ptr::null_mut(),
                    style,
                    cur,
                    b"xsl:text: disable-output-escaping allows only yes or no\n",
                );
                (*style).warnings += 1;
            }
            libc::free(prop.cast());
        }
        let mut text = (*cur).children;
        while !text.is_null() {
            let t = (*text).type_;
            if t == XML_COMMENT_NODE as c_int {
                text = (*text).next;
                continue;
            }
            if t != XML_TEXT_NODE as c_int && t != XML_CDATA_SECTION_NODE as c_int {
                crate::libxml2::xslt::errors::transform_error_msg(
                    ptr::null_mut(),
                    style,
                    cur,
                    b"xsltParseTemplateContent: xslt:text content problem\n",
                );
                (*style).errors += 1;
                break;
            }
            if noesc && t != XML_CDATA_SECTION_NODE as c_int {
                set_text_noenc(text);
            }
            text = (*text).next;
        }
        if text.is_null() {
            // Replace xsl:text by the list of its children. xmlAddPrevSibling
            // merges no text here: the element's name is never a text
            // node's.
            let mut text = (*cur).children;
            while !text.is_null() {
                let next = (*text).next;
                unlink_node(text);
                (*text).parent = (*cur).parent;
                (*text).prev = (*cur).prev;
                (*text).next = cur;
                if (*cur).prev.is_null() {
                    if !(*cur).parent.is_null() {
                        (*(*cur).parent).children = text;
                    }
                } else {
                    (*(*cur).prev).next = text;
                }
                (*cur).prev = text;
                text = next;
            }
        }
    }
}

/// Unlink `node` and free it with its descendants, as tree.c xmlFreeNode
/// does.
///
/// # SAFETY
///
/// - `node` must be a valid node no one else refers to.
pub(crate) unsafe fn free_subtree(node: *mut _xmlNode) {
    crate::libxml2::xml::tree::unlink_node(node);
    let children = (*node).children;
    if !children.is_null() {
        (*node).children = ptr::null_mut();
        (*node).last = ptr::null_mut();
        crate::libxml2::xml::tree::free_node_list(children);
    }
    crate::libxml2::xml::tree::free_node(node);
}

/// Give a text node the xmlStringTextNoenc name, freeing a name of its
/// own.
///
/// # SAFETY
///
/// - `text` must be a valid text node.
unsafe fn set_text_noenc(text: *mut _xmlNode) {
    let name = (*text).name;
    let dict = if (*text).doc.is_null() {
        ptr::null_mut()
    } else {
        (*(*text).doc).dict
    };
    if !name.is_null()
        && !crate::libxml2::xml::tree::is_static_node_name(name)
        && !crate::libxml2::abi::exports_hash::dict_owns_str(dict, name)
    {
        crate::libxml2::abi::allocator::xmlFreeImpl(name.cast_mut().cast());
    }
    (*text).name = crate::libxml2::abi::data_globals::xmlStringTextNoenc.as_ptr();
}

/// A QName attribute of an instruction as preproc.c xsltGetQNameProperty
/// reads it: its local name and namespace URI (both NUL-terminated), or
/// None when it is absent or wrong, which is a compilation error when the
/// attribute is mandatory, the value is no QName, or its prefix is unbound
/// (xsltGetQNameURI2's error).
///
/// # SAFETY
///
/// - `style` and `inst` must be valid pointers.
pub(crate) unsafe fn qname_property(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    prop_name: &std::ffi::CStr,
    mandatory: bool,
) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    use crate::libxml2::xslt::errors::transform_error_msg;
    let prop = get_prop(inst, prop_name.as_ptr().cast());
    let name = prop_name.to_bytes();
    if prop.is_null() {
        if mandatory {
            let mut m = b"The attribute '".to_vec();
            m.extend_from_slice(name);
            m.extend_from_slice(b"' is missing.\n");
            transform_error_msg(ptr::null_mut(), style, inst, &m);
            (*style).errors += 1;
        }
        return None;
    }
    let invalid = crate::libxml2::abi::exports_xml2::xmlValidateQName(prop, 0) != 0;
    let value = std::ffi::CStr::from_ptr(prop.cast()).to_bytes().to_vec();
    libc::free(prop.cast());
    if invalid {
        let mut m = b"The value '".to_vec();
        m.extend_from_slice(&value);
        m.extend_from_slice(b"' of the attribute '");
        m.extend_from_slice(name);
        m.extend_from_slice(b"' is not a valid QName.\n");
        transform_error_msg(ptr::null_mut(), style, inst, &m);
        (*style).errors += 1;
        return None;
    }
    let nul = |b: &[u8]| {
        let mut v = b.to_vec();
        v.push(0);
        v
    };
    let Some(colon) = value.iter().position(|&c| c == b':') else {
        return Some((nul(&value), None));
    };
    let (prefix, local) = (&value[..colon], &value[colon + 1..]);
    if prefix == b"xml" {
        let xml_ns = crate::libxml2::abi::constants::XML_XML_NAMESPACE.to_vec();
        return Some((nul(local), Some(xml_ns)));
    }
    let prefix_z = nul(prefix);
    let ns = search_ns((*inst).doc, inst, prefix_z.as_ptr());
    if ns.is_null() || (*ns).href.is_null() {
        let mut m = b"No namespace bound to prefix '".to_vec();
        m.extend_from_slice(prefix);
        m.extend_from_slice(b"'.\n");
        transform_error_msg(ptr::null_mut(), style, inst, &m);
        // xsltGetQNameURI2 counts the error, then its caller does again.
        (*style).errors += 2;
        return None;
    }
    let href = std::ffi::CStr::from_ptr((*ns).href.cast()).to_bytes();
    Some((nul(local), Some(nul(href))))
}

/// [`validate_content_selects`] for the content of an instruction that is
/// precomputed outside the stylesheet walk (an `xsl:attribute` of an
/// attribute set).
///
/// # SAFETY
///
/// - `style` and `node` must be valid pointers.
pub(crate) unsafe fn precompute_content(style: *mut _xsltStylesheet, node: *mut _xmlNode) {
    validate_content_selects(style, node);
}

/// Validate one instruction's select/test expression (upstream preproc.c
/// message catalog).
///
/// # SAFETY
///
/// - `style` / `inst` must be valid pointers.
unsafe fn validate_one_select(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    let (
        is_value_of,
        is_copy_of,
        is_for_each,
        is_apply,
        is_sort,
        is_if,
        is_when,
        is_variable,
        is_param,
    ) = (
        is_xslt_element(inst, "value-of"),
        is_xslt_element(inst, "copy-of"),
        is_xslt_element(inst, "for-each"),
        is_xslt_element(inst, "apply-templates"),
        is_xslt_element(inst, "sort"),
        is_xslt_element(inst, "if"),
        is_xslt_element(inst, "when"),
        is_xslt_element(inst, "variable"),
        is_xslt_element(inst, "param"),
    );
    if !(is_value_of
        || is_copy_of
        || is_for_each
        || is_apply
        || is_sort
        || is_if
        || is_when
        || is_variable
        || is_param)
    {
        return;
    }
    // UPSTREAM-PARITY (preproc.c xsltCheckParentElement, called from
    // xsltSortComp): xsl:sort is only allowed within xsl:apply-templates or
    // xsl:for-each; otherwise "element sort is not allowed within that
    // context" is reported first (before the select compile). Simplified
    // stylesheets (literal_result) skip the parent checks.
    if is_sort && unsafe { (*style).literal_result } == 0 {
        let parent = unsafe { (*inst).parent };
        let parent_ok = !parent.is_null()
            && (is_xslt_element(parent, "apply-templates") || is_xslt_element(parent, "for-each"));
        if !parent_ok {
            let mut cmsg = b"element sort is not allowed within that context\n".to_vec();
            let msg_len = cmsg.len();
            cmsg.push(0);
            crate::libxml2::xslt::errors::xsltTransformError(
                ptr::null_mut(),
                style,
                inst,
                cmsg.as_ptr() as *const c_char,
            );
            let _ = msg_len;
            unsafe { (*style).errors += 1 };
        }
    }
    // preproc.c xsltSortComp: data-type, order, case-order and lang come
    // before the select.
    if is_sort {
        // SAFETY: style and inst are valid, inst in the stylesheet tree.
        unsafe { crate::libxml2::xslt::sorting::xslt_sort_comp(style, inst) };
    }
    // preproc.c xsltValueOfComp: disable-output-escaping comes first.
    if is_value_of {
        if let Some(v) = unsafe { xslt_cns_prop(inst, c"disable-output-escaping") } {
            if v != b"yes" && v != b"no" {
                crate::libxml2::xslt::errors::transform_error_msg(
                    ptr::null_mut(),
                    style,
                    inst,
                    b"xsl:value-of : disable-output-escaping allows only yes or no\n",
                );
                unsafe { (*style).warnings += 1 };
            }
        }
    }
    let attr = if is_if || is_when {
        c"test".as_ptr() as *const xmlChar
    } else {
        c"select".as_ptr() as *const xmlChar
    };
    let prop = get_prop(inst, attr);
    if prop.is_null() {
        // The instructions whose expression is mandatory (xsltCopyOfComp,
        // xsltValueOfComp, xsltIfComp, xsltWhenComp, xsltForEachComp).
        let missing: &[u8] = if is_value_of {
            b"xsl:value-of : select is missing\n"
        } else if is_copy_of {
            b"xsl:copy-of : select is missing\n"
        } else if is_for_each {
            b"xsl:for-each : select is missing\n"
        } else if is_if {
            b"xsl:if : test is not defined\n"
        } else if is_when {
            b"xsl:when : test is not defined\n"
        } else {
            return;
        };
        crate::libxml2::xslt::errors::transform_error_msg(ptr::null_mut(), style, inst, missing);
        unsafe { (*style).errors += 1 };
        return;
    }
    let s = String::from_utf8_lossy(unsafe {
        core::ffi::CStr::from_ptr(prop.cast()).to_bytes()
    })
    .into_owned();
    // xsltXPathCompileFlags compiles on the stylesheet's XPath context,
    // which has no namespaces: libxml2 2.9.14 first tries the expression as
    // a streamable pattern ("a|", which XPath rejects, is one).
    // SAFETY: a NULL context.
    let streams =
        unsafe { crate::libxml2::xml::xpath::stream::try_stream_compile(ptr::null(), &s) }
            .is_some();
    if !streams && crate::libxml2::xml::xpath::compile(&s).is_none() {
        let msg = if is_value_of {
            format!(
                "xsl:value-of : could not compile select expression '{}'\n",
                s
            )
        } else if is_copy_of {
            format!(
                "xsl:copy-of : could not compile select expression '{}'\n",
                s
            )
        } else if is_for_each {
            format!(
                "xsl:for-each : could not compile select expression '{}'\n",
                s
            )
        } else if is_apply {
            format!(
                "XSLT-apply-templates: could not compile select expression '{}'\n",
                s
            )
        } else if is_sort {
            format!(
                "xsltSortComp: could not compile select expression '{}'\n",
                s
            )
        } else if is_if {
            format!("xsl:if : could not compile test expression '{}'\n", s)
        } else if is_when {
            format!("xsl:when : could not compile test expression '{}'\n", s)
        } else if is_variable {
            format!(
                "XSLT-variable: Failed to compile the XPath expression '{}'.\n",
                s
            )
        } else {
            format!("XSLT-param: could not compile select expression '{}'.\n", s)
        };
        report_invalid_expression();
        let mut cmsg = msg.into_bytes();
        let msg_len = cmsg.len();
        cmsg.push(0);
        crate::libxml2::xslt::errors::xsltTransformError(
            ptr::null_mut(),
            style,
            inst,
            cmsg.as_ptr() as *const c_char,
        );
        let _ = msg_len;
        (*style).errors += 1;
    }
    libc::free(prop as *mut libc::c_void);
}

/// The "Invalid expression" of xpath.c xmlXPathErr for an expression
/// that does not compile: libxslt compiles it in a context without an
/// error handler, so it goes to the generic channel, which hands a
/// registered handler the message alone (PHP's, here the XSLT channel, as
/// for the XPath errors of a transformation) and prints it with its
/// "XPath error : " prefix otherwise.
fn report_invalid_expression() {
    report_xpath_compile_error("Invalid expression");
}

/// [`report_invalid_expression`] for any of xpath.c's compile error
/// messages ("Forbidden variable" under `XML_XPATH_NOVAR`, say).
pub(crate) fn report_xpath_compile_error(message: &str) {
    #[cfg(test)]
    if crate::libxml2::xslt::errors::captured(format!("{message}\n").as_bytes()) {
        return;
    }
    if let Some(sink) = crate::libxml2::xslt::errors::rust_error_sink() {
        let line = format!("{message}\n");
        sink(true, line.as_bytes());
        return;
    }
    unsafe {
        let installed = crate::libxml2::abi::data_globals::xsltGenericError;
        let default = crate::libxml2::abi::data_globals::xslt_default_generic_error_func()
            .map_or(ptr::null(), |d| d as *const ());
        if let Some(handler) = installed {
            if handler as *const () != default {
                // SAFETY: a variadic C callback (xmlGenericErrorFunc).
                let hv: unsafe extern "C" fn(*mut c_void, *const c_char, ...) =
                    core::mem::transmute(handler);
                let line = std::ffi::CString::new(format!("{message}\n")).unwrap_or_default();
                hv(
                    crate::libxml2::abi::data_globals::xsltGenericErrorContext,
                    c"%s".as_ptr(),
                    line.as_ptr(),
                );
                return;
            }
        }
        let xerr = format!("XPath error : {message}\n");
        libc::write(2, xerr.as_ptr() as *const libc::c_void, xerr.len());
    }
}


/// The error of an expression that `compile_result` refused.
pub(crate) fn report_xpath_parse_error(error: &crate::libxml2::xml::xpath::parser::ParseError) {
    use crate::libxml2::abi::types::{
        XPATH_INVALID_PREDICATE_ERROR, XPATH_RECURSION_LIMIT_EXCEEDED,
    };
    report_xpath_compile_error(if error.error_code == XPATH_RECURSION_LIMIT_EXCEEDED {
        "Recursion limit exceeded"
    } else if error.error_code == XPATH_INVALID_PREDICATE_ERROR {
        "Invalid predicate"
    } else {
        "Invalid expression"
    });
}

/// The checks of xsltVariableComp, xsltParamComp and xsltWithParamComp
/// (preproc.c): a name that is a QName, and content or `select`, not both,
/// which only a variable takes for an error.
unsafe fn variable_comp(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    let (msg, error) = if is_xslt_element(inst, "variable") {
        (
            "XSLT-variable: There must be no child nodes, since the attribute 'select' was \
             specified.\n",
            true,
        )
    } else if is_xslt_element(inst, "param") {
        (
            "XSLT-param: The content should be empty since the attribute 'select' is present.\n",
            false,
        )
    } else if is_xslt_element(inst, "with-param") {
        (
            "XSLT-with-param: The content should be empty since the attribute select is \
             present.\n",
            false,
        )
    } else {
        return;
    };
    let _ = qname_property(style, inst, c"name", true);
    let select = get_prop(inst, c"select".as_ptr().cast());
    if select.is_null() {
        return;
    }
    libc::free(select.cast());
    if (*inst).children.is_null() {
        return;
    }
    crate::libxml2::xslt::errors::transform_error_msg(ptr::null_mut(), style, inst, msg.as_bytes());
    if error {
        (*style).errors += 1;
    }
}

/// Whether `node` is below a top-level element whose content
/// xsltParseTemplateContent compiles, or no top-level element at all (the
/// content of a stylesheet that is one literal result element).
unsafe fn is_template_content(node: *mut _xmlNode) -> bool {
    let mut top = node;
    while !(*top).parent.is_null() {
        let parent = (*top).parent;
        if is_xslt_element(parent, "stylesheet") || is_xslt_element(parent, "transform") {
            return is_xslt_element(top, "template")
                || is_xslt_element(top, "variable")
                || is_xslt_element(top, "param")
                || is_exslt_function(top);
        }
        top = parent;
    }
    true
}

/// Resolve an `xsl:include`/`xsl:import` href against the stylesheet
/// document's base URI (upstream imports.c xsltParseStylesheetImport /
/// xsltParseStylesheetInclude: `xmlNodeGetBase(style->doc, cur)` then
/// `xmlBuildURI(uriRef, base)`). Returns owned bytes of the href when no
/// base resolves it.
///
/// # SAFETY
///
/// - `style` and `href` must be valid pointers.
unsafe fn resolve_style_href(style: *mut _xsltStylesheet, href: *const xmlChar) -> Vec<u8> {
    let href_bytes = core::ffi::CStr::from_ptr(href.cast()).to_bytes().to_vec();
    let base = if !(*style).doc.is_null() && !(*(*style).doc).URL.is_null() {
        Some(
            core::ffi::CStr::from_ptr((*(*style).doc).URL.cast())
                .to_bytes()
                .to_vec(),
        )
    } else {
        None
    };
    match base {
        Some(b) => crate::libxml2::xml::uri::resolve_uri(&b, &href_bytes).unwrap_or(href_bytes),
        None => href_bytes,
    }
}

/// Load and compile an included/imported stylesheet through the registered
/// `xsltDocLoaderFunc` (upstream imports.c calls `xsltDocDefaultLoader` with
/// `XSLT_LOAD_STYLESHEET`). This is what lets a consumer's resolver and
/// access-control machinery participate in `xsl:include`/`xsl:import`
/// resolution — lxml installs `_xslt_doc_loader`, which reads the resolver
/// context back out of `style->doc->_private`.
///
/// On failure the diagnostic is recorded through `xsltTransformError` and
/// `style->errors` is bumped (upstream increments at the call site), so a
/// consumer that checks `style->errors` (lxml's `XSLT.__init__`) sees the
/// failure.
///
/// # SAFETY
///
/// - `style` must be a valid stylesheet, `uri` a NUL-terminated string.
unsafe fn load_style_doc(
    style: *mut _xsltStylesheet,
    cur: *mut _xmlNode,
    uri: *const xmlChar,
    kind: crate::libxml2::xslt::stylesheet::StyleKind,
) -> *mut _xsltStylesheet {
    // XSLT_PARSE_OPTIONS = NOENT | DTDLOAD | DTDATTR | NOCDATA.
    const XSLT_PARSE_OPTIONS: c_int = 16398;
    // xsltLoadType: XSLT_LOAD_STYLESHEET.
    const XSLT_LOAD_STYLESHEET: c_int = 1;
    let doc = crate::libxml2::abi::exports_xslt_compile::xslt_doc_default_loader(
        uri,
        (*style).dict,
        XSLT_PARSE_OPTIONS,
        style as *mut c_void,
        XSLT_LOAD_STYLESHEET,
    );
    if doc.is_null() {
        let mut m: Vec<u8> = Vec::new();
        m.extend_from_slice(match kind {
            crate::libxml2::xslt::stylesheet::StyleKind::Include => b"xsl:include : ".as_slice(),
            _ => b"xsl:import : ".as_slice(),
        });
        m.extend_from_slice(b"unable to load ");
        m.extend_from_slice(
            crate::libxml2::abi::versioning::c_str_to_bytes(uri as *const c_char).unwrap_or(b""),
        );
        m.push(b'\n');
        m.push(0);
        crate::libxml2::xslt::errors::xsltTransformError(
            ptr::null_mut(),
            style,
            cur,
            m.as_ptr() as *const c_char,
        );
        (*style).errors = (*style).errors.wrapping_add(1);
        return ptr::null_mut();
    }
    // An import inside an include is parsed twice here, once beneath the
    // include's own stylesheet (C has none) and once for the including
    // stylesheet; only the second is C's.
    let kind = if crate::libxml2::xslt::stylesheet::draws_nothing(style as *const c_void) {
        crate::libxml2::xslt::stylesheet::StyleKind::Include
    } else {
        kind
    };
    crate::libxml2::xslt::stylesheet::parse_stylesheet_doc_as(doc, kind, style)
}

/// The namespace each prefix of a whitespace-separated `attr` list on
/// `cur` names (`xsl:`-namespaced unless `cur` is an XSLT element), as
/// xsltParseStylesheetExcludePrefix and xsltParseStylesheetExtPrefix
/// resolve them: `#default` is the default namespace. A prefix bound to
/// nothing is reported as C reports it, unless `quiet`, and skipped.
///
/// # SAFETY
///
/// - `style` and `cur` must be valid.
unsafe fn prefix_list_namespaces(
    style: *mut _xsltStylesheet,
    cur: *mut _xmlNode,
    attr: &core::ffi::CStr,
    is_xslt_elem: bool,
    quiet: bool,
    what: &str,
) -> Vec<(Vec<u8>, *mut _xmlNs)> {
    let value = if is_xslt_elem {
        get_ns_prop(cur, attr.as_ptr() as *const xmlChar, ptr::null())
    } else {
        get_ns_prop(
            cur,
            attr.as_ptr() as *const xmlChar,
            c"http://www.w3.org/1999/XSL/Transform".as_ptr() as *const xmlChar,
        )
    };
    if value.is_null() {
        return Vec::new();
    }
    let bytes = core::ffi::CStr::from_ptr(value.cast()).to_bytes().to_vec();
    libc::free(value as *mut libc::c_void);
    let mut out = Vec::new();
    for prefix in bytes
        .split(|b| matches!(*b, b' ' | b'\t' | b'\n' | b'\r'))
        .filter(|p| !p.is_empty())
    {
        let ns = if prefix == b"#default" {
            search_ns((*style).doc, cur, ptr::null())
        } else {
            let mut c = prefix.to_vec();
            c.push(0);
            search_ns((*style).doc, cur, c.as_ptr())
        };
        if ns.is_null() {
            if !quiet {
                let msg = format!(
                    "{what} : undefined namespace {}\n",
                    String::from_utf8_lossy(prefix)
                );
                emit_compile_error(style, cur, msg.as_bytes());
                (*style).warnings += 1;
            }
        } else {
            out.push((prefix.to_vec(), ns));
        }
    }
    out
}

/// libxslt 1.1.39 xsltParseStylesheetExtPrefix: register the
/// `extension-element-prefixes` of a stylesheet root (the `xsl:` attribute
/// of a simplified stylesheet's) and, as xsltRegisterExtPrefix does, look
/// up the module of each new prefix's URI.
///
/// # SAFETY
///
/// - `style` and `root` must be valid.
unsafe fn register_ext_prefixes(
    style: *mut _xsltStylesheet,
    root: *mut _xmlNode,
    is_xslt_elem: bool,
    quiet: bool,
) {
    for (prefix, ns) in prefix_list_namespaces(
        style,
        root,
        c"extension-element-prefixes",
        is_xslt_elem,
        quiet,
        "xsl:extension-element-prefix",
    ) {
        let href: &[u8] = if (*ns).href.is_null() {
            b""
        } else {
            core::ffi::CStr::from_ptr((*ns).href.cast()).to_bytes()
        };
        if crate::libxml2::xslt::stylesheet::register_ext_prefix(style, &prefix, href) {
            crate::libxml2::xslt::stylesheet::style_uses_module(style, href);
        }
    }
}

/// libxslt 1.1.39 xsltParseStylesheetExcludePrefix: push the namespaces of
/// `cur`'s `exclude-result-prefixes` (`xsl:exclude-result-prefixes` on a
/// literal result element) on the stylesheet's exclusion stack, returning
/// how many were new.
///
/// # SAFETY
///
/// - `style` and `cur` must be valid.
unsafe fn push_excluded_prefixes(
    style: *mut _xsltStylesheet,
    cur: *mut _xmlNode,
    is_xslt_elem: bool,
    quiet: bool,
) -> c_int {
    let mut nb = 0;
    for (_, ns) in prefix_list_namespaces(
        style,
        cur,
        c"exclude-result-prefixes",
        is_xslt_elem,
        quiet,
        "xsl:exclude-result-prefixes",
    ) {
        if crate::libxml2::xslt::stylesheet::excl_prefix_push(style, (*ns).href.cast_mut()) {
            nb += 1;
        }
    }
    nb
}

/// The stylesheet root's prefix lists, as libxslt 1.1.39
/// xsltParseStylesheetProcess reads them before preprocessing the tree:
/// the excluded result prefixes, then the extension element prefixes.
///
/// # SAFETY
///
/// - `style` and `root` must be valid.
pub(crate) unsafe fn register_root_prefixes(
    style: *mut _xsltStylesheet,
    root: *mut _xmlNode,
    is_stylesheet: bool,
    quiet: bool,
) {
    push_excluded_prefixes(style, root, is_stylesheet, quiet);
    register_ext_prefixes(style, root, is_stylesheet, quiet);
}

/// The exclusion part of libxslt 1.1.39 xsltPreprocessStylesheet: under
/// each literal result element's `xsl:exclude-result-prefixes` (and the
/// root's), a prefixed declaration of an excluded namespace on an element
/// other than the root moves to the root, so a result element no longer
/// copies it. `xsl:text` content and the content of top-level non-XSLT,
/// non-extension elements are not visited.
///
/// # SAFETY
///
/// - `style` and `node` must be valid; `node` is in `style->doc`.
unsafe fn move_excluded_declarations(
    style: *mut _xsltStylesheet,
    node: *mut _xmlNode,
    root: *mut _xmlNode,
    styleelem: *mut _xmlNode,
) {
    let mut cur = node;
    while !cur.is_null() {
        if (*cur).type_ == XML_ELEMENT_NODE as c_int {
            let is_xslt = is_xslt_namespace(cur);
            let pushed = if is_xslt {
                0
            } else {
                push_excluded_prefixes(style, cur, false, false)
            };
            if !(is_xslt && is_xslt_element(cur, "text")) {
                if !(*cur).nsDef.is_null() && (*style).exclPrefixNr > 0 && cur != root {
                    let mut prev: *mut _xmlNs = ptr::null_mut();
                    let mut ns = (*cur).nsDef;
                    while !ns.is_null() {
                        let next = (*ns).next;
                        if !(*ns).prefix.is_null()
                            && crate::libxml2::xslt::stylesheet::excl_prefix_has(style, (*ns).href)
                        {
                            if prev.is_null() {
                                (*cur).nsDef = next;
                            } else {
                                (*prev).next = next;
                            }
                            (*ns).next = (*root).nsDef;
                            (*root).nsDef = ns;
                        } else {
                            prev = ns;
                        }
                        ns = next;
                    }
                }
                let skip_top_level = !is_xslt
                    && !(*cur).ns.is_null()
                    && !styleelem.is_null()
                    && (*cur).parent == styleelem
                    && !crate::libxml2::xslt::stylesheet::check_ext_uri(
                        style,
                        crate::libxml2::abi::versioning::c_str_to_bytes(
                            (*(*cur).ns).href as *const c_char,
                        )
                        .unwrap_or(b""),
                    );
                if pushed > 0 || !skip_top_level {
                    move_excluded_declarations(style, (*cur).children, root, styleelem);
                }
            }
            for _ in 0..pushed {
                crate::libxml2::xslt::stylesheet::excl_prefix_pop(style);
            }
        }
        cur = (*cur).next;
    }
}

/// libxslt 1.1.39 xsltGetInheritedNsList: the namespaces in scope on a
/// template element, nearest declaration first, but for the XSLT namespace,
/// extension prefixes and excluded namespaces; the first-level literal
/// result elements of the template declare them.
///
/// # SAFETY
///
/// - `style`, `templ` and `node` must be valid.
unsafe fn set_inherited_ns(
    style: *mut _xsltStylesheet,
    templ: *mut _xsltTemplate,
    node: *mut _xmlNode,
) {
    let mut list: Vec<*mut _xmlNs> = Vec::new();
    let mut cur = node;
    while !cur.is_null() {
        if (*cur).type_ == XML_ELEMENT_NODE as c_int {
            let mut ns = (*cur).nsDef;
            while !ns.is_null() {
                let href =
                    crate::libxml2::abi::versioning::c_str_to_bytes((*ns).href as *const c_char)
                        .unwrap_or(b"");
                let prefix = if (*ns).prefix.is_null() {
                    None
                } else {
                    crate::libxml2::abi::versioning::c_str_to_bytes((*ns).prefix as *const c_char)
                };
                let skip = href == XSLT_NAMESPACE.as_bytes()
                    || (prefix.is_some()
                        && crate::libxml2::xslt::stylesheet::check_ext_prefix(style, prefix))
                    || crate::libxml2::xslt::stylesheet::excl_prefix_has(style, (*ns).href)
                    || list.iter().any(|&seen| {
                        crate::libxml2::abi::exports_xml2::xmlStrEqual((*seen).prefix, (*ns).prefix)
                            != 0
                    });
                if !skip {
                    list.push(ns);
                }
                ns = (*ns).next;
            }
        }
        cur = (*cur).parent;
    }
    if list.is_empty() {
        return;
    }
    let tab = crate::libxml2::abi::allocator::xmlMallocImpl(
        (list.len() + 1) * core::mem::size_of::<*mut _xmlNs>(),
    ) as *mut *mut _xmlNs;
    if tab.is_null() {
        return;
    }
    for (i, ns) in list.iter().enumerate() {
        *tab.add(i) = *ns;
    }
    *tab.add(list.len()) = ptr::null_mut();
    (*templ).inheritedNs = tab;
    (*templ).inheritedNsNr = list.len() as c_int;
}

/// The literal result element part of libxslt 1.1.39
/// xsltParseTemplateContent: once an `xsl:namespace-alias` has made
/// `#default` an alias, a literal result element in no namespace takes the
/// in-scope declaration of the alias's target.
///
/// # SAFETY
///
/// - `style` and `node` must be valid.
unsafe fn apply_default_alias(style: *mut _xsltStylesheet, node: *mut _xmlNode) {
    let mut cur = node;
    while !cur.is_null() {
        if (*cur).type_ == XML_ELEMENT_NODE as c_int {
            if is_xslt_element(cur, "text") {
                cur = (*cur).next;
                continue;
            }
            let ext = !(*cur).ns.is_null()
                && crate::libxml2::xslt::stylesheet::check_ext_prefix(
                    style,
                    if (*(*cur).ns).prefix.is_null() {
                        None
                    } else {
                        crate::libxml2::abi::versioning::c_str_to_bytes(
                            (*(*cur).ns).prefix as *const c_char,
                        )
                    },
                );
            if !is_xslt_namespace(cur) && !ext && (*cur).ns.is_null() {
                (*cur).ns = crate::libxml2::xml::tree::search_ns_by_href(
                    (*cur).doc,
                    cur,
                    (*style).defaultAlias,
                );
            }
            apply_default_alias(style, (*cur).children);
        }
        cur = (*cur).next;
    }
}

/// libexslt 1.1.39 exsltFuncFunctionComp, as far as its tables go: a
/// top-level `func:function` whose name is a QName with a bound prefix is
/// stored in the functions module's style data.
///
/// # SAFETY
///
/// - `style` and `inst` must be valid.
unsafe fn note_func_function(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    let name = get_prop(inst, c"name".as_ptr() as *const xmlChar);
    if name.is_null() {
        return;
    }
    let bytes = core::ffi::CStr::from_ptr(name.cast()).to_bytes().to_vec();
    libc::free(name as *mut libc::c_void);
    // xmlSplitQName2: a prefix and a local part, both non-empty.
    let Some(colon) = bytes.iter().position(|b| *b == b':') else {
        return;
    };
    if colon == 0 || colon + 1 == bytes.len() {
        return;
    }
    let mut prefix = bytes[..colon].to_vec();
    prefix.push(0);
    if search_ns((*inst).doc, inst, prefix.as_ptr()).is_null() {
        return;
    }
    crate::libxml2::xslt::stylesheet::style_uses_module(
        style,
        crate::libxml2::xslt::stylesheet::FUNCTIONS_URI,
    );
    crate::libxml2::xslt::stylesheet::mark_table(style as *const c_void, CTable::FuncFunctions);
}

/// Compile the top-level elements of a stylesheet.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn compile_top_level(
    style: *mut _xsltStylesheet,
    root: *mut _xmlNode,
    depth: c_int,
) {
    // Process imports first (they must precede other elements).
    let mut child = (*root).children;
    while !child.is_null() {
        let next = (*child).next;
        if is_xslt_element(child, "import") {
            let errors_before = (*style).errors;
            let href = get_prop(child, c"href".as_ptr() as *const xmlChar);
            if !href.is_null() {
                // UPSTREAM-PARITY (imports.c): resolve against the
                // stylesheet base URI, not the process CWD.
                let resolved = resolve_style_href(style, href);
                let mut c = resolved;
                c.push(0);
                let imported = load_style_doc(
                    style,
                    child,
                    c.as_ptr() as *const xmlChar,
                    crate::libxml2::xslt::stylesheet::StyleKind::Import,
                );
                if !imported.is_null() {
                    (*imported).parent = style;
                    (*imported).next = (*style).imports;
                    (*style).imports = imported;
                    // Compile the imported stylesheet's top-level into its
                    // own templates (already done during its parse).
                } else if (*style).errors == errors_before {
                    // xslt.c xsltParseStylesheetTop: an import that does not
                    // compile is an error of the importing stylesheet (one
                    // that does not load is counted already).
                    (*style).errors += 1;
                }
                libc::free(href as *mut libc::c_void);
            }
        }
        child = next;
    }

    // Process remaining top-level elements.
    let mut child = (*root).children;
    while !child.is_null() {
        let next = (*child).next;
        if (*child).type_ != XML_ELEMENT_NODE as c_int {
            child = next;
            continue;
        }
        if !is_xslt_namespace(child) {
            if get_element_ns(child).as_deref() == Some(crate::libxml2::exslt::functions::FUNC_NS)
                && get_element_name(child).as_deref() == Some("function")
            {
                note_func_function(style, child);
            }
            child = next;
            continue;
        }
        let name = get_element_name(child);
        match name.as_deref() {
            Some("import") => {} // already handled
            Some("include") => {
                let href = get_prop(child, c"href".as_ptr() as *const xmlChar);
                if !href.is_null() {
                    // UPSTREAM-PARITY (imports.c): resolve against the
                    // stylesheet base URI, not the process CWD.
                    let resolved = resolve_style_href(style, href);
                    let mut c = resolved;
                    c.push(0);
                    let included = load_style_doc(
                        style,
                        child,
                        c.as_ptr() as *const xmlChar,
                        crate::libxml2::xslt::stylesheet::StyleKind::Include,
                    );
                    if !included.is_null() {
                        // Compile the included stylesheet's top-level
                        // elements at the same depth.
                        let inc_root = doc_get_root_element((*included).doc);
                        if !inc_root.is_null() {
                            // C parses the include into this stylesheet, so
                            // its root's prefix lists stay on it (reported
                            // once, by the include's own parse).
                            register_root_prefixes(style, inc_root, true, true);
                            // xslt.c xsltParseStylesheetProcess: a literal
                            // result element is a template matching "/".
                            if is_xslt_element(inc_root, "stylesheet")
                                || is_xslt_element(inc_root, "transform")
                            {
                                compile_top_level(style, inc_root, depth);
                            } else {
                                compile_simplified(style, inc_root);
                            }
                        }
                        // Merge strip/preserve spaces.
                        merge_strip_spaces(included, style);
                        // The included doc's nodes point at their
                        // precomputed data: it goes to this style, which C
                        // computes it for.
                        move_pre_comps(included, style);
                        // Free the included stylesheet shell (not the doc).
                        (*included).doc = ptr::null_mut();
                        crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(included);
                    }
                    libc::free(href as *mut libc::c_void);
                }
            }
            Some("template") => {
                compile_template(style, child, depth);
            }
            Some("variable") | Some("param") => {
                let is_param = if name.as_deref() == Some("param") {
                    1
                } else {
                    0
                };
                compile_variable(style, child, depth, is_param);
            }
            Some("key") => {
                compile_key(style, child, depth);
            }
            Some("decimal-format") => {
                compile_decimal_format(style, child);
            }
            Some("namespace-alias") => {
                compile_namespace_alias(style, child);
            }
            Some("attribute-set") => {
                compile_attribute_set(style, child, depth);
            }
            Some("strip-space") => {
                compile_space_rules(style, child, 1, depth);
            }
            Some("preserve-space") => {
                compile_space_rules(style, child, 0, depth);
            }
            Some("output") => {
                compile_output(style, child);
            }
            Some("stylesheet") | Some("transform") => {
                // UPSTREAM-PARITY (xslt.c xsltParseStylesheetTop): xsl:stylesheet
                // is not allowed nested inside a stylesheet.
                if let Some(n) = name.as_deref() {
                    emit_compile_error(
                        style,
                        child,
                        format!("xsltParseStylesheetTop: unknown {} element", n).as_bytes(),
                    );
                    (*style).errors += 1;
                }
            }
            _ => {
                // UPSTREAM-PARITY (xslt.c xsltParseStylesheetTop): any other
                // XSLT-namespace element at the top level is an unknown
                // stylesheet element and fails compilation.
                if let Some(n) = name.as_deref() {
                    emit_compile_error(
                        style,
                        child,
                        format!("xsltParseStylesheetTop: unknown {} element", n).as_bytes(),
                    );
                    (*style).errors += 1;
                }
            }
        }
        child = next;
    }
}

/// Check whether a node is an XSLT element with the given local name.
///
/// # SAFETY
///
/// - `node` must be a valid element node.
pub unsafe fn is_xslt_element(node: *mut _xmlNode, name: &str) -> bool {
    if node.is_null() || (*node).type_ != XML_ELEMENT_NODE as c_int {
        return false;
    }
    let ns = get_element_ns(node);
    if ns.as_deref() != Some(XSLT_NAMESPACE) {
        return false;
    }
    get_element_name(node).as_deref() == Some(name)
}

/// Check whether a node is in the XSLT namespace.
///
/// # SAFETY
///
/// - `node` must be a valid element node.
pub unsafe fn is_xslt_namespace(node: *mut _xmlNode) -> bool {
    if node.is_null() || (*node).type_ != XML_ELEMENT_NODE as c_int {
        return false;
    }
    get_element_ns(node).as_deref() == Some(XSLT_NAMESPACE)
}

/// Get the namespace URI of an element as a String.
///
/// # SAFETY
///
/// - `node` must be a valid element node.
pub unsafe fn get_element_ns(node: *mut _xmlNode) -> Option<String> {
    if node.is_null() || (*node).ns.is_null() || (*(*node).ns).href.is_null() {
        return None;
    }
    let bytes = core::ffi::CStr::from_ptr((*(*node).ns).href.cast()).to_bytes();
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// Get the local name of an element as a String.
///
/// # SAFETY
///
/// - `node` must be a valid element node.
pub unsafe fn get_element_name(node: *mut _xmlNode) -> Option<String> {
    if node.is_null() || (*node).name.is_null() {
        return None;
    }
    let bytes = core::ffi::CStr::from_ptr((*node).name.cast()).to_bytes();
    String::from_utf8_lossy(bytes).into_owned().into()
}

/// Preprocess the stylesheet's node tree.
///
/// # UPSTREAM-PARITY
///
/// Faithful port of the strict-mode behavior of
/// `xsltParsePreprocessStylesheetTree` (xslt.c, libxslt 1.1.45):
///
/// - adjacent text/CDATA-section nodes are merged into one text node;
/// - a merged run that is whitespace-only is removed, unless the parent
///   element has `xml:space="preserve"` or is `xsl:text`;
/// - comments and processing instructions are removed from the tree;
/// - CDATA-section nodes are converted to text nodes;
/// - whitespace-only text nodes directly preceding `xsl:param`/`xsl:sort`
///   are removed;
/// - elements in the XSLT "strip" set (`xsl:choose`, `xsl:call-template`,
///   `xsl:apply-templates`, `xsl:apply-imports`, `xsl:attribute-set`, and
///   the `xsl:stylesheet`/`xsl:transform` element itself) always strip
///   whitespace-only runs.
///
/// This explains the observable behavior verified against the oracle:
/// `<xsl:template><a>\n  X\n</a></xsl:template>` keeps the whitespace
/// around `X` (the merged run is not whitespace-only) while
/// `<xsl:template><a>\n  <b/></a></xsl:template>` strips it.
///
/// # SAFETY
///
/// - `root` must be a valid element node of the stylesheet document.
unsafe fn preprocess_stylesheet_tree(root: *mut _xmlNode, is_stylesheet: bool) {
    /// Per-element whitespace-handling state (upstream compiler-node-info).
    struct St {
        strip_whitespace: bool,
        preserve_whitespace: bool,
    }

    /// True when every byte is a whitespace character (upstream xsltIsBlank).
    unsafe fn is_blank(content: *const xmlChar) -> bool {
        if content.is_null() {
            return true;
        }
        core::ffi::CStr::from_ptr(content.cast())
            .to_bytes()
            .iter()
            .all(|&b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
    }

    /// Append `src` bytes to `dst`'s content (upstream xmlNodeAddContent).
    unsafe fn merge_text(dst: *mut _xmlNode, src: *const xmlChar) {
        if src.is_null() {
            return;
        }
        let src_len = crate::libxml2::xml::tree::xml_strlen(src) as usize;
        if src_len == 0 {
            return;
        }
        let cur = unsafe { (*dst).content };
        let cur_len = if cur.is_null() {
            0
        } else {
            crate::libxml2::xml::tree::xml_strlen(cur) as usize
        };
        let new_len = cur_len + src_len;
        let buf = crate::libxml2::abi::allocator::xmlMallocImpl(new_len + 1) as *mut xmlChar;
        if buf.is_null() {
            return;
        }
        if cur_len > 0 && !cur.is_null() {
            core::ptr::copy_nonoverlapping(cur, buf, cur_len);
        }
        core::ptr::copy_nonoverlapping(src, buf.add(cur_len), src_len);
        *buf.add(new_len) = 0;
        if !cur.is_null() {
            crate::libxml2::abi::allocator::xmlFreeImpl(cur as *mut core::ffi::c_void);
        }
        unsafe { (*dst).content = buf };
    }

    /// Convert a CDATA-section node to a text node.
    unsafe fn to_text(node: *mut _xmlNode) {
        if unsafe { (*node).type_ } != XML_CDATA_SECTION_NODE as c_int {
            return;
        }
        unsafe {
            (*node).type_ = XML_TEXT_NODE as c_int;
            let name = crate::libxml2::abi::allocator::xmlMallocImpl(5) as *mut xmlChar;
            if !name.is_null() {
                core::ptr::copy_nonoverlapping(c"text".as_ptr() as *const xmlChar, name, 5);
                (*node).name = name;
            }
        }
    }

    /// The xml:space attribute value of an element (1 = preserve,
    /// 0 = default, -1 = unset).
    unsafe fn xml_space(node: *mut _xmlNode) -> c_int {
        let mut attr = unsafe { (*node).properties };
        while !attr.is_null() {
            let a = unsafe { &*attr };
            let ns_is_xml = if a.ns.is_null() {
                false
            } else {
                let prefix = unsafe { (*a.ns).prefix };
                !prefix.is_null()
                    && unsafe { *prefix == b'x' }
                    && unsafe { *prefix.add(1) == b'm' }
                    && unsafe { *prefix.add(2) == b'l' }
                    && unsafe { *prefix.add(3) == 0 }
            };
            if ns_is_xml && !a.name.is_null() && unsafe { *a.name == b's' } {
                let name = crate::libxml2::abi::versioning::c_str_to_bytes(
                    a.name as *const std::os::raw::c_char,
                )
                .unwrap_or(b"");
                if name == b"space" && !a.children.is_null() {
                    let val = crate::libxml2::abi::versioning::c_str_to_bytes(unsafe {
                        (*a.children).content
                    }
                        as *const std::os::raw::c_char)
                    .unwrap_or(b"");
                    if val == b"preserve" {
                        return 1;
                    }
                    if val == b"default" {
                        return 0;
                    }
                }
            }
            attr = a.next;
        }
        -1
    }

    /// Apply the end-of-text-run strip check (upstream `end_of_text`).
    /// Returns true when the node was scheduled for deletion.
    unsafe fn check_strip(node: *mut _xmlNode, st: &St, delete: &mut Vec<*mut _xmlNode>) {
        if node.is_null() {
            return;
        }
        let content = unsafe { (*node).content };
        let blank = content.is_null() || unsafe { *content == 0 } || is_blank(content);
        if blank && (st.strip_whitespace || !st.preserve_whitespace) {
            delete.push(node);
        } else {
            to_text(node);
        }
    }

    unsafe fn walk(children: *mut _xmlNode, st: &St, stylesheet_depth: bool, _top_level: bool) {
        let mut cur = children;
        let mut text_node: *mut _xmlNode = ptr::null_mut();
        let mut delete: Vec<*mut _xmlNode> = Vec::new();

        while !cur.is_null() {
            let next = unsafe { (*cur).next };
            for d in delete.drain(..) {
                crate::libxml2::xml::tree::unlink_node(d);
                crate::libxml2::xml::tree::free_node(d);
            }

            match unsafe { (*cur).type_ } {
                t if t == XML_ELEMENT_NODE as c_int => {
                    // Compute the state for this element's content. Upstream
                    // resets stripWhitespace to 0 for every element (only the
                    // listed XSLT instructions set it to 1);
                    // preserveWhitespace is inherited and can be changed by
                    // xml:space or xsl:text.
                    let mut nst = St {
                        strip_whitespace: false,
                        preserve_whitespace: st.preserve_whitespace,
                    };
                    if !unsafe { (*cur).children }.is_null() {
                        match xml_space(cur) {
                            1 => nst.preserve_whitespace = true,
                            0 => nst.preserve_whitespace = false,
                            _ => {}
                        }
                    }
                    if is_xslt_element(cur, "text") {
                        nst.preserve_whitespace = true;
                    } else if is_xslt_element(cur, "choose")
                        || is_xslt_element(cur, "call-template")
                        || is_xslt_element(cur, "apply-templates")
                        || is_xslt_element(cur, "apply-imports")
                        || is_xslt_element(cur, "attribute-set")
                    {
                        nst.strip_whitespace = true;
                    } else if stylesheet_depth {
                        // The xsl:stylesheet/xsl:transform element itself.
                        nst.strip_whitespace = true;
                    } else if is_xslt_element(cur, "param") || is_xslt_element(cur, "sort") {
                        // Remove whitespace-only text nodes directly before
                        // xsl:param / xsl:sort (upstream default case).
                        let mut prev = unsafe { (*cur).prev };
                        while !prev.is_null()
                            && unsafe { (*prev).type_ } == XML_TEXT_NODE as c_int
                            && is_blank(unsafe { (*prev).content })
                        {
                            let p = prev;
                            prev = unsafe { (*prev).prev };
                            crate::libxml2::xml::tree::unlink_node(p);
                            crate::libxml2::xml::tree::free_node(p);
                        }
                    }
                    // libxslt 1.1.39 xsltPreprocessStylesheet skips the
                    // content of xsl:text, which xsltParseTemplateContent
                    // then takes as it is.
                    if !unsafe { (*cur).children }.is_null() && !is_xslt_element(cur, "text") {
                        walk(unsafe { (*cur).children }, &nst, false, false);
                    }
                }
                t if t == XML_TEXT_NODE as c_int || t == XML_CDATA_SECTION_NODE as c_int => {
                    // Strict mode: merge adjacent text nodes.
                    if text_node.is_null() {
                        text_node = cur;
                    } else {
                        merge_text(text_node, unsafe { (*cur).content });
                        delete.push(cur);
                    }
                    let end_of_run = unsafe { (*cur).next }.is_null()
                        || unsafe { (*(*cur).next).type_ } == XML_ELEMENT_NODE as c_int;
                    if end_of_run {
                        check_strip(text_node, st, &mut delete);
                        text_node = ptr::null_mut();
                    }
                }
                t if t == XML_COMMENT_NODE as c_int || t == XML_PI_NODE as c_int => {
                    // A comment/PI terminates the pending text run: the
                    // whitespace-only run BEFORE it must be stripped on its
                    // own (upstream xslt.c preprocessing treats the deleted
                    // node as a run boundary), otherwise it merges with the
                    // text after the comment and leaks blank lines into the
                    // template output (xslt010_gt10129 blank-row diff).
                    if !text_node.is_null() {
                        check_strip(text_node, st, &mut delete);
                        text_node = ptr::null_mut();
                    }
                    delete.push(cur);
                }
                _ => {}
            }
            cur = next;
        }
        for d in delete {
            crate::libxml2::xml::tree::unlink_node(d);
            crate::libxml2::xml::tree::free_node(d);
        }
    }

    let st = St {
        strip_whitespace: false,
        preserve_whitespace: false,
    };
    walk(unsafe { (*root).children }, &st, is_stylesheet, true);
}

/// Compile a simplified stylesheet: a literal result element with an
/// implicit `<xsl:template match="/">` (xslt.c xsltParseStylesheetProcess),
/// whose element is the document.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn compile_simplified(style: *mut _xsltStylesheet, root: *mut _xmlNode) {
    // An include's shell: the including stylesheet compiles it.
    if crate::libxml2::xslt::stylesheet::draws_nothing(style as *const c_void) {
        return;
    }
    let templ = libc::calloc(1, core::mem::size_of::<_xsltTemplate>()) as *mut _xsltTemplate;
    if templ.is_null() {
        return;
    }
    (*templ).priority = crate::libxml2::xslt::patterns::XSLT_PAT_NO_PRIORITY;
    (*templ).next = (*style).templates;
    (*style).templates = templ;
    (*templ).r#match = crate::libxml2::xml::string::xml_strdup(c"/".as_ptr() as *const xmlChar);
    (*templ).style = style;
    (*templ).elem = (*style).doc as *mut _xmlNode;
    (*templ).content = root;
    crate::libxml2::xslt::patterns::xsltAddTemplate(style, templ, ptr::null(), ptr::null());
}

/// Compile an `xsl:template` element (xslt.c xsltParseStylesheetTemplate):
/// the template is linked first, its attributes read, its content
/// precomputed, then it goes in the template tables (pattern.c
/// xsltAddTemplate), which compile its pattern.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn compile_template(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    _depth: c_int,
) {
    // The shell of an included stylesheet has no templates: C parses the
    // include into the including stylesheet, which compiles them.
    if crate::libxml2::xslt::stylesheet::draws_nothing(style as *const c_void) {
        return;
    }
    let templ = libc::calloc(1, core::mem::size_of::<_xsltTemplate>()) as *mut _xsltTemplate;
    if templ.is_null() {
        return;
    }
    (*templ).priority = crate::libxml2::xslt::patterns::XSLT_PAT_NO_PRIORITY;
    (*templ).next = (*style).templates;
    (*style).templates = templ;
    (*templ).style = style;
    set_inherited_ns(style, templ, inst);

    // The mode, a QName.
    let mut mode = get_prop(inst, c"mode".as_ptr() as *const xmlChar);
    if !mode.is_null() {
        let uri = crate::libxml2::abi::exports_xslt_avt::xsltGetQNameURI(inst, &mut mode);
        if mode.is_null() {
            (*style).errors += 1;
            return;
        }
        (*templ).mode = mode;
        if !uri.is_null() {
            (*templ).modeURI = crate::libxml2::xml::string::xml_strdup(uri);
        }
    }
    (*templ).r#match = get_prop(inst, c"match".as_ptr() as *const xmlChar);
    let priority = get_prop(inst, c"priority".as_ptr() as *const xmlChar);
    if !priority.is_null() {
        #[allow(clippy::cast_possible_truncation)]
        {
            (*templ).priority =
                crate::libxml2::abi::exports_xml2::xmlXPathCastStringToNumber(priority) as f32;
        }
        libc::free(priority as *mut libc::c_void);
    }
    // The name, a QName whose local part is an NCName.
    let mut name = get_prop(inst, c"name".as_ptr() as *const xmlChar);
    if !name.is_null() {
        let uri = crate::libxml2::abi::exports_xslt_avt::xsltGetQNameURI(inst, &mut name);
        if name.is_null() {
            (*style).errors += 1;
            return;
        }
        if crate::libxml2::abi::exports_xml2::xmlValidateNCName(name, 0) != 0 {
            let mut m = b"xsl:template : error invalid name '".to_vec();
            m.extend_from_slice(std::ffi::CStr::from_ptr(name.cast()).to_bytes());
            m.extend_from_slice(b"'\n");
            crate::libxml2::xslt::errors::transform_error_msg(ptr::null_mut(), style, inst, &m);
            (*style).errors += 1;
            libc::free(name.cast());
            return;
        }
        (*templ).name = name;
        if !uri.is_null() {
            (*templ).nameURI = crate::libxml2::xml::string::xml_strdup(uri);
        }
    }

    // xsltParseTemplateContent, then the pattern.
    if !(*style).defaultAlias.is_null() {
        apply_default_alias(style, (*inst).children);
    }
    validate_content_selects(style, (*inst).children);
    (*templ).elem = inst;
    (*templ).content = (*inst).children;
    crate::libxml2::xslt::patterns::xsltAddTemplate(style, templ, (*templ).mode, (*templ).modeURI);
}

/// Compile an `xsl:variable` or `xsl:param` element.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn compile_variable(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    depth: c_int,
    is_param: c_int,
) {
    // variables.c xsltParseGlobalVariable and xsltParseGlobalParam: the
    // instruction is precomputed, then its content parsed, before the
    // content is registered (xsl:text gives way to its children).
    if crate::libxml2::xslt::compiler::is_top_level_instruction(inst) {
        validate_one_select(style, inst);
        validate_content_selects(style, (*inst).children);
    }
    let var = libc::calloc(1, core::mem::size_of::<_xsltStackElem>()) as *mut _xsltStackElem;
    if var.is_null() {
        return;
    }
    // UPSTREAM-PARITY: xsltStackElem has no style/inst/depth fields; the
    // scope level lives in `level`, the PARAM marker in `flags`.
    (*var).level = depth;
    (*var).flags = if is_param != 0 { 2 } else { 0 }; // PARAM flag

    let name = get_prop(inst, c"name".as_ptr() as *const xmlChar);
    if !name.is_null() {
        (*var).name = name;
    }
    let select = get_prop(inst, c"select".as_ptr() as *const xmlChar);
    if !select.is_null() {
        (*var).select = select;
    }
    // Content (inline value template).
    (*var).tree = (*inst).children;
    crate::libxml2::xslt::variables::note_global_elem(var, inst);

    // variables.c xsltRegisterGlobalVariable: a variable named as an
    // earlier variable of this stylesheet is an error, once per earlier
    // one.
    if is_param == 0 && !name.is_null() {
        let raw = core::ffi::CStr::from_ptr(name.cast::<libc::c_char>()).to_bytes();
        let mine = crate::libxml2::xslt::variables::runtime::expanded_name(inst, raw);
        let mut earlier = Vec::new();
        let mut cur = (*style).variables;
        while !cur.is_null() {
            earlier.push(cur);
            cur = (*cur).next;
        }
        for prev in earlier.into_iter().rev() {
            if (*prev).flags & 2 == 0
                && crate::libxml2::xslt::variables::runtime::declared_name(prev).as_ref()
                    == Some(&mine)
            {
                let mut m = b"redefinition of global variable ".to_vec();
                m.extend_from_slice(&mine.0);
                m.push(b'\n');
                crate::libxml2::xslt::errors::transform_error_msg(ptr::null_mut(), style, inst, &m);
                (*style).errors += 1;
            }
        }
    }

    // Add to the stylesheet's variable list (upstream: `variables` is the
    // xsltStackElem list head).
    (*var).next = (*style).variables;
    (*style).variables = var;
}

/// Compile an `xsl:key` element.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn compile_key(style: *mut _xsltStylesheet, inst: *mut _xmlNode, _depth: c_int) {
    // An include's shell stylesheet is compiled again by its parent.
    if crate::libxml2::xslt::stylesheet::draws_nothing(style as *const c_void) {
        return;
    }
    crate::libxml2::xslt::keys::xslt_parse_stylesheet_key(style, inst);
}

/// Compile an `xsl:decimal-format` element.
///
/// UPSTREAM-PARITY (xslt.c `xsltParseStylesheetDecimalFormat`):
///
/// - With no `name` attribute the **default** decimal format (the chain
///   head, created by `xsltNewStylesheetInternal`) is customized in place.
/// - With a `name` the QName is validated, its prefix resolved against the
///   element's in-scope namespaces, an existing format with the same QName
///   is rejected ("already exists" warning), and the new format is
///   **appended** after the default.
///
/// # SAFETY
///
/// - All pointers must be valid.
pub(crate) unsafe fn compile_decimal_format(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    if style.is_null() || inst.is_null() {
        return;
    }
    let name = get_prop(inst, c"name".as_ptr() as *const xmlChar);
    let fmt: *mut _xsltDecimalFormat;
    let mut ns_uri: *const xmlChar = ptr::null();

    if name.is_null() {
        // No name: customize the default format in place.
        fmt = (*style).decimalFormat;
        if fmt.is_null() {
            return;
        }
    } else {
        // Validate the QName (upstream xmlValidateQName).
        let bytes = core::ffi::CStr::from_ptr(name.cast()).to_bytes();
        let mut valid = !bytes.is_empty() && !bytes.iter().any(|b| b.is_ascii_whitespace());
        let colon = bytes.iter().position(|&b| b == b':');
        if let Some(idx) = colon {
            if idx == 0 || idx + 1 >= bytes.len() || bytes[idx + 1..].contains(&b':') {
                valid = false;
            }
        }
        if !valid {
            let msg = format!(
                "xsl:decimal-format: Invalid QName '{}'\n",
                String::from_utf8_lossy(bytes)
            );
            emit_compile_error(style, inst, msg.as_bytes());
            (*style).warnings += 1;
            libc::free(name as *mut libc::c_void);
            return;
        }
        // Resolve the namespace URI for a prefixed QName.
        let local_name: *mut xmlChar;
        if let Some(idx) = colon {
            let mut prefix_buf = bytes[..idx].to_vec();
            prefix_buf.push(0);
            let ns = search_ns((*inst).doc, inst, prefix_buf.as_ptr() as *const xmlChar);
            if ns.is_null() {
                // Upstream xsltGetQNameURI: unresolvable prefix -> warning.
                let msg = format!(
                    "xsl:decimal-format: Invalid QName '{}'\n",
                    String::from_utf8_lossy(bytes)
                );
                emit_compile_error(style, inst, msg.as_bytes());
                (*style).warnings += 1;
                libc::free(name as *mut libc::c_void);
                return;
            }
            ns_uri = (*ns).href;
            let mut owned = bytes[idx + 1..].to_vec();
            owned.push(0);
            local_name = libc::malloc(owned.len()) as *mut xmlChar;
            if local_name.is_null() {
                libc::free(name as *mut libc::c_void);
                return;
            }
            libc::memcpy(
                local_name as *mut libc::c_void,
                owned.as_ptr() as *const libc::c_void,
                owned.len(),
            );
            libc::free(name as *mut libc::c_void);
        } else {
            local_name = name;
        }
        // Reject duplicate QNames (upstream "already exists" warning).
        let existing = crate::libxml2::abi::exports_xslt_exec::xsltDecimalFormatGetByQName(
            style, ns_uri, local_name,
        );
        if !existing.is_null() {
            let msg = format!(
                "xsltParseStylestyleDecimalFormat: {} already exists\n",
                String::from_utf8_lossy(unsafe {
                    core::ffi::CStr::from_ptr(local_name.cast()).to_bytes()
                })
            );
            emit_compile_error(style, inst, msg.as_bytes());
            (*style).warnings += 1;
            libc::free(local_name as *mut libc::c_void);
            return;
        }
        // Create the new format and append it after the default (upstream
        // walks to the tail).
        fmt =
            libc::calloc(1, core::mem::size_of::<_xsltDecimalFormat>()) as *mut _xsltDecimalFormat;
        if fmt.is_null() {
            libc::free(local_name as *mut libc::c_void);
            return;
        }
        (*fmt).name = local_name;
        // Borrowed ns href (the stylesheet document owns it and outlives
        // the format list; see xsltFreeStylesheet ordering).
        (*fmt).nsUri = ns_uri;
        let mut tail = (*style).decimalFormat;
        while !tail.is_null() && !(*tail).next.is_null() {
            tail = (*tail).next;
        }
        if !tail.is_null() {
            (*tail).next = fmt;
        } else {
            (*style).decimalFormat = fmt;
        }
    }
    // Attribute characters (applied to the default in place, or to the
    // freshly created named format).
    set_fmt_char(fmt, inst, b"decimal-separator\0", b".\0", 0);
    set_fmt_char(fmt, inst, b"grouping-separator\0", b",\0", 1);
    set_fmt_char(fmt, inst, b"infinity\0", b"Infinity\0", 2);
    set_fmt_char(fmt, inst, b"minus-sign\0", b"-\0", 3);
    set_fmt_char(fmt, inst, b"NaN\0", b"NaN\0", 4);
    set_fmt_char(fmt, inst, b"percent\0", b"%\0", 5);
    set_fmt_char(fmt, inst, b"per-mille\0", "‰".as_bytes(), 6);
    set_fmt_char(fmt, inst, b"zero-digit\0", b"0\0", 7);
    set_fmt_char(fmt, inst, b"digit\0", b"#\0", 8);
    set_fmt_char(fmt, inst, b"pattern-separator\0", b";\0", 9);
}

/// Emit a stylesheet-compile error through the XSLT error machinery with
/// upstream-identical observable output (message without a trailing
/// newline; the error channel appends one).
///
/// # SAFETY
///
/// - `style`/`inst` may be NULL.
unsafe fn emit_compile_error(style: *mut _xsltStylesheet, inst: *mut _xmlNode, msg: &[u8]) {
    {
        let mut buf = msg.to_vec();
        buf.push(0);
        crate::libxml2::xslt::errors::xsltTransformError(
            ptr::null_mut(),
            style,
            inst,
            buf.as_ptr() as *const c_char,
        );
    }
}

/// Set a decimal format character from the instruction attributes or default.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn set_fmt_char(
    fmt: *mut _xsltDecimalFormat,
    inst: *mut _xmlNode,
    attr_name: &[u8],
    default: &[u8],
    field: c_int,
) {
    let mut full = attr_name.to_vec();
    full.push(0);
    // UPSTREAM-PARITY: the character comes from the `xsl:decimal-format`
    // instruction's attribute (xslt.c xsltParseStylesheetDecimalFormat), or
    // the standard default when the attribute is absent.
    let val = get_prop(inst, full.as_ptr() as *const xmlChar);
    let chosen = if !val.is_null() {
        val
    } else {
        alloc_str(default)
    };
    // Free any previous value (the default format may be customized in
    // place by a name-less xsl:decimal-format, exactly as upstream frees
    // the old field before assigning).
    match field {
        0 => {
            if !(*fmt).decimalPoint.is_null() {
                libc::free((*fmt).decimalPoint as *mut libc::c_void);
            }
            (*fmt).decimalPoint = chosen;
        }
        1 => {
            if !(*fmt).grouping.is_null() {
                libc::free((*fmt).grouping as *mut libc::c_void);
            }
            (*fmt).grouping = chosen;
        }
        2 => {
            if !(*fmt).infinity.is_null() {
                libc::free((*fmt).infinity as *mut libc::c_void);
            }
            (*fmt).infinity = chosen;
        }
        3 => {
            if !(*fmt).minusSign.is_null() {
                libc::free((*fmt).minusSign as *mut libc::c_void);
            }
            (*fmt).minusSign = chosen;
        }
        4 => {
            if !(*fmt).noNumber.is_null() {
                libc::free((*fmt).noNumber as *mut libc::c_void);
            }
            (*fmt).noNumber = chosen;
        }
        5 => {
            if !(*fmt).percent.is_null() {
                libc::free((*fmt).percent as *mut libc::c_void);
            }
            (*fmt).percent = chosen;
        }
        6 => {
            if !(*fmt).permille.is_null() {
                libc::free((*fmt).permille as *mut libc::c_void);
            }
            (*fmt).permille = chosen;
        }
        7 => {
            if !(*fmt).zeroDigit.is_null() {
                libc::free((*fmt).zeroDigit as *mut libc::c_void);
            }
            (*fmt).zeroDigit = chosen;
        }
        8 => {
            if !(*fmt).digit.is_null() {
                libc::free((*fmt).digit as *mut libc::c_void);
            }
            (*fmt).digit = chosen;
        }
        _ => {
            if !(*fmt).patternSeparator.is_null() {
                libc::free((*fmt).patternSeparator as *mut libc::c_void);
            }
            (*fmt).patternSeparator = chosen;
        }
    }
}

/// Allocate a NUL-terminated string.
fn alloc_str(bytes: &[u8]) -> *mut xmlChar {
    crate::libxml2::xml::string::bytes_to_xmlstr(bytes)
}

/// Compile an `xsl:namespace-alias` element.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn compile_namespace_alias(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    crate::libxml2::abi::exports_xslt_avt::xsltNamespaceAlias(style, inst);
}

/// Compile an `xsl:attribute-set` element.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn compile_attribute_set(style: *mut _xsltStylesheet, inst: *mut _xmlNode, _depth: c_int) {
    // The stylesheet an xsl:include is first parsed into has no C
    // counterpart: its sets are compiled once, into the including
    // stylesheet, which C parses the include into.
    if crate::libxml2::xslt::stylesheet::draws_nothing(style as *const c_void) {
        return;
    }
    crate::libxml2::xslt::attributes::xslt_parse_stylesheet_attribute_set(style, inst);
}

/// Compile `xsl:strip-space` or `xsl:preserve-space` elements.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn compile_space_rules(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    strip: c_int,
    depth: c_int,
) {
    // libxslt 1.1.39 xsltParseStylesheetStripSpace creates
    // style->stripSpaces first; xsltParseStylesheetPreserveSpace only once
    // the elements attribute is there.
    if strip != 0 {
        draw_for_table(style as *const c_void, CTable::StripSpaces);
    }
    let elements = get_prop(inst, c"elements".as_ptr() as *const xmlChar);
    if elements.is_null() {
        return;
    }
    if strip == 0 {
        draw_for_table(style as *const c_void, CTable::StripSpaces);
    }
    // Split on whitespace.
    let bytes = core::ffi::CStr::from_ptr(elements.cast()).to_bytes();
    for name in bytes
        .split(|b| *b == b' ' || *b == b'\t' || *b == b'\n' || *b == b'\r')
        .filter(|s| !s.is_empty())
    {
        let mut cname = name.to_vec();
        cname.push(0);
        let entry = libc::calloc(
            1,
            core::mem::size_of::<crate::libxml2::xslt::whitespace::_xsltStripSpace>(),
        ) as *mut crate::libxml2::xslt::whitespace::_xsltStripSpace;
        if entry.is_null() {
            continue;
        }
        (*entry).name = alloc_str(&cname);
        (*entry).depth = depth;
        if strip != 0 {
            (*entry).next =
                (*style).stripSpaces as *mut crate::libxml2::xslt::whitespace::_xsltStripSpace;
            (*style).stripSpaces = entry as *mut c_void;
        } else {
            // UPSTREAM-PARITY: upstream keeps only a stripSpaces hash + a
            // stripAll flag; the candidate's preserve-list head is carried in
            // the unused nsDefs void* slot (documented divergence).
            (*entry).next =
                (*style).nsDefs as *mut crate::libxml2::xslt::whitespace::_xsltStripSpace;
            (*style).nsDefs = entry as *mut c_void;
        }
    }
    libc::free(elements as *mut libc::c_void);
}

/// Compile the `xsl:output` element into the stylesheet's output settings.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn compile_output(style: *mut _xsltStylesheet, inst: *mut _xmlNode) {
    // libxslt 1.1.39 xsltParseStylesheetOutput. The stylesheet an
    // xsl:include is first parsed into has no C counterpart: the including
    // stylesheet, which C parses the include into, keeps the settings.
    if !crate::libxml2::xslt::stylesheet::draws_nothing(style as *const c_void) {
        crate::libxml2::abi::exports_xslt_compile::xsltParseStylesheetOutput(style, inst);
    }
}

/// Move the precomputed instructions (`style->preComps`) of an included
/// stylesheet to the including one, ahead of its own.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn move_pre_comps(src: *mut _xsltStylesheet, dst: *mut _xsltStylesheet) {
    use crate::libxml2::abi::exports_xslt_compile::_xsltElemPreComp;
    let head = (*src).preComps as *mut _xsltElemPreComp;
    if head.is_null() {
        return;
    }
    let mut last = head;
    while !(*last).next.is_null() {
        last = (*last).next;
    }
    (*last).next = (*dst).preComps as *mut _xsltElemPreComp;
    (*dst).preComps = head as *mut c_void;
    (*src).preComps = ptr::null_mut();
}

/// Merge strip/preserve-space rules from an included stylesheet.
///
/// # SAFETY
///
/// - All pointers must be valid.
unsafe fn merge_strip_spaces(src: *mut _xsltStylesheet, dst: *mut _xsltStylesheet) {
    let mut cur = (*src).stripSpaces as *mut crate::libxml2::xslt::whitespace::_xsltStripSpace;
    while !cur.is_null() {
        let next = (*cur).next;
        (*cur).next = (*dst).stripSpaces as *mut crate::libxml2::xslt::whitespace::_xsltStripSpace;
        (*dst).stripSpaces = cur as *mut c_void;
        cur = next;
    }
    (*src).stripSpaces = ptr::null_mut();
    let mut cur = (*src).nsDefs as *mut crate::libxml2::xslt::whitespace::_xsltStripSpace;
    while !cur.is_null() {
        let next = (*cur).next;
        (*cur).next = (*dst).nsDefs as *mut crate::libxml2::xslt::whitespace::_xsltStripSpace;
        (*dst).nsDefs = cur as *mut c_void;
        cur = next;
    }
    (*src).nsDefs = ptr::null_mut();
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ptr;

    /// Verify that `compile` with NULL arguments returns `-1`.
    ///
    /// # Safety
    ///
    /// - `compile` rejects NULL `style`/`doc` before any dereference, so
    ///   passing `ptr::null_mut()` for both is safe and no raw pointer is
    ///   read inside the unsafe block.
    #[test]
    fn test_compile_null() {
        unsafe {
            assert_eq!(compile(ptr::null_mut(), ptr::null_mut()), -1);
        }
    }

    /// Verify the element/namespace helpers tolerate NULL nodes.
    ///
    /// # Safety
    ///
    /// - `is_xslt_element`, `is_xslt_namespace`, `get_element_ns`, and
    ///   `get_element_name` all return early on a NULL `node` (or NULL
    ///   `ns`/`name` fields) before dereferencing, so passing
    ///   `ptr::null_mut()` is safe and reads no memory.
    #[test]
    fn test_is_xslt_element_null() {
        unsafe {
            assert!(!is_xslt_element(ptr::null_mut(), "template"));
            assert!(!is_xslt_namespace(ptr::null_mut()));
            assert!(get_element_ns(ptr::null_mut()).is_none());
            assert!(get_element_name(ptr::null_mut()).is_none());
        }
    }

    /// Compile a simplified stylesheet (literal result element) and check
    /// the implicit template wrapping the root element.
    ///
    /// # Safety
    ///
    /// - `doc` and `root` are live nodes created by `new_doc`/`new_node`
    ///   and linked with `doc_set_root_element`; `style` is a zeroed
    ///   `_xsltStylesheet` from `libc::calloc`, both required by `compile`.
    /// - `compile` stores `doc` into `style->doc`, so `xsltFreeStylesheet`
    ///   (which owns the stylesheet document) is the single release path;
    ///   the templates list it walks is valid after compilation.
    #[test]
    fn test_compile_simplified_stylesheet() {
        unsafe {
            // A simplified stylesheet: literal result element <html> with the
            // required xsl:version attribute (upstream xslt.c
            // xsltParseStylesheetProcess rejects simplified roots without it).
            let xsl = b"<?xml version=\"1.0\"?><html xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" xsl:version=\"1.0\"><body></body></html>\0";
            let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                xsl.as_ptr() as *const c_char,
                (xsl.len() - 1) as c_int,
                ptr::null(),
                ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            let root = doc_get_root_element(doc);
            assert!(!root.is_null());
            let style =
                libc::calloc(1, core::mem::size_of::<_xsltStylesheet>()) as *mut _xsltStylesheet;
            let ret = compile(style, doc);
            assert_eq!(ret, 0);
            assert_eq!((*style).doc, doc);
            assert!(!(*style).templates.is_null());
            // The implicit template's content is the root element.
            assert_eq!((*(*style).templates).content, root);
            crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
        }
    }

    /// A malformed `select` on `xsl:value-of` is reported at compile time
    /// and increments `style->errors`.
    ///
    /// # Safety
    ///
    /// - The `xsl` byte string is a valid NUL-terminated buffer passed to
    ///   `xmlReadMemory`, which returns a valid document (asserted
    ///   non-NULL) or NULL that `compile` rejects.
    /// - `style` is a zeroed `_xsltStylesheet` from `libc::calloc` as
    ///   required by `compile`; `xsltFreeStylesheet` releases `style` and
    ///   the stylesheet document it owns.
    #[test]
    fn test_compile_bad_select_reports_error() {
        // UPSTREAM-PARITY (preproc.c xsltPreCompute): a malformed select on
        // xsl:value-of is reported at stylesheet-compile time and increments
        // style->errors (xsltproc exits 5).
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\n\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\n\
              <xsl:template match=\"/\">\n\
                <xsl:value-of select=\"number(&apos;x&apos;\"/>\n\
              </xsl:template>\n\
            </xsl:stylesheet>\0";
            let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                xsl.as_ptr() as *const c_char,
                (xsl.len() - 1) as c_int,
                c"bad.xsl".as_ptr() as *const c_char,
                ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            let style =
                libc::calloc(1, core::mem::size_of::<_xsltStylesheet>()) as *mut _xsltStylesheet;
            let ret = compile(style, doc);
            assert_eq!(ret, 0);
            assert!(
                (*style).errors > 0,
                "malformed select must increment style->errors (got {})",
                (*style).errors
            );
            // xsltFreeStylesheet owns the stylesheet document.
            crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
        }
    }

    /// An `xsl:sort` outside `apply-templates`/`for-each` is reported at
    /// compile time and increments `style->errors`.
    ///
    /// # Safety
    ///
    /// - The `xsl` byte string is a valid NUL-terminated buffer passed to
    ///   `xmlReadMemory`, which returns a valid document (asserted
    ///   non-NULL) or NULL that `compile` rejects.
    /// - `style` is a zeroed `_xsltStylesheet` from `libc::calloc` as
    ///   required by `compile`; `xsltFreeStylesheet` releases `style` and
    ///   the stylesheet document it owns.
    #[test]
    fn test_compile_sort_outside_context_reports_error() {
        // UPSTREAM-PARITY (preproc.c xsltCheckParentElement): xsl:sort
        // outside xsl:apply-templates/xsl:for-each reports "element sort is
        // not allowed within that context" and increments style->errors.
        unsafe {
            let xsl = b"<?xml version=\"1.0\"?>\n\
            <xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\n\
              <xsl:template match=\"/\">\n\
                <xsl:sort select=\"title\"/>\n\
              </xsl:template>\n\
            </xsl:stylesheet>\0";
            let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
                xsl.as_ptr() as *const c_char,
                (xsl.len() - 1) as c_int,
                c"bad.xsl".as_ptr() as *const c_char,
                ptr::null(),
                0,
            );
            assert!(!doc.is_null());
            let style =
                libc::calloc(1, core::mem::size_of::<_xsltStylesheet>()) as *mut _xsltStylesheet;
            let ret = compile(style, doc);
            assert_eq!(ret, 0);
            assert!(
                (*style).errors > 0,
                "sort outside apply-templates/for-each must be an error"
            );
            // xsltFreeStylesheet owns the stylesheet document.
            crate::libxml2::xslt::stylesheet::xsltFreeStylesheet(style);
        }
    }
}
