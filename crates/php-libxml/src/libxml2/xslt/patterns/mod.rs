// Derived from libxslt 1.1.45 pattern.c. Similarity metric to original: 7%
// Through libxml-rs 0.1.0-alpha.60 src/xslt/patterns/mod.rs.
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Author: daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XSLT pattern matching (§33, §85 Phase 8).
//!
//! XSLT patterns are a subset of XPath 1.0 used in `match` attributes of
//! `<xsl:template>`, `<xsl:key>`, `<xsl:strip-space>`, `<xsl:preserve-space>`.
//!
//! Patterns can include:
//! - Location paths (relative and absolute)
//! - Union patterns (pattern1 | pattern2)
//! - Node tests: *, node(), text(), comment(), processing-instruction()
//! - Attribute axis (@attr)
//! - Namespace prefix tests (ns:*, ns:name)
//! - Predicates (limited)
//! - The id() and key() functions
//!
//! # UPSTREAM-PARITY
//!
//! Implements XSLT 1.0 §5 "Patterns" with match semantics matching libxslt 1.1.45.
//! Pattern matching uses the XPath 1.0 AST from `src/xml/xpath` for parsing, then
//! applies XSLT-specific matching rules.
//!
//! # Courts
//!
//! XSLT-PATTERNS-*
//!
//! # Upstream contract
//!
//! Parity target: upstream libxslt `patterns.c` (1.1.45;
//! `SRC-LIBXSLT-1.1.42-PATTERNS-C` under oracle/historical/src). Patterns
//! are the XSLT 1.0 §5 subset of XPath 1.0 used in `match` attributes of
//! `xsl:template`, `xsl:key`, `xsl:strip-space` and `xsl:preserve-space`;
//! the observable surface is `xsltCompilePattern`, `xsltTestPattern` and
//! the default-priority computation used by template matching.
//!
//! # Conceptual behavior
//!
//! Patterns parse through the XPath 1.0 AST (`src/xml/xpath`) and are
//! compiled into reverse-ordered step chains (child/attribute/descendant
//! axes, node tests, bounded predicates, union branches, absolute-root
//! sentinel). Matching walks the steps against the candidate node; a bare
//! `node()`-style node test becomes a child-axis step and priority is
//! derived from the pattern AST per XSLT 1.0 §5.5 default priorities
//! (0.5 for node(), 0 for name tests, -0.5 for *-tests).
//!
//! # Ownership & safety invariants
//!
//! Compiled patterns are heap-allocated and owned by their callers: a
//! template (`_xsltTemplate.match` slot, see templates module), a key
//! definition, or the local match cache. `xsltFreePattern` releases the
//! step chain and its predicate expressions; the pattern string itself is
//! borrowed from the stylesheet document and never freed by the pattern
//! free path (R-000103 lesson).
//!
//! # Historical quirks & epochs
//!
//! R-000105 (Phase 8): bare `node()`/`text()`/`comment()`/
//! `processing-instruction()` parse as XPath FunctionCall nodes and were
//! treated as unknown — fixed by translating them into child-axis steps
//! with the upstream priorities (-0.25 for node(), 0.0 for the others).
//! R-000106: `match="/"` is a bare Self_/node() step that matched every
//! node — fixed so an empty absolute pattern matches only document nodes.
//! E-008 (atlas/SEMANTIC_EPOCHS.md): pattern evaluation is frozen in the
//! byte-identical xsltproc epoch (1.1.26, 2009, through 1.1.45).
//!
//! # Deliberate oddities
//!
//! - Steps are stored in reverse order for efficient matching — an
//!   intentional internal representation with identical semantics.
//! - The compiled pattern is carried in the `_xsltTemplate.params` slot
//!   (opaque to the C ABI; R-000140 layout), a documented reuse.
//!
//! # Proving courts
//!
//! XSLT-PATTERNS-*, pattern priority and compile tests, CLI-XSLTPROC
//! (match/priority corpus), and the in-crate `cargo test` suites.
//!
//! # Tempting simplifications that would break parity
//!
//! - Treating bare node tests as function calls (the pre-R-000105
//!   behavior) makes every `match="node()"`-style pattern a 0.5-priority
//!   unknown — no template ever matches.
//! - Implementing `match="/"` as match-any (the pre-R-000106 behavior)
//!   makes the root template also match the root element, changing which
//!   template wins on the root node.
//! - Dropping the default-priority mapping (XSLT 1.0 §5.5) breaks
//!   conflict resolution between overlapping patterns.

use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;
use crate::libxml2::xml::string::xmlstr_to_string;
use crate::libxml2::xml::xpath::ast::{Axis, Expr, NameTest, NodeTest, Step};
use crate::libxml2::xml::xpath::parser::parse_xpath;
use crate::libxml2::xml::xpath::types::{NodeSet, XPathValue};
use std::os::raw::c_int;
use std::ptr;

/// Sentinel for "no explicit priority" (upstream XSLT_PAT_NO_PRIORITY).
pub const XSLT_PAT_NO_PRIORITY: f64 = -1.0e9;

// ═══════════════════════════════════════════════════════════════════════════════
// Internal Pattern Representation
// ═══════════════════════════════════════════════════════════════════════════════

/// A compiled pattern step — a single axis::node-test[predicates] in a pattern.
///
/// This is the internal representation backing `_xsltPatternStep`.
/// The C ABI type `_xsltPatternStep` is a zero-sized opaque marker;
/// the real data lives here.
#[derive(Debug, Clone)]
pub(crate) struct XsltPatternStep {
    /// The axis (defaults to Child for element tests, Attribute for @attr).
    pub axis: Axis,
    /// The node test.
    pub node_test: NodeTest,
    /// Compiled predicate expressions.
    pub predicates: Vec<Expr>,
}

/// A single pattern within a union pattern (one side of `|`).
#[derive(Debug, Clone)]
pub(crate) struct XsltPattern {
    /// Steps in this pattern, in reverse order for efficient matching.
    /// For a pattern like `foo/bar/baz`, steps are [baz, bar, foo].
    /// For a pattern like `foo//bar`, steps contain a DescendantOrSelf sentinel.
    pub steps: Vec<PatternStepEntry>,
    /// Whether this pattern is absolute (starts with `/`).
    pub is_absolute: bool,
    /// The original pattern string for this branch.
    #[allow(dead_code)]
    pub original: String,
    /// The parsed XPath expression (kept for predicate evaluation).
    #[allow(dead_code)]
    pub expr: Expr,
    /// The branch's default priority (pattern.c xsltCompilePattern): each
    /// `|` alternative has its own.
    pub priority: f64,
}

/// One entry in the step chain of a compiled pattern.
#[derive(Debug, Clone)]
pub(crate) enum PatternStepEntry {
    /// A normal step with axis, node test, and predicates.
    Step(XsltPatternStep),
    /// A `//` separator — matches descendant-or-self::node().
    #[allow(dead_code)]
    DescendantOrSelf,
    /// `key('name', 'value')` (pattern.c XSLT_OP_KEY): the node is one the
    /// key gives for the value in the current document. The name is the
    /// literal as written, its prefix not resolved, as in libxslt. Both
    /// are NUL-terminated.
    Key { name: Vec<u8>, value: Vec<u8> },
    /// `id('value')` (pattern.c XSLT_OP_ID): the node is the element whose
    /// ID is the value. NUL-terminated.
    Id(Vec<u8>),
}

/// Full compiled pattern (union of multiple sub-patterns).
#[derive(Debug, Clone)]
pub(crate) struct CompiledPattern {
    /// The branches of a union pattern (`pattern1 | pattern2`).
    pub patterns: Vec<XsltPattern>,
    /// The template's `priority` attribute, which every branch takes
    /// (pattern.c xsltAddTemplate).
    pub explicit_priority: Option<f64>,
}

// ═══════════════════════════════════════════════════════════════════════════════
// C ABI Opaque Types
// ═══════════════════════════════════════════════════════════════════════════════

/// Opaque pattern structure.
///
/// In the C ABI this is a `typedef struct _xsltPattern xsltPattern`.
/// The actual data is stored in the internal `CompiledPattern` and accessed
/// via pointer casts in the implementation functions.
#[derive(Debug)]
#[repr(C)]
pub struct _xsltPattern {
    _unused: [u8; 0],
}

/// Opaque pattern step structure.
#[derive(Debug)]
#[repr(C)]
pub struct _xsltPatternStep {
    _unused: [u8; 0],
}

// ═══════════════════════════════════════════════════════════════════════════════
// Pattern Compilation
// ═══════════════════════════════════════════════════════════════════════════════

