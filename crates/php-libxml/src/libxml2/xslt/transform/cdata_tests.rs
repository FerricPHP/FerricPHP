// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! xsl:output's cdata-section-elements as libxslt 1.1.39 has it: text
//! written into an element the main stylesheet names, by local name and
//! namespace, becomes one CDATA section for each run of text, in XML
//! output only; an unprefixed name takes the default namespace of the
//! xsl:output; and a name that is no QName, or whose prefix is unbound,
//! fails the import with C's messages.

use core::ptr;

use crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc;
use crate::libxml2::xslt::errors::capture_messages;
use crate::libxml2::xslt::php_run::{run_params, run_with, Want};
use crate::libxml2::xslt::transform::variables_tests::{keep, php_lines};

include!("cdata_table.rs");

#[test]
fn cdata_sections_as_php85() {
    for (name, src, xsl, want, messages) in CDATA_SECTIONS {
        // SAFETY: run_params makes and frees everything it uses; the
        // handler is removed before the next case.
        let (got, said) = capture_messages(|| unsafe {
            xmlSetStructuredErrorFunc(ptr::null_mut(), Some(keep));
            let got = run_params(xsl, src, &[]);
            xmlSetStructuredErrorFunc(ptr::null_mut(), None);
            got
        });
        assert_eq!(&got, want, "{name}");
        assert_eq!(php_lines(&said), *messages, "{name}");
    }
}

/// Only the main stylesheet's names count, with those of the stylesheets
/// it includes; an imported stylesheet's names are checked and dropped.
#[test]
fn cdata_sections_across_files_as_php85() {
    let dir = std::env::temp_dir().join(format!("php-libxml-cdata-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    for (file, text) in CDATA_FILES {
        std::fs::write(dir.join(file), text).expect("write a stylesheet");
    }
    let main = dir.join("main.xsl");
    let url = main.to_str().expect("utf-8 path");
    for (name, src, xsl, want, messages) in CDATA_ACROSS {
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
