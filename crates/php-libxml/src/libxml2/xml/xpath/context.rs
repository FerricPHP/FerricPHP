// Derived from libxml2 2.15.3 xpath.c, through libxml-rs 0.1.0-alpha.60 src/xml/xpath/context.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XPath 1.0 Evaluation Context (§25).
//!
//! The evaluation context holds the state required to evaluate an XPath
//! expression: the current document, context node, context position/size,
//! variable bindings, namespace declarations, registered extension functions,
//! and recursion-depth tracking.
//!
//! # UPSTREAM-PARITY
//!
//! Mirrors `xmlXPathContext` from libxml2 with additional Rust-side state
//! for variable/function resolution and safe recursion guards.
//!
//! # Courts
//!
//! XPATH-CONTEXT-*
//!
//! # Upstream contract
//!
//! Mirrors `xmlXPathContext` (xpath.c / xpathInternals.h,
//! `SRC-LIBXML2-2.15.0-XPATH-C`, parity target libxml2 2.15.3 oracle):
//! context node/document, position/size, variable and function registries,
//! namespace scope, the C var/function lookup hooks, and the opLimit/
//! opCount fields (R-000128 fixed their widths in the C mirror).
//!
//! # Conceptual behavior
//!
//! Holds the state an evaluation needs: current document, context node,
//! context position/size, variable bindings, namespace declarations,
//! registered extension functions and recursion-depth tracking. The
//! C function bridge (R-000162) synthesizes an `xmlXPathParserContext`
//! around the value stack, pushes evaluated args, invokes the registered
//! C function and converts its result back — including the namespaced
//! function_lookup fallback the XSLT engine uses for prefix:local calls.
//!
//! # Ownership & safety invariants
//!
//! Callback user-data pointers (`var_lookup_data` / `func_lookup_data`)
//! are stored verbatim and passed back — the caller keeps them alive
//! (OWNERSHIP_ATLAS §6). A `VarLookupFunc` returning an
//! `_xmlXPathObject` transfers ownership to the caller. Context state is
//! single-threaded per evaluation; the recursion guard bounds nesting.
//!
//! # Historical quirks & epochs
//!
//! R-000162: the C XPath function registry was a stub that always errored
//! ('C extension function cannot be called') until the 11.1-L callback
//! audit built the parser-context bridge — registered functions now run
//! with oracle-verified semantics. The recursion guard mirrors upstream
//! depth handling introduced in the hardening epochs (SEC-0001 lineage).
//!
//! # Deliberate oddities
//!
//! The synthesized parser context is an internal adapter, not the full
//! upstream xmlXPathParserContext: only the value-stack operations that
//! C extension functions observe are modeled.
//!
//! # Proving courts
//!
//! XPATH-CONTEXT-* and CALLBACK-001 (courts/suites/data-abi/callback-
//! family-probe.c) verify registered C function invocation byte-identical
//! against the oracle; cargo test covers variable/function resolution.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not drop the C-callback bridge back to a Rust-only registry: XSLT
//! extension functions and C consumers register raw function pointers
//! through xmlXPathRegisterFunc/xmlXPathRegisterFuncNS and observe them
//! firing (R-000162).
//! Do not remove the recursion guard — deep expressions must fail like
//! the oracle, not overflow the stack.

use crate::libxml2::abi::structs::{_xmlDoc, _xmlNode, _xmlXPathContext, _xmlXPathObject};
use crate::libxml2::abi::types::xmlChar;
use crate::libxml2::xml::xpath::types::XPathValue;
use std::collections::HashMap;
use std::os::raw::c_void;
use std::rc::Rc;

/// First 8 bytes of every internal `XPathContext` allocation (`#[repr(C)]`
/// guarantees `signature` sits at offset 0). C-interop helpers that receive a
/// `_xmlXPathContext` whose `extra` slot may hold either the internal Rust
/// context or a `_xsltTransformContext` (whose offset 0 is a pointer) inspect
/// this to tell the two apart safely without risking an out-of-bounds or
/// padding read.
pub const XPATH_CONTEXT_SIGNATURE: u64 = 0x5850_4354_5854_5844;

