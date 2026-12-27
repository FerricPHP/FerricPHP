// Derived from libxml2 2.15.3 xpath.c, through libxml-rs 0.1.0-alpha.60 src/xml/xpath/exports.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! XPath / XPointer C export bridge (§25, 11.1-I XPath family closure).
//!
//! Implements the remaining `xmlXPath*` / `xmlXPtr*` C ABI surface over the
//! internal Rust XPath engine. The bridge converts between the C ABI
//! `_xmlXPathObject` / `_xmlNodeSet` representation and the internal
//! `XPathValue` / `NodeSet` model, and provides the parser-context stack
//! (upstream `xmlXPathParserContext`) that the exported core-function
//! implementations operate on.
//!
//! UPSTREAM-PARITY notes are recorded per function; behaviors verified by the
//! XPATH-001 differential court.
//!
//! # Upstream contract
//!
//! Mirrors upstream `xpath.c` / `xpathInternals.h`
//! (`SRC-LIBXML2-2.15.0-XPATH-C`, parity target libxml2 2.15.3 oracle):
//! the exported `xmlXPath*` / `xmlXPtr*` surface — object constructors and
//! wrappers (xmlXPathNewString, xmlXPathWrapNodeSet, ...), the value-stack
//! push/pop functions and the compiled-expression entry points
//! (xmlXPathCtxtCompile, xmlXPathCompiledEval).
//!
//! # Conceptual behavior
//!
//! Bridges the C ABI `_xmlXPathObject` / `_xmlNodeSet` representation to
//! the internal `XPathValue` / `NodeSet` model and provides the
//! parser-context value stack that exported core-function implementations
//! operate on. Object storage is xmlMalloc'd C-layout; the bridge converts
//! both directions on every crossing.
//!
//! # Ownership & safety invariants
//!
//! Objects returned to C are owned by the caller (freed with
//! `xmlXPathFreeObject`); wrapped strings/node-sets transfer ownership of
//! the backing storage, not the tree nodes. `dup_rust_string` must NOT use
//! xml_strdup on a Rust String as_ptr (not NUL-terminated) — the R-000169
//! heap-buffer-overflow fix is visible here and in pop_string.
//!
//! # Historical quirks & epochs
//!
//! This bridge was built during the 11.1-I XPath family closure
//! (R-000126 header surface, R-000128 struct widths) and hardened in
//! 11.1-X (R-000169 xml_strndup ownership fix); the target is the 2.15.3
//! oracle epoch.
//!
//! # Deliberate oddities
//!
//! Wrapping functions take ownership of caller storage exactly like
//! upstream (xmlXPathWrapString adopts the xmlChar*), including on the
//! error path where upstream frees the input.
//!
//! # Proving courts
//!
//! XPATH-001 (courts/suites/data-abi/xpath-family-probe.c) exercises the
//! object/wrapper surface byte-identical against the oracle DSO; cargo
//! test covers the bridge unit suites.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not copy strings with xml_strdup on Rust String pointers: that is
//! the R-000169 heap-buffer-overflow. Do not return internal Rust values
//! directly as _xmlXPathObject: C consumers read the C-layout fields.

#![allow(
    missing_docs,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals
)]

// SAFETY-SCOPE: EXPORTS-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_double, c_int};

use crate::libxml2::abi::allocator::{xmlFreeImpl, xmlMallocImpl, xmlMallocZero};
use crate::libxml2::abi::structs::{
    _xmlDoc, _xmlNode, _xmlNodeSet, _xmlNs, _xmlXPathContext, _xmlXPathObject,
};
use crate::libxml2::abi::types::{xmlChar, xmlXPathObjectType};
use crate::libxml2::xml::string::xml_strdup;
use crate::libxml2::xml::xpath::types::{node_string_value, NodeSet, XPathValue};


/// Copy a Rust string into a NUL-terminated xmlChar buffer (xmlMalloc'd).
/// NOTE: `s.as_bytes().as_ptr()` is *not* NUL-terminated, so xml_strdup
/// cannot be used on it directly.
fn dup_rust_string(s: &str) -> *mut xmlChar {
    let bytes = s.as_bytes();
    let buf = unsafe { xmlMallocImpl(bytes.len() + 1) } as *mut xmlChar;
    if buf.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), buf, bytes.len());
        *buf.add(bytes.len()) = 0;
    }
    buf
}

// ═══════════════════════════════════════════════════════════════════════════════
// Object construction / wrapping
// ═══════════════════════════════════════════════════════════════════════════════

/// `xmlXPathObjectPtr xmlXPathNewString(const xmlChar *val)`.
///
/// # SAFETY
///
/// - `val` must be a valid NUL-terminated string or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathNewString(val: *const xmlChar) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
        if obj.is_null() {
            return ptr::null_mut();
        }
        (*obj).type_ = xmlXPathObjectType::XPATH_STRING as c_int;
        (*obj).stringval = if val.is_null() {
            xml_strdup(c"".as_ptr() as *const xmlChar)
        } else {
            xml_strdup(val)
        };
        obj
    })
}

/// `xmlXPathObjectPtr xmlXPathNewValueTree(xmlNodePtr val)` — a node-set object
/// containing a single node whose subtree is owned by the object.
///
/// # SAFETY
///
/// - `val` must be a valid node pointer or NULL.
pub unsafe fn xmlXPathNewValueTree(val: *mut _xmlNode) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
        if obj.is_null() {
            return ptr::null_mut();
        }
        (*obj).type_ = xmlXPathObjectType::XPATH_XSLT_TREE as c_int;
        let ns = xmlMallocZero(size_of::<_xmlNodeSet>()) as *mut _xmlNodeSet;
        if ns.is_null() {
            xmlFreeImpl(obj as *mut c_void);
            return ptr::null_mut();
        }
        (*ns).nodeNr = 0;
        (*ns).nodeMax = 1;
        let tab = xmlMallocImpl(size_of::<*mut _xmlNode>()) as *mut *mut _xmlNode;
        if tab.is_null() {
            xmlFreeImpl(ns as *mut c_void);
            xmlFreeImpl(obj as *mut c_void);
            return ptr::null_mut();
        }
        if val.is_null() {
            (*ns).nodeNr = 0;
            (*ns).nodeMax = 0;
            xmlFreeImpl(tab as *mut c_void);
            (*ns).nodeTab = ptr::null_mut();
        } else {
            ptr::write(tab, val);
            (*ns).nodeTab = tab;
            (*ns).nodeNr = 1;
        }
        (*obj).nodesetval = ns as *mut c_void;
        obj
    })
}

/// `xmlXPathObjectPtr xmlXPathNewNodeSetList(xmlNodeSetPtr val)` — a node-set
/// object that COPIES the given node set.
///
/// # SAFETY
///
/// - `val` must be a valid node-set pointer or NULL.
pub unsafe fn xmlXPathNewNodeSetList(val: *mut _xmlNodeSet) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
        if obj.is_null() {
            return ptr::null_mut();
        }
        (*obj).type_ = xmlXPathObjectType::XPATH_NODESET as c_int;
        if val.is_null() {
            (*obj).nodesetval = ptr::null_mut();
            return obj;
        }
        let src = &*val;
        let nr = src.nodeNr;
        let ns = xmlMallocZero(size_of::<_xmlNodeSet>()) as *mut _xmlNodeSet;
        if ns.is_null() {
            xmlFreeImpl(obj as *mut c_void);
            return ptr::null_mut();
        }
        (*ns).nodeNr = nr;
        (*ns).nodeMax = nr;
        if nr > 0 && !src.nodeTab.is_null() {
            let tab =
                xmlMallocImpl((nr as usize) * size_of::<*mut _xmlNode>()) as *mut *mut _xmlNode;
            if tab.is_null() {
                xmlFreeImpl(ns as *mut c_void);
                xmlFreeImpl(obj as *mut c_void);
                return ptr::null_mut();
            }
            ptr::copy_nonoverlapping(src.nodeTab, tab, nr as usize);
            (*ns).nodeTab = tab;
        } else {
            (*ns).nodeTab = ptr::null_mut();
        }
        (*obj).nodesetval = ns as *mut c_void;
        obj
    })
}

