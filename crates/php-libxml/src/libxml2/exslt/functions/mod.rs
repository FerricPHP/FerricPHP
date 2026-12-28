// Derived from libexslt (libxslt 1.1.45) functions.c, through libxml-rs 0.1.0-alpha.60 src/exslt/functions/mod.rs.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! `func:function` and `func:result`: XPath functions written in XSLT.
//!
//! The compile keeps a stylesheet's functions ([`compile_function`]). A
//! transformation registers those of its stylesheet and of the imported
//! ones, the first of a name in import precedence, as functions of its
//! XPath context. A call runs the body as a template's would be run, with
//! variables of its own and everything it writes going to an element that
//! is thrown away; `func:result` (an extension element, so its prefix has
//! to be one of `extension-element-prefixes`) leaves the value.

use core::cell::RefCell;
use core::ffi::{c_int, c_void, CStr};
use core::ptr;
use std::collections::HashMap;
use std::rc::Rc;

use super::stack::{generic_error, silent, transform_context, transform_error, STACK_USAGE};
use crate::libxml2::abi::exports_xslt_compile::{
    _xsltElemPreComp, xsltElemPreCompDeallocator, xsltPreComputeFunction, xsltTransformFunction,
    XSLT_FUNC_EXTENSION,
};
use crate::libxml2::abi::structs::{
    _xmlNode, _xsltStackElem, _xsltStylesheet, _xsltTransformContext,
};
use crate::libxml2::abi::types::xmlChar;
use crate::libxml2::abi::types::xmlElementType::{XML_DOCUMENT_NODE, XML_ELEMENT_NODE};
use crate::libxml2::xml::tree::get_prop;
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::XPathValue;
use crate::libxml2::xslt::compiler::is_xslt_element;
use crate::libxml2::xslt::transform::XSLT_STATE_STOPPED;
use crate::libxml2::xslt::variables::runtime;

/// The EXSLT Functions namespace URI.
pub const FUNC_NS: &str = "http://exslt.org/functions";

/// `exsltFuncFunctionData`: a function of a stylesheet.
struct Function {
    uri: String,
    name: String,
    /// The `xsl:param` elements it begins with.
    params: Vec<*mut _xmlNode>,
    /// The `func:function`. Its content is looked up when it runs: the
    /// compiler replaces an `xsl:text` by its text.
    inst: *mut _xmlNode,
}

impl Function {
    /// What follows the parameters.
    ///
    /// # Safety
    ///
    /// The stylesheet of the function is live.
    unsafe fn content(&self) -> *mut _xmlNode {
        // SAFETY: per the contract.
        unsafe {
            let mut content = (*self.inst).children;
            while !content.is_null() && (is_xslt_element(content, "param") || is_removed(content)) {
                content = (*content).next;
            }
            content
        }
    }
}

/// `exsltFuncData`: what a transformation keeps for its functions.
#[derive(Default)]
struct Run {
    /// The XPath recursion depth its body's expressions begin with.
    depth: u32,
    /// The value of the running function's `func:result`.
    result: Option<XPathValue>,
    /// A `func:result` failed: every function from here on does.
    error: bool,
}

thread_local! {
    /// The functions of each stylesheet, in document order.
    static FUNCTIONS: RefCell<HashMap<usize, Vec<Rc<Function>>>> = RefCell::new(HashMap::new());
    static RUNS: RefCell<HashMap<usize, Run>> = RefCell::new(HashMap::new());
}

/// Forgets what is kept for `owner`, a stylesheet or a transformation that
/// is freed.
pub(crate) fn forget(owner: *const c_void) {
    // The thread's data may be gone when a process ends.
    let _ = FUNCTIONS.try_with(|f| f.borrow_mut().remove(&(owner as usize)));
    let _ = RUNS.try_with(|r| r.borrow_mut().remove(&(owner as usize)));
}

fn with_run<R>(tctxt: *mut _xsltTransformContext, f: impl FnOnce(&mut Run) -> R) -> R {
    RUNS.with(|r| f(r.borrow_mut().entry(tctxt as usize).or_default()))
}

/// The text of a C string, or nothing for NULL.
///
/// # Safety
///
/// `s` is NULL or NUL-terminated.
unsafe fn text(s: *const xmlChar) -> Option<String> {
    // SAFETY: per the contract.
    (!s.is_null()).then(|| unsafe { CStr::from_ptr(s.cast()).to_string_lossy().into_owned() })
}

