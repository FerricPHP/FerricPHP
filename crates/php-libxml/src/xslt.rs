// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct Rust bridge between `php-xsl` and the in-tree `libxml2`/`libxslt`
//! port, replacing `php-xsl`'s former C glue (`csrc/glue.c`) completely.

use std::ffi::{c_char, c_double, c_int, c_void, CStr};
use std::ptr;

use crate::ffi::{xmlChar, xmlDoc, xmlNode, xmlNs};
use crate::libxml2::abi::allocator::{xmlMallocImpl, xmlMemStrdupImpl};
use crate::libxml2::abi::constants::{XML_COMPLETE_ATTRS, XML_DETECT_IDS};
use crate::libxml2::abi::data_globals::{xsltLibxmlVersion, xsltLibxsltVersion};
use crate::libxml2::abi::exports_tree::xmlFreeProp;
use crate::libxml2::abi::exports_treedump::xmlNodeListGetString;
use crate::libxml2::abi::exports_xml2::xmlUnlinkNode;
use crate::libxml2::abi::exports_xslt_ext::register_ext_module_function_addr;
use crate::libxml2::abi::exports_xslt_functions::xsltXPathGetTransformContext;
use crate::libxml2::abi::exports_xslt_util::xsltSetCtxtSecurityPrefs;
use crate::libxml2::abi::exports_xslt_vars::xsltQuoteOneUserParam;
use crate::libxml2::abi::structs::{
    _xmlDoc, _xmlNode, _xmlNodeSet, _xmlNs, _xmlXPathObject, _xsltStylesheet,
    _xsltTransformContext,
};
use crate::libxml2::abi::types::{xmlElementType, XML_LOCAL_NAMESPACE};
use crate::libxml2::exslt::exsltRegisterAll;
use crate::libxml2::xml::globals::{self, tls};
use crate::libxml2::xml::xpath::exports::{xmlXPathValuePop, xmlXPathValuePush};
use crate::libxml2::xml::xpath::parser_context::XmlXPathParserContext;
use crate::libxml2::xslt::errors::XsltRustErrorSink;
use crate::libxml2::xslt::extensions::xsltRegisterExtFunction;
use crate::libxml2::xslt::security::{
    xsltFreeSecurityPrefs, xsltNewSecurityPrefs, xsltSetSecurityPrefs,
};
use crate::libxml2::xslt::serialization::{xsltSaveResultToFilename, xsltSaveResultToString};
use crate::libxml2::xslt::stylesheet::{xsltFreeStylesheet, xsltParseStylesheetDoc};
use crate::libxml2::xslt::transform::{
    xsltApplyStylesheetUser, xsltFreeTransformContext, xsltMaxDepth, xsltMaxVars,
    xsltNewTransformContext, XSLT_STATE_STOPPED,
};

/// `xmlXPathFunction` callback signature.
pub type XPathFunction = Option<unsafe extern "C" fn(*mut c_void, c_int)>;

/// Registers all built-in EXSLT extension functions.
pub fn exslt_register_all() {
    exsltRegisterAll();
}

/// `xsltParseStylesheetDoc`.
///
/// # Safety
/// `doc` must be a live, exclusively owned `xmlDoc`.
pub unsafe fn parse_stylesheet_doc(doc: *mut xmlDoc) -> *mut c_void {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltParseStylesheetDoc(doc.cast()) }.cast()
}

/// `xsltFreeStylesheet`.
///
/// # Safety
/// `style` must be NULL or an owned `xsltStylesheet`.
pub unsafe fn free_stylesheet(style: *mut c_void) {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltFreeStylesheet(style.cast()) };
}

/// `xsltNewTransformContext`.
///
/// # Safety
/// `style` and `doc` must be live pointers.
pub unsafe fn new_transform_context(style: *mut c_void, doc: *mut xmlDoc) -> *mut c_void {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltNewTransformContext(style.cast(), doc.cast()) }.cast()
}

/// `xsltFreeTransformContext`.
///
/// # Safety
/// `ctxt` must be NULL or an owned `xsltTransformContext`.
pub unsafe fn free_transform_context(ctxt: *mut c_void) {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltFreeTransformContext(ctxt.cast()) };
}