/// `xmlXPathObjectPtr xmlXPathWrapString(xmlChar *val)` — wraps a string,
/// TAKING OWNERSHIP of `val`.
///
/// # SAFETY
///
/// - `val` must be a heap-allocated NUL-terminated string or NULL.
pub unsafe fn xmlXPathWrapString(val: *mut xmlChar) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
        if obj.is_null() {
            if !val.is_null() {
                xmlFreeImpl(val as *mut c_void);
            }
            return ptr::null_mut();
        }
        (*obj).type_ = xmlXPathObjectType::XPATH_STRING as c_int;
        (*obj).stringval = val;
        obj
    })
}


/// `xmlXPathObjectPtr xmlXPathWrapNodeSet(xmlNodeSetPtr val)` — wraps a node
/// set, TAKING OWNERSHIP.
///
/// # SAFETY
///
/// - `val` must be a heap-allocated node set or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathWrapNodeSet(val: *mut _xmlNodeSet) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        let obj = xmlMallocZero(size_of::<_xmlXPathObject>()) as *mut _xmlXPathObject;
        if obj.is_null() {
            if !val.is_null() {
                xmlFreeImpl(val as *mut c_void);
            }
            return ptr::null_mut();
        }
        (*obj).type_ = xmlXPathObjectType::XPATH_NODESET as c_int;
        (*obj).nodesetval = val as *mut c_void;
        obj
    })
}



// ═══════════════════════════════════════════════════════════════════════════════
// Conversion (in-place, upstream semantics: the old object is freed unless the
// type already matches)
// ═══════════════════════════════════════════════════════════════════════════════



/// `xmlXPathObjectPtr xmlXPathConvertString(xmlXPathObjectPtr val)`.
///
/// # SAFETY
///
/// - `val` must be a valid object pointer or NULL.
pub unsafe fn xmlXPathConvertString(val: *mut _xmlXPathObject) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        if val.is_null() {
            return unsafe { xmlXPathNewString(ptr::null()) };
        }
        let typ = (*val).type_;
        if typ == xmlXPathObjectType::XPATH_STRING as c_int {
            return val;
        }
        let s = crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(val).as_string();
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(val);
        let buf = dup_rust_string(&s);
        unsafe { xmlXPathWrapString(buf) }
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// Casts (value-level, no object allocation)
// ═══════════════════════════════════════════════════════════════════════════════








/// Convert a C node set into an internal NodeSet (copying the node pointers).
unsafe fn node_set_to_internal(ns: *mut _xmlNodeSet) -> NodeSet {
    let mut out = NodeSet::new();
    if ns.is_null() {
        return out;
    }
    let nr = unsafe { (*ns).nodeNr };
    let tab = unsafe { (*ns).nodeTab };
    if !tab.is_null() {
        for i in 0..nr as isize {
            out.push(unsafe { *tab.add(i as usize) });
        }
    }
    out.sort();
    out
}


/// `xmlChar *xmlXPathCastNodeToString(xmlNodePtr node)`.
///
/// # SAFETY
///
/// - `node` must be a valid node pointer or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathCastNodeToString(node: *mut _xmlNode) -> *mut xmlChar {
    crate::libxml2::c_heap(|| {
        let s = node_string_value(node);
        dup_rust_string(&s)
    })
}




/// `int xmlXPathIsNaN(double val)`.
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
pub const fn xmlXPathIsNaN(val: c_double) -> c_int {
    val.is_nan() as c_int
}

/// `int xmlXPathIsInf(double val)` — 1 for +inf, -1 for -inf, 0 otherwise.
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
pub fn xmlXPathIsInf(val: c_double) -> c_int {
    crate::libxml2::c_heap(|| {
        if val.is_infinite() {
            if val > 0.0 {
                1
            } else {
                -1
            }
        } else {
            0
        }
    })
}


/// `int xmlXPathIsNodeType(const xmlChar *name)` — whether `name` is one of
/// the XPath node-type names.
///
/// # SAFETY
///
/// - `name` must be a valid NUL-terminated string or NULL.
pub unsafe fn xmlXPathIsNodeType(name: *const xmlChar) -> c_int {
    crate::libxml2::c_heap(|| {
        if name.is_null() {
            return 0;
        }
        let s = unsafe { crate::libxml2::xml::string::xmlstr_to_string(name) };
        match s.as_str() {
            "comment" | "text" | "processing-instruction" | "node" => 1,
            _ => 0,
        }
    })
}


/// `void xmlXPathErr(xmlXPathParserContextPtr ctxt, int error)` — stub entry
/// (the parser-context error channel is set via the context bridge).
///
/// # SAFETY
///
/// - `ctxt` must be a valid parser context or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathErr(
    ctxt: *mut crate::libxml2::xml::xpath::parser_context::XmlXPathParserContext,
    error: c_int,
) {
    crate::libxml2::c_heap(|| {
        if !ctxt.is_null() {
            unsafe { (*ctxt).error = error };
        }
    })
}


#[allow(unused)]
const fn _unused_doc(_d: *mut _xmlDoc) {}

// ═══════════════════════════════════════════════════════════════════════════════
// Node-set operations
// ═══════════════════════════════════════════════════════════════════════════════

/// Internal: ensure a node set has room for one more node.
unsafe fn node_set_grow(ns: *mut _xmlNodeSet) {
    if ns.is_null() {
        return;
    }
    unsafe {
        let nr = (*ns).nodeNr;
        let max = (*ns).nodeMax;
        if nr < max {
            return;
        }
        let new_max = if max <= 0 { 8 } else { max * 2 };
        let new_tab = crate::libxml2::abi::allocator::xmlReallocImpl(
            (*ns).nodeTab as *mut c_void,
            (new_max as usize) * size_of::<*mut _xmlNode>(),
        ) as *mut *mut _xmlNode;
        if !new_tab.is_null() {
            (*ns).nodeTab = new_tab;
            (*ns).nodeMax = new_max;
        }
    }
}

/// `int xmlXPathNodeSetContains(xmlNodeSetPtr cur, xmlNodePtr val)`.
///
/// # SAFETY
///
/// - `cur` must be a valid node set or NULL; `val` a valid node or NULL.
pub unsafe fn xmlXPathNodeSetContains(
    cur: *mut _xmlNodeSet,
    val: *mut _xmlNode,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if cur.is_null() || val.is_null() {
            return 0;
        }
        unsafe {
            let nr = (*cur).nodeNr;
            let tab = (*cur).nodeTab;
            if !tab.is_null() {
                for i in 0..nr as isize {
                    if *tab.add(i as usize) == val {
                        return 1;
                    }
                }
            }
        }
        0
    })
}

/// `int xmlXPathNodeSetAdd(xmlNodeSetPtr cur, xmlNodePtr val)` — adds `val` if
/// not already present; returns 0 on success, -1 on error.
///
/// # SAFETY
///
/// - `cur` must be a valid node set or NULL; `val` a valid node or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathNodeSetAdd(cur: *mut _xmlNodeSet, val: *mut _xmlNode) -> c_int {
    crate::libxml2::c_heap(|| {
        if cur.is_null() || val.is_null() {
            return -1;
        }
        if xmlXPathNodeSetContains(cur, val) != 0 {
            return 0;
        }
        unsafe {
            node_set_grow(cur);
            if (*cur).nodeNr >= (*cur).nodeMax {
                return -1;
            }
            let idx = (*cur).nodeNr as usize;
            ptr::write((*cur).nodeTab.add(idx), val);
            (*cur).nodeNr += 1;
        }
        0
    })
}

/// `int xmlXPathNodeSetAddUnique(xmlNodeSetPtr cur, xmlNodePtr val)` — adds
/// without a duplicate check.
///
/// # SAFETY
///
/// - `cur` must be a valid node set or NULL; `val` a valid node or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathNodeSetAddUnique(
    cur: *mut _xmlNodeSet,
    val: *mut _xmlNode,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if cur.is_null() || val.is_null() {
            return -1;
        }
        unsafe {
            node_set_grow(cur);
            if (*cur).nodeNr >= (*cur).nodeMax {
                return -1;
            }
            let idx = (*cur).nodeNr as usize;
            ptr::write((*cur).nodeTab.add(idx), val);
            (*cur).nodeNr += 1;
        }
        0
    })
}