/// The value of an attribute without a namespace.
///
/// # Safety
///
/// `node` is a live element.
unsafe fn attribute(node: *mut _xmlNode, name: &CStr) -> Option<String> {
    // SAFETY: per the contract; get_prop allocates its result with malloc.
    unsafe {
        let value = get_prop(node, name.as_ptr().cast());
        let out = text(value);
        libc::free(value.cast::<c_void>());
        out
    }
}

/// `exsltFuncFunctionComp`: keeps the function of a top-level
/// `func:function`. Returns whether it is one of the stylesheet's; one
/// without a prefixed name, or with an unknown prefix, is reported and
/// ignored, and a second one of a name is an error of the stylesheet.
///
/// # Safety
///
/// `style` is the stylesheet being compiled and `inst` an element of it.
pub(crate) unsafe fn compile_function(style: *mut _xsltStylesheet, inst: *mut _xmlNode) -> bool {
    // SAFETY: per the contract; the nodes live as long as the stylesheet.
    unsafe {
        let qname = attribute(inst, c"name").unwrap_or_default();
        // xmlSplitQName2: a name that begins with a colon has no prefix.
        let Some((prefix, name)) = qname
            .split_once(':')
            .filter(|(p, n)| !p.is_empty() && !n.is_empty())
        else {
            generic_error("func:function: not a QName\n");
            return false;
        };
        let prefix_c = super::stack::c_string(prefix.as_bytes());
        let ns = crate::libxml2::xml::tree::search_ns((*inst).doc, inst, prefix_c.as_ptr());
        let uri = if ns.is_null() { None } else { text((*ns).href) };
        let Some(uri) = uri else {
            generic_error(&format!("func:function: undeclared prefix {prefix}\n"));
            return false;
        };
        let mut params = Vec::new();
        let mut content = (*inst).children;
        while !content.is_null() {
            if is_xslt_element(content, "param") {
                params.push(content);
            } else if !is_removed(content) {
                break;
            }
            content = (*content).next;
        }
        let function = Rc::new(Function {
            uri,
            name: name.to_string(),
            params,
            inst,
        });
        let known = FUNCTIONS.with(|f| {
            let mut f = f.borrow_mut();
            let functions = f.entry(style as usize).or_default();
            let known = functions
                .iter()
                .any(|f| f.name == function.name && f.uri == function.uri);
            if !known {
                functions.push(Rc::clone(&function));
            }
            known
        });
        if known {
            crate::libxml2::xslt::errors::transform_error_msg(
                ptr::null_mut(),
                style,
                inst,
                format!(
                    "Failed to register function {{{}}}{}\n",
                    function.uri, function.name
                )
                .as_bytes(),
            );
            (*style).errors += 1;
        }
        true
    }
}

/// Whether libxslt takes the node out of a stylesheet: everything but
/// elements and text.
///
/// # Safety
///
/// `node` is a live node.
unsafe fn is_removed(node: *mut _xmlNode) -> bool {
    use crate::libxml2::abi::types::xmlElementType::{XML_CDATA_SECTION_NODE, XML_TEXT_NODE};
    // SAFETY: per the contract.
    let kind = unsafe { (*node).type_ };
    ![XML_ELEMENT_NODE, XML_TEXT_NODE, XML_CDATA_SECTION_NODE]
        .iter()
        .any(|k| *k as c_int == kind)
}

/// `exsltFuncInit`: the functions of the transformation's stylesheet and
/// of the ones it imports, in import precedence.
///
/// # Safety
///
/// `tctxt` is a live transformation and `ctx` its XPath context.
pub(crate) unsafe fn register_stylesheet_functions(
    ctx: &mut XPathContext,
    tctxt: *mut _xsltTransformContext,
) {
    let mut seen = std::collections::HashSet::new();
    // SAFETY: per the contract.
    let mut style = unsafe { (*tctxt).style };
    while !style.is_null() {
        let owner = style as usize;
        let functions = FUNCTIONS.with(|f| f.borrow().get(&owner).cloned());
        for (i, function) in functions.unwrap_or_default().iter().enumerate() {
            let name = format!("{{{}}}{}", function.uri, function.name);
            if seen.insert(name.clone()) {
                ctx.register_function(&name, move |ctx, args| {
                    let function =
                        FUNCTIONS.with(|f| f.borrow().get(&owner).and_then(|f| f.get(i).cloned()));
                    match function {
                        // SAFETY: the stylesheet outlives its transformations.
                        Some(function) => unsafe { call(ctx, args, &function) },
                        None => Err(STACK_USAGE.to_string()),
                    }
                });
            }
        }
        // SAFETY: a stylesheet of the transformation.
        style = unsafe { crate::libxml2::abi::exports_xslt_apply::xsltNextImport(style) };
    }
}