/// `xsltApplyStylesheetUser`.
///
/// # Safety
/// `style`, `doc`, `user_ctxt`, and any non-NULL `params`/`output`/`profile` must be valid.
pub unsafe fn apply_stylesheet_user(
    style: *mut c_void,
    doc: *mut xmlDoc,
    params: *mut *const c_char,
    output: *const c_char,
    profile: *mut c_void,
    user_ctxt: *mut c_void,
) -> *mut xmlDoc {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe {
        xsltApplyStylesheetUser(
            style.cast(),
            doc.cast(),
            params,
            output,
            profile,
            user_ctxt.cast(),
        )
    }
    .cast()
}

/// `xsltQuoteOneUserParam`.
///
/// # Safety
/// `ctxt`, `name`, and `value` must be valid pointers.
pub unsafe fn quote_one_user_param(
    ctxt: *mut c_void,
    name: *const xmlChar,
    value: *const xmlChar,
) -> c_int {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltQuoteOneUserParam(ctxt.cast(), name, value) }
}

/// `xsltNewSecurityPrefs`.
pub fn new_security_prefs() -> *mut c_void {
    // SAFETY: allocates a fresh `XsltSecurityPrefs`.
    unsafe { xsltNewSecurityPrefs() }
}

/// `xsltFreeSecurityPrefs`.
///
/// # Safety
/// `sec` must be NULL or an owned security-prefs pointer.
pub unsafe fn free_security_prefs(sec: *mut c_void) {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltFreeSecurityPrefs(sec) };
}

unsafe extern "C" fn security_forbid(
    _sec: *mut c_void,
    _ctxt: *mut c_void,
    _value: *const c_char,
) -> c_int {
    0
}

/// Sets a security preference option to forbid the operation (`xsltSecurityForbid`).
///
/// # Safety
/// `sec` must be a live security-prefs pointer.
pub unsafe fn set_security_forbid(sec: *mut c_void, option: c_int) -> c_int {
    // SAFETY: forwarded to in-tree libxslt with static forbid callback.
    unsafe { xsltSetSecurityPrefs(sec, option, Some(security_forbid)) }
}

/// `xsltSetCtxtSecurityPrefs`.
///
/// # Safety
/// `sec` and `ctxt` must be live pointers.
pub unsafe fn set_ctxt_security_prefs(sec: *mut c_void, ctxt: *mut c_void) -> c_int {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltSetCtxtSecurityPrefs(sec, ctxt.cast()) }
}

/// `xsltSaveResultToString`.
///
/// # Safety
/// Output pointers, `result`, and `style` must be valid.
pub unsafe fn save_result_to_string(
    doc_txt_ptr: *mut *mut xmlChar,
    doc_txt_len: *mut c_int,
    result: *mut xmlDoc,
    style: *mut c_void,
) -> c_int {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltSaveResultToString(doc_txt_ptr, doc_txt_len, result.cast(), style.cast()) }
}

/// `xsltSaveResultToFilename`.
///
/// # Safety
/// `uri`, `result`, and `style` must be valid pointers.
pub unsafe fn save_result_to_filename(
    uri: *const c_char,
    result: *mut xmlDoc,
    style: *mut c_void,
    compression: c_int,
) -> c_int {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltSaveResultToFilename(uri, result.cast(), style.cast(), compression) }
}

/// `xsltRegisterExtModuleFunction`.
///
/// # Safety
/// `name` and `uri` must be valid NUL-terminated strings.
pub unsafe fn register_ext_module_function(
    name: *const xmlChar,
    uri: *const xmlChar,
    function: XPathFunction,
) -> c_int {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { register_ext_module_function_addr(name, uri, function.map_or(0, |f| f as usize)) }
}

/// `xsltRegisterExtFunction`.
///
/// # Safety
/// `ctxt`, `name`, and `uri` must be valid pointers.
pub unsafe fn register_ext_function(
    ctxt: *mut c_void,
    name: *const xmlChar,
    uri: *const xmlChar,
    function: XPathFunction,
) -> c_int {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltRegisterExtFunction(ctxt.cast(), name, uri, function) }
}

/// `xsltXPathGetTransformContext`.
///
/// # Safety
/// `ctxt` must be a live `xmlXPathParserContext`.
pub unsafe fn xpath_get_transform_context(ctxt: *mut c_void) -> *mut c_void {
    // SAFETY: forwarded to in-tree libxslt.
    unsafe { xsltXPathGetTransformContext(ctxt) }.cast()
}

