// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! A stylesheet's expressions as libxslt 1.1.39 on libxml2 2.9.14 runs
//! them: the ones the pattern grammar takes stream (in xsl:for-each,
//! xsl:value-of, xsl:if and xsl:key), without the namespaces of the
//! stylesheet, and the errors of xsl:for-each and xsl:apply-templates
//! when a select fails or gives no node-set, with the undeclared
//! variable's report before XPath's own.

use core::ffi::c_void;
use core::ptr;

use crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc;
use crate::libxml2::abi::structs::_xmlError;
use crate::libxml2::xslt::errors::{capture_messages, captured};
use crate::libxml2::xslt::php_run::{run_with, Want};

/// A case: its name, the source document, the stylesheet, and php8.5's
/// output and messages.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    Want,
    &'static [&'static str],
);

include!("stream_table.rs");

/// The structured handler PHP installs, here keeping each message with
/// the transformation's own, in order.
///
/// # Safety
///
/// `error` is NULL or a live error record.
unsafe extern "C" fn keep(_: *mut c_void, error: *const _xmlError) {
    if !error.is_null() && !(*error).message.is_null() {
        captured(std::ffi::CStr::from_ptr((*error).message).to_bytes());
    }
}

#[test]
fn stream_and_select_errors_as_php85() {
    for (name, src, xsl, want, messages) in TABLE {
        // SAFETY: run_with makes and frees everything it uses; the handler
        // is removed before the next case.
        let (got, said) = capture_messages(|| unsafe {
            xmlSetStructuredErrorFunc(ptr::null_mut(), Some(keep));
            let got = run_with(xsl, src, None, true);
            xmlSetStructuredErrorFunc(ptr::null_mut(), None);
            got
        });
        assert_eq!(&got, want, "{name}");
        let said: Vec<&str> = said
            .iter()
            .map(|m| m.strip_suffix('\n').unwrap_or(m))
            .collect();
        assert_eq!(said, *messages, "{name}");
    }
}