/// What the XPath evaluation makes of a function that returned without
/// touching the value stack: a single argument is taken for the result.
fn untouched(args: &[XPathValue]) -> Result<XPathValue, String> {
    match args {
        [only] => Ok(only.clone()),
        _ => Err(STACK_USAGE.to_string()),
    }
}

/// `exsltFuncFunctionFunction`: a call.
///
/// # Safety
///
/// The function's stylesheet is live, as is the transformation of `ctx`.
unsafe fn call(
    ctx: &mut XPathContext,
    args: &[XPathValue],
    function: &Function,
) -> Result<XPathValue, String> {
    let tctxt = transform_context(ctx);
    if tctxt.is_null() {
        return Err(STACK_USAGE.to_string());
    }
    let full_name = format!("{{{}}}{}", function.uri, function.name);
    let outer_result = with_run(tctxt, |run| run.result.take());
    if args.len() > function.params.len() {
        generic_error(&format!("{full_name}: called with too many arguments\n"));
        return Err(silent());
    }
    // SAFETY: per the contract.
    if unsafe { function.content() }.is_null() && !function.params.is_empty() {
        generic_error("exsltFuncFunctionFunction: nargs != 0 and param == NULL\n");
        return untouched(args);
    }
    // SAFETY: per the contract; what the body changes is put back.
    unsafe {
        if (*tctxt).depth >= (*tctxt).maxTemplateDepth {
            transform_error(
                tctxt,
                ptr::null_mut(),
                &format!(
                    "exsltFuncFunctionFunction: Potentially infinite recursion detected in \
                     function {full_name}.\n"
                ),
            );
            (*tctxt).state = XSLT_STATE_STOPPED;
            return untouched(args);
        }
        let fake = crate::libxml2::abi::exports_tree::xmlNewDocNode(
            (*tctxt).output,
            ptr::null_mut(),
            c"fake".as_ptr().cast(),
            ptr::null(),
        );
        if fake.is_null() {
            return Err(STACK_USAGE.to_string());
        }
        (*tctxt).depth += 1;
        // libxml2 counts 5,000 levels through all the calls, xpath here
        // 1,000 in one expression: of what this one used a fifth goes on.
        let depth = ctx.recursion_depth;
        let begin = with_run(tctxt, |run| {
            let begin = run.depth;
            run.depth = begin + depth.saturating_sub(begin) / 5;
            ctx.recursion_depth = run.depth;
            begin
        });
        in_body(ctx, tctxt, || {
            run_body(tctxt, args, function, fake);
        });
        ctx.recursion_depth = depth;
        with_run(tctxt, |run| run.depth = begin);
        let (result, error) = with_run(tctxt, |run| {
            if run.error {
                (None, true)
            } else {
                (std::mem::replace(&mut run.result, outer_result), false)
            }
        });
        let wrote = !(*fake).children.is_null();
        // The text the body added last went with the element.
        (*tctxt).lasttext = ptr::null();
        crate::libxml2::abi::exports_xml2::xmlFreeNode(fake);
        (*tctxt).depth -= 1;
        if error {
            return Err(STACK_USAGE.to_string());
        }
        if wrote {
            generic_error(&format!(
                "{full_name}: cannot write to result tree while executing a function\n"
            ));
            return Err(STACK_USAGE.to_string());
        }
        Ok(result.unwrap_or_else(|| XPathValue::String(String::new())))
    }
}