/// True when `ptr` points at an internal `XPathContext` allocation (the
/// engine stores one in `_xmlXPathContext.extra`). False when it points at
/// an upstream-layout `xsltTransformContext` in the same slot (the XSLT
/// extension-function mirror bridge) or at anything else.
pub const fn has_signature(ptr: *const c_void) -> bool {
    if ptr.is_null() {
        return false;
    }
    // SAFETY: `XPathContext` is `#[repr(C)]` with `signature: u64` at offset 0,
    // and `_xsltTransformContext` starts with a pointer-sized field at offset 0.
    let value = unsafe { *(ptr.cast::<u64>()) };
    value == XPATH_CONTEXT_SIGNATURE
}

// ═══════════════════════════════════════════════════════════════════════════════
// Type Aliases
// ═══════════════════════════════════════════════════════════════════════════════

/// A boxed, capture-capable XPath function implementation.
///
/// Plain function pointers coerce into this via boxing; capturing closures
/// (e.g. EXSLT `func:function` bodies) can also be stored. Used for the
/// extension-function registry and the EXSLT registry.
pub type BoxedXPathFunction =
    Box<dyn Fn(&mut XPathContext, &[XPathValue]) -> Result<XPathValue, String> + Send + Sync>;

/// A namespaced function-lookup fallback: consulted by `lookup_function`
/// after the exact-name registry misses, so engines (XSLT) can resolve
/// `prefix:local(...)` calls against their own extension registries.
pub type FunctionLookupFn =
    Box<dyn Fn(&XPathContext, &str) -> Option<BoxedXPathFunction> + Send + Sync>;

/// C callback for variable lookup.
///
/// SAFETY: This is called from C ABI boundaries (e.g. when libxml2's XPath
/// evaluator invokes the variable lookup hook). The implementation must not
/// panic and must handle null pointers gracefully.
///
/// * `data` — user-supplied data pointer (the `var_lookup_data` field).
/// * `ns`   — namespace URI of the variable (may be null for no namespace).
/// * `name` — local part of the variable name.
///
/// Returns a pointer to an `_xmlXPathObject` that the caller takes ownership
/// of, or null if the variable is not found.
pub type VarLookupFunc =
    unsafe fn(*mut c_void, *const xmlChar, *const xmlChar) -> *mut _xmlXPathObject;

/// C callback for function lookup.
///
/// SAFETY: Called from C ABI boundaries. The implementation must not panic
/// and must handle null pointers gracefully.
///
/// * `data` — user-supplied data pointer (the `func_lookup_data` field).
/// * `ns`   — namespace URI of the function (may be null for no namespace).
/// * `name` — local part of the function name.
///
/// Returns an opaque pointer to a function implementation, or null if the
/// function is not found. The interpretation of the returned pointer is
/// defined by the caller that registered the callback.
pub type FuncLookupFunc = unsafe fn(*mut c_void, *const xmlChar, *const xmlChar) -> *mut c_void;

// ═══════════════════════════════════════════════════════════════════════════════
// XPathContext
// ═══════════════════════════════════════════════════════════════════════════════

/// Namespace bindings (prefix → URI) of a context: shared until one of its
/// holders changes them, so that a stylesheet instruction hands the
/// bindings of its element to an evaluation without a copy. Contexts have a
/// handful of them, which a search finds faster than a hash.
#[derive(Debug, Clone, Default)]
pub struct NsMap(Option<Rc<Vec<(String, String)>>>);

impl NsMap {
    /// No bindings.
    pub const fn new() -> Self {
        Self(None)
    }