/// `xmlNodeSetPtr xmlXPathNodeSetMerge(xmlNodeSetPtr val1, xmlNodeSetPtr val2)`
/// — merges val2 into val1 (nodes not already present), returns val1.
///
/// # SAFETY
///
/// - `val1`/`val2` must be valid node sets or NULL.
pub unsafe fn xmlXPathNodeSetMerge(
    val1: *mut _xmlNodeSet,
    val2: *mut _xmlNodeSet,
) -> *mut _xmlNodeSet {
    crate::libxml2::c_heap(|| {
        if val1.is_null() && val2.is_null() {
            return ptr::null_mut();
        }
        if val1.is_null() {
            // UPSTREAM-PARITY: merging into NULL returns a copy of val2.
            let obj = xmlXPathNewNodeSetList(val2);
            let ns = unsafe { (*obj).nodesetval as *mut _xmlNodeSet };
            if obj.is_null() {
                return ptr::null_mut();
            }
            return ns;
        }
        if val2.is_null() {
            return val1;
        }
        unsafe {
            let nr2 = (*val2).nodeNr;
            let tab2 = (*val2).nodeTab;
            if !tab2.is_null() {
                for i in 0..nr2 as isize {
                    let n = *tab2.add(i as usize);
                    if xmlXPathNodeSetContains(val1, n) == 0 {
                        xmlXPathNodeSetAddUnique(val1, n);
                    }
                }
            }
        }
        val1
    })
}

















use std::ffi::CStr;

use crate::libxml2::abi::structs::_xmlAttr;
use crate::libxml2::xml::validation::get_id;
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::parser_context::{
    cast_top_to_number, new_bool,
    new_number, pc_set_error, value_pop, value_push, XmlXPathParserContext,
};

// ── Shared helpers ──────────────────────────────────────────────────────

/// Opaque `xmlXPathParserContextPtr` → typed pointer.
const unsafe fn pc_from(p: *mut c_void) -> *mut XmlXPathParserContext {
    p as *mut XmlXPathParserContext
}

/// Byte-wise C string equality (upstream `xmlStrEqual`).
unsafe fn cstr_eq(a: *const xmlChar, b: *const xmlChar) -> bool {
    if a.is_null() || b.is_null() {
        return a == b;
    }
    let mut i = 0usize;
    loop {
        let ca = unsafe { *a.add(i) };
        let cb = unsafe { *b.add(i) };
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}

/// Upstream IS_BLANK_CH: space, tab, LF, CR.
const fn is_blank_ch(c: xmlChar) -> bool {
    c == b' ' || c == b'\t' || c == b'\n' || c == b'\r'
}

/// CAST_TO_STRING equivalent on the top-of-stack object (in place).
///
/// # SAFETY
///
/// - `pc` must be a valid parser context with a non-NULL `value`.
unsafe fn cast_top_to_string(pc: *mut XmlXPathParserContext) {
    unsafe {
        let val = (*pc).value;
        if val.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        if (*val).type_ != xmlXPathObjectType::XPATH_STRING as c_int {
            let v = crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(val);
            let s = v.as_string();
            if !(*val).stringval.is_null() {
                xmlFreeImpl((*val).stringval as *mut c_void);
            }
            (*val).stringval = dup_rust_string(&s);
            (*val).type_ = xmlXPathObjectType::XPATH_STRING as c_int;
        }
    }
}

/// CAST_TO_BOOLEAN equivalent on the top-of-stack object (in place).
///
/// # SAFETY
///
/// - `pc` must be a valid parser context with a non-NULL `value`.
unsafe fn cast_top_to_boolean(pc: *mut XmlXPathParserContext) {
    unsafe {
        let val = (*pc).value;
        if val.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        if (*val).type_ != xmlXPathObjectType::XPATH_BOOLEAN as c_int {
            let v = crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(val);
            (*val).boolval = v.as_boolean() as c_int;
            (*val).type_ = xmlXPathObjectType::XPATH_BOOLEAN as c_int;
        }
    }
}

/// CHECK_ARITY equivalent: fails with XPATH_INVALID_ARITY when fewer than `n`
/// values are stacked.
unsafe fn check_arity(pc: *mut XmlXPathParserContext, n: c_int) -> bool {
    if pc.is_null() || (*pc).value_nr < n {
        pc_set_error(pc, crate::libxml2::abi::types::XPATH_INVALID_ARITY as c_int);
        return false;
    }
    true
}


/// Byte-wise substring search (upstream `xmlStrstr`).
unsafe fn cstr_find(hay: *const xmlChar, needle: *const xmlChar) -> *const xmlChar {
    if hay.is_null() || needle.is_null() {
        return ptr::null();
    }
    if unsafe { *needle } == 0 {
        return hay;
    }
    let hlen = unsafe { crate::libxml2::xml::string::xml_strlen(hay) };
    let nlen = unsafe { crate::libxml2::xml::string::xml_strlen(needle) };
    if nlen > hlen {
        return ptr::null();
    }
    let hay_b = unsafe { core::slice::from_raw_parts(hay, hlen) };
    let needle_b = unsafe { core::slice::from_raw_parts(needle, nlen) };
    for off in 0..=hlen - nlen {
        if &hay_b[off..off + nlen] == needle_b {
            return unsafe { hay.add(off) };
        }
    }
    ptr::null()
}

/// The `xml:` namespace URI (upstream `XML_XML_NAMESPACE`).
const XML_XML_NAMESPACE_BYTES: &[u8] = b"http://www.w3.org/XML/1998/namespace\0";

/// Static fake `xml` namespace node (upstream `xmlXPathXMLNamespace`).
/// Wrapped so the raw-pointer struct can live in a `static` (the pointer
/// fields are never written after construction).
struct XmlXPathXmlNs(_xmlNs);
unsafe impl Sync for XmlXPathXmlNs {}

// Upstream `xmlXPathStringHash` (FNV-ish over the string bytes) is not
// observable through the public API; the node-set equality helpers below
// perform the full string comparison the hash only gates.
// ═══════════════════════════════════════════════════════════════════════════════
// Value stack operators (upstream xmlXPathValuePush/Pop + typed Pop*)
// ═══════════════════════════════════════════════════════════════════════════════

/// `int xmlXPathValuePush(xmlXPathParserContextPtr ctxt, xmlXPathObjectPtr
/// value)` — returns the stack slot index of the pushed value (upstream
/// xpath.c `return (ctxt->valueNr++)`), -1 on NULL arguments. R-000176: the
/// candidate previously returned the pushed value pointer.
///
/// # SAFETY
///
/// - `ctxt` must be a valid parser context or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathValuePush(
    ctxt: *mut c_void,
    value: *mut _xmlXPathObject,
) -> c_int {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || value.is_null() {
            return -1;
        }
        let pc = pc_from(ctxt);
        // SAFETY: pc is non-NULL here; the slot index is the pre-increment
        // value_nr (upstream `return (ctxt->valueNr++)`).
        let idx = unsafe { (*pc).value_nr };
        value_push(pc, value);
        idx
    })
}

/// `xmlXPathObjectPtr xmlXPathValuePop(xmlXPathParserContextPtr ctxt)`.
///
/// # SAFETY
///
/// - `ctxt` must be a valid parser context or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathValuePop(ctxt: *mut c_void) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| value_pop(pc_from(ctxt)))
}
















// ═══════════════════════════════════════════════════════════════════════════════
// Parser context
// ═══════════════════════════════════════════════════════════════════════════════







/// Shared predicate-result evaluation (upstream `xmlXPathEvalPredicate`).
unsafe fn eval_predicate_result(ctxt: *mut _xmlXPathContext, res: *mut _xmlXPathObject) -> c_int {
    if ctxt.is_null() || res.is_null() {
        return 0;
    }
    unsafe {
        let t = (*res).type_;
        if t == xmlXPathObjectType::XPATH_BOOLEAN as c_int {
            (*res).boolval
        } else if t == xmlXPathObjectType::XPATH_NUMBER as c_int {
            ((*res).floatval == (*ctxt).proximityPosition as f64) as c_int
        } else if t == xmlXPathObjectType::XPATH_NODESET as c_int
            || t == xmlXPathObjectType::XPATH_XSLT_TREE as c_int
        {
            let nsp = (*res).nodesetval as *mut _xmlNodeSet;
            if nsp.is_null() || (*nsp).nodeNr == 0 {
                0
            } else {
                1
            }
        } else if t == xmlXPathObjectType::XPATH_STRING as c_int {
            if (*res).stringval.is_null() || *(*res).stringval == 0 {
                0
            } else {
                1
            }
        } else {
            0
        }
    }
}

/// `int xmlXPathEvalPredicate(xmlXPathContext *ctxt, xmlXPathObject *res)`
/// (2.15 signature).
///
/// # SAFETY
///
/// - `ctxt` must be a valid context or NULL; `res` a valid object or NULL.
pub unsafe fn xmlXPathEvalPredicate(
    ctxt: *mut _xmlXPathContext,
    res: *mut _xmlXPathObject,
) -> c_int {
    crate::libxml2::c_heap(|| eval_predicate_result(ctxt, res))
}