/// Runs `body`, whose instructions evaluate expressions in the context
/// that is evaluating the call: they see its document, position and size
/// (a function called in a predicate has the predicate's), and it is as it
/// was afterwards.
///
/// # Safety
///
/// `tctxt` is a live transformation and `ctx` its XPath context.
unsafe fn in_body(ctx: &mut XPathContext, tctxt: *mut _xsltTransformContext, body: impl FnOnce()) {
    // SAFETY: per the contract.
    unsafe {
        let xpath = (*tctxt).xpathCtxt;
        let outer = (
            (*xpath).node,
            (*xpath).doc,
            (*xpath).contextSize,
            (*xpath).proximityPosition,
        );
        (*xpath).doc = ctx.document;
        (*xpath).contextSize = ctx.context_size;
        (*xpath).proximityPosition = ctx.proximity_position;
        let state = (
            ctx.document,
            ctx.context_node,
            ctx.context_position,
            ctx.context_size,
            ctx.proximity_position,
            ctx.recursion_depth,
        );
        let list = std::mem::take(&mut ctx.context_list);
        let namespaces = ctx.namespaces.clone();
        // The caller's expression is one level deeper in C, which sorts
        // its result.
        ctx.recursion_depth += 1;
        let inst = (*tctxt).inst;
        let node = (*tctxt).node;
        body();
        (*tctxt).inst = inst;
        (*tctxt).node = node;
        ctx.namespaces = namespaces;
        ctx.context_list = list;
        (
            ctx.document,
            ctx.context_node,
            ctx.context_position,
            ctx.context_size,
            ctx.proximity_position,
            ctx.recursion_depth,
        ) = state;
        (
            (*xpath).node,
            (*xpath).doc,
            (*xpath).contextSize,
            (*xpath).proximityPosition,
        ) = outer;
    }
}

/// The parameters and the body of a call, writing to `fake`.
///
/// # Safety
///
/// As for [`call`].
unsafe fn run_body(
    tctxt: *mut _xsltTransformContext,
    args: &[XPathValue],
    function: &Function,
    fake: *mut _xmlNode,
) {
    // SAFETY: per the contract; the parameters are on the stack only until
    // it is popped, and freed after.
    unsafe {
        let base = (*tctxt).varsNr;
        // The default of a parameter is evaluated even if there is an
        // argument, where the call is: it sees the caller's variables and
        // the parameters before it.
        let mut params: Vec<*mut _xsltStackElem> = Vec::with_capacity(function.params.len());
        for (i, node) in function.params.iter().enumerate() {
            let param = crate::libxml2::xslt::transform::evaluate_function_param(tctxt, *node);
            if param.is_null() {
                continue;
            }
            if let Some(arg) = args.get(i) {
                if !(*param).value.is_null() {
                    crate::libxml2::abi::exports_xml2::xmlXPathFreeObject((*param).value);
                }
                (*param).value =
                    crate::libxml2::abi::exports_xml2::xpath_to_object_pub(arg.clone());
                (*param).computed = 1;
            }
            runtime::local_variable_push(tctxt, param, -1);
            params.push(param);
        }
        let outer_base = (*tctxt).varsBase;
        let insert = (*tctxt).insert;
        (*tctxt).varsBase = base;
        (*tctxt).insert = fake;
        crate::libxml2::xslt::transform::execute_content(tctxt, function.content());
        runtime::local_variable_pop(tctxt, base, -2);
        (*tctxt).insert = insert;
        (*tctxt).varsBase = outer_base;
        for param in params {
            crate::libxml2::xslt::variables::xsltFreeStackElem(param);
        }
    }
}

/// `exsltFuncResultPreComp`: a compiled `func:result`.
#[repr(C)]
struct ResultComp {
    base: _xsltElemPreComp,
    /// Whether it has a `select` that is an expression.
    has_select: bool,
}