    /// The bindings, in no order a caller may rely on.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .flat_map(|v| v.iter())
            .map(|(p, u)| (p.as_str(), u.as_str()))
    }

    /// The URI `prefix` is bound to.
    pub fn get(&self, prefix: &str) -> Option<&str> {
        self.iter().find(|(p, _)| *p == prefix).map(|(_, u)| u)
    }

    /// Whether `prefix` is bound.
    pub fn contains_key(&self, prefix: &str) -> bool {
        self.get(prefix).is_some()
    }

    /// Whether there is no binding.
    pub fn is_empty(&self) -> bool {
        self.0.as_ref().is_none_or(|v| v.is_empty())
    }

    /// Bind `prefix` to `uri`, and give the URI it was bound to.
    pub fn insert(&mut self, prefix: String, uri: String) -> Option<String> {
        let bindings = Rc::make_mut(self.0.get_or_insert_with(Rc::default));
        if let Some((_, bound)) = bindings.iter_mut().find(|(p, _)| *p == prefix) {
            return Some(std::mem::replace(bound, uri));
        }
        bindings.push((prefix, uri));
        None
    }

    /// Take the binding of `prefix` away.
    pub fn remove(&mut self, prefix: &str) {
        if let Some(shared) = &mut self.0 {
            if let Some(i) = shared.iter().position(|(p, _)| p == prefix) {
                Rc::make_mut(shared).swap_remove(i);
            }
        }
    }

    /// Whether the two are one map, neither changed since it was cloned.
    pub fn is_same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Take every binding away.
    pub fn clear(&mut self) {
        self.0 = None;
    }
}

/// XPath 1.0 evaluation context.
///
/// Carries all state required to evaluate an XPath expression:
///
/// * **Document and node** — the current XML document and context node.
/// * **Context position/size** — for `position()` and `last()`.
/// * **Variable bindings** — in-scope XPath variables.
/// * **Namespace bindings** — prefix-to-URI mappings.
/// * **Extension functions** — registered extension functions.
/// * **Recursion guard** — depth counter to prevent infinite recursion.
/// * **C callbacks** — hooks for variable and function lookup from the C ABI.
///
/// # Lifetime / Safety
///
/// The context borrows raw pointers to the document and nodes. It is the
/// caller's responsibility to ensure those pointers remain valid for the
/// duration of evaluation. The context does **not** own the document tree.
#[repr(C)]
pub struct XPathContext {
    /// Signature marker: always `XPATH_CONTEXT_SIGNATURE`. Lets C-interop
    /// helpers distinguish an internal Rust context (stored in
    /// `_xmlXPathContext.extra`) from an upstream-style transform context in
    /// the same slot (see `transform_context_from_parser`).
    pub signature: u64,

    /// The current XML document.
    pub document: *mut _xmlDoc,

    /// The current context node.
    pub context_node: *mut _xmlNode,

    /// Position of the context node within the context list (1-based).
    pub context_position: i32,

    /// Size of the context list.
    pub context_size: i32,

    /// Bound variables (name → value).
    pub variables: HashMap<String, XPathValue>,

    /// Values shadowed by a same-named binding further in (LIFO). XSLT scoping
    /// allows a template parameter to shadow an outer variable of the same
    /// name (e.g. a recursive template passing `<xsl:with-param
    /// name="caller">`). Popping the inner binding must RESTORE the outer
    /// value, not delete the name.
    pub variable_shadow: HashMap<String, Vec<XPathValue>>,

    /// Namespace bindings (prefix → URI).
    pub namespaces: NsMap,

    /// Registered extension functions (name → function).
    pub functions: HashMap<String, BoxedXPathFunction>,

    /// Namespaced function-lookup fallback (e.g. the XSLT extension
    /// function registry), consulted after `functions`.
    pub function_lookup: Option<FunctionLookupFn>,

    /// Last error message, if any.
    pub error: Option<String>,

    /// Current proximity position (for `last()` / `position()`).
    pub proximity_position: i32,

    /// Recursion depth counter (to prevent infinite recursion).
    pub recursion_depth: u32,

    /// The XSLT transformation whose variables an evaluation looks up
    /// (libxslt registers xsltXPathVariableLookup on its XPath context),
    /// NULL outside XSLT.
    pub xslt_ctxt: *mut c_void,

    /// C callback for variable lookup.
    pub var_lookup_func: Option<VarLookupFunc>,