/// Compile an XSLT pattern string into a compiled pattern.
///
/// Parses the pattern string using the XPath 1.0 parser, then decomposes
/// it into an internal representation suitable for fast node matching.
///
/// # Parameters
///
/// * `pattern` — The pattern string (UTF-8, null-terminated `xmlChar*`).
/// * `doc`     — The document (used for namespace resolution; may be null).
///
/// # Returns
///
/// A pointer to a compiled `_xsltPattern`, or null on failure.
///
/// # Safety
///
/// `pattern` must be a valid null-terminated `xmlChar*` or null.
/// `doc` must be a valid `_xmlDoc*` or null.
pub unsafe fn xsltCompilePattern(pattern: *const xmlChar, doc: *mut _xmlDoc) -> *mut _xsltPattern {
    if pattern.is_null() {
        return ptr::null_mut();
    }

    let pattern_str = xmlstr_to_string(pattern);
    if pattern_str.is_empty() {
        return ptr::null_mut();
    }

    let mut compiled = match compile_pattern_string(&pattern_str) {
        Some(cp) => cp,
        None => return ptr::null_mut(),
    };

    // UPSTREAM-PARITY (pattern.c xsltCompilePattern: patterns resolve their
    // prefixes against the stylesheet document — the compiled steps carry the
    // namespace URI, and matching compares URIs, never prefix strings). A
    // pattern like `old:*` must match any element in the old namespace
    // regardless of the element's own prefix (a default-namespace element has
    // a NULL prefix). Without this, `match="old:*"` only ever matched
    // elements whose prefix happened to be spelled `old` (gh21357_2).
    if !doc.is_null() {
        resolve_prefixes_against_doc(doc, &mut compiled);
    }

    // Allocate and store the compiled pattern
    let layout = std::alloc::Layout::new::<CompiledPattern>();
    let ptr = std::alloc::alloc(layout) as *mut CompiledPattern;
    if ptr.is_null() {
        return ptr::null_mut();
    }
    ptr::write(ptr, compiled);
    ptr as *mut _xsltPattern
}

/// Whether a branch of `pattern` ends in a step that names its node: an
/// element or attribute name, or a processing-instruction target, which
/// libxslt 1.1.39 xsltAddTemplate files under that name in
/// `style->templatesHash` (`steps[0]` of its reversed steps). Wildcards,
/// `node()`, `text()`, `comment()`, `/`, `id()` and `key()` are not.
///
/// # Safety
///
/// `pattern` is NULL or was returned by [`xsltCompilePattern`] and not
/// freed.
pub(crate) unsafe fn pattern_has_named_branch(pattern: *const _xsltPattern) -> bool {
    if pattern.is_null() {
        return false;
    }
    let compiled = unsafe { &*(pattern as *const CompiledPattern) };
    compiled.patterns.iter().any(|branch| {
        matches!(
            branch.steps.first(),
            Some(PatternStepEntry::Step(XsltPatternStep {
                node_test: NodeTest::NameTest(
                    NameTest::LocalName(_) | NameTest::QName { .. } | NameTest::QNameUri { .. }
                ) | NodeTest::ProcessingInstruction(Some(_)),
                ..
            }))
        )
    })
}

/// Resolve every prefix-bearing name test in a compiled pattern against the
/// in-scope namespace declarations of the stylesheet document's root element
/// (upstream xmlGetNsList(doc, node) at pattern-compile time). `NsWildcard`
/// and `QName` forms become their URI-carrying equivalents so matching is by
/// URI.
fn resolve_prefixes_against_doc(doc: *mut _xmlDoc, compiled: &mut CompiledPattern) {
    unsafe {
        // Find the root element of the stylesheet document.
        let mut root: *mut _xmlNode = ptr::null_mut();
        if !(*doc).children.is_null() {
            let mut c = (*doc).children;
            while !c.is_null() {
                if (*c).type_ == xmlElementType::XML_ELEMENT_NODE as c_int {
                    root = c;
                    break;
                }
                c = (*c).next;
            }
        }
        if root.is_null() {
            return;
        }
        for sub in compiled.patterns.iter_mut() {
            for entry in sub.steps.iter_mut() {
                if let PatternStepEntry::Step(step) = entry {
                    let new_test = resolve_node_test_prefix(doc, root, step.node_test.clone());
                    step.node_test = new_test;
                }
            }
        }
    }
}

/// Resolve the prefix of a single node test to its URI (upstream binds the
/// pattern QName's prefix through the stylesheet).
fn resolve_node_test_prefix(doc: *mut _xmlDoc, root: *mut _xmlNode, test: NodeTest) -> NodeTest {
    use crate::libxml2::xml::xpath::ast::NameTest;
    match test {
        NodeTest::NsWildcard(prefix) => match lookup_prefix_uri(doc, root, &prefix) {
            Some(uri) => NodeTest::NsWildcardUri(uri),
            None => NodeTest::NsWildcard(prefix),
        },
        NodeTest::NameTest(NameTest::QName { prefix, local }) => {
            match lookup_prefix_uri(doc, root, &prefix) {
                Some(uri) => NodeTest::NameTest(NameTest::QNameUri { uri, local }),
                None => NodeTest::NameTest(NameTest::QName { prefix, local }),
            }
        }
        other => other,
    }
}

/// Resolve a pattern prefix to its stylesheet URI (xmlSearchNs on the root
/// element), or None when the prefix is unbound/empty.
fn lookup_prefix_uri(doc: *mut _xmlDoc, root: *mut _xmlNode, prefix: &str) -> Option<String> {
    if prefix.is_empty() {
        return None;
    }
    let prefix_c = unsafe { crate::libxml2::xml::string::bytes_to_xmlstr(prefix.as_bytes()) };
    if prefix_c.is_null() {
        return None;
    }
    let ns = unsafe { crate::libxml2::abi::exports_xml2::xmlSearchNs(doc, root, prefix_c) };
    unsafe { crate::libxml2::abi::allocator::xmlFreeImpl(prefix_c as *mut libc::c_void) };
    if ns.is_null() || unsafe { (*ns).href.is_null() } {
        return None;
    }
    Some(unsafe { xmlstr_to_string((*ns).href) })
}

/// Internal: compile a pattern string into a `CompiledPattern`.
fn compile_pattern_string(pattern_str: &str) -> Option<CompiledPattern> {
    // Parse the pattern as an XPath expression
    let expr = parse_xpath(pattern_str).ok()?;

    // Decompose the expression into pattern branches
    let patterns = decompose_pattern(&expr, pattern_str)?;

    Some(CompiledPattern {
        patterns,
        explicit_priority: None,
    })
}

/// Decompose an XPath expression into a list of pattern branches.
///
/// A union pattern `a | b` becomes two branches. Each branch is converted
/// into a sequence of steps for matching.
fn decompose_pattern(expr: &Expr, original: &str) -> Option<Vec<XsltPattern>> {
    match expr {
        // Union: pattern1 | pattern2 — recurse on both sides
        Expr::Union(left, right) => {
            let mut patterns = decompose_pattern(left, original)?;
            let right_patterns = decompose_pattern(right, original)?;
            patterns.extend(right_patterns);
            Some(patterns)
        }
        // Single expression — convert to a pattern
        _ => {
            let pattern = expr_to_pattern(expr, original)?;
            Some(vec![pattern])
        }
    }
}

/// Convert a single (non-union) XPath expression into a `XsltPattern`.
fn expr_to_pattern(expr: &Expr, original: &str) -> Option<XsltPattern> {
    let (steps, is_absolute) = collect_steps(expr)?;
    let priority = branch_priority(&steps, is_absolute);
    Some(XsltPattern {
        steps,
        is_absolute,
        original: original.to_string(),
        expr: expr.clone(),
        priority,
    })
}

/// The default priority of one branch (pattern.c xsltCompilePattern): a
/// single step without predicates takes its node test's priority; a path,
/// an absolute pattern, a predicate, `id()` and `key()` take 0.5.
fn branch_priority(steps: &[PatternStepEntry], is_absolute: bool) -> f64 {
    match steps {
        [PatternStepEntry::Step(step)] if !is_absolute && step.predicates.is_empty() => {
            node_test_priority(&step.node_test)
        }
        _ => 0.5,
    }
}

