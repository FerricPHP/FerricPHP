// Derived from libxslt 1.1.45 pattern.c, through libxml-rs 0.1.0-alpha.60 src/xslt/templates/mod.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT template representation and matching (§33, §85 Phase 8).
//!
//! Templates are the core of XSLT processing. Each template has a match pattern,
//! optional name, mode, priority, and content (instruction tree).
//!
//! This module implements:
//! - Template lifecycle: creation, insertion (priority-ordered), teardown
//! - Template matching: finding the best-matching template for a source node
//!   in a given mode (XSLT 1.0 §5.2)
//! - Named template lookup
//! - Default priority computation from pattern AST nodes (XSLT 1.0 §5.5)
//!
//! # Match pattern storage
//!
//! The `_xsltTemplate.match` field stores the compiled pattern as a
//! `*mut _xsltPattern` cast to `*mut _xmlNode`. This is safe because
//! both are pointer-sized and the field is only ever accessed by casting
//! back to the correct type. The pattern lifecycle functions in the
//! `patterns` module handle the actual allocation, deallocation, and
//! matching logic.
//!
//! # Upstream contract
//!
//! Parity target: upstream libxslt `templates.c` (1.1.45;
//! `SRC-LIBXSLT-1.1.42-TEMPLATES-C` under oracle/historical/src).
//! Subsystem census: xslt-templates, xslt-priorities. ABI surface:
//! `xsltAddTemplate`, `xsltLookupTemplate`, `xsltFreeTemplate`,
//! `xsltFreeTemplates`, plus the matching entry points used by the
//! transform engine.
//!
//! # Conceptual behavior
//!
//! Templates are inserted into the stylesheet list in priority order
//! (highest first); equal priorities are ordered by import depth
//! (last imported first), implementing XSLT 1.0 conflict resolution.
//! Matching finds the highest-priority template whose pattern matches the
//! node in the given mode; named templates are looked up by name;
//! `xsl:apply-imports` resolves through the import chain (transform
//! module). Default priorities come from the pattern AST per XSLT 1.0
//! §5.5.
//!
//! # Ownership & safety invariants
//!
//! Template content nodes are owned by the stylesheet document and must
//! never be freed by `xsltFreeTemplate` (R-000103: the original
//! implementation double-freed them with `xsltFreeStylesheet`); only the
//! heap-copied name/mode strings and the compiled pattern are freed here.
//! The `match` slot is a pointer-punning reuse of the `_xsltTemplate`
//! layout (R-000140 mirror) — always cast back before use.
//!
//! # Historical quirks & epochs
//!
//! R-000103 (Phase 8) corrected the content ownership to match upstream.
//! R-000140 covered the `_xslt*` ABI mirrors. E-008 (atlas/
//! SEMANTIC_EPOCHS.md): template selection output is frozen in the
//! byte-identical xsltproc epoch (1.1.26, 2009, through 1.1.45). The
//! import-depth tiebreak is carried in the candidate `position` field
//! (see imports module).
//!
//! # Deliberate oddities
//!
//! - Upstream `_xsltTemplate` has no flags field; the candidate derives
//!   HAS_MATCH/HAS_NAME/HAS_MODE/HAS_PRIORITY from the compiled fields
//!   (annotated in `xsltAddTemplate`).
//! - Priority ties use `f64::EPSILON` comparison on the stored priority
//!   (f32 upstream), a faithful tolerance for cross-layout priorities.
//!
//! # Proving courts
//!
//! CLI-XSLTPROC (apply-templates/match corpus), XSLT-001, the in-crate
//! template tests, and `cargo test`.
//!
//! # Tempting simplifications that would break parity
//!
//! - Freeing template content in `xsltFreeTemplate` reintroduces the
//!   R-000103 double-free; content belongs to the stylesheet document.
//! - Sorting templates without the import-depth tiebreak breaks import
//!   precedence (the last import wins on equal priority).
//! - Matching by name only (ignoring mode) breaks mode-specific template
//!   selection.

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::string::xml_strcmp;
use crate::libxml2::xslt::patterns::{_xsltPattern, xsltFreePattern};
use std::os::raw::{c_int, c_void};
use std::ptr;

// ── Re-export xmlElementType variants for readability ────────────────────

// ── Template flags ───────────────────────────────────────────────────────

/// Template has a `match` attribute.
pub const XSLT_TEMPLATE_HAS_MATCH: c_int = 1 << 0;

/// Template has a `name` attribute.
pub const XSLT_TEMPLATE_HAS_NAME: c_int = 1 << 1;