    /// Opaque data pointer passed to `var_lookup_func`.
    pub var_lookup_data: *mut c_void,

    /// C callback for function lookup.
    pub func_lookup_func: Option<FuncLookupFunc>,

    /// Opaque data pointer passed to `func_lookup_func`.
    pub func_lookup_data: *mut c_void,

    /// The C-visible `_xmlXPathContext` this internal context belongs to
    /// (set by `xmlXPathNewContext`); needed to invoke C-registered
    /// extension functions through the `xmlXPathParserContext` protocol.
    pub c_context: *mut _xmlXPathContext,
}

impl std::fmt::Debug for XPathContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The extension-function map holds boxed callables and cannot be
        // formatted; report the registered names instead.
        let names: Vec<&String> = self.functions.keys().collect();
        f.debug_struct("XPathContext")
            .field("document", &self.document)
            .field("context_node", &self.context_node)
            .field("context_position", &self.context_position)
            .field("context_size", &self.context_size)
            .field("variables", &self.variables)
            .field("namespaces", &self.namespaces)
            .field("functions", &names)
            .field("error", &self.error)
            .field("recursion_depth", &self.recursion_depth)
            .finish()
    }
}

impl Clone for XPathContext {
    fn clone(&self) -> Self {
        // Extension functions are not cloned (boxed callables cannot be
        // duplicated); the clone carries the same state otherwise.
        let mut cloned = XPathContext::new(self.document);
        cloned.context_node = self.context_node;
        cloned.context_position = self.context_position;
        cloned.context_size = self.context_size;
        cloned.variables = self.variables.clone();
        cloned.variable_shadow = self.variable_shadow.clone();
        cloned.namespaces = self.namespaces.clone();
        cloned.error = self.error.clone();
        cloned.proximity_position = self.proximity_position;
        cloned.recursion_depth = self.recursion_depth;
        cloned.xslt_ctxt = self.xslt_ctxt;
        cloned.var_lookup_func = self.var_lookup_func;
        cloned.var_lookup_data = self.var_lookup_data;
        cloned.func_lookup_func = self.func_lookup_func;
        cloned.func_lookup_data = self.func_lookup_data;
        cloned.c_context = self.c_context;
        cloned
    }
}

impl XPathContext {
    /// Create a new XPath evaluation context for the given document.
    ///
    /// The context is initialised with:
    /// * The document pointer set to `doc`.
    /// * No context node (`null`).
    /// * Context position = 1, context size = 1 (defaults per XPath 1.0).
    /// * Empty variable, namespace, and function tables.
    /// * No error.
    /// * Proximity position = 1.
    /// * Recursion depth = 0.
    /// * No C callbacks registered.
    /// * Callback data pointers set to null.
    pub fn new(doc: *mut _xmlDoc) -> Self {
        Self {
            signature: XPATH_CONTEXT_SIGNATURE,
            document: doc,
            context_node: std::ptr::null_mut(),
            context_position: 1,
            context_size: 1,
            variables: HashMap::new(),
            variable_shadow: HashMap::new(),
            namespaces: NsMap::new(),
            functions: HashMap::new(),
            function_lookup: None,
            error: None,
            proximity_position: 1,
            recursion_depth: 0,
            xslt_ctxt: std::ptr::null_mut(),
            var_lookup_func: None,
            var_lookup_data: std::ptr::null_mut(),
            func_lookup_func: None,
            func_lookup_data: std::ptr::null_mut(),
            c_context: std::ptr::null_mut(),
        }
    }

    /// Make `node` the context node, alone in its context (`position()` and
    /// `last()` are 1).
    pub fn set_context_node(&mut self, node: *mut _xmlNode) {
        self.context_node = node;
        self.context_position = 1;
        self.context_size = 1;
        self.proximity_position = 1;
    }