// ═══════════════════════════════════════════════════════════════════════════════
// Axis traversal (xmlXPathNext*)
// ═══════════════════════════════════════════════════════════════════════════════















// ═══════════════════════════════════════════════════════════════════════════════
// The explicit core function library (xmlXPath*Function)
// ═══════════════════════════════════════════════════════════════════════════════

/// `void xmlXPathBooleanFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathBooleanFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        let cur = value_pop(pc);
        if cur.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        let b = crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(cur).as_boolean();
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
        value_push(pc, new_bool(b));
    })
}

/// `void xmlXPathNotFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathNotFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        cast_top_to_boolean(pc);
        if (*pc).error != 0 {
            return;
        }
        unsafe {
            (*(*pc).value).boolval = if (*(*pc).value).boolval == 0 { 1 } else { 0 };
        }
    })
}

/// `void xmlXPathTrueFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathTrueFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }

        value_push(pc, new_bool(true));
    })
}

/// `void xmlXPathFalseFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathFalseFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }

        value_push(pc, new_bool(false));
    })
}

/// Upstream `lang()` semantics: `lang` matches the nearest ancestor/self
/// `xml:lang` attribute value, case-insensitively, with `-` sublanguage.
const unsafe fn lang_matches(lang: *const xmlChar, the_lang: *const xmlChar) -> bool {
    if lang.is_null() || the_lang.is_null() {
        return false;
    }
    let mut i = 0usize;
    loop {
        let lc = unsafe { *lang.add(i) };
        if lc == 0 {
            break;
        }
        let tc = unsafe { *the_lang.add(i) };
        if tc == 0 {
            return false;
        }
        if !lc.eq_ignore_ascii_case(&tc) {
            return false;
        }
        i += 1;
    }
    let c = unsafe { *the_lang.add(i) };
    c == 0 || c == b'-'
}

/// `void xmlXPathLangFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathLangFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            return;
        }
        let val = value_pop(pc);
        if val.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        let lang = unsafe { (*val).stringval };
        let mut ret = 0;
        unsafe {
            let mut n = (*ctx).node;
            let mut found: *mut xmlChar = ptr::null_mut();
            while !n.is_null() {
                let got = crate::libxml2::xml::tree::get_ns_prop(
                    n,
                    c"lang".as_ptr() as *const xmlChar,
                    XML_XML_NAMESPACE_BYTES.as_ptr() as *const xmlChar,
                );
                if !got.is_null() {
                    found = got;
                    break;
                }
                n = (*n).parent;
            }
            if !found.is_null() && lang_matches(lang, found) {
                ret = 1;
            }
            if !found.is_null() {
                xmlFreeImpl(found as *mut c_void);
            }
        }
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(val);
        value_push(pc, new_bool(ret != 0));
    })
}

/// `void xmlXPathNumberFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathNumberFunction(ctxt: *mut c_void, nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }
        if nargs == 0 {
            let node = unsafe { (*ctx).node };
            let res = if node.is_null() {
                0.0
            } else {
                let sv = node_string_value(node);
                crate::libxml2::xml::xpath::types::string_to_number(&sv)
            };
            value_push(pc, new_number(res));
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        cast_top_to_number(pc);
    })
}

/// `void xmlXPathSumFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathSumFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        let cur = value_pop(pc);
        if cur.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        let typ = unsafe { (*cur).type_ };
        if typ != xmlXPathObjectType::XPATH_NODESET as c_int
            && typ != xmlXPathObjectType::XPATH_XSLT_TREE as c_int
        {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
            pc_set_error(pc, crate::libxml2::abi::types::XPATH_INVALID_TYPE as c_int);
            return;
        }
        let mut res = 0.0;
        unsafe {
            let ns = (*cur).nodesetval as *mut _xmlNodeSet;
            if !ns.is_null() {
                let nr = (*ns).nodeNr;
                let tab = (*ns).nodeTab;
                if !tab.is_null() {
                    for i in 0..nr as isize {
                        let node = *tab.add(i as usize);
                        let sv = node_string_value(node);
                        res += crate::libxml2::xml::xpath::types::string_to_number(&sv);
                    }
                }
            }
        }
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
        value_push(pc, new_number(res));
    })
}

/// `void xmlXPathFloorFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathFloorFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        cast_top_to_number(pc);
        if (*pc).error != 0 {
            return;
        }
        unsafe {
            (*(*pc).value).floatval = (*(*pc).value).floatval.floor();
        }
    })
}

/// `void xmlXPathCeilingFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathCeilingFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        cast_top_to_number(pc);
        if (*pc).error != 0 {
            return;
        }
        unsafe {
            (*(*pc).value).floatval = (*(*pc).value).floatval.ceil();
        }
    })
}

/// `void xmlXPathRoundFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathRoundFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        cast_top_to_number(pc);
        if (*pc).error != 0 {
            return;
        }
        unsafe {
            let f = (*(*pc).value).floatval;
            if (-0.5..0.5).contains(&f) {
                // Handles negative zero.
                (*(*pc).value).floatval *= 0.0;
            } else {
                let mut rounded = f.floor();
                if f - rounded >= 0.5 {
                    rounded += 1.0;
                }
                (*(*pc).value).floatval = rounded;
            }
        }
    })
}

/// `void xmlXPathLastFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathLastFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }

        // 2.9.14: XP_ERROR(XPATH_INVALID_CTXT_SIZE) without a context list.
        let size = unsafe { (*ctx).contextSize };
        if size < 0 {
            unsafe { pc_set_error(pc, crate::libxml2::abi::types::XPATH_INVALID_CTXT_SIZE) };
            return;
        }
        value_push(pc, new_number(size as f64));
    })
}

/// `void xmlXPathPositionFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathPositionFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }

        // 2.9.14: XP_ERROR(XPATH_INVALID_CTXT_POSITION) without a context
        // list.
        let pos = unsafe { (*ctx).proximityPosition };
        if pos < 0 {
            unsafe { pc_set_error(pc, crate::libxml2::abi::types::XPATH_INVALID_CTXT_POSITION) };
            return;
        }
        value_push(pc, new_number(pos as f64));
    })
}

/// `void xmlXPathCountFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathCountFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        let cur = value_pop(pc);
        if cur.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        let typ = unsafe { (*cur).type_ };
        if typ != xmlXPathObjectType::XPATH_NODESET as c_int
            && typ != xmlXPathObjectType::XPATH_XSLT_TREE as c_int
        {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
            pc_set_error(pc, crate::libxml2::abi::types::XPATH_INVALID_TYPE as c_int);
            return;
        }
        let count = unsafe {
            let ns = (*cur).nodesetval as *mut _xmlNodeSet;
            if ns.is_null() {
                0
            } else {
                (*ns).nodeNr
            }
        };
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
        value_push(pc, new_number(count as f64));
    })
}

/// Elements selected by whitespace-separated ID tokens (upstream
/// `xmlXPathGetElementsByIds`).
unsafe fn get_elements_by_ids(doc: *mut _xmlDoc, ids: *const xmlChar) -> *mut _xmlNodeSet {
    use crate::libxml2::abi::types::xmlElementType as ET;
    if ids.is_null() {
        return ptr::null_mut();
    }
    let mut out = NodeSet::new();
    unsafe {
        let mut p = ids;
        while *p != 0 {
            while is_blank_ch(*p) {
                p = p.add(1);
            }
            if *p == 0 {
                break;
            }
            let start = p;
            while *p != 0 && !is_blank_ch(*p) {
                p = p.add(1);
            }
            let id_c =
                crate::libxml2::xml::string::xml_strndup(start, p.offset_from(start) as usize);
            if id_c.is_null() {
                break;
            }
            let attr = get_id(doc, id_c);
            xmlFreeImpl(id_c as *mut c_void);
            if !attr.is_null() {
                let t = (*attr).type_;
                let elem = if t == ET::XML_ATTRIBUTE_NODE as c_int {
                    (*attr).parent
                } else if t == ET::XML_ELEMENT_NODE as c_int {
                    attr as *mut _xmlNode
                } else {
                    ptr::null_mut()
                };
                if !elem.is_null() {
                    out.push(elem);
                }
            }
        }
    }
    out.to_raw()
}

