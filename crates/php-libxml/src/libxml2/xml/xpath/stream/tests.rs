// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! DOMXPath::query as php8.5 answers it with libxml2 2.9.14's streamed
//! XPath: the context node's in-scope namespaces in the context, as
//! DOMXPath puts them there; the strings only the pattern grammar takes
//! (`a|`, `/é`), `.//.` without the context node, names out of ASCII,
//! 2.9.14's location paths (`/ /r`, `///r`) and spaced QNames (`p :i`),
//! and what both compilers reject. With them, the messages of a variable
//! not defined.

use core::ffi::c_int;
use core::ptr;
use std::ffi::{CStr, CString};

use crate::libxml2::abi::allocator::xmlFreeImpl;
use crate::libxml2::abi::exports_xml2::{
    xmlFreeDoc, xmlGetNsList, xmlReadMemory, xmlSetStructuredErrorFunc, xmlXPathEvalExpression,
    xmlXPathFreeContext, xmlXPathFreeObject, xmlXPathNewContext,
};
use crate::libxml2::abi::structs::{_xmlError, _xmlNode, _xmlNodeSet};
use crate::libxml2::abi::types::xmlElementType::{
    XML_COMMENT_NODE, XML_DOCUMENT_NODE, XML_ELEMENT_NODE, XML_PI_NODE, XML_TEXT_NODE,
};
use crate::libxml2::xslt::errors::{capture_messages, captured};

include!("table.rs");

/// DOMNode::$nodeName.
unsafe fn node_name(node: *mut _xmlNode) -> String {
    let t = (*node).type_;
    let name = || {
        if (*node).name.is_null() {
            String::new()
        } else {
            CStr::from_ptr((*node).name.cast())
                .to_string_lossy()
                .into_owned()
        }
    };
    if t == XML_ELEMENT_NODE as c_int {
        let ns = (*node).ns;
        if !ns.is_null() && !(*ns).prefix.is_null() {
            let prefix = CStr::from_ptr((*ns).prefix.cast()).to_string_lossy();
            return format!("{prefix}:{}", name());
        }
        name()
    } else if t == XML_TEXT_NODE as c_int {
        "#text".into()
    } else if t == XML_COMMENT_NODE as c_int {
        "#comment".into()
    } else if t == XML_PI_NODE as c_int {
        name()
    } else if t == XML_DOCUMENT_NODE as c_int {
        "#document".into()
    } else {
        format!("type {t}")
    }
}

#[test]
fn queries_as_php85() {
    unsafe {
        let doc = xmlReadMemory(
            DOC.as_ptr().cast(),
            c_int::try_from(DOC.len()).unwrap(),
            ptr::null(),
            ptr::null(),
            0,
        );
        assert!(!doc.is_null());
        let ctxt = xmlXPathNewContext(doc);
        assert!(!ctxt.is_null());
        let mut failures = Vec::new();
        for &(expr, path, want) in CASES {
            let mut node = doc.cast::<_xmlNode>();
            for &k in path {
                node = (*node).children;
                for _ in 0..k {
                    node = (*node).next;
                }
            }
            // DOMXPath registers the context node's namespaces.
            let ns = xmlGetNsList(doc, node);
            let mut count = 0;
            while !ns.is_null() && !(*ns.add(count)).is_null() {
                count += 1;
            }
            (*ctxt).node = node;
            (*ctxt).namespaces = ns;
            (*ctxt).nsNr = c_int::try_from(count).unwrap();
            let source = CString::new(expr).unwrap();
            let obj = xmlXPathEvalExpression(source.as_ptr().cast(), ctxt);
            let got = if obj.is_null() {
                "ERR".to_owned()
            } else {
                let set = (*obj).nodesetval.cast::<_xmlNodeSet>();
                let mut names = Vec::new();
                if !set.is_null() {
                    for i in 0..usize::try_from((*set).nodeNr).unwrap() {
                        names.push(node_name(*(*set).nodeTab.add(i)));
                    }
                }
                xmlXPathFreeObject(obj);
                names.join(",")
            };
            (*ctxt).namespaces = ptr::null_mut();
            (*ctxt).nsNr = 0;
            if !ns.is_null() {
                xmlFreeImpl(ns.cast());
            }
            if got != want {
                failures.push(format!(
                    "{expr:?} at {path:?}: got {got:?}, php8.5 {want:?}"
                ));
            }
        }
        xmlXPathFreeContext(ctxt);
        xmlFreeDoc(doc);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// The structured handler DOMXPath runs under, here keeping each message
/// with the generic ones, in order.
///
/// # Safety
///
/// `error` is NULL or a live error record.
unsafe extern "C" fn keep(_: *mut core::ffi::c_void, error: *const _xmlError) {
    if !error.is_null() && !(*error).message.is_null() {
        captured(CStr::from_ptr((*error).message).to_bytes());
    }
}

/// php8.5's DOMXPath::query and evaluate over `<r/>` with no variables:
/// each fails, with these messages.
const VARIABLE_CASES: &[(&str, &[&str])] = &[
    ("$nope", &["Undefined variable"]),
    (
        "$a:nope",
        &["xmlXPathCompOpEval: variable nope bound to undefined prefix a"],
    ),
    ("count($nope)", &["Undefined variable"]),
    ("//r[$nope]", &["Undefined variable"]),
];

#[test]
fn undefined_variables_as_php85() {
    unsafe {
        let doc = xmlReadMemory(c"<r/>".as_ptr(), 4, ptr::null(), ptr::null(), 0);
        assert!(!doc.is_null());
        let ctxt = xmlXPathNewContext(doc);
        assert!(!ctxt.is_null());
        for &(expr, want) in VARIABLE_CASES {
            let source = CString::new(expr).unwrap();
            let (obj, said) = capture_messages(|| {
                xmlSetStructuredErrorFunc(ptr::null_mut(), Some(keep));
                let obj = xmlXPathEvalExpression(source.as_ptr().cast(), ctxt);
                xmlSetStructuredErrorFunc(ptr::null_mut(), None);
                obj
            });
            let failed = obj.is_null();
            if !failed {
                xmlXPathFreeObject(obj);
            }
            assert!(failed, "{expr}");
            let said: Vec<&str> = said
                .iter()
                .map(|m| m.strip_suffix('\n').unwrap_or(m))
                .collect();
            assert_eq!(said, want, "{expr}");
        }
        xmlXPathFreeContext(ctxt);
        xmlFreeDoc(doc);
    }
}
