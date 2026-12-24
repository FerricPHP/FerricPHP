// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2's own URI functions, for checking
//! [`crate::port::uri`] against them.

use super::{c_string, ensure_init, opt_bytes, take_xml_string};
use crate::ffi;
use crate::port::uri::Uri;

/// The fields of a C `xmlURI`.
///
/// # Safety
/// `uri` must point to a live `xmlURI`.
unsafe fn fields(uri: *const ffi::xmlURI) -> Uri {
    // SAFETY: the caller guarantees `uri` is live; its strings are NULL or
    // NUL-terminated.
    unsafe {
        let u = &*uri;
        Uri {
            scheme: opt_bytes(u.scheme),
            opaque: opt_bytes(u.opaque),
            authority: opt_bytes(u.authority),
            server: opt_bytes(u.server),
            user: opt_bytes(u.user),
            port: u.port,
            path: opt_bytes(u.path),
            query: opt_bytes(u.query),
            fragment: opt_bytes(u.fragment),
            cleanup: u.cleanup,
            query_raw: opt_bytes(u.query_raw),
        }
    }
}

/// `xmlParseURIRaw(s, raw)`, and `xmlSaveUri` of the result.
pub(crate) fn parse(s: &[u8], raw: bool) -> Option<(Uri, Option<Vec<u8>>)> {
    ensure_init();
    let c = c_string(s);
    // SAFETY: c is a valid C string; the URI and the saved string are
    // freed before returning.
    unsafe {
        let uri = ffi::xmlParseURIRaw(c.as_ptr(), i32::from(raw));
        if uri.is_null() {
            return None;
        }
        let parsed = fields(uri);
        let saved = take_xml_string(ffi::xmlSaveUri(uri));
        ffi::xmlFreeURI(uri);
        Some((parsed, saved))
    }
}

/// `xmlParseURIReference` into a fresh `xmlCreateURI()`: the return code
/// and what the structure holds afterwards.
pub(crate) fn parse_reference(s: &[u8]) -> (i32, Uri) {
    ensure_init();
    let c = c_string(s);
    // SAFETY: as in `parse`.
    unsafe {
        let uri = ffi::xmlCreateURI();
        assert!(!uri.is_null());
        let ret = ffi::xmlParseURIReference(uri, c.as_ptr());
        let parsed = fields(uri);
        ffi::xmlFreeURI(uri);
        (ret, parsed)
    }
}

/// `xmlBuildURI(uri, base)`.
pub(crate) fn build(uri: &[u8], base: Option<&[u8]>) -> Option<Vec<u8>> {
    ensure_init();
    let u = c_string(uri);
    let b = base.map(c_string);
    // SAFETY: valid C strings (or NULL); the result is ours to free.
    unsafe {
        take_xml_string(ffi::xmlBuildURI(
            u.as_ptr().cast(),
            b.as_ref().map_or(std::ptr::null(), |b| b.as_ptr().cast()),
        ))
    }
}

/// `xmlNormalizeURIPath` on a copy of `path`.
pub(crate) fn normalize(path: &[u8]) -> Vec<u8> {
    ensure_init();
    let raw = c_string(path).into_raw();
    // SAFETY: `raw` is a NUL-terminated buffer the call shortens in place;
    // it is taken back into a CString once.
    unsafe {
        ffi::xmlNormalizeURIPath(raw);
        std::ffi::CString::from_raw(raw).into_bytes()
    }
}

/// `xmlURIEscapeStr(s, list)`.
pub(crate) fn escape(s: &[u8], list: &[u8]) -> Option<Vec<u8>> {
    ensure_init();
    let (c, l) = (c_string(s), c_string(list));
    // SAFETY: valid C strings; the result is ours to free.
    unsafe { take_xml_string(ffi::xmlURIEscapeStr(c.as_ptr().cast(), l.as_ptr().cast())) }
}

/// `xmlURIUnescapeString(s, len, NULL)`.
pub(crate) fn unescape(s: &[u8], len: i32) -> Option<Vec<u8>> {
    ensure_init();
    let c = c_string(s);
    // SAFETY: valid C string, read for at most its length; the result is
    // ours to free.
    unsafe {
        take_xml_string(ffi::xmlURIUnescapeString(c.as_ptr(), len, std::ptr::null_mut()).cast())
    }
}

/// `xmlCanonicPath(path)`.
pub(crate) fn canonic(path: &[u8]) -> Option<Vec<u8>> {
    ensure_init();
    let c = c_string(path);
    // SAFETY: valid C string; the result is ours to free.
    unsafe { take_xml_string(ffi::xmlCanonicPath(c.as_ptr().cast())) }
}

/// `xmlPathToURI(path)`.
pub(crate) fn path_to_uri(path: &[u8]) -> Option<Vec<u8>> {
    ensure_init();
    let c = c_string(path);
    // SAFETY: valid C string; the result is ours to free.
    unsafe { take_xml_string(ffi::xmlPathToURI(c.as_ptr().cast())) }
}