/// `void xmlXPathIdFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathIdFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        let obj = value_pop(pc);
        if obj.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        let doc = unsafe { (*ctx).doc };
        let v = crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(obj);
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(obj);
        match &v {
            XPathValue::NodeSet(ns) => {
                let mut merged = NodeSet::new();
                for n in ns.iter() {
                    let sv = node_string_value(n);
                    let c = dup_rust_string(&sv);
                    let sub = get_elements_by_ids(doc, c);
                    xmlFreeImpl(c as *mut c_void);
                    if !sub.is_null() {
                        let sub_internal = node_set_to_internal(sub);
                        for m in sub_internal.iter() {
                            if !merged.contains(m) {
                                merged.push(m);
                            }
                        }
                        // Release the raw node-set (nodes are borrowed).
                        crate::libxml2::abi::exports_xml2::xmlXPathFreeNodeSet(sub);
                    }
                }
                value_push(
                    pc,
                    crate::libxml2::abi::exports_xml2::xpath_to_object_pub(XPathValue::NodeSet(
                        merged,
                    )),
                );
            }
            _ => {
                let s = v.as_string();
                let c = dup_rust_string(&s);
                let ret = get_elements_by_ids(doc, c);
                xmlFreeImpl(c as *mut c_void);
                if ret.is_null() {
                    value_push(
                        pc,
                        crate::libxml2::abi::exports_xml2::xpath_to_object_pub(
                            XPathValue::NodeSet(NodeSet::new()),
                        ),
                    );
                } else {
                    let obj2 = crate::libxml2::abi::exports_xml2::xpath_to_object_pub(
                        XPathValue::NodeSet(node_set_to_internal(ret)),
                    );
                    crate::libxml2::abi::exports_xml2::xmlXPathFreeNodeSet(ret);
                    value_push(pc, obj2);
                }
            }
        }
    })
}

/// Local part of a node name (upstream `xmlXPathLocalNameFunction` first-node
/// logic). Returns an empty string when the node has no local name.
pub(crate) unsafe fn node_local_name(node: *mut _xmlNode) -> String {
    use crate::libxml2::abi::types::xmlElementType as ET;
    if node.is_null() {
        return String::new();
    }
    unsafe {
        match (*node).type_ {
            t if t == ET::XML_ELEMENT_NODE as c_int
                || t == ET::XML_ATTRIBUTE_NODE as c_int
                || t == ET::XML_PI_NODE as c_int =>
            {
                let name = (*node).name;
                if name.is_null() || *name == b' ' {
                    String::new()
                } else {
                    // The name field as it is: an element or attribute whose
                    // prefix was unbound at parse time keeps "a:b" there,
                    // and C gives all of it.
                    CStr::from_ptr(name as *const c_char)
                        .to_string_lossy()
                        .into_owned()
                }
            }
            t if t == ET::XML_NAMESPACE_DECL as c_int => {
                let ns = node as *mut crate::libxml2::abi::structs::_xmlNs;
                let p = (*ns).prefix;
                if p.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(p as *const c_char)
                        .to_string_lossy()
                        .into_owned()
                }
            }
            _ => String::new(),
        }
    }
}

/// QName of a node (upstream `xmlXPathNameFunction` first-node logic):
/// element/attribute nodes return `prefix:local` when bound to a prefixed
/// namespace, else the plain name; every other node type falls back to the
/// local-name rule.
pub(crate) unsafe fn node_qname(node: *mut _xmlNode) -> String {
    use crate::libxml2::abi::types::xmlElementType as ET;
    if node.is_null() {
        return String::new();
    }
    unsafe {
        let t = (*node).type_;
        if t == ET::XML_ELEMENT_NODE as c_int || t == ET::XML_ATTRIBUTE_NODE as c_int {
            let name = (*node).name;
            if name.is_null() || *name == b' ' {
                return String::new();
            }
            let local = CStr::from_ptr(name as *const c_char)
                .to_string_lossy()
                .into_owned();
            let ns = (*node).ns;
            if !ns.is_null() && !(*ns).prefix.is_null() {
                let prefix = CStr::from_ptr((*ns).prefix as *const c_char)
                    .to_string_lossy()
                    .into_owned();
                format!("{prefix}:{local}")
            } else {
                local
            }
        } else {
            node_local_name(node)
        }
    }
}

/// `void xmlXPathLocalNameFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathLocalNameFunction(ctxt: *mut c_void, nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }
        if nargs == 0 {
            value_push(
                pc,
                crate::libxml2::abi::exports_xml2::xpath_to_object_pub(XPathValue::NodeSet(
                    NodeSet::singleton(unsafe { (*ctx).node }),
                )),
            );
            // fallthrough with nargs = 1
        }

        if !check_arity(pc, 1) {
            return;
        }
        let cur = value_pop(pc);
        if cur.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        let typ = unsafe { (*cur).type_ };
        if typ != xmlXPathObjectType::XPATH_NODESET as c_int
            && typ != xmlXPathObjectType::XPATH_XSLT_TREE as c_int
        {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
            pc_set_error(pc, crate::libxml2::abi::types::XPATH_INVALID_TYPE as c_int);
            return;
        }
        let name = unsafe {
            let ns = (*cur).nodesetval as *mut _xmlNodeSet;
            if ns.is_null() || (*ns).nodeNr == 0 {
                String::new()
            } else {
                node_local_name(*(*ns).nodeTab)
            }
        };
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
        let out = dup_rust_string(&name);
        value_push(pc, xmlXPathWrapString(out));
    })
}

/// `void xmlXPathNameFunction(xmlXPathParserContextPtr ctxt, int nargs)` —
/// QName of the first node in document order (prefix:local for prefixed
/// element/attribute names, else the local name).
///
/// # SAFETY
///
/// - `ctxt` must be a valid parser-context pointer (or NULL) obtained from
///   the matching constructor/owner and not yet freed.
pub unsafe extern "C" fn xmlXPathNameFunction(ctxt: *mut c_void, nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }
        if nargs == 0 {
            value_push(
                pc,
                crate::libxml2::abi::exports_xml2::xpath_to_object_pub(XPathValue::NodeSet(
                    NodeSet::singleton(unsafe { (*ctx).node }),
                )),
            );
            // fallthrough with nargs = 1
        }

        if !check_arity(pc, 1) {
            return;
        }
        let cur = value_pop(pc);
        if cur.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        let typ = unsafe { (*cur).type_ };
        if typ != xmlXPathObjectType::XPATH_NODESET as c_int
            && typ != xmlXPathObjectType::XPATH_XSLT_TREE as c_int
        {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
            pc_set_error(pc, crate::libxml2::abi::types::XPATH_INVALID_TYPE as c_int);
            return;
        }
        let name = unsafe {
            let ns = (*cur).nodesetval as *mut _xmlNodeSet;
            if ns.is_null() || (*ns).nodeNr == 0 {
                String::new()
            } else {
                node_qname(*(*ns).nodeTab)
            }
        };
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
        let out = dup_rust_string(&name);
        value_push(pc, xmlXPathWrapString(out));
    })
}

/// Namespace URI of a node (upstream `xmlXPathNamespaceURIFunction`).
pub(crate) unsafe fn node_namespace_uri(node: *mut _xmlNode) -> String {
    use crate::libxml2::abi::types::xmlElementType as ET;
    if node.is_null() {
        return String::new();
    }
    unsafe {
        match (*node).type_ {
            t if t == ET::XML_ELEMENT_NODE as c_int || t == ET::XML_ATTRIBUTE_NODE as c_int => {
                let ns = (*node).ns;
                if ns.is_null() || (*ns).href.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr((*ns).href as *const c_char)
                        .to_string_lossy()
                        .into_owned()
                }
            }
            // A namespace node has no namespace URI: C gives "" for every
            // other node type.
            _ => String::new(),
        }
    }
}

/// `void xmlXPathNamespaceURIFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathNamespaceURIFunction(ctxt: *mut c_void, nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }
        if nargs == 0 {
            value_push(
                pc,
                crate::libxml2::abi::exports_xml2::xpath_to_object_pub(XPathValue::NodeSet(
                    NodeSet::singleton(unsafe { (*ctx).node }),
                )),
            );
        }

        if !check_arity(pc, 1) {
            return;
        }
        let cur = value_pop(pc);
        if cur.is_null() {
            pc_set_error(
                pc,
                crate::libxml2::abi::types::XPATH_INVALID_OPERAND as c_int,
            );
            return;
        }
        let typ = unsafe { (*cur).type_ };
        if typ != xmlXPathObjectType::XPATH_NODESET as c_int
            && typ != xmlXPathObjectType::XPATH_XSLT_TREE as c_int
        {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
            pc_set_error(pc, crate::libxml2::abi::types::XPATH_INVALID_TYPE as c_int);
            return;
        }
        let uri = unsafe {
            let ns = (*cur).nodesetval as *mut _xmlNodeSet;
            if ns.is_null() || (*ns).nodeNr == 0 {
                String::new()
            } else {
                node_namespace_uri(*(*ns).nodeTab)
            }
        };
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
        let out = dup_rust_string(&uri);
        value_push(pc, xmlXPathWrapString(out));
    })
}

