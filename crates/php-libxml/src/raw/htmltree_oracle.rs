// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2's own `htmlGetMetaEncoding`, for checking
//! [`crate::port::htmltree`] against it.

use std::ffi::c_int;
use std::ptr;

use super::{ensure_init, opt_bytes};
use crate::ffi;

/// libxml2's answer and the port's, for the document `xml` parses to.
pub(crate) fn meta_encoding(xml: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    ensure_init();
    let len = c_int::try_from(xml.len()).unwrap_or(c_int::MAX);
    // SAFETY: the document is parsed, read and freed here.
    unsafe {
        let doc = ffi::xmlReadMemory(xml.as_ptr().cast(), len, ptr::null(), ptr::null(), 0);
        assert!(!doc.is_null(), "unparsable test document");
        let want = opt_bytes(ffi::htmlGetMetaEncoding(doc).cast());
        let got = super::tree::meta_encoding(doc);
        ffi::xmlFreeDoc(doc);
        (want, got)
    }
}