/// Compile-time `LIBXSLT_VERSION` (from `include/libxslt/xsltconfig.h`).
pub const LIBXSLT_VERSION: c_int = 10139;
/// Compile-time `LIBXSLT_DOTTED_VERSION`.
pub const LIBXSLT_DOTTED_VERSION: &str = "1.1.39";
/// Compile-time `LIBEXSLT_VERSION` (from `include/libexslt/exsltconfig.h`).
pub const LIBEXSLT_VERSION: c_int = 821;
/// Compile-time `LIBEXSLT_DOTTED_VERSION`.
pub const LIBEXSLT_DOTTED_VERSION: &str = "0.8.21";

/// `xsltMaxDepth`.
pub fn xslt_max_depth() -> c_int {
    // SAFETY: initialized static `c_int` global never mutated by PHP.
    unsafe { xsltMaxDepth }
}

/// `xsltMaxVars`.
pub fn xslt_max_vars() -> c_int {
    // SAFETY: initialized static `c_int` global never mutated by PHP.
    unsafe { xsltMaxVars }
}

/// `xsltLibxsltVersion`.
pub fn xslt_libxslt_version() -> c_int {
    xsltLibxsltVersion
}

/// `xsltLibxmlVersion`.
pub fn xslt_libxml_version() -> c_int {
    xsltLibxmlVersion
}

/// Installs a pure-Rust libxslt error sink (`xsl_libxslt_error_handler`).
pub fn install_xslt_error_sink(sink: XsltRustErrorSink) {
    crate::libxml2::xslt::errors::set_rust_error_sink(Some(sink));
}

/// RAII guard that routes libxml2's per-thread generic error channel to a
/// Rust sink and restores the previous sink on drop.
#[derive(Debug)]
pub struct GenericErrorScope {
    prev: Option<fn(&[u8])>,
}

impl GenericErrorScope {
    /// Installs `sink` as the active thread's Rust generic error sink.
    pub fn push(sink: fn(&[u8])) -> Self {
        let prev = globals::swap_rust_generic_error_sink(Some(sink));
        Self { prev }
    }
}

impl Drop for GenericErrorScope {
    fn drop(&mut self) {
        globals::swap_rust_generic_error_sink(self.prev);
    }
}

/// RAII guard implementing `PHP_LIBXML_SANITIZE_GLOBALS(parse)` plus XSL's
/// parser overrides (`xmlSubstituteEntitiesDefault(1)` and
/// `xmlLoadExtDtdDefaultValue = XML_DETECT_IDS | XML_COMPLETE_ATTRS`),
/// restoring all 6 thread-local parser globals on drop.
#[derive(Debug)]
pub struct ParseGlobalsScope {
    load_ext_dtd: c_int,
    do_validity: c_int,
    pedantic: c_int,
    substitute_entities: c_int,
    line_numbers: c_int,
    keep_blanks: c_int,
}

impl ParseGlobalsScope {
    /// Saves the current thread's parser globals and installs XSL's defaults.
    pub fn enter() -> Self {
        let saved = Self {
            load_ext_dtd: tls::tls_get(&tls::LOAD_EXT_DTD),
            do_validity: tls::tls_get(&tls::DO_VALIDITY),
            pedantic: tls::tls_get(&tls::PEDANTIC),
            substitute_entities: tls::tls_get(&tls::SUBSTITUTE_ENTITIES),
            line_numbers: tls::tls_get(&tls::LINE_NUMBERS),
            keep_blanks: tls::tls_get(&tls::KEEP_BLANKS),
        };
        tls::tls_set(&tls::DO_VALIDITY, 0);
        tls::tls_set(&tls::PEDANTIC, 0);
        tls::tls_set(&tls::LINE_NUMBERS, 0);
        tls::tls_set(&tls::KEEP_BLANKS, 1);
        tls::tls_set(&tls::SUBSTITUTE_ENTITIES, 1);
        tls::tls_set(&tls::LOAD_EXT_DTD, XML_DETECT_IDS | XML_COMPLETE_ATTRS);
        saved
    }
}