/// `void xmlXPathStringFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathStringFunction(ctxt: *mut c_void, nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }
        if nargs == 0 {
            let node = unsafe { (*ctx).node };
            let sv = if node.is_null() {
                String::new()
            } else {
                node_string_value(node)
            };
            let out = dup_rust_string(&sv);
            value_push(pc, xmlXPathWrapString(out));
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        cast_top_to_string(pc);
    })
}

/// `void xmlXPathStringLengthFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathStringLengthFunction(ctxt: *mut c_void, nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }
        if nargs == 0 {
            let node = unsafe { (*ctx).node };
            let len = if node.is_null() {
                0
            } else {
                let sv = node_string_value(node);
                sv.chars().count()
            };
            value_push(pc, new_number(len as f64));
            return;
        }
        if !check_arity(pc, 1) {
            return;
        }
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            return;
        }
        let len = unsafe {
            let s = (*(*pc).value).stringval;
            if s.is_null() {
                0
            } else {
                let sv = CStr::from_ptr(s as *const c_char).to_string_lossy();
                sv.chars().count()
            }
        };
        let cur = value_pop(pc);
        if !cur.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(cur);
        }
        value_push(pc, new_number(len as f64));
    })
}

/// `void xmlXPathConcatFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathConcatFunction(ctxt: *mut c_void, nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if nargs < 2 && !check_arity(pc, 2) {
            return;
        }
        if !check_arity(pc, nargs) {
            return;
        }
        let mut parts: Vec<String> = Vec::with_capacity(nargs as usize);
        for _ in 0..nargs {
            cast_top_to_string(pc);
            if (*pc).error != 0 {
                return;
            }
            let v =
                crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(unsafe { (*pc).value });
            let s = v.as_string();
            let obj = value_pop(pc);
            if !obj.is_null() {
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(obj);
            }
            parts.push(s);
        }
        parts.reverse();
        let joined = parts.concat();
        let out = dup_rust_string(&joined);
        value_push(pc, xmlXPathWrapString(out));
    })
}

/// `void xmlXPathContainsFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathContainsFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 2) {
            return;
        }
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            return;
        }
        let needle = value_pop(pc);
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            if !needle.is_null() {
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(needle);
            }
            return;
        }
        let hay = value_pop(pc);
        let found = if hay.is_null() || needle.is_null() {
            false
        } else {
            unsafe { !cstr_find((*hay).stringval, (*needle).stringval).is_null() }
        };
        if !hay.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(hay);
        }
        if !needle.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(needle);
        }
        value_push(pc, new_bool(found));
    })
}

/// `void xmlXPathStartsWithFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathStartsWithFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 2) {
            return;
        }
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            return;
        }
        let needle = value_pop(pc);
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            if !needle.is_null() {
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(needle);
            }
            return;
        }
        let hay = value_pop(pc);
        let found = if hay.is_null() || needle.is_null() {
            false
        } else {
            unsafe {
                crate::libxml2::xml::string::xml_str_starts_with(
                    (*hay).stringval,
                    (*needle).stringval,
                )
            }
        };
        if !hay.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(hay);
        }
        if !needle.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(needle);
        }
        value_push(pc, new_bool(found));
    })
}

/// `void xmlXPathSubstringFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathSubstringFunction(ctxt: *mut c_void, nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if nargs < 2 {
            if !check_arity(pc, 2) {
                return;
            }
        } else if nargs > 3 && !check_arity(pc, 3) {
            return;
        }
        let mut le = 0.0;
        if nargs == 3 {
            cast_top_to_number(pc);
            if (*pc).error != 0 {
                return;
            }
            let len_obj = value_pop(pc);
            if !len_obj.is_null() {
                le = unsafe { (*len_obj).floatval };
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(len_obj);
            }
        }
        cast_top_to_number(pc);
        if (*pc).error != 0 {
            return;
        }
        let start_obj = value_pop(pc);
        let in_ = if start_obj.is_null() {
            f64::NAN
        } else {
            let v = unsafe { (*start_obj).floatval };
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(start_obj);
            v
        };
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            return;
        }
        let str_obj = value_pop(pc);
        let s = if str_obj.is_null() {
            String::new()
        } else {
            let v = unsafe { CStr::from_ptr((*str_obj).stringval as *const c_char) }
                .to_string_lossy()
                .into_owned();
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(str_obj);
            v
        };

        let int_max = i32::MAX as f64;
        let mut i: i64 = 1;
        let mut j: i64 = i32::MAX as i64;
        // UPSTREAM-PARITY: `!(in < int_max)` mirrors xpath.c xmlXPathSubstring
        // verbatim; rewriting it as `in >= int_max` would change NaN handling
        // (the oracle treats NaN as "not less" -> clamps to INT_MAX).
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        if !(in_ < int_max) {
            i = i32::MAX as i64;
        } else if in_ >= 1.0 {
            i = in_ as i64;
            if in_ - in_.floor() >= 0.5 {
                i += 1;
            }
        }
        if nargs == 3 {
            let mut rin = in_.floor();
            if in_ - rin >= 0.5 {
                rin += 1.0;
            }
            let mut rle = le.floor();
            if le - rle >= 0.5 {
                rle += 1.0;
            }
            let end = rin + rle;
            #[allow(clippy::neg_cmp_op_on_partial_ord)]
            if !(end >= 1.0) {
                j = 1;
            } else if end < int_max {
                j = end as i64;
            }
        }
        i -= 1;
        j -= 1;
        let chars: Vec<char> = s.chars().collect();
        let slen = chars.len() as i64;
        let out = if i < j && i < slen {
            let start_i = i.max(0) as usize;
            let end_i = (j.min(slen)).max(start_i as i64) as usize;
            chars[start_i..end_i].iter().collect()
        } else {
            String::new()
        };
        let c = dup_rust_string(&out);
        value_push(pc, xmlXPathWrapString(c));
    })
}

/// `void xmlXPathSubstringBeforeFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathSubstringBeforeFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 2) {
            return;
        }
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            return;
        }
        let find = value_pop(pc);
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            if !find.is_null() {
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(find);
            }
            return;
        }
        let str_obj = value_pop(pc);
        let out: String = if str_obj.is_null() || find.is_null() {
            String::new()
        } else {
            unsafe {
                let hay = (*str_obj).stringval;
                let needle = (*find).stringval;
                let point = cstr_find(hay, needle);
                if point.is_null() {
                    String::new()
                } else {
                    let len = point.offset_from(hay) as usize;
                    let bytes = core::slice::from_raw_parts(hay as *const u8, len);
                    String::from_utf8_lossy(bytes).into_owned()
                }
            }
        };
        if !str_obj.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(str_obj);
        }
        if !find.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(find);
        }
        let c = dup_rust_string(&out);
        value_push(pc, xmlXPathWrapString(c));
    })
}

/// `void xmlXPathSubstringAfterFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathSubstringAfterFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 2) {
            return;
        }
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            return;
        }
        let find = value_pop(pc);
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            if !find.is_null() {
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(find);
            }
            return;
        }
        let str_obj = value_pop(pc);
        let out: String = if str_obj.is_null() || find.is_null() {
            String::new()
        } else {
            unsafe {
                let hay = (*str_obj).stringval;
                let needle = (*find).stringval;
                let point = cstr_find(hay, needle);
                if point.is_null() {
                    String::new()
                } else {
                    let nlen = crate::libxml2::xml::string::xml_strlen(needle);
                    let rest = point.add(nlen);
                    let len = crate::libxml2::xml::string::xml_strlen(rest);
                    let bytes = core::slice::from_raw_parts(rest, len);
                    String::from_utf8_lossy(bytes).into_owned()
                }
            }
        };
        if !str_obj.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(str_obj);
        }
        if !find.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(find);
        }
        let c = dup_rust_string(&out);
        value_push(pc, xmlXPathWrapString(c));
    })
}

