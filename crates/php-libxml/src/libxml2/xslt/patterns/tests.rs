// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! Tests of the pattern compiler and matcher: the compiled steps and
//! default priorities, and template selection, with php8.5's results.

use super::*;
use crate::libxml2::xslt::errors::capture_messages;
use crate::libxml2::xslt::php_run::{run, run_at, Want};

/// The alternatives of `pattern` compiled against `<r xmlns:p="urn:p"/>`:
/// each one's ops and priority, or None when it does not compile.
fn compiled(pattern: &str) -> Option<Vec<(Vec<Op>, f32)>> {
    // SAFETY: the document and the list are made and freed here.
    unsafe {
        let src = "<r xmlns:p=\"urn:p\"/>";
        let doc = crate::libxml2::abi::exports_xml2::xmlReadMemory(
            src.as_ptr().cast(),
            c_int::try_from(src.len()).unwrap_or(0),
            ptr::null(),
            ptr::null(),
            0,
        );
        assert!(!doc.is_null());
        let root = crate::libxml2::xml::tree::doc_get_root_element(doc);
        let text = xstr(pattern.as_bytes());
        let comp = compile_pattern_internal(text.as_ptr(), doc, root, ptr::null_mut(), true);
        let mut out = Vec::new();
        let mut cur = comp;
        while !cur.is_null() {
            out.push(((*cur).steps.iter().map(|s| s.op).collect(), (*cur).priority));
            cur = (*cur).next;
        }
        xsltFreeCompMatchList(comp);
        crate::libxml2::xml::tree::free_doc(doc);
        (!comp.is_null()).then_some(out)
    }
}

#[test]
/// The steps come out reversed, ending in END, each predicate after the
/// test it filters; the priorities are XSLT 1.0 §5.5's as pattern.c
/// assigns them.
fn compiles_steps_and_priorities_as_pattern_c() {
    use Op::*;
    let cases: &[(&str, &[(&[Op], f32)])] = &[
        ("a", &[(&[Elem, End], 0.0)]),
        ("p:a", &[(&[Elem, End], 0.0)]),
        ("p:*", &[(&[Ns, End], -0.25)]),
        ("*", &[(&[All, End], -0.5)]),
        ("@*", &[(&[Attr, End], -0.5)]),
        ("@p:*", &[(&[Attr, End], -0.25)]),
        ("@a", &[(&[Attr, End], 0.0)]),
        ("node()", &[(&[Node, End], -0.5)]),
        ("text()", &[(&[Text, End], -0.5)]),
        ("comment()", &[(&[Comment, End], -0.5)]),
        ("processing-instruction()", &[(&[Pi, End], -0.5)]),
        ("processing-instruction('x')", &[(&[Pi, End], 0.0)]),
        ("/", &[(&[Root, End], 0.5)]),
        ("/a", &[(&[Elem, Parent, Root, End], 0.5)]),
        ("//a", &[(&[Elem, End], 0.5)]),
        ("a/b", &[(&[Elem, Parent, Elem, End], 0.5)]),
        ("a//b", &[(&[Elem, Ancestor, Elem, End], 0.5)]),
        ("a[1]", &[(&[Elem, Predicate, End], 0.5)]),
        ("a[1][2]", &[(&[Elem, Predicate, Predicate, End], 0.5)]),
        ("id('x')", &[(&[Id, End], 0.5)]),
        ("key('k','v')/a", &[(&[Elem, Parent, Key, End], 0.5)]),
        ("child::a", &[(&[Elem, End], 0.0)]),
        ("attribute::node()", &[(&[Attr, End], -0.5)]),
        (
            "a | @b | text()",
            &[
                (&[Elem, End], 0.0),
                (&[Attr, End], 0.0),
                (&[Text, End], -0.5),
            ],
        ),
        // Trailing text after an id() or key() is not looked at.
        ("id('x') junk", &[(&[Id, End], 0.5)]),
    ];
    for (pattern, want) in cases {
        let got = compiled(pattern).unwrap_or_else(|| panic!("{pattern} compiles"));
        let want: Vec<(Vec<Op>, f32)> = want.iter().map(|(o, p)| (o.to_vec(), *p)).collect();
        assert_eq!(got, want, "{pattern}");
    }
}

#[test]
/// Patterns outside the grammar do not compile.
fn rejects_what_pattern_c_rejects() {
    for pattern in [
        "",
        "|a",
        "a||b",
        "a b",
        "a/",
        "@",
        "q:a",
        "foo()",
        "a/foo()",
        "id(@x)",
        "key('k')",
        "a[1",
        "parent::a",
        "@child::a",
    ] {
        assert_eq!(compiled(pattern), None, "{pattern:?}");
    }
    // A trailing `|` ends the list.
    assert_eq!(compiled("a|").map(|v| v.len()), Some(1));
}

#[test]
/// An unprefixed name needs an element to resolve against
/// (xsltGetQNameURI).
fn unprefixed_names_need_an_element() {
    // SAFETY: the list is made and freed here; no document is needed.
    unsafe {
        let text = xstr(b"a[1][2]");
        let comp = compile_pattern_internal(
            text.as_ptr(),
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            false,
        );
        assert!(comp.is_null());
    }
}

/// The messages as PHP's warnings show them: without the final newline.
fn trimmed(messages: &[String]) -> Vec<&str> {
    messages
        .iter()
        .map(|m| m.strip_suffix('\n').unwrap_or(m))
        .collect()
}

/// The head of each table case's stylesheet, open for the body's
/// namespace declarations.
const HEAD: &str =
    r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform""#;

#[test]
/// Template selection and its errors as php8.5 makes them (the table
/// comes from running each case through /usr/bin/php8.5's XSLTProcessor).
fn selects_templates_as_php85() {
    for (i, (body, src, want, messages)) in TABLE.iter().enumerate() {
        let xsl = format!("{HEAD}{body}</xsl:stylesheet>");
        // SAFETY: run makes and frees everything it uses.
        let (got, said) = capture_messages(|| unsafe { run(&xsl, src) });
        assert_eq!(&got, want, "case {i}: {body}");
        assert_eq!(&trimmed(&said), messages, "case {i}: {body}");
    }
}

#[test]
/// Import precedence and xsl:apply-imports across imported and included
/// stylesheets, as php8.5 selects (FILES sit beside the main stylesheet).
fn selects_across_imports_as_php85() {
    let dir = std::env::temp_dir().join(format!("php-libxml-patterns-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    for (name, text) in FILES {
        std::fs::write(dir.join(name), text).expect("write a stylesheet");
    }
    let main = dir.join("main.xsl");
    let url = main.to_str().expect("utf-8 path");
    for (i, (body, src, want, messages)) in IMPORTS.iter().enumerate() {
        let xsl = format!("{HEAD}>{body}</xsl:stylesheet>");
        // SAFETY: run_at makes and frees everything it uses.
        let (got, said) = capture_messages(|| unsafe { run_at(&xsl, src, Some(url)) });
        assert_eq!(&got, want, "case {i}: {body}");
        assert_eq!(&trimmed(&said), messages, "case {i}: {body}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

include!("table.rs");