impl Drop for ParseGlobalsScope {
    fn drop(&mut self) {
        tls::tls_set(&tls::LOAD_EXT_DTD, self.load_ext_dtd);
        tls::tls_set(&tls::DO_VALIDITY, self.do_validity);
        tls::tls_set(&tls::PEDANTIC, self.pedantic);
        tls::tls_set(&tls::SUBSTITUTE_ENTITIES, self.substitute_entities);
        tls::tls_set(&tls::LINE_NUMBERS, self.line_numbers);
        tls::tls_set(&tls::KEEP_BLANKS, self.keep_blanks);
    }
}

// ---------------------------------------------------------------------------
// xsltStylesheet / xsltTransformContext accessors
// ---------------------------------------------------------------------------

/// `sheet ? sheet->doc : NULL`.
///
/// # Safety
/// `sheet` must be NULL or a live `xsltStylesheet`.
pub unsafe fn sheet_doc(sheet: *mut c_void) -> *mut xmlDoc {
    let s = sheet.cast::<_xsltStylesheet>();
    if s.is_null() {
        ptr::null_mut()
    } else {
        // SAFETY: caller guarantees `sheet` is live.
        unsafe { (*s).doc }.cast()
    }
}

/// Sets `_private`, `xinclude`, `maxTemplateDepth`, `maxTemplateVars`.
///
/// # Safety
/// `ctxt` must be a live `xsltTransformContext`.
pub unsafe fn ctxt_configure(
    ctxt: *mut c_void,
    priv_ptr: *mut c_void,
    xinclude: c_int,
    max_template_depth: c_int,
    max_template_vars: c_int,
) {
    let c = ctxt.cast::<_xsltTransformContext>();
    // SAFETY: caller guarantees `ctxt` is live.
    unsafe {
        (*c)._private = priv_ptr;
        (*c).xinclude = xinclude;
        (*c).maxTemplateDepth = max_template_depth;
        (*c).maxTemplateVars = max_template_vars;
    }
}

/// `ctxt ? ctxt->_private : NULL`.
///
/// # Safety
/// `ctxt` must be NULL or a live `xsltTransformContext`.
pub unsafe fn ctxt_private(ctxt: *mut c_void) -> *mut c_void {
    let c = ctxt.cast::<_xsltTransformContext>();
    if c.is_null() {
        ptr::null_mut()
    } else {
        // SAFETY: caller guarantees `ctxt` is live.
        unsafe { (*c)._private }
    }
}

/// Clears `ctxt->_private`.
///
/// # Safety
/// `ctxt` must be NULL or a live `xsltTransformContext`.
pub unsafe fn ctxt_clear_private(ctxt: *mut c_void) {
    let c = ctxt.cast::<_xsltTransformContext>();
    if !c.is_null() {
        // SAFETY: caller guarantees `ctxt` is live.
        unsafe { (*c)._private = ptr::null_mut() };
    }
}

/// Sets `ctxt->state = XSLT_STATE_STOPPED`.
///
/// # Safety
/// `ctxt` must be NULL or a live `xsltTransformContext`.
pub unsafe fn ctxt_stop(ctxt: *mut c_void) {
    let c = ctxt.cast::<_xsltTransformContext>();
    if !c.is_null() {
        // SAFETY: caller guarantees `ctxt` is live.
        unsafe { (*c).state = XSLT_STATE_STOPPED };
    }
}

/// `ctxt && ctxt->document ? ctxt->document->doc : NULL`.
///
/// # Safety
/// `ctxt` must be NULL or a live `xsltTransformContext`.
pub unsafe fn ctxt_main_doc(ctxt: *mut c_void) -> *mut xmlDoc {
    let c = ctxt.cast::<_xsltTransformContext>();
    if c.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: caller guarantees `ctxt` is live.
    let doc_wrap = unsafe { (*c).document };
    if doc_wrap.is_null() {
        ptr::null_mut()
    } else {
        // SAFETY: `document` belongs to the live transform context.
        unsafe { (*doc_wrap).doc }.cast()
    }
}

// ---------------------------------------------------------------------------
// XPath parser context / value stack / objects
// ---------------------------------------------------------------------------

/// `valuePop(ctxt)`.
///
/// # Safety
/// `ctxt` must be a live `xmlXPathParserContext`.
pub unsafe fn xpath_value_pop(ctxt: *mut c_void) -> *mut c_void {
    // SAFETY: forwarded to the in-tree XPath stack pop.
    unsafe { xmlXPathValuePop(ctxt) }.cast()
}

