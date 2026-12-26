// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! xsl:sort as libxslt 1.1.39 sorts: data-type, order, case-order and
//! lang are attribute value templates, checked when the stylesheet is
//! compiled if constant and evaluated for each sort if not, with C's
//! messages for a bad value; text sorts by bytes, or by the collation
//! keys of the locale `lang` names; and a select that fails stops the
//! transformation.

use core::ptr;

use crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc;
use crate::libxml2::xslt::errors::capture_messages;
use crate::libxml2::xslt::php_run::{run_params, Want};
use crate::libxml2::xslt::transform::variables_tests::{keep, php_lines};

include!("sort_table.rs");

/// Whether glibc has the en_US.UTF-8 locale the `lang` cases collate in.
fn has_en_us() -> bool {
    // SAFETY: newlocale reads the NUL-terminated name; the locale made is
    // freed at once.
    unsafe {
        let locale = libc::newlocale(
            1 << libc::LC_COLLATE,
            c"en_US.UTF-8".as_ptr(),
            ptr::null_mut(),
        );
        if locale.is_null() {
            return false;
        }
        libc::freelocale(locale);
        true
    }
}

#[test]
fn sorts_as_php85() {
    let en_us = has_en_us();
    for (name, src, xsl, want, messages) in SORTS {
        if name.starts_with("lang") && !en_us {
            continue;
        }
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