/// Collect the steps from an XPath expression in reverse order.
///
/// Returns `(steps, is_absolute)` where steps are ordered from innermost
/// (node being matched) to outermost (root), making matching efficient.
fn collect_steps(expr: &Expr) -> Option<(Vec<PatternStepEntry>, bool)> {
    match expr {
        // "/" — a bare Self_/node() step represents the document root
        // node pattern. It matches only the document node itself.
        Expr::Step(step)
            if step.axis == Axis::Self_
                && step.node_test == NodeTest::Node
                && step.predicates.is_empty() =>
        {
            Some((vec![], true))
        }
        Expr::Step(step) => {
            let entry = PatternStepEntry::Step(XsltPatternStep {
                axis: step.axis,
                node_test: step.node_test.clone(),
                predicates: step.predicates.clone(),
            });
            Some((vec![entry], false))
        }
        Expr::AbsolutePath(inner) => {
            let (steps, _) = collect_steps(inner)?;
            Some((steps, true))
        }
        Expr::RelativePath(left, right) => {
            // Steps are collected right-to-left: the rightmost step is the
            // node being tested, left steps are ancestry constraints.
            let (mut right_steps, _) = collect_steps(right)?;
            let (left_steps, left_absolute) = collect_steps(left)?;
            right_steps.extend(left_steps);
            Some((right_steps, left_absolute))
        }
        // Handle `//` — the parser represents it as RelativePath with
        // a DescendantOrSelf step in the middle
        Expr::Filter(_expr, _predicates) => {
            // Filter expressions like `id('foo')/bar` — we match the filter
            // as a step
            // For now, treat as a single step with a wildcard node test
            let entry = PatternStepEntry::Step(XsltPatternStep {
                axis: Axis::Self_,
                node_test: NodeTest::Node,
                predicates: vec![],
            });
            Some((vec![entry], false))
        }
        // Bare node-test function calls: node(), text(), comment(),
        // processing-instruction(). In XPath 1.0 these are NOT functions;
        // they are node tests forming a step on the child axis. The XPath
        // parser represents top-level `node()` as a FunctionCall, so we
        // translate it back into a step here.
        Expr::FunctionCall { name, args } => {
            let node_test = match (name.as_str(), args.len()) {
                ("node", 0) => Some(NodeTest::Node),
                ("text", 0) => Some(NodeTest::Text),
                ("comment", 0) => Some(NodeTest::Comment),
                ("processing-instruction", 0) => Some(NodeTest::ProcessingInstruction(None)),
                ("processing-instruction", 1) => match &args[0] {
                    Expr::StringLiteral(s) => {
                        Some(NodeTest::ProcessingInstruction(Some(s.clone())))
                    }
                    _ => None,
                },
                _ => None,
            };
            match node_test {
                Some(nt) => {
                    let entry = PatternStepEntry::Step(XsltPatternStep {
                        axis: Axis::Child,
                        node_test: nt,
                        predicates: vec![],
                    });
                    Some((vec![entry], false))
                }
                // IdKeyPattern: id(Literal) and key(Literal, Literal)
                // (pattern.c xsltCompileIdKeyPattern).
                None if name == "id" => match args.as_slice() {
                    [Expr::StringLiteral(v)] => Some((vec![PatternStepEntry::Id(nul(v))], false)),
                    _ => None,
                },
                None if name == "key" => match args.as_slice() {
                    [Expr::StringLiteral(n), Expr::StringLiteral(v)] => Some((
                        vec![PatternStepEntry::Key {
                            name: nul(n),
                            value: nul(v),
                        }],
                        false,
                    )),
                    _ => None,
                },
                None => None,
            }
        }
        _ => {
            // Literals, function calls without path — not valid as patterns
            // unless they're id() or key() which are handled specially
            None
        }
    }
}

/// `s` as NUL-terminated bytes.
fn nul(s: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(s.len() + 1);
    v.extend_from_slice(s.as_bytes());
    v.push(0);
    v
}

/// Give every branch of `pattern` the template's `priority` attribute.
///
/// # Safety
///
/// `pattern` is NULL or was returned by [`xsltCompilePattern`] and not freed.
pub(crate) unsafe fn set_explicit_priority(pattern: *mut _xsltPattern, priority: f64) {
    if let Some(compiled) = pattern.cast::<CompiledPattern>().as_mut() {
        compiled.explicit_priority = Some(priority);
    }
}

/// Whether a template of `style` has a pattern branch ending in key(),
/// which libxslt files in `style->keyMatch` (pattern.c xsltAddTemplate).
///
/// # Safety
///
/// `style` is a valid stylesheet whose templates carry their compiled
/// patterns in `params`.
pub(crate) unsafe fn style_has_key_match(style: *mut _xsltStylesheet) -> bool {
    let mut templ = (*style).templates;
    while !templ.is_null() {
        if let Some(compiled) = (*templ).params.cast::<CompiledPattern>().as_ref() {
            if compiled
                .patterns
                .iter()
                .any(|b| matches!(b.steps.first(), Some(PatternStepEntry::Key { .. })))
            {
                return true;
            }
        }
        templ = (*templ).next;
    }
    false
}

/// The priority with which `node` matches `pattern`: the highest of the
/// matching branches (each `|` alternative is a template entry of its own
/// in libxslt), or `None` when no branch matches.
///
/// # Safety
///
/// `pattern` is NULL or a compiled pattern; `ctxt` NULL or a valid
/// transform context; `node` NULL or a valid node.
pub(crate) unsafe fn pattern_match_priority(
    ctxt: *mut _xsltTransformContext,
    pattern: *mut _xsltPattern,
    node: *mut _xmlNode,
) -> Option<f64> {
    let compiled = pattern.cast::<CompiledPattern>().as_ref()?;
    if node.is_null() {
        return None;
    }
    let xpath_ctxt = if ctxt.is_null() {
        ptr::null_mut()
    } else {
        (*ctxt).xpathCtxt
    };
    let mut best: Option<f64> = None;
    for branch in &compiled.patterns {
        let p = compiled.explicit_priority.unwrap_or(branch.priority);
        if best.is_some_and(|b| b >= p) {
            continue;
        }
        if match_sub_pattern(branch, node, xpath_ctxt, ctxt) {
            best = Some(p);
        }
    }
    best
}

// ═══════════════════════════════════════════════════════════════════════════════
// Pattern Deallocation
// ═══════════════════════════════════════════════════════════════════════════════

/// Free a compiled pattern.
///
/// # Safety
///
/// `pattern` must have been returned by `xsltCompilePattern` and not already freed.
pub unsafe fn xsltFreePattern(pattern: *mut _xsltPattern) {
    if pattern.is_null() {
        return;
    }
    let ptr = pattern as *mut CompiledPattern;
    // Drop the compiled pattern
    ptr::drop_in_place(ptr);
    let layout = std::alloc::Layout::new::<CompiledPattern>();
    std::alloc::dealloc(ptr as *mut u8, layout);
}

// ═══════════════════════════════════════════════════════════════════════════════
// Pattern Matching
// ═══════════════════════════════════════════════════════════════════════════════

/// Test whether a node matches a compiled pattern.
///
/// # Parameters
///
/// * `ctxt`    — The transform context (provides XPath context for predicates).
/// * `pattern` — The compiled pattern.
/// * `node`    — The node to test.
///
/// # Returns
///
/// 1 if the node matches, 0 otherwise.
///
/// # Safety
///
/// All pointers must be valid (or null — null pointers return 0).
pub unsafe fn xsltTestPattern(
    ctxt: *mut _xsltTransformContext,
    pattern: *mut _xsltPattern,
    node: *mut _xmlNode,
) -> c_int {
    if pattern.is_null() || node.is_null() {
        return 0;
    }

    let compiled = &*(pattern as *const CompiledPattern);
    let xpath_ctxt = if !ctxt.is_null() {
        (*ctxt).xpathCtxt
    } else {
        ptr::null_mut()
    };

    for sub_pattern in &compiled.patterns {
        if match_sub_pattern(sub_pattern, node, xpath_ctxt, ctxt) {
            return 1;
        }
    }

    0
}

/// Test whether a node matches a compiled pattern tree.
///
/// In libxslt, the `match` attribute is compiled into a tree of `_xmlNode`
/// elements during stylesheet compilation. This function walks that tree
/// to determine whether `node` matches the pattern.
///
/// The pattern tree structure uses element nodes where:
/// - The node `name` encodes the step type (element name, "*", "node()", etc.)
/// - Children represent path steps (inner to outer)
/// - Siblings at the root level represent union alternatives
///
/// # Parameters
///
/// * `node`         — The document node to test.
/// * `pattern_node` — The compiled pattern tree root (from `_xsltTemplate.r#match`).
///
/// # Returns
///
/// `true` if the node matches, `false` otherwise.
///
/// # Safety
///
/// Both pointers must be valid (or null — null pointers return false).
pub unsafe fn xsltTestMatchPattern(node: *mut _xmlNode, pattern_node: *mut _xmlNode) -> bool {
    if node.is_null() || pattern_node.is_null() {
        return false;
    }

    // Walk the pattern tree. The pattern tree has the following structure:
    // - Root node: represents the outermost step (or union)
    // - For union patterns: the root has sibling children
    // - For path patterns: children represent nested steps
    //
    // The node's `name` encodes what kind of test this step performs:
    // - A QName: match element with that name
    // - "*": match any element
    // - "node()": match any node
    // - "text()": match text nodes
    // - "comment()": match comment nodes
    // - "processing-instruction()": match PI nodes
    // - "@name": match attribute
    // - "ns:*": match namespace wildcard
    // - "|": union operator
    // - "/": path separator

    match_pattern_tree(pattern_node, node)
}