/// `valuePush(ctxt, value)`.
///
/// # Safety
/// `ctxt` and `value` must be live pointers.
pub unsafe fn xpath_value_push(ctxt: *mut c_void, value: *mut c_void) -> c_int {
    // SAFETY: forwarded to the in-tree XPath stack push.
    unsafe { xmlXPathValuePush(ctxt, value.cast()) }
}

/// `ctxt && ctxt->context ? ctxt->context->function : NULL`.
///
/// # Safety
/// `ctxt` must be NULL or a live `xmlXPathParserContext`.
pub unsafe fn xpath_function(ctxt: *mut c_void) -> *const xmlChar {
    let c = ctxt.cast::<XmlXPathParserContext>();
    if c.is_null() {
        return ptr::null();
    }
    // SAFETY: caller guarantees `ctxt` is live.
    let ctx = unsafe { (*c).context };
    if ctx.is_null() {
        ptr::null()
    } else {
        // SAFETY: `context` belongs to the live parser context.
        unsafe { (*ctx).function }
    }
}

/// `ctxt && ctxt->context ? ctxt->context->functionURI : NULL`.
///
/// # Safety
/// `ctxt` must be NULL or a live `xmlXPathParserContext`.
pub unsafe fn xpath_function_uri(ctxt: *mut c_void) -> *const xmlChar {
    let c = ctxt.cast::<XmlXPathParserContext>();
    if c.is_null() {
        return ptr::null();
    }
    // SAFETY: caller guarantees `ctxt` is live.
    let ctx = unsafe { (*c).context };
    if ctx.is_null() {
        ptr::null()
    } else {
        // SAFETY: `context` belongs to the live parser context.
        unsafe { (*ctx).functionURI }
    }
}

/// `obj->type`.
///
/// # Safety
/// `obj` must be a live `xmlXPathObject`.
pub unsafe fn xpobj_type(obj: *mut c_void) -> c_int {
    // SAFETY: caller guarantees `obj` is live.
    unsafe { (*obj.cast::<_xmlXPathObject>()).type_ }
}

/// `obj->stringval`.
///
/// # Safety
/// `obj` must be a live `xmlXPathObject`.
pub unsafe fn xpobj_stringval(obj: *mut c_void) -> *const xmlChar {
    // SAFETY: caller guarantees `obj` is live.
    unsafe { (*obj.cast::<_xmlXPathObject>()).stringval }
}

/// `obj->boolval`.
///
/// # Safety
/// `obj` must be a live `xmlXPathObject`.
pub unsafe fn xpobj_boolval(obj: *mut c_void) -> c_int {
    // SAFETY: caller guarantees `obj` is live.
    unsafe { (*obj.cast::<_xmlXPathObject>()).boolval }
}

/// `obj->floatval`.
///
/// # Safety
/// `obj` must be a live `xmlXPathObject`.
pub unsafe fn xpobj_floatval(obj: *mut c_void) -> c_double {
    // SAFETY: caller guarantees `obj` is live.
    unsafe { (*obj.cast::<_xmlXPathObject>()).floatval }
}

/// `obj->nodesetval ? obj->nodesetval->nodeNr : 0`.
///
/// # Safety
/// `obj` must be a live `xmlXPathObject`.
pub unsafe fn xpobj_node_count(obj: *mut c_void) -> c_int {
    // SAFETY: caller guarantees `obj` is live.
    let ns = unsafe { (*obj.cast::<_xmlXPathObject>()).nodesetval }.cast::<_xmlNodeSet>();
    if ns.is_null() {
        0
    } else {
        // SAFETY: `nodesetval` belongs to the live XPath object.
        unsafe { (*ns).nodeNr }
    }
}

/// `obj->nodesetval->nodeTab[i]` (with bounds check).
///
/// # Safety
/// `obj` must be a live `xmlXPathObject`.
pub unsafe fn xpobj_node(obj: *mut c_void, i: c_int) -> *mut xmlNode {
    // SAFETY: caller guarantees `obj` is live.
    let ns = unsafe { (*obj.cast::<_xmlXPathObject>()).nodesetval }.cast::<_xmlNodeSet>();
    if ns.is_null() || i < 0 {
        return ptr::null_mut();
    }
    // SAFETY: `nodesetval` belongs to the live XPath object.
    unsafe {
        if i >= (*ns).nodeNr || (*ns).nodeTab.is_null() {
            ptr::null_mut()
        } else {
            (*(*ns).nodeTab.add(i as usize)).cast()
        }
    }
}