/// `exsltFuncResultComp`: only `xsl:fallback` may follow a `func:result`,
/// and it has to be in a `func:function`, not in another `func:result` or
/// a variable.
///
/// # Safety
///
/// `style` is the stylesheet being compiled and `inst` an element of it.
unsafe fn compile_result(
    style: *mut _xsltStylesheet,
    inst: *mut _xmlNode,
    function: Option<xsltTransformFunction>,
) -> *mut c_void {
    let fail = |msg: &str| {
        generic_error(msg);
        // SAFETY: per the contract.
        unsafe { (*style).errors += 1 };
        ptr::null_mut()
    };
    // SAFETY: per the contract.
    unsafe {
        let mut test = (*inst).next;
        while !test.is_null() {
            if (*test).type_ == XML_ELEMENT_NODE as c_int && !is_xslt_element(test, "fallback") {
                return fail(
                    "exsltFuncResultElem: only xsl:fallback is allowed to follow func:result\n",
                );
            }
            test = (*test).next;
        }
        let mut test = (*inst).parent;
        while !test.is_null() {
            if (*test).type_ == XML_DOCUMENT_NODE as c_int || is_xslt_element(test, "stylesheet") {
                return fail("func:result element not a descendant of a func:function\n");
            }
            if !(*test).ns.is_null() && text((*(*test).ns).href).as_deref() == Some(FUNC_NS) {
                match text((*test).name).as_deref() {
                    Some("function") => break,
                    Some("result") => {
                        return fail(
                            "func:result element not allowed within another func:result element\n",
                        );
                    }
                    _ => {}
                }
            }
            if is_xslt_element(test, "variable") || is_xslt_element(test, "param") {
                return fail("func:result element not allowed within a variable binding element\n");
            }
            test = (*test).parent;
        }
        let comp = libc::calloc(1, size_of::<ResultComp>()).cast::<ResultComp>();
        if comp.is_null() {
            return fail("exsltFuncResultComp : malloc failed\n");
        }
        // xsltInitElemPreComp: the stylesheet frees it.
        (*comp).base.type_ = XSLT_FUNC_EXTENSION;
        (*comp).base.func = function;
        (*comp).base.inst = inst;
        (*comp).base.free = Some(free_result as xsltElemPreCompDeallocator);
        (*comp).base.next = (*style).preComps.cast();
        (*style).preComps = comp.cast();
        if let Some(select) = attribute(inst, c"select") {
            match crate::libxml2::xml::xpath::compile_result(&select) {
                Ok(_) => (*comp).has_select = true,
                Err(e) => crate::libxml2::xslt::compiler::report_xpath_parse_error(&e),
            }
        }
        comp.cast()
    }
}

/// `exsltFreeFuncResultPreComp`.
///
/// # Safety
///
/// `comp` was made by [`compile_result`].
unsafe fn free_result(comp: *mut c_void) {
    // SAFETY: per the contract.
    unsafe { libc::free(comp) };
}

/// `exsltFuncResultElem`: the value of the running function, by `select`
/// or as the fragment of the content; one a call.
///
/// # Safety
///
/// `tctxt` is a live transformation running `inst`, which `comp` was
/// compiled from.
unsafe fn run_result(
    tctxt: *mut _xsltTransformContext,
    _node: *mut _xmlNode,
    inst: *mut _xmlNode,
    comp: *mut c_void,
) {
    let fail = |msg: &str| {
        generic_error(msg);
        with_run(tctxt, |run| run.error = true);
    };
    if with_run(tctxt, |run| run.result.is_some()) {
        fail("func:result already instanciated\n");
        return;
    }
    // SAFETY: per the contract; an object is ours until it is freed.
    unsafe {
        let has_select = !comp.is_null() && (*comp.cast::<ResultComp>()).has_select;
        let value = if has_select {
            if !(*inst).children.is_null() {
                fail("func:result content must be empty if the function has a select attribute\n");
                return;
            }
            let select = get_prop(inst, c"select".as_ptr().cast());
            let object = crate::libxml2::xslt::transform::eval_xpath(tctxt, select);
            libc::free(select.cast::<c_void>());
            if object.is_null() {
                generic_error("exsltFuncResultElem: ret == NULL\n");
                return;
            }
            object
        } else if (*inst).children.is_null() {
            with_run(tctxt, |run| {
                run.result = Some(XPathValue::String(String::new()));
            });
            return;
        } else {
            let object =
                crate::libxml2::xslt::transform::eval_content_fragment(tctxt, (*inst).children);
            if object.is_null() {
                fail("exsltFuncResultElem: ret == NULL\n");
                return;
            }
            object
        };
        let result = crate::libxml2::abi::exports_xml2::object_to_xpathvalue_pub(value);
        crate::libxml2::abi::exports_xml2::xmlXPathFreeObject(value);
        with_run(tctxt, |run| run.result = Some(result));
    }
}

/// `exsltFuncRegister`: the element `func:result`. `func:function` is a
/// top-level element, which the compiler hands to [`compile_function`].
pub fn register_all() {
    // SAFETY: both strings are NUL-terminated literals and the functions
    // have the C signatures the registry stores.
    unsafe {
        crate::libxml2::abi::exports_xslt_ext::xsltRegisterExtModuleElement(
            c"result".as_ptr().cast(),
            c"http://exslt.org/functions".as_ptr().cast(),
            Some(compile_result as xsltPreComputeFunction),
            Some(run_result as xsltTransformFunction),
        );
    }
}