/// Template has a `mode` attribute.
pub const XSLT_TEMPLATE_HAS_MODE: c_int = 1 << 2;

/// Template has an explicit `priority` attribute.
pub const XSLT_TEMPLATE_HAS_PRIORITY: c_int = 1 << 3;

// ── Template list management ─────────────────────────────────────────────

/// Add a template to a stylesheet (upstream pattern.c `xsltAddTemplate`:
/// `(style, cur, name, nameURI)` — R-000176, the candidate previously
/// dropped the name/nameURI arguments and only handled match templates).
///
/// Named templates (`name != NULL`) are registered in the stylesheet's
/// `namedTemplates` hash keyed by `(name, nameURI)` (upstream
/// `xmlHashAdd2`); match templates (`name == NULL`) are inserted into the
/// priority-ordered `templates` list (highest priority first, ties broken
/// by import depth).
///
/// Returns 0 on success, -1 on error (null pointer or hash failure).
///
/// # Safety
///
/// `style`, `templ` and `name`/`nameURI` (when non-NULL) must be valid,
/// non-null pointers to their respective types, allocated via the libxml
/// allocator.
#[no_mangle]
pub unsafe extern "C" fn xsltAddTemplate(
    style: *mut _xsltStylesheet,
    templ: *mut _xsltTemplate,
    name: *const xmlChar,
    name_uri: *const xmlChar,
) -> c_int {
    if style.is_null() || templ.is_null() {
        return -1;
    }

    // Mark the owning stylesheet.
    (*templ).style = style;

    // UPSTREAM-PARITY: xsltTemplate has no flags field. The candidate's
    // markers are derived: HAS_MATCH = compiled pattern in params, HAS_NAME
    // = name non-null, HAS_MODE = mode non-null, HAS_PRIORITY = priority
    // != XSLT_PAT_NO_PRIORITY.

    // Named template: register in the namedTemplates hash (upstream
    // pattern.c xsltAddTemplate, xmlHashAdd2 keyed by (name, nameURI)).
    if !name.is_null() {
        unsafe {
            if (*style).namedTemplates.is_null() {
                (*style).namedTemplates = crate::libxml2::xml::hash::hash_create(10) as *mut c_void;
            }
            let res = crate::libxml2::xml::hash::hash_add_entry2(
                (*style).namedTemplates as *mut crate::libxml2::xml::hash::HashTable,
                name,
                name_uri,
                templ as *mut c_void,
            );
            if res != 0 {
                return -1;
            }
        }
        return 0;
    }

    // Match template: insert into the linked list in priority order
    // (highest first). Ties are broken by import depth (stored in
    // `position`; deeper wins).
    let priority = (*templ).priority as f64;
    let depth = (*templ).position;

    // Find the insertion point: walk the list until we find a template
    // whose priority is lower (or equal but with smaller depth).
    let mut prev: *mut _xsltTemplate = ptr::null_mut();
    let mut cur: *mut _xsltTemplate = (*style).templates;

    while !cur.is_null() {
        let cur_priority = (*cur).priority as f64;
        let cur_depth = (*cur).position;

        // We want descending priority order. If the new template has
        // strictly higher priority, insert before `cur`.
        if priority > cur_priority {
            break;
        }
        // If priorities are equal (within epsilon), the one with the
        // greater import depth comes first (last imported = highest
        // import precedence per XSLT §5.2).
        if (priority - cur_priority).abs() < f64::EPSILON && depth > cur_depth {
            break;
        }

        prev = cur;
        cur = (*cur).next;
    }

    // Perform the insertion.
    if prev.is_null() {
        // Insert at head.
        (*templ).next = (*style).templates;
        (*style).templates = templ;
    } else {
        (*templ).next = cur;
        (*prev).next = templ;
    }

    0
}

// ── Template destruction ─────────────────────────────────────────────────