/// `void xmlXPathNormalizeFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathNormalizeFunction(ctxt: *mut c_void, nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        let ctx = unsafe { (*pc).context };
        if ctx.is_null() {
            return;
        }
        if nargs == 0 {
            let node = unsafe { (*ctx).node };
            let sv = if node.is_null() {
                String::new()
            } else {
                node_string_value(node)
            };
            let c = dup_rust_string(&sv);
            value_push(pc, xmlXPathWrapString(c));
            // fallthrough with nargs = 1
        }

        if !check_arity(pc, 1) {
            return;
        }
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            return;
        }
        let s = unsafe {
            let p = (*(*pc).value).stringval;
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p as *const c_char)
                    .to_string_lossy()
                    .into_owned()
            }
        };
        // Strip leading/trailing blanks; collapse internal runs to a single space.
        let mut out = String::with_capacity(s.len());
        let mut blank = false;
        let mut started = false;
        for c in s.chars() {
            let is_b = c == ' ' || c == '\t' || c == '\n' || c == '\r';
            if is_b {
                if started {
                    blank = true;
                }
            } else {
                if blank {
                    out.push(' ');
                    blank = false;
                }
                out.push(c);
                started = true;
            }
        }
        unsafe {
            let val = (*pc).value;
            if !(*val).stringval.is_null() {
                xmlFreeImpl((*val).stringval as *mut c_void);
            }
            (*val).stringval = dup_rust_string(&out);
        }
    })
}

/// `void xmlXPathTranslateFunction(xmlXPathParserContextPtr ctxt, int nargs)`.
///
/// # SAFETY
///
/// - `ctxt` must be valid pointers (or NULL
///   where the upstream C contract allows), obtained from the
///   matching constructor/owner and not yet freed; the callee may
///   take or keep ownership exactly as the C API specifies.
///
/// The caller must not race this call with concurrent mutation of the
/// same objects from other threads (per-object state is not internally
/// synchronized). Violating any of the above is undefined behavior.
///
/// Exercised by the C-API differential courts
/// (courts/suites/data-abi/*-family-probe.c) and the CLI differential
/// courts; those pass byte-for-byte against the upstream oracle.
pub unsafe extern "C" fn xmlXPathTranslateFunction(ctxt: *mut c_void, _nargs: c_int) {
    crate::libxml2::c_heap(|| {
        let pc = pc_from(ctxt);
        if pc.is_null() {
            return;
        }
        if !check_arity(pc, 3) {
            return;
        }
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            return;
        }
        let to = value_pop(pc);
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            if !to.is_null() {
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(to);
            }
            return;
        }
        let from = value_pop(pc);
        cast_top_to_string(pc);
        if (*pc).error != 0 {
            if !to.is_null() {
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(to);
            }
            if !from.is_null() {
                crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(from);
            }
            return;
        }
        let str_obj = value_pop(pc);
        let (s, f, t) = unsafe {
            let s = if str_obj.is_null() || (*str_obj).stringval.is_null() {
                String::new()
            } else {
                CStr::from_ptr((*str_obj).stringval as *const c_char)
                    .to_string_lossy()
                    .into_owned()
            };
            let f = if from.is_null() || (*from).stringval.is_null() {
                String::new()
            } else {
                CStr::from_ptr((*from).stringval as *const c_char)
                    .to_string_lossy()
                    .into_owned()
            };
            let t = if to.is_null() || (*to).stringval.is_null() {
                String::new()
            } else {
                CStr::from_ptr((*to).stringval as *const c_char)
                    .to_string_lossy()
                    .into_owned()
            };
            (s, f, t)
        };
        if !str_obj.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(str_obj);
        }
        if !from.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(from);
        }
        if !to.is_null() {
            crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(to);
        }
        let from_chars: Vec<char> = f.chars().collect();
        let to_chars: Vec<char> = t.chars().collect();
        // UPSTREAM-PARITY: a character in `from` with no corresponding `to`
        // character (from longer than to) is removed from the output.
        let out: String = s
            .chars()
            .filter_map(|c| match from_chars.iter().position(|&x| x == c) {
                Some(i) if i < to_chars.len() => Some(to_chars[i]),
                Some(_) => None,
                _ => Some(c),
            })
            .collect();
        let c = dup_rust_string(&out);
        value_push(pc, xmlXPathWrapString(c));
    })
}


/// Standard core function name → exported C shim pointer (upstream
/// `xmlXPathStandardFunctions` table).
unsafe fn standard_function_pointer(
    name: &str,
) -> Option<unsafe extern "C" fn(*mut c_void, c_int)> {
    let f: unsafe extern "C" fn(*mut c_void, c_int) = match name {
        "boolean" => xmlXPathBooleanFunction,
        "not" => xmlXPathNotFunction,
        "true" => xmlXPathTrueFunction,
        "false" => xmlXPathFalseFunction,
        "lang" => xmlXPathLangFunction,
        "number" => xmlXPathNumberFunction,
        "sum" => xmlXPathSumFunction,
        "floor" => xmlXPathFloorFunction,
        "ceiling" => xmlXPathCeilingFunction,
        "round" => xmlXPathRoundFunction,
        "last" => xmlXPathLastFunction,
        "position" => xmlXPathPositionFunction,
        "count" => xmlXPathCountFunction,
        "id" => xmlXPathIdFunction,
        "local-name" => xmlXPathLocalNameFunction,
        "name" => xmlXPathNameFunction,
        "namespace-uri" => xmlXPathNamespaceURIFunction,
        "string" => xmlXPathStringFunction,
        "string-length" => xmlXPathStringLengthFunction,
        "concat" => xmlXPathConcatFunction,
        "contains" => xmlXPathContainsFunction,
        "starts-with" => xmlXPathStartsWithFunction,
        "substring" => xmlXPathSubstringFunction,
        "substring-before" => xmlXPathSubstringBeforeFunction,
        "substring-after" => xmlXPathSubstringAfterFunction,
        "normalize-space" => xmlXPathNormalizeFunction,
        "translate" => xmlXPathTranslateFunction,
        _ => return None,
    };
    Some(f)
}


/// `xmlXPathFunction xmlXPathFunctionLookupNS(xmlXPathContextPtr ctxt, const xmlChar *name, const xmlChar *ns_uri)`.
///
/// # SAFETY
///
/// - `ctxt` must be a valid context or NULL; `name` a valid string or NULL.
pub unsafe fn xmlXPathFunctionLookupNS(
    ctxt: *mut _xmlXPathContext,
    name: *const xmlChar,
    ns_uri: *const xmlChar,
) -> Option<unsafe extern "C" fn(*mut c_void, c_int)> {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || name.is_null() {
            return None;
        }
        let name_str = match CStr::from_ptr(name as *const c_char).to_str() {
            Ok(s) => s.to_string(),
            Err(_) => return None,
        };
        if ns_uri.is_null() {
            if let Some(f) = standard_function_pointer(&name_str) {
                return Some(f);
            }
        }
        // User function-lookup callback first, then the C-registered hash.
        if let Some(f) = (*ctxt).funcLookupFunc {
            let ret = f((*ctxt).funcLookupData, name, ns_uri);
            if !ret.is_null() {
                // The callback stores an xmlXPathFunction (fn pointer) as void*.
                let fp = std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, c_int)>(
                    ret,
                );
                return Some(fp);
            }
        }
        let qualified = if ns_uri.is_null() {
            name_str
        } else {
            let ns = match CStr::from_ptr(ns_uri as *const c_char).to_str() {
                Ok(s) => s,
                Err(_) => return None,
            };
            format!("{{{}}}{}", ns, name_str)
        };
        crate::libxml2::abi::exports_xml2::xpath_cfunc_lookup((*ctxt).extra, &qualified)
    })
}

// ═══════════════════════════════════════════════════════════════════════════════
// Context / compiled-expression handling
// ═══════════════════════════════════════════════════════════════════════════════