// ---------------------------------------------------------------------------
// Node & namespace accessors
// ---------------------------------------------------------------------------

/// `node->type`.
///
/// # Safety
/// `node` must be a live `xmlNode`.
pub unsafe fn node_type(node: *mut xmlNode) -> c_int {
    // SAFETY: caller guarantees `node` is live.
    unsafe { (*node.cast::<_xmlNode>()).type_ }
}

/// `node->doc`.
///
/// # Safety
/// `node` must be a live `xmlNode`.
pub unsafe fn node_doc(node: *mut xmlNode) -> *mut xmlDoc {
    // SAFETY: caller guarantees `node` is live.
    unsafe { (*node.cast::<_xmlNode>()).doc }.cast()
}

/// `node->name`.
///
/// # Safety
/// `node` must be a live `xmlNode`.
pub unsafe fn node_name(node: *mut xmlNode) -> *const xmlChar {
    // SAFETY: caller guarantees `node` is live.
    unsafe { (*node.cast::<_xmlNode>()).name }
}

/// `node->children`.
///
/// # Safety
/// `node` must be a live `xmlNode`.
pub unsafe fn node_children(node: *mut xmlNode) -> *mut xmlNode {
    // SAFETY: caller guarantees `node` is live.
    unsafe { (*node.cast::<_xmlNode>()).children }.cast()
}

/// `node->next`.
///
/// # Safety
/// `node` must be a live `xmlNode`.
pub unsafe fn node_next(node: *mut xmlNode) -> *mut xmlNode {
    // SAFETY: caller guarantees `node` is live.
    unsafe { (*node.cast::<_xmlNode>()).next }.cast()
}

/// `node->ns ? node->ns->href : NULL`.
///
/// # Safety
/// `node` must be a live `xmlNode`.
pub unsafe fn node_ns_href(node: *mut xmlNode) -> *const xmlChar {
    // SAFETY: caller guarantees `node` is live.
    let ns = unsafe { (*node.cast::<_xmlNode>()).ns };
    if ns.is_null() {
        ptr::null()
    } else {
        // SAFETY: `ns` belongs to the live node.
        unsafe { (*ns).href }
    }
}

/// `(xmlNodePtr) ns->next` (parent element of an XPath namespace node).
///
/// # Safety
/// `ns` must be a live XPath namespace node.
pub unsafe fn nsnode_parent(ns: *mut xmlNs) -> *mut xmlNode {
    // SAFETY: caller guarantees `ns` is live.
    unsafe { (*ns.cast::<_xmlNs>()).next }.cast()
}

/// `ns->prefix`.
///
/// # Safety
/// `ns` must be a live `xmlNs`.
pub unsafe fn nsnode_prefix(ns: *mut xmlNs) -> *const xmlChar {
    // SAFETY: caller guarantees `ns` is live.
    unsafe { (*ns.cast::<_xmlNs>()).prefix }
}

/// `ns->href`.
///
/// # Safety
/// `ns` must be a live `xmlNs`.
pub unsafe fn nsnode_href(ns: *mut xmlNs) -> *const xmlChar {
    // SAFETY: caller guarantees `ns` is live.
    unsafe { (*ns.cast::<_xmlNs>()).href }
}

// ---------------------------------------------------------------------------
// Modern-DOM xmlns -> nsDef restoration for libxslt
// ---------------------------------------------------------------------------

const XMLNS_URI: &[u8] = b"http://www.w3.org/2000/xmlns/";

unsafe fn is_xmlns_href(href: *const xmlChar) -> bool {
    if href.is_null() {
        return false;
    }
    // SAFETY: `href` is a NUL-terminated C string.
    unsafe { CStr::from_ptr(href.cast()).to_bytes() == XMLNS_URI }
}

unsafe fn next_in_tree(mut node: *mut _xmlNode, base: *mut _xmlNode) -> *mut _xmlNode {
    // SAFETY: `node` and `base` belong to a live document tree.
    unsafe {
        if (*node).type_ == xmlElementType::XML_ELEMENT_NODE as c_int && !(*node).children.is_null()
        {
            return (*node).children;
        }
        while !node.is_null() && node != base {
            if !(*node).next.is_null() {
                return (*node).next;
            }
            node = (*node).parent;
        }
        ptr::null_mut()
    }
}