/// Free a single template and its owned resources.
///
/// Releases the inherited namespace array, match pattern, and content
/// tree, then frees the template struct itself.
///
/// Safe to call with a null pointer (no-op).
///
/// # Safety
///
/// After this call the pointer must not be dereferenced.
/// Calling `xsltFreeTemplate` twice on the same pointer is undefined
/// behaviour.
#[no_mangle]
pub unsafe extern "C" fn xsltFreeTemplate(templ: *mut _xsltTemplate) {
    if templ.is_null() {
        return;
    }

    // Free inherited namespace declarations.
    // The inheritedNs array contains `inheritedNsNr` pointers to xmlNs
    // structs. We free the array itself but not the individual namespace
    // declarations (they are owned by the document or stylesheet).
    if !(*templ).inheritedNs.is_null() {
        xmlFreeImpl((*templ).inheritedNs as *mut c_void);
        (*templ).inheritedNs = ptr::null_mut();
        (*templ).inheritedNsNr = 0;
    }

    // Free the compiled match pattern (carried in `params`; the `match`
    // string itself is freed below).
    if !(*templ).params.is_null() {
        let pattern_ptr = (*templ).params as *mut _xsltPattern;
        xsltFreePattern(pattern_ptr);
        (*templ).params = ptr::null_mut();
    }
    // Free the match string (compiler copy).
    if !(*templ).r#match.is_null() {
        libc::free((*templ).r#match as *mut libc::c_void);
        (*templ).r#match = ptr::null_mut();
    }
    // Free the name/mode strings (heap copies made by the compiler via
    // xmlGetProp). These are NOT borrowed from the stylesheet document.
    if !(*templ).name.is_null() {
        libc::free((*templ).name as *mut libc::c_void);
        (*templ).name = ptr::null_mut();
    }
    if !(*templ).nameURI.is_null() {
        libc::free((*templ).nameURI as *mut libc::c_void);
        (*templ).nameURI = ptr::null_mut();
    }
    if !(*templ).mode.is_null() {
        libc::free((*templ).mode as *mut libc::c_void);
        (*templ).mode = ptr::null_mut();
    }
    if !(*templ).modeURI.is_null() {
        libc::free((*templ).modeURI as *mut libc::c_void);
        (*templ).modeURI = ptr::null_mut();
    }

    // The template content (instruction tree) is NOT freed here: it is
    // owned by the stylesheet document (style->doc) and is released when
    // xsltFreeStylesheet frees the document. Freeing it here would
    // double-free the nodes. This matches upstream libxslt, where
    // xsltFreeTemplate does not release the content tree.

    // Clear pointers so any use-after-free is more likely to crash
    // deterministically rather than silently corrupting.
    (*templ).next = ptr::null_mut();
    (*templ).style = ptr::null_mut();

    // Free the template struct itself.
    xmlFreeImpl(templ as *mut c_void);
}

/// Free all templates in a stylesheet's template list.
///
/// Walks the `templates` linked list and frees each template. Also
/// frees any templates on the `templatesFree` free list (recycling
/// cache).
///
/// Safe to call with a null pointer (no-op).
///
/// # Safety
///
/// After this call the stylesheet's template pointers are invalidated.
#[no_mangle]
pub unsafe extern "C" fn xsltFreeTemplates(style: *mut _xsltStylesheet) {
    if style.is_null() {
        return;
    }

    // Free the active template list.
    let mut templ: *mut _xsltTemplate = (*style).templates;
    while !templ.is_null() {
        let next: *mut _xsltTemplate = (*templ).next;
        xsltFreeTemplate(templ);
        templ = next;
    }
    (*style).templates = ptr::null_mut();
}

// ── Template matching (XSLT 1.0 §5.2) ────────────────────────────────────

/// Find the best matching template for a node in the given mode.
///
/// Returns the template with the highest priority that matches the node.
/// If multiple templates have the same priority, the one with the highest
/// import depth (last in import tree) wins.
///
/// Only templates that have a `match` attribute (i.e.
/// `XSLT_TEMPLATE_HAS_MATCH` is set) are considered. Mode matching
/// follows XSLT 1.0 §5.2 rules:
/// - A template with an explicit mode matches only when that mode is
///   requested.
/// - A template without an explicit mode matches only when no mode is
///   requested (the default/implicit mode).
///
/// Returns a borrowed pointer to the winning template, or NULL if no
/// template matches.
///
/// XSLT 1.0 §5.2: Template Resolution
///
/// # Safety
///
/// `style` and `node` must be valid, non-null pointers. `mode` may be
/// null.
#[no_mangle]
pub unsafe extern "C" fn xsltFindTemplate(
    style: *mut _xsltStylesheet,
    node: *mut _xmlNode,
    mode: *const xmlChar,
) -> *mut _xsltTemplate {
    // The exported entry point carries no transform context, so pattern
    // PREDICATES cannot be evaluated and are skipped. Internal template
    // selection uses `xsltFindTemplateInCtxt` with the live context so that
    // `match="*[@href]"`-style patterns are honored.
    unsafe { xsltFindTemplateInCtxt(style, node, mode, ptr::null_mut()) }
}