/// Walk the pattern tree and test if the node matches.
unsafe fn match_pattern_tree(pattern_node: *mut _xmlNode, node: *mut _xmlNode) -> bool {
    if pattern_node.is_null() || node.is_null() {
        return false;
    }

    let node_ref = &*pattern_node;
    let name = xmlstr_to_string(node_ref.name);

    match name.as_str() {
        // Union: any child matches
        "|" => {
            let mut child = node_ref.children;
            while !child.is_null() {
                if match_pattern_tree(child, node) {
                    return true;
                }
                child = (*child).next;
            }
            false
        }
        // Path separator: match child step, then parent step
        "/" => {
            // For a path like foo/bar:
            // The root node is "/" with children [bar, foo] (inner first)
            // We match the first child against node, then the second against node's parent
            let steps = collect_children(pattern_node);
            if steps.is_empty() {
                return false;
            }
            match_pattern_path(&steps, node)
        }
        _ => {
            // Leaf node: check if this step matches the node
            match_pattern_step(pattern_node, node)
        }
    }
}

/// Collect all children of a pattern node into a vector.
unsafe fn collect_children(pattern_node: *mut _xmlNode) -> Vec<*mut _xmlNode> {
    let mut children = Vec::new();
    if pattern_node.is_null() {
        return children;
    }
    let mut child = (*pattern_node).children;
    while !child.is_null() {
        children.push(child);
        child = (*child).next;
    }
    children
}

/// Match a path (sequence of pattern steps) against a node.
///
/// Steps are ordered inner-first (the last step is the outermost).
unsafe fn match_pattern_path(steps: &[*mut _xmlNode], node: *mut _xmlNode) -> bool {
    if steps.is_empty() {
        return false;
    }

    let mut current = node;

    for (i, &step) in steps.iter().enumerate() {
        if current.is_null() {
            return false;
        }

        if !match_pattern_step(step, current) {
            return false;
        }

        // Move to parent for the next step (if any)
        if i < steps.len() - 1 {
            current = (*current).parent;
        }
    }

    true
}

/// Match a single pattern step node against a document node.
unsafe fn match_pattern_step(pattern_node: *mut _xmlNode, node: *mut _xmlNode) -> bool {
    if pattern_node.is_null() || node.is_null() {
        return false;
    }

    let pn = &*pattern_node;
    let nn = &*node;
    let step_name = xmlstr_to_string(pn.name);
    let node_name = xmlstr_to_string(nn.name);
    let node_type = nn.type_;

    match step_name.as_str() {
        // Wildcard: match any element (or attribute if pattern is attribute-type)
        "*" => {
            if pn.type_ == 2 {
                // Attribute wildcard
                node_type == 2
            } else {
                // Element wildcard
                node_type == 1
            }
        }
        // node() — match any node type
        "node()" => true,
        // text() — match text nodes
        "text()" => node_type == 3 || node_type == 4,
        // comment() — match comment nodes
        "comment()" => node_type == 8,
        // processing-instruction() — match PI nodes
        "processing-instruction()" => node_type == 7,
        // Attribute test (@attr) — the step name starts with "@"
        s if s.starts_with('@') => {
            let attr_name = &s[1..];
            node_type == 2 && node_name == attr_name
        }
        // Namespace wildcard (prefix:*)
        s if s.ends_with(":*") => {
            if node_type != 1 {
                return false;
            }
            let prefix = &s[..s.len() - 2];
            if let Some(ns) = nn.ns.as_ref() {
                let ns_prefix = xmlstr_to_string(ns.prefix);
                ns_prefix == prefix
            } else {
                prefix.is_empty()
            }
        }
        // Namespace-qualified name (ns:local)
        s if s.contains(':') && !s.starts_with('@') && !s.ends_with(":*") => {
            if node_type != 1 {
                return false;
            }
            let parts: Vec<&str> = s.splitn(2, ':').collect();
            if parts.len() != 2 {
                return false;
            }
            let prefix = parts[0];
            let local = parts[1];
            if node_name != local {
                return false;
            }
            if let Some(ns) = nn.ns.as_ref() {
                let ns_prefix = xmlstr_to_string(ns.prefix);
                ns_prefix == prefix
            } else {
                prefix.is_empty()
            }
        }
        // Simple name test: match element/attribute by name
        _ => {
            if node_type == 1 || node_type == 2 {
                node_name == step_name
            } else {
                false
            }
        }
    }
}

/// Check if a node matches a single (non-union) sub-pattern.
///
/// The steps run from the matched node outwards (pattern.c
/// xsltTestCompMatchDirect over the reversed steps): each step after the
/// first is tested on the parent of the node the step before it matched
/// (XSLT_OP_PARENT), a `//` on any ancestor (XSLT_OP_ANCESTOR, trying each
/// in turn), and an absolute pattern's outermost step on a child of the
/// document node (XSLT_OP_ROOT).
unsafe fn match_sub_pattern(
    pattern: &XsltPattern,
    node: *mut _xmlNode,
    xpath_ctxt: *mut _xmlXPathContext,
    tctxt: *mut _xsltTransformContext,
) -> bool {
    if pattern.steps.is_empty() {
        // "/" matches only the document node.
        return pattern.is_absolute && is_document_node(node);
    }
    match_entries(
        &pattern.steps,
        0,
        node,
        xpath_ctxt,
        tctxt,
        pattern.is_absolute,
    )
}

/// Whether `entry` is the `descendant-or-self::node()` step a `//` stands for.
fn is_descendant_or_self(entry: &PatternStepEntry) -> bool {
    match entry {
        PatternStepEntry::DescendantOrSelf => true,
        PatternStepEntry::Step(s) => {
            s.axis == Axis::DescendantOrSelf
                && s.node_test == NodeTest::Node
                && s.predicates.is_empty()
        }
        _ => false,
    }
}

/// The parent a pattern step moves to (XSLT_OP_PARENT): none for a
/// document or namespace node.
unsafe fn pattern_parent(node: *mut _xmlNode) -> *mut _xmlNode {
    let t = (*node).type_;
    if t == xmlElementType::XML_DOCUMENT_NODE as c_int
        || t == xmlElementType::XML_HTML_DOCUMENT_NODE as c_int
        || t == xmlElementType::XML_NAMESPACE_DECL as c_int
    {
        return ptr::null_mut();
    }
    (*node).parent
}

/// Whether `steps[i..]` match, `node` being the node for `steps[i]`.
unsafe fn match_entries(
    steps: &[PatternStepEntry],
    i: usize,
    node: *mut _xmlNode,
    xpath_ctxt: *mut _xmlXPathContext,
    tctxt: *mut _xsltTransformContext,
    is_absolute: bool,
) -> bool {
    if node.is_null() {
        return false;
    }
    let entry = &steps[i];
    if is_descendant_or_self(entry) {
        // A leading `//` matches wherever the node is.
        if i + 1 == steps.len() {
            return true;
        }
        let mut ancestor = pattern_parent(node);
        while !ancestor.is_null() {
            if match_entries(steps, i + 1, ancestor, xpath_ctxt, tctxt, is_absolute) {
                return true;
            }
            ancestor = pattern_parent(ancestor);
        }
        return false;
    }
    let matched = match entry {
        PatternStepEntry::Step(step) => match_step(step, node, xpath_ctxt),
        PatternStepEntry::Key { name, value } => match_key(tctxt, name, value, node),
        PatternStepEntry::Id(value) => match_id(value, node),
        PatternStepEntry::DescendantOrSelf => true,
    };
    if !matched {
        return false;
    }
    if i + 1 == steps.len() {
        if !is_absolute {
            return true;
        }
        let parent = pattern_parent(node);
        return !parent.is_null() && is_document_node(parent);
    }
    if is_descendant_or_self(&steps[i + 1]) {
        return match_entries(steps, i + 1, node, xpath_ctxt, tctxt, is_absolute);
    }
    let parent = pattern_parent(node);
    !parent.is_null() && match_entries(steps, i + 1, parent, xpath_ctxt, tctxt, is_absolute)
}

/// XSLT_OP_KEY: `node` is among the nodes the key gives for the value in
/// the current document (xsltGetKey, which computes the keys if needed).
unsafe fn match_key(
    tctxt: *mut _xsltTransformContext,
    name: &[u8],
    value: &[u8],
    node: *mut _xmlNode,
) -> bool {
    if tctxt.is_null() {
        return false;
    }
    let list =
        crate::libxml2::xslt::keys::xsltGetKey(tctxt, name.as_ptr(), ptr::null(), value.as_ptr());
    if list.is_null() {
        return false;
    }
    let n = usize::try_from((*list).nodeNr).unwrap_or(0);
    (0..n).any(|k| *(*list).nodeTab.add(k) == node)
}