    /// Look up a variable by expanded name, as 2.9.14's
    /// xmlXPathVariableLookupNS: the registered lookup function first
    /// (`varLookupFunc(varLookupData, name, ns_uri)`), then the variables
    /// registered on the context, `key` being their key (`local`, or
    /// `{uri}local` when there is a URI).
    pub fn resolve_variable_ns(
        &self,
        key: &str,
        local: &str,
        uri: Option<&str>,
    ) -> Option<XPathValue> {
        if let Some(lookup) = self.var_lookup_func {
            let name = std::ffi::CString::new(local).ok()?;
            let ns = match uri {
                Some(u) => Some(std::ffi::CString::new(u).ok()?),
                None => None,
            };
            // SAFETY: the callback was registered with this data pointer and
            // gets NUL-terminated strings; the object it returns is ours.
            unsafe {
                let result = lookup(
                    self.var_lookup_data,
                    name.as_ptr().cast(),
                    ns.as_ref().map_or(std::ptr::null(), |n| n.as_ptr().cast()),
                );
                if !result.is_null() {
                    let value = crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(result);
                    crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(result);
                    return Some(value);
                }
            }
        }
        self.variables.get(key).cloned()
    }

    /// Look up a namespace URI by prefix.
    ///
    /// Checks the local `namespaces` map first. If the prefix is not found
    /// there, it falls back to scanning the namespace definitions on the
    /// context node (`nsDef` chain) and its ancestors.
    ///
    /// Returns `None` if the prefix is not bound.
    pub fn resolve_namespace(&self, prefix: &str) -> Option<String> {
        // Check local bindings first.
        if let Some(uri) = self.namespaces.get(prefix) {
            return Some(uri.to_owned());
        }

        // Fall back to scanning the node's namespace definitions.
        // Walk up the ancestor chain looking for nsDef declarations.
        let mut current = self.context_node;
        while !current.is_null() {
            // SAFETY: We dereference raw pointers up the parent chain.
            // The caller guarantees these pointers remain valid.
            unsafe {
                let mut ns = (*current).nsDef;
                while !ns.is_null() {
                    let ns_prefix = (*ns).prefix;
                    let ns_href = (*ns).href;

                    // Compare prefix.
                    let prefix_matches = if ns_prefix.is_null() {
                        // Default namespace (no prefix) — only matches
                        // if the caller is asking for the default namespace.
                        prefix.is_empty()
                    } else {
                        core::ffi::CStr::from_ptr(ns_prefix as *const std::os::raw::c_char)
                            .to_bytes()
                            == prefix.as_bytes()
                    };

                    if prefix_matches {
                        if ns_href.is_null() {
                            return Some(String::new());
                        }
                        let slice =
                            core::ffi::CStr::from_ptr(ns_href as *const std::os::raw::c_char)
                                .to_bytes();
                        return Some(String::from_utf8_lossy(slice).into_owned());
                    }

                    ns = (*ns).next;
                }
            }

            // Move to parent.
            // SAFETY: The node tree is valid for the lifetime of the context.
            unsafe {
                current = (*current).parent;
            }
        }

        None
    }

    /// Look up a registered extension function by name.
    ///
    /// Checks the local `functions` map first, then `function_lookup`. The
    /// core library is not looked up: a compiled expression calls it
    /// directly (see lower.rs).
    ///
    /// Returns `None` if no such function is registered.
    pub fn lookup_function(&mut self, name: &str) -> Option<&BoxedXPathFunction> {
        // Check local Rust-side (consumer-registered / extension) functions
        // first — this preserves the upstream override contract (a consumer
        // may register a same-named function that shadows a built-in).
        if self.functions.contains_key(name) {
            return self.functions.get(name);
        }

        // Namespaced fallback (XSLT extension functions, EXSLT, ...): the
        // resolved closure is memoised into the registry.
        if let Some(lookup) = &self.function_lookup {
            if let Some(func) = lookup(self, name) {
                self.functions.insert(name.to_string(), func);
                return self.functions.get(name);
            }
        }

        // C-registered extension functions (xmlXPathRegisterFuncLookup) are
        // resolved and invoked through the parser-context protocol in
        // eval_function_call — they are NOT resolved here (a bare callback
        // call with a non-NUL-terminated name crashes C consumers like
        // nokogiri's handler lookup).
        None
    }