/// Find the best matching template for a node, evaluating pattern predicates
/// against `ctxt`'s XPath context.
///
/// # Safety
///
/// `style`/`node` must be valid; `mode` and `ctxt` may be null (with a null
/// context, predicates are conservatively treated as satisfied).
pub(crate) unsafe fn xsltFindTemplateInCtxt(
    style: *mut _xsltStylesheet,
    node: *mut _xmlNode,
    mode: *const xmlChar,
    ctxt: *mut _xsltTransformContext,
) -> *mut _xsltTemplate {
    if style.is_null() || node.is_null() {
        return ptr::null_mut();
    }
    // pattern.c xsltGetTemplate: with a template pattern ending in key(),
    // the document's keys are computed before matching.
    if crate::libxml2::xslt::keys::compute_keys_for_template_lookup(ctxt, node) == -1 {
        return ptr::null_mut();
    }
    let mut best: *mut _xsltTemplate = ptr::null_mut();
    let mut best_priority: f64 = f64::NEG_INFINITY;
    let mut best_depth: c_int = c_int::MAX;
    xsltFindTemplateRec(
        style,
        node,
        mode,
        ctxt,
        0,
        &mut best,
        &mut best_priority,
        &mut best_depth,
    );
    best
}

/// Recursive worker for `xsltFindTemplateInCtxt` that walks the import chain.
///
/// UPSTREAM-PARITY (pattern.c xsltGetTemplate): template selection considers
/// the templates of the importing stylesheet AND every stylesheet it imports,
/// transitively. Import precedence is the primary key (a template in a
/// stylesheet with lower import depth wins over one in a deeper import);
/// within one stylesheet, higher priority wins, then the later template in
/// document order (the `templates` list is kept in document order).
///
/// The previous implementation scanned only `(*style).templates`, so a
/// stylesheet that imported its match templates (e.g. iso_svrl_for_xslt1.xsl,
/// which imports iso_schematron_skeleton_for_xslt1.xsl) matched nothing and
/// fell through to the built-in rules — producing character data instead of the
/// generated stylesheet.
#[allow(clippy::too_many_arguments)]
unsafe fn xsltFindTemplateRec(
    style: *mut _xsltStylesheet,
    node: *mut _xmlNode,
    mode: *const xmlChar,
    ctxt: *mut _xsltTransformContext,
    depth: c_int,
    best: &mut *mut _xsltTemplate,
    best_priority: &mut f64,
    best_depth: &mut c_int,
) {
    let mut templ: *mut _xsltTemplate = (*style).templates;
    while !templ.is_null() {
        // Only consider templates with a compiled match pattern (params).
        if (*templ).params.is_null() {
            templ = (*templ).next;
            continue;
        }

        // ── Mode compatibility (XSLT 1.0 §5.2) ─────────────────────────
        let templ_has_mode = !(*templ).mode.is_null();
        if templ_has_mode {
            if mode.is_null() || xml_strcmp((*templ).mode, mode) != 0 {
                templ = (*templ).next;
                continue;
            }
        } else if !mode.is_null() {
            templ = (*templ).next;
            continue;
        }

        // ── Pattern matching ───────────────────────────────────────────
        let pattern_ptr = (*templ).params as *mut _xsltPattern;
        if pattern_ptr.is_null() {
            templ = (*templ).next;
            continue;
        }
        // ── Priority / import-precedence comparison ────────────────────
        // Each `|` branch matches with its own priority, or with the
        // template's priority attribute (pattern.c xsltAddTemplate).
        let Some(effective_priority) =
            crate::libxml2::xslt::patterns::pattern_match_priority(ctxt, pattern_ptr, node)
        else {
            templ = (*templ).next;
            continue;
        };

        // Lower import depth wins; otherwise strictly higher priority;
        // otherwise keep the first candidate seen. The compiler PREPENDS match
        // templates, so the list is in reverse document order and "first seen"
        // is the LAST template in the stylesheet — the XSLT 1.0 §5.5 winner on
        // a priority tie.
        let better = (*best).is_null()
            || depth < *best_depth
            || (depth == *best_depth && effective_priority > *best_priority);
        if better {
            *best = templ;
            *best_priority = effective_priority;
            *best_depth = depth;
        }

        templ = (*templ).next;
    }

    // Imported stylesheets: one step deeper (lower import precedence).
    let mut imp: *mut _xsltStylesheet = (*style).imports;
    while !imp.is_null() {
        xsltFindTemplateRec(
            imp,
            node,
            mode,
            ctxt,
            depth + 1,
            best,
            best_priority,
            best_depth,
        );
        imp = (*imp).next;
    }
}

