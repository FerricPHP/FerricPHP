// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! Variables and parameters as libxslt 1.1.39 scopes them: a template
//! sees its own locals and the globals, not its caller's; a sequence
//! constructor's locals end with it; a redefinition in scope is an
//! error; an xsl:with-param binds only a param the template declares;
//! the globals are computed on demand, a recursive one reported; and the
//! caller's parameters set global params, not variables, by their
//! expanded names.

use core::ffi::c_void;
use core::ptr;

use crate::libxml2::abi::exports_xml2::xmlSetStructuredErrorFunc;
use crate::libxml2::abi::structs::_xmlError;
use crate::libxml2::xslt::errors::{capture_messages, captured};
use crate::libxml2::xslt::php_run::{run_limited, run_params, Want};

/// A case: its name, the source document, the stylesheet, the
/// parameters, and php8.5's output and messages.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    Want,
    &'static [&'static str],
);

include!("variables_table.rs");
include!("depth_table.rs");

/// The structured handler PHP installs, here keeping each message with
/// the transformation's own, in order.
///
/// # Safety
///
/// `error` is NULL or a live error record.
pub(super) unsafe extern "C" fn keep(_: *mut c_void, error: *const _xmlError) {
    if !error.is_null() && !(*error).message.is_null() {
        captured(std::ffi::CStr::from_ptr((*error).message).to_bytes());
    }
}

#[test]
fn variables_and_parameters_as_php85() {
    for (name, src, xsl, params, want, messages) in TABLE {
        // SAFETY: run_params makes and frees everything it uses; the
        // handler is removed before the next case.
        let (got, said) = capture_messages(|| unsafe {
            xmlSetStructuredErrorFunc(ptr::null_mut(), Some(keep));
            let got = run_params(xsl, src, params);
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

#[test]
fn recursion_limits_as_php85() {
    for (name, src, xsl, want, messages) in DEPTH {
        // SAFETY: as in variables_and_parameters_as_php85.
        let (got, said) = capture_messages(|| unsafe {
            xmlSetStructuredErrorFunc(ptr::null_mut(), Some(keep));
            let got = run_limited(xsl, src, "/depth/", 10);
            xmlSetStructuredErrorFunc(ptr::null_mut(), None);
            got
        });
        assert_eq!(&got, want, "{name}");
        assert_eq!(php_lines(&said), *messages, "{name}");
    }
}

/// The messages as PHP's libxml error handler reports them: the pieces
/// of one line (libxslt's xsltDebug dump writes "#0 ", "name t " and "\n"
/// separately) joined until one ends with a newline, which is dropped.
pub(super) fn php_lines(pieces: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for piece in pieces {
        line.push_str(piece);
        if let Some(done) = line.strip_suffix('\n') {
            lines.push(done.to_owned());
            line.clear();
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}