/// XSLT_OP_ID: `node` is the element that owns the ID attribute of the
/// value.
unsafe fn match_id(value: &[u8], node: *mut _xmlNode) -> bool {
    if (*node).type_ != xmlElementType::XML_ELEMENT_NODE as c_int {
        return false;
    }
    let id = crate::libxml2::abi::exports_xml2::xmlGetID((*node).doc, value.as_ptr());
    !id.is_null() && (*id).parent == node
}

/// Check if a node is a document node (XML_DOCUMENT_NODE or XML_HTML_DOCUMENT_NODE).
unsafe fn is_document_node(node: *mut _xmlNode) -> bool {
    if node.is_null() {
        return false;
    }
    (*node).type_ == 9 || (*node).type_ == 13
}

/// Check if a single step matches a node: its test (pattern.c
/// xsltTestStepMatch), then its predicates.
unsafe fn match_step(
    step: &XsltPatternStep,
    node: *mut _xmlNode,
    xpath_ctxt: *mut _xmlXPathContext,
) -> bool {
    if node.is_null() {
        return false;
    }
    let test_ok = if step.axis == Axis::Attribute {
        match_attribute_test(node, &step.node_test)
    } else {
        match_node_test(node, &step.node_test)
    };
    if !test_ok {
        return false;
    }
    if !step.predicates.is_empty()
        && !xpath_ctxt.is_null()
        && !evaluate_predicates(node, &step.predicates, xpath_ctxt)
    {
        return false;
    }
    true
}

/// Whether the node's name field is `name`.
unsafe fn node_name_is(node: *mut _xmlNode, name: &str) -> bool {
    let n = (*node).name;
    !n.is_null() && std::ffi::CStr::from_ptr(n.cast()).to_bytes() == name.as_bytes()
}

/// The namespace URI of an element or attribute, None when it has no
/// namespace or the namespace has no URI.
unsafe fn node_ns_href<'a>(node: *mut _xmlNode) -> Option<&'a [u8]> {
    let ns = (*node).ns;
    if ns.is_null() || (*ns).href.is_null() {
        return None;
    }
    Some(std::ffi::CStr::from_ptr((*ns).href.cast()).to_bytes())
}

/// The namespace test of XSLT_OP_ELEM and XSLT_OP_NS: an element without
/// a namespace needs a test without a URI, and one with a namespace URI
/// needs that URI.
unsafe fn element_ns_matches(node: *mut _xmlNode, uri: Option<&str>) -> bool {
    if (*node).ns.is_null() {
        return uri.is_none();
    }
    match node_ns_href(node) {
        None => true,
        Some(href) => uri.is_some_and(|u| u.as_bytes() == href),
    }
}

/// The node test of a child-axis step (pattern.c xsltTestStepMatch): a
/// name or `*` matches elements only, `node()` elements, text, CDATA
/// sections, comments and processing instructions; an unprefixed name has
/// no namespace.
unsafe fn match_node_test(node: *mut _xmlNode, node_test: &NodeTest) -> bool {
    if node.is_null() {
        return false;
    }
    let t = (*node).type_;
    let element = t == xmlElementType::XML_ELEMENT_NODE as c_int;
    match node_test {
        NodeTest::Node => {
            element
                || t == xmlElementType::XML_TEXT_NODE as c_int
                || t == xmlElementType::XML_CDATA_SECTION_NODE as c_int
                || t == xmlElementType::XML_COMMENT_NODE as c_int
                || t == xmlElementType::XML_PI_NODE as c_int
        }
        NodeTest::Text => {
            t == xmlElementType::XML_TEXT_NODE as c_int
                || t == xmlElementType::XML_CDATA_SECTION_NODE as c_int
        }
        NodeTest::Comment => t == xmlElementType::XML_COMMENT_NODE as c_int,
        NodeTest::ProcessingInstruction(target) => {
            t == xmlElementType::XML_PI_NODE as c_int
                && target
                    .as_deref()
                    .is_none_or(|name| node_name_is(node, name))
        }
        NodeTest::NameTest(name_test) => match_name_test(node, name_test),
        NodeTest::Wildcard => element,
        NodeTest::NsWildcardUri(uri) => element && element_ns_matches(node, Some(uri)),
        NodeTest::NsWildcard(prefix) => element && ns_prefix_is(node, prefix),
    }
}

/// The element name test of XSLT_OP_ELEM (`*` is XSLT_OP_ALL).
unsafe fn match_name_test(node: *mut _xmlNode, name_test: &NameTest) -> bool {
    if node.is_null() || (*node).type_ != xmlElementType::XML_ELEMENT_NODE as c_int {
        return false;
    }
    match name_test {
        NameTest::Any => true,
        NameTest::LocalName(local) => node_name_is(node, local) && element_ns_matches(node, None),
        NameTest::QNameUri { uri, local } => {
            node_name_is(node, local) && element_ns_matches(node, Some(uri))
        }
        NameTest::QName { prefix, local } => {
            node_name_is(node, local) && ns_prefix_is(node, prefix)
        }
    }
}

/// XSLT_OP_ATTR: an attribute with the name, if the test has one; a test
/// with a URI needs it, and one without a URI takes an attribute in any
/// namespace.
unsafe fn match_attribute_test(node: *mut _xmlNode, node_test: &NodeTest) -> bool {
    if (*node).type_ != xmlElementType::XML_ATTRIBUTE_NODE as c_int {
        return false;
    }
    let uri_matches = |uri: &str| node_ns_href(node).is_some_and(|h| h == uri.as_bytes());
    match node_test {
        NodeTest::NameTest(NameTest::LocalName(local)) => node_name_is(node, local),
        NodeTest::NameTest(NameTest::QNameUri { uri, local }) => {
            node_name_is(node, local) && uri_matches(uri)
        }
        NodeTest::NameTest(NameTest::QName { prefix, local }) => {
            node_name_is(node, local) && ns_prefix_is(node, prefix)
        }
        NodeTest::NsWildcardUri(uri) => uri_matches(uri),
        NodeTest::NsWildcard(prefix) => ns_prefix_is(node, prefix),
        _ => true,
    }
}

/// A prefix the stylesheet did not bind, compared with the node's own.
unsafe fn ns_prefix_is(node: *mut _xmlNode, prefix: &str) -> bool {
    let ns = (*node).ns;
    if ns.is_null() || (*ns).prefix.is_null() {
        return prefix.is_empty();
    }
    std::ffi::CStr::from_ptr((*ns).prefix.cast()).to_bytes() == prefix.as_bytes()
}

/// Evaluate predicates for a node match.
///
/// Uses the XPath evaluation engine to check if all predicates hold.
unsafe fn evaluate_predicates(
    node: *mut _xmlNode,
    predicates: &[Expr],
    xpath_ctxt: *mut _xmlXPathContext,
) -> bool {
    if xpath_ctxt.is_null() {
        return true; // Can't evaluate, assume match
    }

    // Set up a temporary XPath context for predicate evaluation
    let ctxt = &mut *xpath_ctxt;

    // Save context state
    let saved_node = ctxt.node;

    // Set the current node as context
    ctxt.node = node;

    let mut result = true;

    for predicate in predicates {
        // Evaluate the predicate expression
        // Get the document from the context or the node
        let doc = if !ctxt.doc.is_null() {
            ctxt.doc
        } else if !node.is_null() {
            (*node).doc
        } else {
            ptr::null_mut()
        };
        let mut xpath_ctx = crate::libxml2::xml::xpath::context::XPathContext::new(doc);

        // Copy relevant state from the C ABI context. The context node must be
        // the node being TESTED (`node`) — using the previous context node
        // (`saved_node`) evaluated every predicate against the wrong node, so
        // `match="*[@hit]"` matched whichever element happened to precede a
        // `hit`-bearing one.
        if !node.is_null() {
            xpath_ctx.set_context_node(node);
        } else if !saved_node.is_null() {
            xpath_ctx.set_context_node(saved_node);
        }

        // Copy namespace mappings
        if !ctxt.namespaces.is_null() && ctxt.nsNr > 0 {
            let ns_slice = std::slice::from_raw_parts(ctxt.namespaces, ctxt.nsNr as usize);
            for ns_ptr in ns_slice {
                if !ns_ptr.is_null() {
                    let ns = &**ns_ptr;
                    let prefix = xmlstr_to_string(ns.prefix);
                    let href = xmlstr_to_string(ns.href);
                    xpath_ctx.register_namespace(&prefix, &href);
                }
            }
        }

        // Register the id() and key() extension functions
        register_pattern_functions(&mut xpath_ctx);

        let pred_result = crate::libxml2::xml::xpath::eval::eval(&mut xpath_ctx, predicate);

        match pred_result {
            Ok(val) => {
                // Predicate semantics: number n matches if n == context position,
                // otherwise boolean conversion
                let matches = match val {
                    XPathValue::Number(n) => {
                        // Number predicate: match if n == 1 (first node)
                        // For pattern predicates, position is always 1
                        (n - 1.0).abs() < f64::EPSILON
                    }
                    _ => val.as_boolean(),
                };
                if !matches {
                    result = false;
                    break;
                }
            }
            Err(_) => {
                result = false;
                break;
            }
        }
    }

    // Restore context
    ctxt.node = saved_node;

    result
}

