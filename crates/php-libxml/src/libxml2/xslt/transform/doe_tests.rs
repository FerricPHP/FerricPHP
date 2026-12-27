// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! disable-output-escaping and the text of the result tree as libxslt
//! 1.1.39 has them: xsl:text gives way to its children, its text marked
//! unescaped under `disable-output-escaping="yes"`, its CDATA sections
//! not, and xsl:value-of copies its string so; a value other than yes or
//! no is a warning (twice for xsl:text); a child of xsl:text other than
//! text, CDATA or a comment fails the import; the instructions whose
//! select or test is mandatory fail it without one; text joins the text
//! node before it when both escape alike.

use core::ptr;
use std::ffi::CStr;
use std::os::raw::{c_char, c_int};

use crate::libxml2::abi::exports_xml2::{xmlReadMemory, xmlSetStructuredErrorFunc};
use crate::libxml2::abi::structs::_xmlDoc;
use crate::libxml2::xml::tree::{doc_get_root_element, free_doc};
use crate::libxml2::xslt::errors::capture_messages;
use crate::libxml2::xslt::php_run::{run_with, Want};
use crate::libxml2::xslt::stylesheet::{xsltFreeStylesheet, xsltParseStylesheetDoc};
use crate::libxml2::xslt::transform::variables_tests::{keep, php_lines};
use crate::libxml2::xslt::transform::xsltApplyStylesheet;

include!("doe_table.rs");

#[test]
fn disable_output_escaping_as_php85() {
    for (name, src, xsl, want, messages) in DOE {
        // SAFETY: run_with makes and frees everything it uses; the
        // handler is removed before the next case.
        let (got, said) = capture_messages(|| unsafe {
            xmlSetStructuredErrorFunc(ptr::null_mut(), Some(keep));
            let got = run_with(xsl, src, None, true);
            xmlSetStructuredErrorFunc(ptr::null_mut(), None);
            got
        });
        assert_eq!(&got, want, "{name}");
        assert_eq!(php_lines(&said), *messages, "{name}");
    }
}

/// The children of the result's root element as php8.5's transformToDoc
/// shows them: node type and value, joined by " | ".
fn root_children(body: &str) -> String {
    let xsl = format!(
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:template match=\"/\">{body}</xsl:template></xsl:stylesheet>"
    );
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
    let sdoc = read(&xsl);
    assert!(!sdoc.is_null());
    // SAFETY: each pointer comes from the call before it, and everything
    // made is freed before return.
    unsafe {
        let style = xsltParseStylesheetDoc(sdoc);
        assert!(!style.is_null(), "{body}");
        let doc = read("<r a=\"A\"><t>T</t></r>");
        let res: *mut _xmlDoc = xsltApplyStylesheet(style, doc, ptr::null_mut());
        assert!(!res.is_null(), "{body}");
        let root = doc_get_root_element(res);
        assert!(!root.is_null(), "{body}");
        let mut kids = Vec::new();
        let mut cur = (*root).children;
        while !cur.is_null() {
            let content = if (*cur).content.is_null() {
                String::new()
            } else {
                CStr::from_ptr((*cur).content.cast::<c_char>())
                    .to_string_lossy()
                    .into_owned()
            };
            kids.push(format!("{}:{content}", (*cur).type_));
            cur = (*cur).next;
        }
        free_doc(res);
        free_doc(doc);
        xsltFreeStylesheet(style);
        kids.join(" | ")
    }
}

/// The text nodes of php8.5's result trees: xsltCopyText and
/// xsltCopyTextString join text to a last text node that escapes alike,
/// and xmlAddChild joins the copy of a CDATA section to it.
#[test]
fn result_text_nodes_as_php85() {
    let doe = |t: &str| format!("<xsl:text disable-output-escaping=\"yes\">{t}</xsl:text>");
    let cases = [
        (
            "<o>a<xsl:value-of select=\"'b'\"/><xsl:text>c</xsl:text></o>".to_owned(),
            "3:abc",
        ),
        (
            "<o>a<xsl:copy-of select=\"r/t/text()\"/>b</o>".to_owned(),
            "3:aTb",
        ),
        (format!("<o>a{}b</o>", doe("&lt;")), "3:a | 3:< | 3:b"),
        (
            "<o>a<xsl:comment>c</xsl:comment>b</o>".to_owned(),
            "3:a | 8:c | 3:b",
        ),
        (
            "<xsl:variable name=\"v\">a<xsl:value-of select=\"'b'\"/></xsl:variable><o><xsl:copy-of select=\"$v\"/>c</o>".to_owned(),
            "3:abc",
        ),
        (
            "<o>x<xsl:apply-templates select=\"r/t\"/>y</o>".to_owned(),
            "3:xTy",
        ),
        (
            "<xsl:element name=\"o\">a<xsl:value-of select=\"1\"/></xsl:element>".to_owned(),
            "3:a1",
        ),
        ("<o>a<xsl:number value=\"3\"/></o>".to_owned(), "3:a3"),
        ("<o>a<![CDATA[<b>]]>c</o>".to_owned(), "3:a<b>c"),
        (
            format!("<o>{}z</o>", doe("&lt;<![CDATA[<]]>")),
            "3:< | 3:<z",
        ),
        (
            "<o><xsl:value-of select=\"r/t\" disable-output-escaping=\"yes\"/><xsl:value-of select=\"r/t\" disable-output-escaping=\"yes\"/>x</o>".to_owned(),
            "3:TT | 3:x",
        ),
        ("<o><xsl:text>a<!--c-->b</xsl:text></o>".to_owned(), "3:ab"),
        (
            "<o>a<xsl:apply-templates select=\"r/@a\"/></o>".to_owned(),
            "3:aA",
        ),
    ];
    for (body, want) in cases {
        assert_eq!(root_children(&body), want, "{body}");
    }
}
