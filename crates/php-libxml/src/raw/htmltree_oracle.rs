// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2 2.9.14's `htmlGetMetaEncoding`, for checking
//! [`crate::port::htmltree`] against it.

use std::ffi::{c_char, c_int};
use std::ptr;

use super::opt_bytes;
use super::oracle_lib::{c, c_call};
use crate::ffi;

/// Both parsers keep their warnings and errors to themselves: the answers
/// are compared, not the messages, which would go straight to stderr.
const QUIET: c_int = ffi::XML_PARSE_NOERROR | ffi::XML_PARSE_NOWARNING;

/// libxml2's answer and the port's, for the document `xml` parses to
/// (parsed by 2.9.14 for it, and by us for the port).
pub(crate) fn meta_encoding(xml: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let lib = c();
    let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
    // SAFETY: the document is parsed, read and freed here.
    unsafe {
        let doc = c_call!(lib, xmlReadMemory(xml.as_ptr().cast() => *const c_char, len => c_int, ptr::null() => *const c_char, ptr::null() => *const c_char, QUIET => c_int) -> *mut ffi::xmlDoc);
        assert!(!doc.is_null(), "unparsable test document");
        let want =
            opt_bytes(c_call!(lib, htmlGetMetaEncoding(doc => *mut ffi::xmlDoc) -> *const c_char));
        super::ensure_init();
        let ours = ffi::xmlReadMemory(xml.as_ptr().cast(), len, ptr::null(), ptr::null(), QUIET);
        assert!(!ours.is_null(), "we cannot parse what 2.9.14 parses");
        let got = super::tree::meta_encoding(ours);
        ffi::xmlFreeDoc(ours);
        c_call!(lib, xmlFreeDoc(doc => *mut ffi::xmlDoc));
        (want, got)
    }
}