// ── Named template lookup ────────────────────────────────────────────────

/// Look up a named template.
///
/// Walks the stylesheet's template list (including imported stylesheets
/// recursively) and returns the first template with a matching `name`
/// attribute.
///
/// Returns a borrowed pointer to the template, or NULL if no template
/// with the given name exists.
///
/// # Safety
///
/// `style` and `name` must be valid, non-null pointers.
#[no_mangle]
pub unsafe extern "C" fn xsltLookupTemplate(
    style: *mut _xsltStylesheet,
    name: *const xmlChar,
) -> *mut _xsltTemplate {
    if style.is_null() || name.is_null() {
        return ptr::null_mut();
    }

    // Search this stylesheet's template list.
    let mut templ: *mut _xsltTemplate = (*style).templates;
    while !templ.is_null() {
        if !(*templ).name.is_null() && xml_strcmp((*templ).name, name) == 0 {
            return templ;
        }
        templ = (*templ).next;
    }

    // Not found — search imported stylesheets recursively.
    // Imported stylesheets form a linked list via `next`.
    let mut import: *mut _xsltStylesheet = (*style).imports;
    while !import.is_null() {
        let result = xsltLookupTemplate(import, name);
        if !result.is_null() {
            return result;
        }
        import = (*import).next;
    }

    ptr::null_mut()
}

// ── Default priority computation (XSLT 1.0 §5.5) ────────────────────────

/// Compute the default priority for a pattern node (the AST node
/// representing the match expression).
///
/// XSLT 1.0 §5.5 specifies:
///
/// | Pattern kind                               | Priority |
/// |--------------------------------------------|----------|
/// | Simple QName (e.g. `foo`, `ns:foo`)        |  0.0     |
/// | `node()` (or `text()`, `comment()`, `pi()`) | -0.25   |
/// | Wildcard (`*` or `ns:*`)                   | -0.5     |
/// | Compound patterns (paths, predicates, etc.)|  0.5     |
///
/// If `match_node` is null, returns 0.5 as a safe default.
///
/// # Safety
///
/// `match_node` must be a valid pointer to a compiled pattern node, or
/// null.
#[no_mangle]
pub const unsafe extern "C" fn xsltDefaultPriorityFromNode(match_node: *mut _xmlNode) -> f64 {
    if match_node.is_null() {
        return 0.5;
    }

    // The match node is a compiled pattern (`_xsltPattern` cast to
    // `*mut _xmlNode`). We cannot directly read its fields as xmlNode
    // fields because the backing allocation is a `CompiledPattern`, not
    // an `_xmlNode`.
    //
    // Instead, we cast to `_xsltPattern` and examine the compiled
    // pattern's structure by testing the match node pointer as a
    // `_xsltPattern`. However, since the internal `CompiledPattern`
    // layout is private to the patterns module, we cannot directly
    // inspect it here.
    //
    // For now, we return the safe default of 0.5. The patterns module's
    // `xsltDefaultPriority` function provides correct priority computation
    // given the original pattern string; it should be called by the
    // compiler when priority is not explicitly specified.
    //
    // A future enhancement could store the computed default priority on
    // the template struct during compilation, avoiding the need to
    // recompute it here.
    0.5
}

// ── Template lookup structure initialization ─────────────────────────────

/// Initialize template lookup structures for a stylesheet.
///
/// In the full implementation this allocates and populates a hash table
/// (`style.internalHash`) for fast named-template and mode-based template
/// lookup, avoiding linear scans of the template list during transformation.
///
/// Currently a no-op (the linear-scan fallback in `xsltFindTemplate` and
/// `xsltLookupTemplate` is functionally correct but slower).
///
/// # Safety
///
/// `style` must be a valid pointer to a compiled stylesheet.
#[no_mangle]
pub const unsafe extern "C" fn xsltInitTemplateLookup(style: *mut _xsltStylesheet) {
    if style.is_null() {}

    // Phase 8: stub — a future implementation will:
    //
    //   1. Allocate a hash table (e.g. via xmlHashCreate) and store it
    //      in `style.internalHash`.
    //
    //   2. Walk the template list and insert each template keyed by:
    //      - For named templates: key = template name
    //      - For match templates: key = mode (or a special sentinel for
    //        templates without a mode)
    //
    //   3. `xsltFindTemplate` and `xsltLookupTemplate` will then query
    //      the hash table instead of doing a linear scan.
    //
    // Until then, the linear-scan fallback is functionally correct.
}