    /// Register an extension function.
    ///
    /// The function is stored in the local `functions` map under `name`.
    /// It will be found by [`lookup_function`](Self::lookup_function) before
    /// any C callback is consulted. Accepts both fn pointers and capturing
    /// closures.
    pub fn register_function<F>(&mut self, name: &str, func: F)
    where
        F: Fn(&mut XPathContext, &[XPathValue]) -> Result<XPathValue, String>
            + Send
            + Sync
            + 'static,
    {
        self.functions.insert(name.to_string(), Box::new(func));
    }

    /// Register a namespace binding.
    ///
    /// Maps `prefix` to `uri` in the local `namespaces` map.
    /// An empty prefix registers the default namespace.
    pub fn register_namespace(&mut self, prefix: &str, uri: &str) {
        self.namespaces.insert(prefix.to_string(), uri.to_string());
    }

    /// Record an error message.
    ///
    /// Overwrites any previously recorded error. Use `clear_error` to reset.
    pub fn set_error(&mut self, msg: &str) {
        self.error = Some(msg.to_string());
    }

    /// Clear any recorded error.
    pub fn clear_error(&mut self) {
        self.error = None;
    }

    /// Push onto the recursion stack.
    ///
    /// Increments `recursion_depth`. If the depth exceeds a reasonable limit
    /// (currently 1000), returns `Err` with an overflow message.
    ///
    /// Callers should invoke this before recursing into expression evaluation
    /// and call [`pop_recursion`](Self::pop_recursion) after returning.
    pub fn push_recursion(&mut self) -> Result<(), String> {
        const MAX_RECURSION_DEPTH: u32 = 1000;
        if self.recursion_depth >= MAX_RECURSION_DEPTH {
            return Err("Recursion limit exceeded".to_string());
        }
        self.recursion_depth += 1;
        Ok(())
    }

    /// Pop from the recursion stack.
    ///
    /// Decrements `recursion_depth`. Must be called after a corresponding
    /// [`push_recursion`](Self::push_recursion).
    ///
    /// # Panics
    ///
    /// Panics if `recursion_depth` is already 0 (indicating unbalanced
    /// push/pop calls).
    pub fn pop_recursion(&mut self) {
        assert!(
            self.recursion_depth > 0,
            "unbalanced pop_recursion: recursion_depth is already 0"
        );
        self.recursion_depth -= 1;
    }

    /// Returns the current proximity position (1-based).
    ///
    /// Equivalent to the XPath `position()` function.
    pub const fn position(&self) -> i32 {
        self.proximity_position
    }

    /// Returns the context size.
    ///
    /// Equivalent to the XPath `last()` function.
    pub const fn last(&self) -> i32 {
        self.context_size
    }
}

impl Default for XPathContext {
    /// Create a default context with a null document pointer.
    ///
    /// This is useful when you need a context for testing or when the
    /// document will be set later via [`set_context_node`](Self::set_context_node).
    fn default() -> Self {
        Self::new(std::ptr::null_mut())
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::NsMap;

    #[test]
    fn bindings_are_shared_until_changed() {
        let mut a = NsMap::new();
        assert!(a.is_empty());
        assert_eq!(a.insert("p".into(), "urn:1".into()), None);
        let b = a.clone();
        assert!(a.is_same(&b));
        assert_eq!(a.insert("p".into(), "urn:2".into()), Some("urn:1".into()));
        assert_eq!(a.insert("q".into(), "urn:3".into()), None);
        assert_eq!(a.get("p"), Some("urn:2"));
        assert_eq!(b.get("p"), Some("urn:1"));
        assert!(!b.contains_key("q"));
        assert!(!a.is_same(&b));
        a.remove("p");
        assert_eq!(a.iter().collect::<Vec<_>>(), [("q", "urn:3")]);
        a.clear();
        assert!(a.is_empty());
        assert!(!b.is_empty());
    }
}
