// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2's own name validators and `QName` splitters, for
//! checking [`crate::port::tree`] against them.

use std::ffi::c_int;
use std::ptr;

use super::{c_string, ensure_init, opt_bytes, take_xml_string};
use crate::ffi;

macro_rules! validator {
    ($name:ident, $c:ident) => {
        pub(crate) fn $name(s: &[u8], space: bool) -> bool {
            ensure_init();
            let c = c_string(s);
            // SAFETY: valid C string.
            unsafe { ffi::$c(c.as_ptr().cast(), c_int::from(space)) == 0 }
        }
    };
}

validator!(validate_name, xmlValidateName);
validator!(validate_ncname, xmlValidateNCName);
validator!(validate_qname, xmlValidateQName);

/// `(prefix, local)`.
pub(crate) fn split_qname2(s: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let c = c_string(s);
    let mut prefix: *mut u8 = ptr::null_mut();
    // SAFETY: valid C string; both results are ours to free.
    unsafe {
        let local = take_xml_string(ffi::xmlSplitQName2(c.as_ptr().cast(), &raw mut prefix));
        let prefix = take_xml_string(prefix);
        local.map(|l| (prefix.unwrap_or_default(), l))
    }
}

/// `(prefix length, local)`.
pub(crate) fn split_qname3(s: &[u8]) -> Option<(usize, Vec<u8>)> {
    let c = c_string(s);
    let mut len: c_int = -1;
    // SAFETY: valid C string; the result points into it.
    unsafe {
        let local = opt_bytes(ffi::xmlSplitQName3(c.as_ptr().cast(), &raw mut len).cast())?;
        Some((usize::try_from(len).ok()?, local))
    }
}
