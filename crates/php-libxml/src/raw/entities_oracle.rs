// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2 2.9.14's `xmlEncodeEntitiesReentrant`, for checking
//! [`crate::port::entities`] against it.

use std::ptr;

use super::c_string;
use super::oracle_lib::{c, c_call};
use crate::ffi;
use crate::port::entities::DocState;

/// The output, and the document's state afterwards, on a fresh document
/// made to match `doc` (no document for `None`).
pub(crate) fn encode_entities_reentrant(
    doc: Option<DocState>,
    input: &[u8],
) -> (Vec<u8>, Option<DocState>) {
    let lib = c();
    let s = c_string(input);
    // SAFETY: the document is created, used and freed here, by 2.9.14,
    // whose `xmlDoc` has our layout up to `encoding`; the encoding string
    // is its allocation, which the document owns.
    super::oracle_lib::errors_of(|| unsafe {
        let d = match doc {
            None => ptr::null_mut(),
            Some(st) => {
                let d = if st.html {
                    c_call!(lib, htmlNewDocNoDtD(ptr::null() => *const u8, ptr::null() => *const u8) -> *mut ffi::xmlDoc)
                } else {
                    c_call!(lib, xmlNewDoc(c"1.0".as_ptr().cast() => *const u8) -> *mut ffi::xmlDoc)
                };
                if st.has_encoding {
                    (*d).encoding =
                        c_call!(lib, xmlStrdup(c"UTF-8".as_ptr().cast() => *const u8) -> *mut u8);
                }
                d
            }
        };
        let out = lib.take(c_call!(lib, xmlEncodeEntitiesReentrant(d => *mut ffi::xmlDoc, s.as_ptr().cast() => *const u8) -> *mut u8));
        let after = doc.map(|st| DocState {
            html: st.html,
            has_encoding: !(*d).encoding.is_null(),
        });
        if !d.is_null() {
            c_call!(lib, xmlFreeDoc(d => *mut ffi::xmlDoc));
        }
        (out.unwrap_or_default(), after)
    })
}
