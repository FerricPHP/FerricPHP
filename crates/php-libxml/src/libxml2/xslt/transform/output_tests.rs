// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! xsl:output's method and DOCTYPE as libxslt 1.1.39 has them: the
//! settings of the first stylesheet in import order that has each; a
//! method other than xml, html and text is a warning and stays unset, and
//! a method with a prefix fails the transformation unless it is
//! html, xml or text, whose result then cannot be saved; html output is an
//! HTML document, with the DOCTYPE the doctype attributes or the version
//! give; with no method, a result whose root is an html element in no
//! namespace is HTML; XML output gets the DOCTYPE first, named after the
//! root; bad values of standalone, indent and omit-xml-declaration fail
//! the import, naming the value.

use core::ptr;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int};

use crate::libxml2::abi::exports_xml2::{xmlReadMemory, xmlSetStructuredErrorFunc};
use crate::libxml2::abi::structs::_xmlDoc;
use crate::libxml2::abi::types::xmlElementType::{XML_DOCUMENT_NODE, XML_HTML_DOCUMENT_NODE};
use crate::libxml2::xml::tree::free_doc;
use crate::libxml2::xslt::errors::capture_messages;
use crate::libxml2::xslt::php_run::{run_with, Want};
use crate::libxml2::xslt::stylesheet::{xsltFreeStylesheet, xsltParseStylesheetDoc};
use crate::libxml2::xslt::transform::variables_tests::{keep, php_lines};
use crate::libxml2::xslt::transform::xsltApplyStylesheet;

include!("output_table.rs");

#[test]
fn output_methods_as_php85() {
    let dir = std::env::temp_dir().join(format!("php-libxml-output-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    for (file, text) in OUTPUT_FILES {
        std::fs::write(dir.join(file), text).expect("write a stylesheet");
    }
    let main = dir.join("main.xsl");
    let url = main.to_str().expect("utf-8 path");
    for (name, src, xsl, want, messages) in OUTPUTS {
        // SAFETY: run_with makes and frees everything it uses; the
        // handler is removed before the next case.
        let (got, said) = capture_messages(|| unsafe {
            xmlSetStructuredErrorFunc(ptr::null_mut(), Some(keep));
            let got = run_with(xsl, src, Some(url), true);
            xmlSetStructuredErrorFunc(ptr::null_mut(), None);
            got
        });
        assert_eq!(&got, want, "{name}");
        assert_eq!(php_lines(&said), *messages, "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What transformToDoc's result shows of a document: HTML or not, its
/// version, encoding and standalone, and its DOCTYPE's name and
/// identifiers.
#[derive(Debug, PartialEq)]
struct Shape {
    html: bool,
    version: Option<String>,
    encoding: Option<String>,
    standalone: c_int,
    doctype: Option<(String, Option<String>, Option<String>)>,
}

/// An owned copy of a C string, or None for NULL.
///
/// # SAFETY
///
/// - `s` must be NULL or a NUL-terminated string.
unsafe fn owned(s: *const u8) -> Option<String> {
    if s.is_null() {
        None
    } else {
        Some(
            CStr::from_ptr(s.cast::<c_char>())
                .to_string_lossy()
                .into_owned(),
        )
    }
}

/// The shape of the result of `xsl` over `<r/>`.
fn shape(xsl: &str) -> Shape {
    let read = |s: &str| {
        // SAFETY: the buffer and its length come from one &str.
        unsafe {
            xmlReadMemory(
                s.as_ptr().cast::<c_char>(),
                c_int::try_from(s.len()).unwrap_or(c_int::MAX),
                ptr::null(),
                ptr::null(),
                0,
            )
        }
    };
    let sdoc = read(xsl);
    assert!(!sdoc.is_null());
    // SAFETY: each pointer comes from the call before it, and everything
    // made is freed before return.
    unsafe {
        let style = xsltParseStylesheetDoc(sdoc);
        assert!(!style.is_null());
        let doc = read("<r/>");
        let res: *mut _xmlDoc = xsltApplyStylesheet(style, doc, ptr::null_mut());
        assert!(!res.is_null());
        let dtd = (*res).intSubset;
        let got = Shape {
            html: (*res).type_ == XML_HTML_DOCUMENT_NODE as c_int,
            version: owned((*res).version),
            encoding: owned((*res).encoding),
            standalone: (*res).standalone,
            doctype: if dtd.is_null() {
                None
            } else {
                Some((
                    owned((*dtd).name).unwrap_or_default(),
                    owned((*dtd).ExternalID),
                    owned((*dtd).SystemID),
                ))
            },
        };
        assert!(
            (*res).type_ == XML_HTML_DOCUMENT_NODE as c_int
                || (*res).type_ == XML_DOCUMENT_NODE as c_int
        );
        free_doc(res);
        free_doc(doc);
        xsltFreeStylesheet(style);
        got
    }
}

/// The result documents php8.5's transformToDoc gives: an HTML document
/// with no version and standalone set for the html method, an XML one
/// whose type alone changes for an html root.
#[test]
fn result_documents_as_php85() {
    let st = |out: &str, body: &str| {
        format!("<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">{out}<xsl:template match=\"/\">{body}</xsl:template></xsl:stylesheet>")
    };
    let html = "<html><body><br/><p>a&lt;b</p></body></html>";
    let s = |v: &str| Some(v.to_owned());
    let cases = [
        (
            st("<xsl:output method=\"html\"/>", html),
            Shape {
                html: true,
                version: None,
                encoding: None,
                standalone: 1,
                doctype: None,
            },
        ),
        (
            st("<xsl:output method=\"html\" version=\"1.0\"/>", html),
            Shape {
                html: true,
                version: None,
                encoding: None,
                standalone: 1,
                doctype: Some((
                    "html".to_owned(),
                    s("-//W3C//DTD HTML 4.0 Transitional//EN"),
                    s("http://www.w3.org/TR/REC-html40/loose.dtd"),
                )),
            },
        ),
        (
            st("<xsl:output method=\"html\" version=\"4.0\"/>", html),
            Shape {
                html: true,
                version: None,
                encoding: None,
                standalone: 1,
                doctype: Some((
                    "html".to_owned(),
                    s("-//W3C//DTD HTML 4.01 Transitional//EN"),
                    s("http://www.w3.org/TR/html4/loose.dtd"),
                )),
            },
        ),
        (
            st("", html),
            Shape {
                html: true,
                version: s("1.0"),
                encoding: None,
                standalone: -1,
                doctype: None,
            },
        ),
        (
            st(
                "<xsl:output doctype-system=\"s.dtd\" encoding=\"ISO-8859-1\"/>",
                "<o/>",
            ),
            Shape {
                html: false,
                version: s("1.0"),
                encoding: s("ISO-8859-1"),
                standalone: -1,
                doctype: Some(("o".to_owned(), None, s("s.dtd"))),
            },
        ),
        (
            st("<xsl:output method=\"text\"/>", "<o>t</o>"),
            Shape {
                html: false,
                version: s("1.0"),
                encoding: None,
                standalone: -1,
                doctype: None,
            },
        ),
    ];
    for (xsl, want) in cases {
        assert_eq!(shape(&xsl), want, "{xsl}");
    }
}
