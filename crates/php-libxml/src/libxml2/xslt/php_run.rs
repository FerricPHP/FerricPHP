// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! Test support: a stylesheet run the way PHP's XSLTProcessor runs it, so
//! tests can hold php8.5's results for a case and compare ours with them.

use crate::libxml2::abi::types::xmlChar;
use std::ffi::c_void;
use std::os::raw::{c_char, c_int};
use std::ptr;

/// What PHP's XSLTProcessor gives for a stylesheet: importStylesheet fails,
/// transformToXml returns false, or it returns this text (null when empty).
#[derive(Debug, PartialEq)]
pub(crate) enum Want {
    Import,
    Fail,
    Out(&'static str),
}

/// `xsl` applied to `src` as PHP's binding does it: both documents parsed
/// with no options, `xsltParseStylesheetDoc`, `xsltApplyStylesheet` and
/// `xsltSaveResultToString`.
///
/// # Safety
///
/// Every pointer comes from the call before it and is freed before return.
pub(crate) unsafe fn run(xsl: &str, src: &str) -> Want {
    run_at(xsl, src, None)
}

/// [`run`] with the stylesheet document at `url`, which its imports and
/// includes resolve against (PHP's `documentURI`).
///
/// # Safety
///
/// As for [`run`].
pub(crate) unsafe fn run_at(xsl: &str, src: &str, url: Option<&str>) -> Want {
    run_with(xsl, src, url, false)
}

/// [`run_at`] with PHP's default security preferences when `secure`
/// holds: XSL_SECPREF_DEFAULT forbids writing files, creating directories
/// and writing to the network, which php_xsl.c sets on a transform context
/// of its own before xsltApplyStylesheetUser.
///
/// # Safety
///
/// As for [`run`].
pub(crate) unsafe fn run_with(xsl: &str, src: &str, url: Option<&str>, secure: bool) -> Want {
    use crate::libxml2::xslt::security::{
        xsltFreeSecurityPrefs, xsltNewSecurityPrefs, xsltSetSecurityPrefs,
        XSLT_SECPREF_CREATE_DIRECTORY, XSLT_SECPREF_WRITE_FILE, XSLT_SECPREF_WRITE_NETWORK,
    };
    unsafe extern "C" fn forbid(_: *mut c_void, _: *mut c_void, _: *const c_char) -> c_int {
        0
    }
    use crate::libxml2::abi::exports_xml2::xmlReadMemory;
    use crate::libxml2::xml::tree::free_doc;
    use crate::libxml2::xslt::{serialization, stylesheet, transform};
    let read = |s: &str, url: *const c_char| {
        xmlReadMemory(
            s.as_ptr().cast::<c_char>(),
            c_int::try_from(s.len()).unwrap_or(c_int::MAX),
            url,
            ptr::null(),
            0,
        )
    };
    let url = url.map(|u| std::ffi::CString::new(u).unwrap_or_default());
    let sdoc = read(xsl, url.as_ref().map_or(ptr::null(), |u| u.as_ptr()));
    assert!(!sdoc.is_null(), "the stylesheet is well-formed");
    let style = stylesheet::xsltParseStylesheetDoc(sdoc);
    if style.is_null() {
        free_doc(sdoc);
        return Want::Import;
    }
    let doc = read(src, ptr::null());
    assert!(!doc.is_null(), "the source is well-formed");
    let (ctxt, sec) = if secure {
        let sec = xsltNewSecurityPrefs();
        for option in [
            XSLT_SECPREF_WRITE_FILE,
            XSLT_SECPREF_CREATE_DIRECTORY,
            XSLT_SECPREF_WRITE_NETWORK,
        ] {
            assert_eq!(xsltSetSecurityPrefs(sec, option, Some(forbid)), 0);
        }
        let ctxt = transform::xsltNewTransformContext(style, doc);
        assert_eq!(
            crate::libxml2::abi::exports_xslt_util::xsltSetCtxtSecurityPrefs(sec, ctxt),
            0
        );
        (ctxt, sec)
    } else {
        (ptr::null_mut(), ptr::null_mut())
    };
    let result = if ctxt.is_null() {
        transform::xsltApplyStylesheet(style, doc, ptr::null_mut())
    } else {
        transform::xsltApplyStylesheetUser(
            style,
            doc,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ctxt,
        )
    };
    let want = if result.is_null() {
        Want::Fail
    } else {
        let mut txt: *mut xmlChar = ptr::null_mut();
        let mut len: c_int = 0;
        assert_eq!(
            serialization::xsltSaveResultToString(&mut txt, &mut len, result, style),
            0
        );
        let out = if txt.is_null() {
            String::new()
        } else {
            let bytes = core::slice::from_raw_parts(txt, usize::try_from(len).unwrap_or(0));
            let s = String::from_utf8_lossy(bytes).into_owned();
            libc::free(txt.cast::<c_void>());
            s
        };
        free_doc(result);
        Want::Out(Box::leak(out.into_boxed_str()))
    };
    if !ctxt.is_null() {
        transform::xsltFreeTransformContext(ctxt);
        xsltFreeSecurityPrefs(sec);
    }
    free_doc(doc);
    stylesheet::xsltFreeStylesheet(style);
    want
}
