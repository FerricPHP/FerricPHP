// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2's own `xmlEncodeEntitiesReentrant`, for checking
//! [`crate::port::entities`] against it.

use std::ptr;

use super::{c_string, ensure_init, take_xml_string};
use crate::ffi;
use crate::port::entities::DocState;

/// The output, and the document's state afterwards, on a fresh document
/// made to match `doc` (no document for `None`).
pub(crate) fn encode_entities_reentrant(
    doc: Option<DocState>,
    input: &[u8],
) -> (Vec<u8>, Option<DocState>) {
    ensure_init();
    let c = c_string(input);
    // SAFETY: the document is created, used and freed here; the encoding
    // string is a libxml2 allocation the document owns.
    unsafe {
        let d = match doc {
            None => ptr::null_mut(),
            Some(s) => {
                let d = if s.html {
                    ffi::htmlNewDocNoDtD(ptr::null(), ptr::null())
                } else {
                    ffi::xmlNewDoc(c"1.0".as_ptr().cast())
                };
                if s.has_encoding {
                    (*d).encoding = ffi::xmlStrdup(c"UTF-8".as_ptr().cast());
                }
                d
            }
        };
        let out = take_xml_string(ffi::xmlEncodeEntitiesReentrant(d, c.as_ptr().cast()));
        let after = doc.map(|s| DocState {
            html: s.html,
            has_encoding: !(*d).encoding.is_null(),
        });
        if !d.is_null() {
            ffi::xmlFreeDoc(d);
        }
        (out.unwrap_or_default(), after)
    }
}