unsafe fn push_ns_def(
    target: *mut _xmlNode,
    src_doc: *mut _xmlDoc,
    src_attr_children: *mut _xmlNode,
    src_attr_name: *const xmlChar,
    src_ns_prefix: *const xmlChar,
) {
    // SAFETY: allocates an `_xmlNs` on the libxml2 heap owned by `target->nsDef`.
    unsafe {
        let ns = xmlMallocImpl(std::mem::size_of::<_xmlNs>()).cast::<_xmlNs>();
        if ns.is_null() {
            return;
        }
        let value = xmlNodeListGetString(src_doc, src_attr_children, 1);
        let href = if !value.is_null() {
            value
        } else {
            xmlMemStrdupImpl(c"".as_ptr()).cast()
        };
        let prefix = if !src_ns_prefix.is_null() {
            xmlMemStrdupImpl(src_attr_name.cast()).cast()
        } else {
            ptr::null()
        };
        ptr::write(
            ns,
            _xmlNs {
                next: (*target).nsDef,
                type_: XML_LOCAL_NAMESPACE as c_int,
                href,
                prefix,
                _private: ptr::null_mut(),
                context: ptr::null_mut(),
            },
        );
        (*target).nsDef = ns;
    }
}

/// Turns modern-DOM `xmlns` attributes back into `nsDef` namespace declarations
/// so libxslt sees them (`xsl_add_ns_def`).
///
/// # Safety
/// `doc` must be a live, exclusively owned `xmlDoc`.
pub unsafe fn add_ns_defs(doc: *mut xmlDoc) {
    let base = doc.cast::<_xmlNode>();
    if base.is_null() {
        return;
    }
    // SAFETY: caller guarantees `doc` is live.
    unsafe {
        let mut node = (*base).children;
        while !node.is_null() {
            if (*node).type_ == xmlElementType::XML_ELEMENT_NODE as c_int {
                let mut attr = (*node).properties;
                while !attr.is_null() {
                    let ans = (*attr).ns;
                    if !ans.is_null() && is_xmlns_href((*ans).href) {
                        push_ns_def(
                            node,
                            (*attr).doc,
                            (*attr).children,
                            (*attr).name,
                            (*ans).prefix,
                        );
                    }
                    attr = (*attr).next;
                }
            }
            node = next_in_tree(node, base);
        }
    }
}

/// Modern-DOM variant for a document copied with `xmlCopyDoc()`: walks `orig`
/// and `copy` in parallel, restores `nsDef` declarations onto `copy`, and
/// unlinks copied `xmlns` attributes that lost their namespace.
///
/// # Safety
/// `orig` and `copy` must be live documents; `copy` must be exclusively owned.
pub unsafe fn add_ns_defs_from(orig: *mut xmlDoc, copy: *mut xmlDoc) {
    let obase = orig.cast::<_xmlNode>();
    let cbase = copy.cast::<_xmlNode>();
    if obase.is_null() || cbase.is_null() {
        return;
    }
    // SAFETY: caller guarantees both documents are live.
    unsafe {
        let mut o = (*obase).children;
        let mut c = (*cbase).children;
        while !o.is_null() && !c.is_null() {
            if (*o).type_ != (*c).type_ {
                return;
            }
            if (*o).type_ == xmlElementType::XML_ELEMENT_NODE as c_int {
                let mut oa = (*o).properties;
                let mut ca = (*c).properties;
                while !oa.is_null() && !ca.is_null() {
                    let cnext = (*ca).next;
                    let oans = (*oa).ns;
                    if !oans.is_null() && is_xmlns_href((*oans).href) {
                        push_ns_def(c, (*o).doc, (*oa).children, (*oa).name, (*oans).prefix);
                        if (*ca).ns.is_null() {
                            xmlUnlinkNode(ca.cast());
                            xmlFreeProp(ca);
                        }
                    }
                    oa = (*oa).next;
                    ca = cnext;
                }
            }
            o = next_in_tree(o, obase);
            c = next_in_tree(c, cbase);
        }
    }
}