/// The xpath.c error code and message a failed compile reports: compile
/// failures surface as "Invalid expression" (XPATH_EXPR_ERROR) except the
/// variable reference under `XML_XPATH_NOVAR` ("Forbidden variable"), the
/// predicate grammar failure ("Invalid predicate") and the recursion budget
/// ("Recursion limit exceeded").
pub(crate) fn compile_error_code_message(error_code: c_int) -> (c_int, &'static str) {
    use crate::libxml2::abi::types::{
        XPATH_EXPR_ERROR, XPATH_FORBID_VARIABLE_ERROR, XPATH_INVALID_PREDICATE_ERROR,
        XPATH_RECURSION_LIMIT_EXCEEDED,
    };
    match error_code {
        XPATH_FORBID_VARIABLE_ERROR => (XPATH_FORBID_VARIABLE_ERROR, "Forbidden variable"),
        XPATH_INVALID_PREDICATE_ERROR => (XPATH_INVALID_PREDICATE_ERROR, "Invalid predicate"),
        XPATH_RECURSION_LIMIT_EXCEEDED => {
            (XPATH_RECURSION_LIMIT_EXCEEDED, "Recursion limit exceeded")
        }
        _ => (XPATH_EXPR_ERROR, "Invalid expression"),
    }
}

/// `xmlXPathObject *xmlXPathCompiledEval(xmlXPathCompExpr *comp, xmlXPathContext *ctx)`.
///
/// # SAFETY
///
/// - `comp` must be a compiled expression or NULL; `ctx` a valid context.
pub unsafe fn xmlXPathCompiledEval(
    comp: *mut c_void,
    ctx: *mut _xmlXPathContext,
) -> *mut _xmlXPathObject {
    crate::libxml2::c_heap(|| {
        if comp.is_null() || ctx.is_null() {
            return ptr::null_mut();
        }
        let internal = (*ctx).extra as *mut XPathContext;
        if internal.is_null() {
            return ptr::null_mut();
        }
        let internal = &mut *internal;
        if let Some(pattern) = crate::libxml2::abi::exports_xml2::xpath_stream_pattern(comp) {
            return stream_compiled_eval(ctx, pattern, false);
        }
        // UPSTREAM-PARITY (xpath.c xmlXPathCompiledEvalInternal): the context
        // node, document and position come from the C context fields — consumers
        // (lxml's compiled XPath evaluator) set xpathCtxt->doc/node per
        // evaluation — so mirror them into the internal context before
        // evaluating, exactly like xmlXPathEvalExpression does.
        let state = crate::libxml2::abi::exports_xml2::enter_xpath_eval(ctx, internal);
        internal.clear_error();
        // The registry lock is released before evaluating: an evaluation can
        // compile or evaluate another expression (key() building a key table
        // evaluates the key's 'match' and 'use'). Each expression is boxed, so
        // its address holds while it stays registered, and its owner frees it
        // only after this call returns.
        let compiled: *const crate::libxml2::xml::xpath::ast::CompiledExpr = {
            let registry = crate::libxml2::abi::exports_xml2::xpath_compiled_registry();
            let map = registry.lock();
            map.get(&(comp as u64))
                .map_or(ptr::null(), |c| &raw const **c)
        };
        let result = match compiled.as_ref() {
            Some(compiled) => match crate::libxml2::xml::xpath::evaluate(compiled, internal) {
                Some(mut val) => {
                    crate::libxml2::xml::xpath::sort_result(&mut val);
                    crate::libxml2::abi::exports_xml2::xpath_to_object_pub(val)
                }
                None => {
                    // UPSTREAM-PARITY (xpath.c xmlXPathCompiledEvalInternal): an
                    // evaluation failure is raised through the context's error
                    // handler before NULL is returned.
                    unsafe {
                        crate::libxml2::abi::exports_xml2::raise_internal_xpath_error(
                            ctx,
                            internal,
                            &compiled.original,
                        );
                    }
                    ptr::null_mut()
                }
            },
            None => ptr::null_mut(),
        };
        crate::libxml2::abi::exports_xml2::leave_xpath_eval(internal, state);
        result
    })
}

/// 2.9.14 xmlXPathCompiledEvalInternal for a stream-compiled expression:
/// the walk of the context node's subtree, a boolean object for `to_bool`.
///
/// # SAFETY
///
/// `ctx` must be a valid context; `pattern` a live stream-compiled pattern.
unsafe fn stream_compiled_eval(
    ctx: *mut _xmlXPathContext,
    pattern: crate::libxml2::abi::exports_automata::xmlPatternPtr,
    to_bool: bool,
) -> *mut _xmlXPathObject {
    use crate::libxml2::xml::xpath::stream::{run_stream_pattern, StreamOutcome};
    match run_stream_pattern(ctx, pattern, to_bool) {
        StreamOutcome::Nodes(nodes) => crate::libxml2::abi::exports_xml2::xpath_to_object_pub(
            crate::libxml2::xml::xpath::types::XPathValue::NodeSet(nodes),
        ),
        StreamOutcome::Boolean(b) => crate::libxml2::abi::exports_xml2::xpath_to_object_pub(
            crate::libxml2::xml::xpath::types::XPathValue::Boolean(b),
        ),
        StreamOutcome::Failed => {
            if !to_bool {
                crate::libxml2::abi::exports_xml2::xpath_generic_error(
                    "xmlXPathCompiledEval: No result on the stack.\n",
                );
            }
            ptr::null_mut()
        }
    }
}





/// `void xmlXPathRegisterFuncLookup(xmlXPathContextPtr ctxt, xmlXPathFuncLookupFunc f, void *funcCtxt)`.
///
/// # SAFETY
///
/// - `ctxt` must be a valid context or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathRegisterFuncLookup(
    ctxt: *mut _xmlXPathContext,
    f: Option<crate::libxml2::abi::callbacks::xmlXPathFuncLookupFunc>,
    data: *mut c_void,
) {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return;
        }
        (*ctxt).funcLookupFunc = f;
        (*ctxt).funcLookupData = data;
        let internal = (*ctxt).extra as *mut XPathContext;
        if !internal.is_null() {
            (*internal).func_lookup_func = f;
            (*internal).func_lookup_data = data;
        }
    })
}





/// `const xmlChar *xmlXPathNsLookup(xmlXPathContextPtr ctxt, const xmlChar *prefix)`.
///
/// # SAFETY
///
/// - `ctxt` must be a valid context; `prefix` a valid string or NULL.
pub unsafe fn xmlXPathNsLookup(
    ctxt: *mut _xmlXPathContext,
    prefix: *const xmlChar,
) -> *const xmlChar {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() || prefix.is_null() {
            return ptr::null();
        }
        // The xml prefix always maps to the XML namespace (upstream).
        if cstr_eq(prefix, c"xml".as_ptr() as *const xmlChar) {
            return XML_XML_NAMESPACE_BYTES.as_ptr() as *const xmlChar;
        }
        // In-scope namespace declarations on the context.
        let namespaces = (*ctxt).namespaces;
        if !namespaces.is_null() {
            for i in 0..(*ctxt).nsNr as isize {
                let ns = *namespaces.add(i as usize);
                if !ns.is_null() && !(*ns).prefix.is_null() && cstr_eq((*ns).prefix, prefix) {
                    return (*ns).href;
                }
            }
        }
        // Registered namespace hash (upstream xmlXPathRegisterNs stores
        // strdup'd URIs in ctxt->nsHash, a real xmlHashTable).
        if !(*ctxt).nsHash.is_null() {
            let uri = crate::libxml2::abi::exports_xml2::xmlHashLookup((*ctxt).nsHash, prefix);
            if !uri.is_null() {
                return uri as *const xmlChar;
            }
        }
        ptr::null()
    })
}



/// `void xmlXPathRegisteredNsCleanup(xmlXPathContextPtr ctxt)`.
///
/// # SAFETY
///
/// - `ctxt` must be a valid context or NULL.
#[no_mangle]
pub unsafe extern "C" fn xmlXPathRegisteredNsCleanup(ctxt: *mut _xmlXPathContext) {
    crate::libxml2::c_heap(|| {
        if ctxt.is_null() {
            return;
        }
        let internal = (*ctxt).extra as *mut XPathContext;
        if !internal.is_null() {
            (*internal).namespaces.clear();
        }
        if !(*ctxt).nsHash.is_null() {
            // UPSTREAM-PARITY (xpath.c xmlXPathRegisteredNsCleanup):
            // xmlHashFree(ctxt->nsHash, xmlFree) — payloads are strdup'd URIs.
            crate::libxml2::abi::exports_xml2::xmlHashFree(
                (*ctxt).nsHash,
                Some(crate::libxml2::abi::exports_xml2::free_ns_uri_payload),
            );
            (*ctxt).nsHash = ptr::null_mut();
        }
    })
}


extern "C" {
}




#[allow(unused)]
const fn _unused_xpath_batch(_: *mut _xmlAttr) {}