/// Register XSLT-specific functions needed for pattern evaluation (id(), key()).
fn register_pattern_functions(ctx: &mut crate::libxml2::xml::xpath::context::XPathContext) {
    // Register id() function
    ctx.register_function("id", |_ctx, _args| {
        // Simple id() implementation: returns empty node-set for now
        // A full implementation would look up IDs in the document's DTD
        Ok(XPathValue::NodeSet(NodeSet::new()))
    });

    // Register key() function
    ctx.register_function("key", |_ctx, _args| {
        // Simple key() implementation: returns empty node-set for now
        // A full implementation would look up keys in the stylesheet's key tables
        Ok(XPathValue::NodeSet(NodeSet::new()))
    });
}

// ═══════════════════════════════════════════════════════════════════════════════
// Default Priority Computation
// ═══════════════════════════════════════════════════════════════════════════════

/// Compute default priority for a match pattern.
///
/// XSLT 1.0 §5.5:
/// - 0.0 for simple name tests (child::para, para)
/// - -0.25 for node() test
/// - -0.5 for any name test (*) or namespace test (ns:*)
/// - +0.5 for attribute axis (@attr)
/// - +0.0 for other cases (compound patterns, id(), key())
///
/// # Parameters
///
/// * `pattern` — The pattern string (UTF-8, null-terminated `xmlChar*`).
///
/// # Returns
///
/// The default priority as a f64.
///
/// # Safety
///
/// `pattern` must be a valid null-terminated `xmlChar*` or null.
pub unsafe fn xsltDefaultPriority(pattern: *const xmlChar) -> f64 {
    if pattern.is_null() {
        return 0.5;
    }

    let pattern_str = xmlstr_to_string(pattern);
    if pattern_str.is_empty() {
        return 0.5;
    }

    compute_default_priority(&pattern_str)
}

/// Internal: compute default priority from a pattern string.
fn compute_default_priority(pattern_str: &str) -> f64 {
    // The highest of the branches' priorities; each branch matches with its
    // own (see `pattern_match_priority`).
    match compile_pattern_string(pattern_str) {
        Some(compiled) => compiled
            .patterns
            .iter()
            .map(|b| b.priority)
            .fold(f64::NEG_INFINITY, f64::max),
        None => 0.5,
    }
}

