// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test oracle: libxml2 2.9.14's URI functions, for checking
//! [`crate::port::uri`] against them.

use std::ffi::{c_char, c_int};

use super::oracle_lib::{c, c_call};
use super::{c_string, opt_bytes};
use crate::ffi;
use crate::port::uri::Uri;

/// The fields of a C `xmlURI`.
///
/// # Safety
/// `uri` must point to a live `xmlURI` (2.9.14's has our layout).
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
    let lib = c();
    let s = c_string(s);
    // SAFETY: s is a valid C string; the URI and the saved string are
    // freed before returning.
    unsafe {
        let uri = c_call!(lib, xmlParseURIRaw(s.as_ptr() => *const c_char, c_int::from(raw) => c_int) -> *mut ffi::xmlURI);
        if uri.is_null() {
            return None;
        }
        let parsed = fields(uri);
        let saved = lib.take(c_call!(lib, xmlSaveUri(uri => *mut ffi::xmlURI) -> *mut u8));
        c_call!(lib, xmlFreeURI(uri => *mut ffi::xmlURI));
        Some((parsed, saved))
    }
}

/// `xmlParseURIReference` into a fresh `xmlCreateURI()`: the return code
/// and what the structure holds afterwards.
pub(crate) fn parse_reference(s: &[u8]) -> (i32, Uri) {
    let lib = c();
    let s = c_string(s);
    // SAFETY: as in `parse`.
    unsafe {
        let uri = c_call!(lib, xmlCreateURI() -> *mut ffi::xmlURI);
        assert!(!uri.is_null());
        let ret = c_call!(lib, xmlParseURIReference(uri => *mut ffi::xmlURI, s.as_ptr() => *const c_char) -> c_int);
        let parsed = fields(uri);
        c_call!(lib, xmlFreeURI(uri => *mut ffi::xmlURI));
        (ret, parsed)
    }
}

/// `xmlBuildURI(uri, base)`.
pub(crate) fn build(uri: &[u8], base: Option<&[u8]>) -> Option<Vec<u8>> {
    let lib = c();
    let u = c_string(uri);
    let b = base.map(c_string);
    let bp = b
        .as_ref()
        .map_or(std::ptr::null(), |b| b.as_ptr().cast::<u8>());
    // SAFETY: valid C strings (or NULL); the result is the library's.
    unsafe {
        lib.take(
            c_call!(lib, xmlBuildURI(u.as_ptr().cast() => *const u8, bp => *const u8) -> *mut u8),
        )
    }
}

/// `xmlNormalizeURIPath` on a copy of `path`.
pub(crate) fn normalize(path: &[u8]) -> Vec<u8> {
    let lib = c();
    let raw = c_string(path).into_raw();
    // SAFETY: `raw` is a NUL-terminated buffer the call shortens in place;
    // it is taken back into a CString once.
    unsafe {
        c_call!(lib, xmlNormalizeURIPath(raw => *mut c_char) -> c_int);
        std::ffi::CString::from_raw(raw).into_bytes()
    }
}

/// `xmlURIEscapeStr(s, list)`.
pub(crate) fn escape(s: &[u8], list: &[u8]) -> Option<Vec<u8>> {
    let lib = c();
    let (cs, l) = (c_string(s), c_string(list));
    // SAFETY: valid C strings; the result is the library's.
    unsafe {
        lib.take(c_call!(lib, xmlURIEscapeStr(cs.as_ptr().cast() => *const u8, l.as_ptr().cast() => *const u8) -> *mut u8))
    }
}

/// `xmlURIUnescapeString(s, len, NULL)`.
pub(crate) fn unescape(s: &[u8], len: i32) -> Option<Vec<u8>> {
    let lib = c();
    let cs = c_string(s);
    // SAFETY: valid C string, read for at most its length; the result is
    // the library's.
    unsafe {
        lib.take(
            c_call!(lib, xmlURIUnescapeString(cs.as_ptr() => *const c_char, len => c_int, std::ptr::null_mut() => *mut c_char) -> *mut c_char)
                .cast(),
        )
    }
}

/// `xmlCanonicPath(path)`.
pub(crate) fn canonic(path: &[u8]) -> Option<Vec<u8>> {
    let lib = c();
    let cs = c_string(path);
    // SAFETY: valid C string; the result is the library's.
    unsafe { lib.take(c_call!(lib, xmlCanonicPath(cs.as_ptr().cast() => *const u8) -> *mut u8)) }
}

/// `xmlPathToURI(path)`.
pub(crate) fn path_to_uri(path: &[u8]) -> Option<Vec<u8>> {
    let lib = c();
    let cs = c_string(path);
    // SAFETY: valid C string; the result is the library's.
    unsafe { lib.take(c_call!(lib, xmlPathToURI(cs.as_ptr().cast() => *const u8) -> *mut u8)) }
}
