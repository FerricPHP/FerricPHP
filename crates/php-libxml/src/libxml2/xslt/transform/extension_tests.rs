// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! Extension elements as libxslt runs them: only an element whose prefix
//! is an extension prefix of its stylesheet is one, `exsl:document`,
//! `xt:document`, `saxon:output` and `xalan:write` go through xsltDocumentComp and
//! xsltDocumentElem (security preferences, an href AVT on the current
//! node, the output attributes), and one without an implementation runs
//! its `xsl:fallback` children or fails. With them, xsl:message as
//! xsltMessage sends it, and the rule that only `terminate="yes"` stops a
//! transformation: after an error it goes on, and only its result is lost.

use crate::libxml2::xslt::errors::capture_messages;
use crate::libxml2::xslt::php_run::{run_with, Want};

/// A case: its name, the stylesheet's extension-element-prefixes, whether
/// PHP's default security preferences apply, the template body, and
/// php8.5's output, written files and messages.
type Case = (
    &'static str,
    &'static str,
    bool,
    &'static str,
    Want,
    &'static [(&'static str, &'static [u8])],
    &'static [&'static str],
);

include!("extension_table.rs");

/// The stylesheet every case runs, with its extension-element-prefixes
/// (EEP) and template body (BODY).
const STYLESHEET: &str = r#"<xsl:stylesheet version="1.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:exsl="http://exslt.org/common" xmlns:xt="http://www.jclark.com/xt" xmlns:saxon="http://icl.com/saxon" xmlns:my="urn:my" xmlns:redirect="org.apache.xalan.xslt.extensions.Redirect"EEP><xsl:template match="/">BODY<done/></xsl:template></xsl:stylesheet>"#;

#[test]
fn extension_elements_as_php85() {
    crate::libxml2::exslt::register_all();
    let dir = std::env::temp_dir().join(format!("php-libxml-ext-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("the output directory");
    let dir_str = dir.to_str().expect("a UTF-8 temporary directory");
    for (name, eep, secure, body, want, files, messages) in TABLE {
        let eep = if eep.is_empty() {
            String::new()
        } else {
            format!(r#" extension-element-prefixes="{eep}""#)
        };
        let xsl = STYLESHEET
            .replace("EEP", &eep)
            .replace("BODY", &body.replace("DIR", dir_str));
        // SAFETY: run_with makes and frees everything it uses.
        let (got, said) = capture_messages(|| unsafe {
            run_with(
                &xsl,
                "<r><f n=\"a\">A</f><f n=\"b\">B</f></r>",
                None,
                *secure,
            )
        });
        let got = match got {
            Want::Out(s) => Want::Out(Box::leak(s.replace(dir_str, "DIR").into_boxed_str())),
            other => other,
        };
        assert_eq!(&got, want, "{name}");
        let said: Vec<String> = said
            .iter()
            .map(|m| m.strip_suffix('\n').unwrap_or(m).replace(dir_str, "DIR"))
            .collect();
        assert_eq!(said, *messages, "{name}");
        let mut written: Vec<_> = std::fs::read_dir(&dir)
            .expect("the output directory")
            .map(|e| e.expect("an entry").path())
            .collect();
        written.sort();
        let written: Vec<(String, Vec<u8>)> = written
            .iter()
            .map(|p| {
                let bytes = std::fs::read(p).expect("a written file");
                std::fs::remove_file(p).expect("removable");
                (
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    bytes,
                )
            })
            .collect();
        let expected: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|(n, b)| ((*n).to_string(), b.to_vec()))
            .collect();
        assert_eq!(written, expected, "{name}");
    }
    std::fs::remove_dir(&dir).expect("the output directory is empty");
}