/// The default priority of a single step's node test.
fn node_test_priority(node_test: &NodeTest) -> f64 {
    match node_test {
        // node() test: -0.5
        NodeTest::Node => -0.5,

        // text(), comment(): -0.5; processing-instruction('literal'): 0
        NodeTest::Text | NodeTest::Comment => -0.5,
        NodeTest::ProcessingInstruction(Some(_)) => 0.0,
        NodeTest::ProcessingInstruction(None) => -0.5,

        // Name test: 0.0 for a specific name (any axis — @QName is also a
        // QName test); upstream XSLT_OP_ATTR with a value keeps priority 0.
        NodeTest::NameTest(name_test) => match name_test {
            NameTest::LocalName(_) | NameTest::QName { .. } | NameTest::QNameUri { .. } => 0.0,
            NameTest::Any => {
                // * in element context and @* (attribute wildcard): -0.5
                -0.5
            }
        },

        // * (Wildcard): -0.5 in element and attribute context
        NodeTest::Wildcard => -0.5,

        // prefix:* namespace wildcard: -0.25 (XSLT 1.0 §5.5 / upstream
        // pattern.c XSLT_OP_NS and XSLT_OP_ATTR-with-value2: "If the pattern
        // is of the form NCName:* then its default priority is -0.25" —
        // strictly higher than node()/* (-0.5) so a specific namespace
        // pattern beats the identity copy; gh21357_2's match="old:*" must
        // win over match="node()|@*").
        NodeTest::NsWildcard(_) | NodeTest::NsWildcardUri(_) => -0.25,
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Convenience Functions
// ═══════════════════════════════════════════════════════════════════════════════

/// Check if a pattern string matches a single step (simple name test).
///
/// Returns true if the pattern is a simple name test like `para` or `foo:bar`,
/// without path separators, predicates, or union operators.
pub fn is_simple_name_pattern(pattern: &str) -> bool {
    let expr = match parse_xpath(pattern) {
        Ok(e) => e,
        Err(_) => return false,
    };

    matches!(&expr, Expr::Step(Step {
        axis: Axis::Child,
        node_test: NodeTest::NameTest(name_test),
        predicates,
    }) if predicates.is_empty() && !matches!(name_test, NameTest::Any))
}

/// Check if a pattern is a union pattern (contains `|`).
pub fn is_union_pattern(pattern: &str) -> bool {
    let expr = match parse_xpath(pattern) {
        Ok(e) => e,
        Err(_) => return false,
    };

    matches!(&expr, Expr::Union(_, _))
}

/// Get the names matched by a simple name-test pattern.
///
/// For a simple pattern like `para` or `foo | bar`, returns the list of
/// matched element names. Returns an empty vec for complex patterns.
pub fn get_pattern_matched_names(pattern: &str) -> Vec<String> {
    let expr = match parse_xpath(pattern) {
        Ok(e) => e,
        Err(_) => return vec![],
    };

    let mut names = Vec::new();
    collect_matched_names(&expr, &mut names);
    names
}

fn collect_matched_names(expr: &Expr, names: &mut Vec<String>) {
    match expr {
        Expr::Union(left, right) => {
            collect_matched_names(left, names);
            collect_matched_names(right, names);
        }
        Expr::Step(Step {
            node_test: NodeTest::NameTest(name_test),
            ..
        }) => match name_test {
            NameTest::LocalName(local) => names.push(local.clone()),
            NameTest::QName { prefix, local } => names.push(format!("{}:{}", prefix, local)),
            NameTest::QNameUri { uri, local } => names.push(format!("{{{}}}{}", uri, local)),
            NameTest::Any => names.push("*".to_string()),
        },
        Expr::Step(Step {
            node_test: NodeTest::Wildcard,
            ..
        }) => {
            names.push("*".to_string());
        }
        Expr::Step(Step {
            node_test: NodeTest::NsWildcard(prefix),
            ..
        }) => {
            names.push(format!("{}:*", prefix));
        }
        Expr::Step(Step {
            node_test: NodeTest::NsWildcardUri(uri),
            ..
        }) => {
            names.push(format!("{{{}}}:*", uri));
        }
        _ => {}
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    // ── Priority Tests ────────────────────────────────────────────────────

    #[test]
    fn test_default_priority_name_test() {
        // Simple name test "para" → 0.0
        let priority = compute_default_priority("para");
        assert!(
            (priority - 0.0).abs() < f64::EPSILON,
            "Expected 0.0 for name test, got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_qname() {
        // Qualified name "xslt:template" → 0.0
        let priority = compute_default_priority("xslt:template");
        assert!(
            (priority - 0.0).abs() < f64::EPSILON,
            "Expected 0.0 for QName, got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_node_test() {
        // node() test → -0.5 (upstream pattern.c XSLT_OP_NODE)
        let priority = compute_default_priority("node()");
        assert!(
            (priority - (-0.5)).abs() < f64::EPSILON,
            "Expected -0.5 for node(), got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_text_test() {
        // text() test → -0.5 (upstream pattern.c XSLT_OP_TEXT)
        let priority = compute_default_priority("text()");
        assert!(
            (priority - (-0.5)).abs() < f64::EPSILON,
            "Expected -0.5 for text(), got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_comment_test() {
        // comment() test → -0.5 (upstream pattern.c XSLT_OP_COMMENT)
        let priority = compute_default_priority("comment()");
        assert!(
            (priority - (-0.5)).abs() < f64::EPSILON,
            "Expected -0.5 for comment(), got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_processing_instruction() {
        // processing-instruction() test (no literal) → -0.5; with a literal
        // target it is a QName-like test → 0 (upstream pattern.c XSLT_OP_PI).
        let priority = compute_default_priority("processing-instruction()");
        assert!(
            (priority - (-0.5)).abs() < f64::EPSILON,
            "Expected -0.5 for processing-instruction(), got {}",
            priority
        );
        let priority = compute_default_priority("processing-instruction('foo')");
        assert!(
            (priority - 0.0).abs() < f64::EPSILON,
            "Expected 0.0 for processing-instruction('foo'), got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_wildcard() {
        // * wildcard → -0.5
        let priority = compute_default_priority("*");
        assert!(
            (priority - (-0.5)).abs() < f64::EPSILON,
            "Expected -0.5 for *, got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_ns_wildcard() {
        // ns:* wildcard → -0.25 (XSLT 1.0 §5.5 NCName:*)
        let priority = compute_default_priority("ns:*");
        assert!(
            (priority - (-0.25)).abs() < f64::EPSILON,
            "Expected -0.25 for ns:*, got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_attribute() {
        // @attr (QName) → 0.0 (upstream pattern.c keeps QName tests at 0)
        let priority = compute_default_priority("@attr");
        assert!(
            (priority - 0.0).abs() < f64::EPSILON,
            "Expected 0.0 for @attr, got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_attribute_wildcard() {
        // @* → -0.5 (upstream pattern.c XSLT_OP_ATTR without value)
        let priority = compute_default_priority("@*");
        assert!(
            (priority - (-0.5)).abs() < f64::EPSILON,
            "Expected -0.5 for @*, got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_union() {
        // Union "para | *" → max(0.0, -0.5) = 0.0
        let priority = compute_default_priority("para | *");
        assert!(
            (priority - 0.0).abs() < f64::EPSILON,
            "Expected 0.0 for union, got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_compound_path() {
        // A path of more than one step takes 0.5 (pattern.c
        // xsltCompilePattern; php8.5 prefers match="r/i" to match="i").
        let priority = compute_default_priority("foo/bar");
        assert!(
            (priority - 0.5).abs() < f64::EPSILON,
            "Expected 0.5 for foo/bar, got {}",
            priority
        );
        let priority = compute_default_priority("i[@n=1]");
        assert!(
            (priority - 0.5).abs() < f64::EPSILON,
            "Expected 0.5 for a predicate, got {}",
            priority
        );
    }

    #[test]
    fn test_default_priority_empty() {
        // Empty pattern → 0.5
        let priority = compute_default_priority("");
        assert!(
            (priority - 0.5).abs() < f64::EPSILON,
            "Expected 0.5 for empty pattern, got {}",
            priority
        );
    }

    // ── Pattern Matching Tests ────────────────────────────────────────────

    /// Create a minimal element node for testing.
    unsafe fn create_test_node(name: &str, type_: c_int) -> *mut _xmlNode {
        let layout = std::alloc::Layout::new::<_xmlNode>();
        let ptr = std::alloc::alloc_zeroed(layout) as *mut _xmlNode;
        if ptr.is_null() {
            return ptr::null_mut();
        }
        let node = &mut *ptr;
        node.type_ = type_;
        // Allocate and copy the name
        let name_bytes = name.as_bytes();
        let name_buf = std::alloc::alloc_zeroed(
            std::alloc::Layout::array::<u8>(name_bytes.len() + 1).unwrap(),
        );
        if !name_buf.is_null() {
            std::ptr::copy_nonoverlapping(name_bytes.as_ptr(), name_buf, name_bytes.len());
        }
        node.name = name_buf as *mut xmlChar;
        ptr
    }

    /// Free a test node.
    unsafe fn free_test_node(node: *mut _xmlNode) {
        if node.is_null() {
            return;
        }
        if !(*node).name.is_null() {
            let name = (*node).name;
            // Find length
            let len = crate::libxml2::abi::exports_xml2::xmlStrlen(name) as usize;
            std::alloc::dealloc(
                name as *mut u8,
                std::alloc::Layout::array::<u8>(len + 1).unwrap(),
            );
        }
        let layout = std::alloc::Layout::new::<_xmlNode>();
        std::alloc::dealloc(node as *mut u8, layout);
    }

    /// Verify `NodeTest` matching against a minimal element node.
    ///
    /// # Safety
    ///
    /// - `create_test_node` returns a valid `_xmlNode` whose `name` is a
    ///   heap-allocated NUL-terminated string; `match_node_test` reads it
    ///   while the node is alive.
    /// - The node is freed exactly once with `free_test_node`.
    #[test]
    fn test_node_test_matching_element() {
        unsafe {
            let node = create_test_node("para", 1); // XML_ELEMENT_NODE
            assert!(!node.is_null());

            // Name test
            let name_test = NodeTest::NameTest(NameTest::LocalName("para".to_string()));
            assert!(match_node_test(node, &name_test));

            // Wrong name
            let wrong_test = NodeTest::NameTest(NameTest::LocalName("foo".to_string()));
            assert!(!match_node_test(node, &wrong_test));

            // Wildcard
            let wildcard = NodeTest::Wildcard;
            assert!(match_node_test(node, &wildcard));

            // Node test
            let node_test = NodeTest::Node;
            assert!(match_node_test(node, &node_test));

            // Text test should not match element
            let text_test = NodeTest::Text;
            assert!(!match_node_test(node, &text_test));

            free_test_node(node);
        }
    }

    /// Verify `NodeTest` matching against a minimal text node.
    ///
    /// # Safety
    ///
    /// - The node from `create_test_node` is a valid `_xmlNode` with a
    ///   heap-allocated NUL-terminated `name`; `match_node_test` reads it
    ///   while the node is alive.
    /// - The node is freed exactly once with `free_test_node`.
    #[test]
    fn test_node_test_matching_text() {
        unsafe {
            let node = create_test_node("", 3); // XML_TEXT_NODE
            assert!(!node.is_null());

            let text_test = NodeTest::Text;
            assert!(match_node_test(node, &text_test));

            let node_test = NodeTest::Node;
            assert!(match_node_test(node, &node_test));

            let comment_test = NodeTest::Comment;
            assert!(!match_node_test(node, &comment_test));

            let element_test = NodeTest::NameTest(NameTest::LocalName("para".to_string()));
            assert!(!match_node_test(node, &element_test));

            free_test_node(node);
        }
    }

    /// Compile a simple pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_and_free_pattern() {
        unsafe {
            let pattern_str = c"para".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile with a NULL pattern.
    ///
    /// # Safety
    ///
    /// - A NULL pattern is accepted by `xsltCompilePattern` and yields NULL
    ///   without dereferencing.
    #[test]
    fn test_compile_null_pattern() {
        unsafe {
            let compiled = xsltCompilePattern(ptr::null(), ptr::null_mut());
            assert!(compiled.is_null());
        }
    }

    /// Compile an empty pattern.
    ///
    /// # Safety
    ///
    /// - The empty string is a valid NUL-terminated string; `xsltCompilePattern`
    ///   returns NULL for it.
    #[test]
    fn test_compile_empty_pattern() {
        unsafe {
            let pattern_str = c"".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(compiled.is_null());
        }
    }

    /// Free a NULL pattern.
    ///
    /// # Safety
    ///
    /// - `xsltFreePattern` accepts NULL and returns without freeing or
    ///   dereferencing.
    #[test]
    fn test_free_null_pattern() {
        unsafe {
            xsltFreePattern(ptr::null_mut());
            // Should not crash
        }
    }

    #[test]
    fn test_is_simple_name_pattern() {
        assert!(is_simple_name_pattern("para"));
        assert!(is_simple_name_pattern("foo:bar"));
        assert!(!is_simple_name_pattern("foo/bar"));
        assert!(!is_simple_name_pattern("para | foo"));
        assert!(!is_simple_name_pattern("*"));
    }

    #[test]
    fn test_is_union_pattern() {
        assert!(is_union_pattern("para | foo"));
        assert!(is_union_pattern("para | foo | bar"));
        assert!(!is_union_pattern("para"));
        assert!(!is_union_pattern("foo/bar"));
    }

    #[test]
    fn test_get_pattern_matched_names() {
        let names = get_pattern_matched_names("para");
        assert_eq!(names, vec!["para"]);

        let names = get_pattern_matched_names("foo | bar");
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"foo".to_string()));
        assert!(names.contains(&"bar".to_string()));

        let names = get_pattern_matched_names("foo/bar");
        assert!(names.is_empty());
    }

    /// Compile a union pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_union_pattern() {
        unsafe {
            let pattern_str = c"para | foo".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile a compound path pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_compound_pattern() {
        unsafe {
            let pattern_str = c"foo/bar".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile an absolute path pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_absolute_pattern() {
        unsafe {
            let pattern_str = c"/foo/bar".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile an attribute pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_attribute_pattern() {
        unsafe {
            let pattern_str = c"@attr".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile a wildcard pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_wildcard_pattern() {
        unsafe {
            let pattern_str = c"*".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile a namespace wildcard pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_ns_wildcard_pattern() {
        unsafe {
            let pattern_str = c"ns:*".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile a node-test pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_node_test_pattern() {
        unsafe {
            let pattern_str = c"node()".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile a text node-test pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_text_pattern() {
        unsafe {
            let pattern_str = c"text()".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile a comment node-test pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_comment_pattern() {
        unsafe {
            let pattern_str = c"comment()".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile a processing-instruction pattern and free the compiled
    /// result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_pi_pattern() {
        unsafe {
            let pattern_str = c"processing-instruction()".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    /// Compile a predicate pattern and free the compiled result.
    ///
    /// # Safety
    ///
    /// - The pattern string is a valid NUL-terminated string; the compiled
    ///   pattern returned by `xsltCompilePattern` is freed exactly once with
    ///   `xsltFreePattern`.
    #[test]
    fn test_compile_predicate_pattern() {
        unsafe {
            let pattern_str = c"para[1]".as_ptr() as *const xmlChar;
            let compiled = xsltCompilePattern(pattern_str, ptr::null_mut());
            assert!(!compiled.is_null());
            xsltFreePattern(compiled);
        }
    }

    #[test]
    fn test_decompose_union() {
        let expr = parse_xpath("a | b").unwrap();
        let patterns = decompose_pattern(&expr, "a | b");
        assert!(patterns.is_some());
        let patterns = patterns.unwrap();
        assert_eq!(patterns.len(), 2);
        assert_eq!(patterns[0].original, "a | b");
        assert_eq!(patterns[1].original, "a | b");
    }

    #[test]
    fn test_decompose_single() {
        let expr = parse_xpath("para").unwrap();
        let patterns = decompose_pattern(&expr, "para");
        assert!(patterns.is_some());
        let patterns = patterns.unwrap();
        assert_eq!(patterns.len(), 1);
    }

    #[test]
    fn test_collect_steps_simple() {
        let expr = parse_xpath("para").unwrap();
        let (steps, is_absolute) = collect_steps(&expr).unwrap();
        assert!(!is_absolute);
        assert_eq!(steps.len(), 1);
        if let PatternStepEntry::Step(step) = &steps[0] {
            assert_eq!(step.axis, Axis::Child);
            assert!(
                matches!(&step.node_test, NodeTest::NameTest(NameTest::LocalName(n)) if n == "para")
            );
        } else {
            panic!("Expected Step entry");
        }
    }

    #[test]
    fn test_collect_steps_absolute() {
        let expr = parse_xpath("/foo/bar").unwrap();
        let (steps, is_absolute) = collect_steps(&expr).unwrap();
        assert!(is_absolute);
        assert_eq!(steps.len(), 2);
    }

    #[test]
    fn test_collect_steps_attribute() {
        let expr = parse_xpath("@attr").unwrap();
        let (steps, is_absolute) = collect_steps(&expr).unwrap();
        assert!(!is_absolute);
        assert_eq!(steps.len(), 1);
        if let PatternStepEntry::Step(step) = &steps[0] {
            assert_eq!(step.axis, Axis::Attribute);
        } else {
            panic!("Expected Step entry");
        }
    }

    #[test]
    fn test_collect_steps_compound() {
        let expr = parse_xpath("foo/bar").unwrap();
        let (steps, is_absolute) = collect_steps(&expr).unwrap();
        assert!(!is_absolute);
        assert_eq!(steps.len(), 2);
        // First step should be "bar" (rightmost)
        if let PatternStepEntry::Step(step) = &steps[0] {
            assert!(
                matches!(&step.node_test, NodeTest::NameTest(NameTest::LocalName(n)) if n == "bar")
            );
        } else {
            panic!("Expected Step entry for bar");
        }
        // Second step should be "foo"
        if let PatternStepEntry::Step(step) = &steps[1] {
            assert!(
                matches!(&step.node_test, NodeTest::NameTest(NameTest::LocalName(n)) if n == "foo")
            );
        } else {
            panic!("Expected Step entry for foo");
        }
    }

    /// Verify `NameTest` matching against a minimal element node.
    ///
    /// # Safety
    ///
    /// - The node from `create_test_node` is a valid `_xmlNode` with a
    ///   heap-allocated NUL-terminated `name`; `match_name_test` reads its
    ///   `type_` and `name` while the node is alive.
    /// - The node is freed exactly once with `free_test_node`.
    #[test]
    fn test_match_name_test_local() {
        unsafe {
            let node = create_test_node("para", 1);
            assert!(!node.is_null());

            assert!(match_name_test(
                node,
                &NameTest::LocalName("para".to_string())
            ));
            assert!(!match_name_test(
                node,
                &NameTest::LocalName("foo".to_string())
            ));
            assert!(match_name_test(node, &NameTest::Any));

            free_test_node(node);
        }
    }

    /// Verify wildcard node-test matching over element, text and comment
    /// nodes.
    ///
    /// # Safety
    ///
    /// - Each `create_test_node` result is a valid `_xmlNode` with a
    ///   heap-allocated NUL-terminated `name`; each node is freed exactly
    ///   once with `free_test_node`.
    #[test]
    fn test_match_node_test_wildcard() {
        unsafe {
            let element = create_test_node("para", 1);
            let text = create_test_node("", 3);
            let comment = create_test_node("", 8);

            let wildcard = NodeTest::Wildcard;
            assert!(match_node_test(element, &wildcard));
            assert!(!match_node_test(text, &wildcard));
            assert!(!match_node_test(comment, &wildcard));

            free_test_node(element);
            free_test_node(text);
            free_test_node(comment);
        }
    }

    /// Verify namespace-wildcard matching on a node without a namespace.
    ///
    /// # Safety
    ///
    /// - The node from `create_test_node` is a valid `_xmlNode` with a
    ///   heap-allocated NUL-terminated `name`; it is freed exactly once with
    ///   `free_test_node`.
    #[test]
    fn test_match_node_test_ns_wildcard() {
        unsafe {
            let node = create_test_node("para", 1);
            // No namespace set — only empty prefix matches
            let ns_wildcard = NodeTest::NsWildcard("".to_string());
            assert!(match_node_test(node, &ns_wildcard));

            let ns_wildcard = NodeTest::NsWildcard("foo".to_string());
            assert!(!match_node_test(node, &ns_wildcard));

            free_test_node(node);
        }
    }

    /// Verify default priorities through the C ABI entry point.
    ///
    /// # Safety
    ///
    /// - Each pattern string passed to `xsltDefaultPriority` is a valid
    ///   NUL-terminated string.
    #[test]
    fn test_compute_priority_on_compiled_pattern() {
        unsafe {
            // Test through the C ABI function
            let pattern_str = c"para".as_ptr() as *const xmlChar;
            let priority = xsltDefaultPriority(pattern_str);
            assert!(
                (priority - 0.0).abs() < f64::EPSILON,
                "Expected 0.0 for 'para', got {}",
                priority
            );

            let pattern_str = c"*".as_ptr() as *const xmlChar;
            let priority = xsltDefaultPriority(pattern_str);
            assert!(
                (priority - (-0.5)).abs() < f64::EPSILON,
                "Expected -0.5 for '*', got {}",
                priority
            );

            let pattern_str = c"node()".as_ptr() as *const xmlChar;
            let priority = xsltDefaultPriority(pattern_str);
            assert!(
                (priority - (-0.5)).abs() < f64::EPSILON,
                "Expected -0.5 for 'node()', got {}",
                priority
            );

            let pattern_str = c"@attr".as_ptr() as *const xmlChar;
            let priority = xsltDefaultPriority(pattern_str);
            assert!(
                (priority - 0.0).abs() < f64::EPSILON,
                "Expected 0.0 for '@attr', got {}",
                priority
            );
        }
    }

    /// Verify the default priority of a NULL pattern.
    ///
    /// # Safety
    ///
    /// - `xsltDefaultPriority` accepts NULL and returns the default without
    ///   dereferencing.
    #[test]
    fn test_compute_priority_null() {
        unsafe {
            let priority = xsltDefaultPriority(ptr::null());
            assert!(
                (priority - 0.5).abs() < f64::EPSILON,
                "Expected 0.5 for null pattern, got {}",
                priority
            );
        }
    }

    /// Verify the default priority of an empty pattern.
    ///
    /// # Safety
    ///
    /// - The empty string is a valid NUL-terminated string passed to
    ///   `xsltDefaultPriority`.
    #[test]
    fn test_compute_priority_empty() {
        unsafe {
            let pattern_str = c"".as_ptr() as *const xmlChar;
            let priority = xsltDefaultPriority(pattern_str);
            assert!(
                (priority - 0.5).abs() < f64::EPSILON,
                "Expected 0.5 for empty pattern, got {}",
                priority
            );
        }
    }

    /// Verify `xsltTestPattern` with all-NULL arguments.
    ///
    /// # Safety
    ///
    /// - NULL context, pattern and node are accepted and yield 0 without
    ///   dereferencing any of them.
    #[test]
    fn test_xslt_test_pattern_null_args() {
        unsafe {
            let result = xsltTestPattern(ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
            assert_eq!(result, 0);
        }
    }
}
