// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! EXSLT's functions beside what php8.5's XSLTProcessor gives for them.
//!
//! A case of a table is a line with an XPath expression, or with the
//! content of a stylesheet when it starts with `<`; the line `  = RESULT`
//! after it holds what transformToXml returned, and each line `    ! TEXT`
//! a warning, without libxslt's "runtime error: ..." lines, which name a
//! file. A line break inside one of them is written `\n`.

use super::register_all;
use crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc;
use crate::libxml2::xslt::errors::capture_messages;
use crate::libxml2::xslt::php_run::{run_with, Want};
use crate::libxml2::xslt::transform::variables_tests::{keep, php_lines};
use std::fmt::Write;
use std::ptr;

const NAMESPACES: &[(&str, &str)] = &[
    ("xsl", "http://www.w3.org/1999/XSL/Transform"),
    ("exsl", super::EXSLT_NS_COMMON),
    ("math", super::EXSLT_NS_MATH),
    ("set", super::EXSLT_NS_SETS),
    ("str", super::EXSLT_NS_STRINGS),
    ("date", super::EXSLT_NS_DATES),
    ("dyn", super::EXSLT_NS_DYNAMIC),
    ("func", super::EXSLT_NS_FUNCTIONS),
    ("crypto", super::EXSLT_NS_CRYPTO),
    ("saxon", super::EXSLT_NS_SAXON),
    ("libxslt", "http://xmlsoft.org/XSLT/namespace"),
    ("xt", "http://www.jclark.com/xt"),
    ("my", "urn:my"),
];

const SOURCE: &str = "<r xmlns:n='urn:n'><v>3</v><v>10</v><v>-2</v><v>10</v><v>2.5</v>\
    <s>b</s><s>a</s><s>b</s><bad>x</bad><e/><n:q a='1'>1<k>2</k></n:q>\
    <mix><i>1</i><i>x</i></mix><inf>1e400</inf>\
    <dur>P1D</dur><dur>PT12H</dur><dur>-P2D</dur><mdur>P1M</mdur></r>";

/// The stylesheet of one case.
fn sheet(case: &str) -> String {
    let body = if case.starts_with('<') {
        case.replace("\\n", "\n")
    } else {
        let expr = case
            .replace("\\n", "\n")
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#039;");
        format!(
            "<xsl:template match='/r'><xsl:variable name='v' select=\"{expr}\"/>\
             <o><xsl:value-of select='exsl:object-type($v)'/>: <xsl:copy-of select='$v'/></o>\
             </xsl:template>"
        )
    };
    let mut head = String::new();
    let mut prefixes = Vec::new();
    for &(prefix, uri) in NAMESPACES {
        let _ = write!(head, " xmlns:{prefix}='{uri}'");
        prefixes.push(prefix);
    }
    if body.starts_with("<xsl:stylesheet") {
        return body.replace("NS>", &format!("{head}>"));
    }
    format!(
        "<xsl:stylesheet version='1.0'{head} extension-element-prefixes='func' \
         exclude-result-prefixes='{}'>\
         <xsl:output omit-xml-declaration='yes'/>{body}</xsl:stylesheet>",
        prefixes[1..].join(" ")
    )
}

/// What a case gives here, in the form of the tables.
fn ours(case: &str) -> String {
    // SAFETY: the handler is a function of this crate and is removed
    // before the messages are looked at.
    let (got, said) = capture_messages(|| unsafe {
        xmlSetStructuredErrorFunc(ptr::null_mut(), Some(keep));
        let got = run_with(&sheet(case), SOURCE, None, true);
        xmlSetStructuredErrorFunc(ptr::null_mut(), None);
        got
    });
    let mut text = match got {
        Want::Import => "  = no stylesheet\n".to_owned(),
        Want::Fail => "  = false\n".to_owned(),
        Want::Out(text) => format!("  = {}\n", text.trim().replace('\n', "\\n")),
    };
    for line in php_lines(&said).iter().filter(|l| !l.trim().is_empty()) {
        let _ = writeln!(text, "    ! {}", line.replace('\n', "\\n"));
    }
    text
}

/// Runs every case of a table and fails with all that differ.
fn check(table: &str) {
    register_all();
    let mut wrong = String::new();
    let mut lines = table.lines().peekable();
    while let Some(case) = lines.next() {
        let mut want = String::new();
        while let Some(line) = lines.next_if(|l| l.starts_with("  ")) {
            want.push_str(line);
            want.push('\n');
        }
        let got = ours(case);
        if got != want {
            let _ = write!(wrong, "{case}\n php8.5:\n{want} ours:\n{got}");
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// `=`, `!=` and the four orders over every pair of types.
#[test]
fn compare_as_php85() {
    check(include_str!("compare.txt"));
}

#[test]
fn common_as_php85() {
    check(include_str!("common.txt"));
}

#[test]
fn math_as_php85() {
    check(include_str!("math.txt"));
}

#[test]
fn sets_as_php85() {
    check(include_str!("sets.txt"));
}

#[test]
fn strings_as_php85() {
    check(include_str!("strings.txt"));
}

#[test]
fn dates_as_php85() {
    check(include_str!("dates.txt"));
}

#[test]
fn dynamic_as_php85() {
    check(include_str!("dynamic.txt"));
}

#[test]
fn saxon_as_php85() {
    check(include_str!("saxon.txt"));
}

#[test]
fn crypto_as_php85() {
    check(include_str!("crypto.txt"));
}

#[test]
fn functions_as_php85() {
    check(include_str!("functions.txt"));
}

/// `document()` and `generate-id()`.
#[test]
fn documents_as_php85() {
    check(include_str!("documents.txt"));
}

/// What libxslt says of instructions that are wrong or in the wrong place.
#[test]
fn instructions_as_php85() {
    check(include_str!("instructions.txt"));
}

/// A function that never ends is stopped at `maxTemplateDepth`, not by the
/// stack (a debug build's frames are large).
#[test]
fn endless_functions_as_php85() {
    let case = "<func:function name='my:d'><xsl:param name='n'/>\
                <func:result select='my:d(1)'/></func:function>\
                <xsl:template match='/r'><o><xsl:value-of select='my:d(1)'/></o></xsl:template>";
    let said = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            register_all();
            ours(case)
        })
        .expect("a thread")
        .join()
        .expect("no panic");
    assert_eq!(
        said,
        "  = false\n    ! exsltFuncFunctionFunction: Potentially infinite recursion detected \
         in function {urn:my}d.\n"
    );
}
