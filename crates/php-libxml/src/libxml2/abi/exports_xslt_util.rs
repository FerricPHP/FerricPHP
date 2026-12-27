// Derived from libxslt 1.1.39 xsltlocale.c and 1.1.45 xsltutils.c, security.c, xslt.c and documents.c, through libxml-rs 0.1.0-alpha.60 src/abi/exports_xslt_util.rs. Similarity metric to original: 26%
//   libxslt: Copyright (C) 2001-2002 Daniel Veillard.  All Rights Reserved. Authors: Nick Wellnhofer, winapi port: Roumen Petrov, daniel@veillard.com
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! C ABI exports for libxslt.so.1 — the "util" family (§16, Phase 8).
//!
//! Security (`xsltSecurityAllow/Forbid`, `xsltSetCtxtSecurityPrefs`,
//! `xsltCheckRead/Write`), parser options, generic error handling
//! (`xsltSetGenericErrorFunc`, the variadic `xsltTransformError`,
//! `xsltPrintErrorContext`), timing (`xsltTimestamp`, `xsltCalibrateAdjust`),
//! collation locales (`xsltNewLocale`, `xsltFreeLocale(s)`,
//! `xsltLocaleStrcmp`, `xsltStrxfrm`), the debugger hooks
//! (`xsltGetDebuggerStatus`, `xsltDebugGet/SetDefaultTrace`), profiling
//! (`xsltProfileStylesheet`, `xsltSaveProfiling`, `xsltGetProfileInformation`),
//! `xsltSaveResultTo` and the document-list management (`xsltNewDocument`,
//! `xsltLoadDocument`, `xsltFindDocument`, `xsltFreeDocuments`).
//!
//! Semantics follow upstream libxslt 1.1.45 (`archaeology/libxslt-git/`).
//!
//! # Upstream contract
//!
//! Parity target is upstream libxslt 1.1.45 `xsltutils.c` (plus `security.c`)
//! and 1.1.39 `xsltlocale.c`, the version C PHP links here, with the
//! upstream headers; residuals R-000160 (trivial security/debug bodies) and
//! R-000161 (variadic generic error printers) touch this module.
//!
//! # Conceptual behavior
//!
//! This module implements the utility ABI: security prefs (`xsltSecurityAllow`/
//! `Forbid`, `xsltSetCtxtSecurityPrefs`, `xsltCheckRead/Write`), parser
//! options, generic error handling (`xsltSetGenericErrorFunc`, the variadic
//! `xsltTransformError`, `xsltPrintErrorContext`), timing/calibration,
//! collation locales (`xsltNewLocale`, `xsltFreeLocale(s)`, `xsltStrxfrm`),
//! debugger hooks, profiling, `xsltSaveResultTo` and document-list management.
//!
//! # Ownership & safety invariants
//!
//! Locales are caller-owned (created `xsltNewLocale`, freed `xsltFreeLocale`;
//! `xsltFreeLocales` releases the whole list); security prefs are caller-owned
//! (`xsltNewSecurityPrefs` → `xsltFreeSecurityPrefs` per OWNERSHIP_ATLAS
//! section 4); error-handler contexts are caller-kept user-data; `xsltSaveResultTo`
//! output buffers follow the upstream ownership (result strings
//! xml-allocated).
//!
//! # Historical quirks & epochs
//!
//! R-000160 (11.1-I): `xsltSecurityAllow` returns 1 and `xsltSecurityForbid`/
//! `xsltGetDebuggerStatus` return 0 — literal upstream 1.1.45 bodies,
//! dispositioned as intentional no-ops rather than stubs. R-000161 (11.1-K):
//! `xsltGenericError`/`xsltGenericErrorContext` default to the variadic stderr
//! printers via x86-64 SysV inline-asm va_list shims (stable Rust cannot
//! define variadic extern fns). LC_COLLATE_MASK is built by hand because the
//! libc crate lacks it for musl.
//!
//! # Deliberate oddities
//!
//! The constant-return security callbacks and the inline-asm variadic shims
//! are the deliberate oddities; `xsltFreeLocales` is an empty body matching
//! upstreams (the candidate keeps no locale list to free).
//!
//! # Proving courts
//!
//! The CLI-XSLTPROC, EXSLT and XSLT court families, the ERROR-001 probe
//! (error routing byte-identical) and DSO-LOADER / HEADER-COMPILE
//! cover this module; the util unit tests run under cargo test.
//!
//! # Tempting simplifications that would break parity
//!
//! A tempting simplification is to delete the security callbacks as trivial
//! (they return constants) — they ARE the upstream bodies (R-000160) and the
//! security-prefs API (R-000125 callback model) depends on them; deleting
//! would break linking. Another shortcut, defaulting `xsltGenericError` to
//! NULL, would break the 6-fragment error-stream counting the ERROR probes
//! verify (R-000161 lesson).

#![allow(non_snake_case)]
#![allow(unused_variables)]
#![allow(clippy::missing_safety_doc)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

// SAFETY-SCOPE: EXPORT-XSLT_UTIL-MECHANICAL-001
// (11.1-Z.3 proof scope, classified-generated) — this module is the
// mechanical extern-"C" export surface: every `unsafe` block in it is
// the documented indirection/registry-access pattern whose validity
// rests on the upstream C contract, and the exported signatures are
// machine-measured by the ABI-FUNCTION-SIGNATURE and DSO-LOADER
// courts and the C-API differential probes. The safety contract of
// each export is stated in its own doc comment; this scope covers the
// mechanical wrappers' unsafe blocks.

use core::ffi::c_void;
use core::ptr;
use std::os::raw::{c_char, c_int, c_long};

use crate::libxml2::abi::allocator::xmlMallocImpl;
use crate::libxml2::abi::structs::*;
use crate::libxml2::abi::types::*;

// LC_COLLATE_MASK, the one category xsltNewLocale asks newlocale for,
// built as glibc and musl build it (the libc crate lacks it for musl).
const LC_COLLATE_MASK: c_int = 1 << libc::LC_COLLATE;

// ═══════════════════════════════════════════════════════════════════════════════
// Security (security.c)
// ═══════════════════════════════════════════════════════════════════════════════


/// `xsltSecurityForbid` (security.c): the restrictive security callback.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltSecurityForbid(xsltSecurityPrefsPtr sec,
///                        xsltTransformContextPtr ctxt,
///                        const char *value);
/// ```
///
/// Always returns 0 (forbidden).
/// R-000160: upstream 1.1.45 security.c body is literally `return(0)` — same
/// trivial-body disposition as xsltSecurityAllow.
#[no_mangle]
pub const unsafe extern "C" fn xsltSecurityForbid(
    _sec: *mut c_void,
    _ctxt: *mut _xsltTransformContext,
    _value: *const c_char,
) -> c_int {
    0
}

/// `xsltSetCtxtSecurityPrefs` (security.c): attach security preferences to a
/// transform context.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltSetCtxtSecurityPrefs(xsltSecurityPrefsPtr sec,
///                              xsltTransformContextPtr ctxt);
/// ```
///
/// Returns 0 on success, -1 on error (NULL ctxt).
#[no_mangle]
pub unsafe extern "C" fn xsltSetCtxtSecurityPrefs(
    sec: *mut c_void,
    ctxt: *mut _xsltTransformContext,
) -> c_int {
    if ctxt.is_null() {
        return -1;
    }
    (*ctxt).sec = sec;
    0
}

/// Check whether reading `URL` is allowed (security.c `xsltCheckRead`).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// int xsltCheckRead(xsltSecurityPrefsPtr sec,
///                   xsltTransformContextPtr ctxt, const xmlChar *URL);
/// ```
///
/// Consults the `readFile` callback when set; otherwise allows file and
/// unknown-scheme URLs and defers network URLs to the network callback
/// (which defaults to allow when unset). Returns 1 = allowed, 0 = denied.
pub unsafe fn xsltCheckRead(
    sec: *mut c_void,
    ctxt: *mut _xsltTransformContext,
    URL: *const xmlChar,
) -> c_int {
    // UPSTREAM-PARITY (libxslt 1.1.39 security.c xsltCheckRead): a URL
    // without "://" is a local file; otherwise a `file` URL (or one without
    // a scheme) is checked as a file read of its path, anything else as a
    // network read. A refusal is reported and gives 0; no preferences, or
    // no check for the kind of read, allow it.
    if URL.is_null() {
        return 0;
    }
    let url = unsafe { core::ffi::CStr::from_ptr(URL.cast()) }.to_bytes();
    let prefs = sec as *mut crate::libxml2::xslt::security::XsltSecurityPrefs;
    let refuse = |what: &[u8]| {
        let mut m = what.to_vec();
        m.extend_from_slice(b" read for ");
        m.extend_from_slice(url);
        m.extend_from_slice(b" refused\n\0");
        crate::libxml2::xslt::errors::xsltTransformError(
            ctxt,
            ptr::null_mut(),
            ptr::null_mut(),
            m.as_ptr().cast(),
        );
        0
    };
    let read_file = if prefs.is_null() {
        None
    } else {
        unsafe { (*prefs).readFile }
    };
    if !url.windows(3).any(|w| w == b"://") {
        if let Some(cb) = read_file {
            if unsafe { cb(sec, ctxt.cast(), URL.cast()) } == 0 {
                return refuse(b"Local file");
            }
        }
        return 1;
    }
    let scheme = url_scheme(URL);
    if scheme.is_none_or(|s| s.eq_ignore_ascii_case(b"file")) {
        if let Some(cb) = read_file {
            let path =
                crate::libxml2::xml::uri::convert_uri_to_path(url).unwrap_or_else(|| url.to_vec());
            let mut path_c = path;
            path_c.push(0);
            if unsafe { cb(sec, ctxt.cast(), path_c.as_ptr().cast()) } == 0 {
                return refuse(b"Local file");
            }
        }
    } else if !prefs.is_null() {
        if let Some(cb) = unsafe { (*prefs).readNet } {
            if unsafe { cb(sec, ctxt.cast(), URL.cast()) } == 0 {
                return refuse(b"Network file");
            }
        }
    }
    1
}


/// Extract the URI scheme of a URL (everything before ':', lowercased).
unsafe fn url_scheme(url: *const xmlChar) -> Option<Vec<u8>> {
    if url.is_null() {
        return None;
    }
    let bytes = std::ffi::CStr::from_ptr(url as *const c_char).to_bytes();
    match bytes.iter().position(|&b| b == b':') {
        Some(i) if i > 0 => Some(bytes[..i].to_ascii_lowercase()),
        _ => None,
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Parser options / generic errors / transform errors (xslt.c, xsltutils.c)
// ═══════════════════════════════════════════════════════════════════════════════


/// `xsltSetGenericErrorFunc` (xslt.c): set the global generic error handler.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltSetGenericErrorFunc(void *ctx, xmlGenericErrorFunc handler);
/// ```
#[no_mangle]
pub unsafe extern "C" fn xsltSetGenericErrorFunc(
    ctx: *mut c_void,
    handler: Option<unsafe extern "C" fn(*mut c_void, *const c_char)>,
) {
    // Upstream xsltutils.c xsltSetGenericErrorFunc: NULL resets to the
    // built-in default stderr printer (xsltGenericErrorDefaultFunc).
    crate::libxml2::abi::data_globals::xsltGenericErrorContext = ctx;
    crate::libxml2::abi::data_globals::xsltGenericError = match handler {
        Some(h) => Some(h),
        None => crate::libxml2::abi::data_globals::default_generic_error_func(),
    };
}

// ═══════════════════════════════════════════════════════════════════════════════
// Timing (xsltutils.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// `XSLT_TIMESTAMP_TICS_PER_SEC` (xsltutils.h): an `xsltTimestamp` tic is
/// a hundred-thousandth of a second.
pub(crate) const XSLT_TIMESTAMP_TICS_PER_SEC: c_long = 100_000;

/// xsltutils.c `calibration`: what an `xsltTimestamp` call costs, in tics;
/// -1 until the first call starts the clock.
static CALIBRATION: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(-1);
/// xsltutils.c `startup` (seconds, nanoseconds): when the clock started.
static STARTUP_SEC: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);
static STARTUP_NSEC: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);

/// `clock_gettime(CLOCK_MONOTONIC)` as (seconds, nanoseconds).
fn monotonic_now() -> (i64, i64) {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid timespec to write.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    (i64::from(ts.tv_sec), i64::from(ts.tv_nsec))
}

fn set_startup() {
    use core::sync::atomic::Ordering::Relaxed;
    let (s, ns) = monotonic_now();
    STARTUP_SEC.store(s, Relaxed);
    STARTUP_NSEC.store(ns, Relaxed);
}

/// `xsltCalibrateTimestamps` (xsltutils.c): the cost of a timestamp, from
/// a thousand of them.
fn calibrate_timestamps() -> i64 {
    for _ in 0..999 {
        // SAFETY: xsltTimestamp only reads the clock.
        { xsltTimestamp() };
    }
    // SAFETY: as above.
    i64::from({ xsltTimestamp() }) / 1000
}

/// `xsltTimestamp` (xsltutils.c): the tics (`XSLT_TIMESTAMP_TICS_PER_SEC`)
/// since the first call, less the calibration; the first call calibrates,
/// starts the clock and returns 0.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// long xsltTimestamp(void);
/// ```
pub fn xsltTimestamp() -> c_long {
    use core::sync::atomic::Ordering::Relaxed;
    if CALIBRATION.load(Relaxed) < 0 {
        set_startup();
        CALIBRATION.store(0, Relaxed);
        CALIBRATION.store(calibrate_timestamps(), Relaxed);
        set_startup();
        return 0;
    }
    let (s, ns) = monotonic_now();
    let tics_per_sec = i64::from(XSLT_TIMESTAMP_TICS_PER_SEC);
    let mut tics = (s - STARTUP_SEC.load(Relaxed)) * tics_per_sec;
    tics += (ns - STARTUP_NSEC.load(Relaxed)) / (1_000_000_000 / tics_per_sec);
    tics -= CALIBRATION.load(Relaxed);
    tics as c_long
}

/// `xsltCalibrateAdjust` (xsltutils.c): corrects the calibration by
/// `delta`, a negative time a template was found to take.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltCalibrateAdjust(long delta);
/// ```
pub fn xsltCalibrateAdjust(delta: c_long) {
    CALIBRATION.fetch_add(i64::from(delta), core::sync::atomic::Ordering::Relaxed);
}

// ═══════════════════════════════════════════════════════════════════════════════
// Collation locales (xsltlocale.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// `xsltNewLocale` (xsltlocale.c): the collation locale (a `locale_t`
/// with LC_COLLATE only) of a language tag, or NULL when none is
/// installed.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void *xsltNewLocale(const xmlChar *languageTag, int lowerFirst);
/// ```
pub unsafe extern "C" fn xsltNewLocale(
    languageTag: *const xmlChar,
    _lowerFirst: c_int,
) -> *mut c_void {
    // libxslt 1.1.39 xsltlocale.c xsltNewLocale (XSLT_LOCALE_POSIX):
    // "pt-br" becomes "pt_BR.UTF-8", a collation locale; then the
    // language alone; then, for a two-letter language, its most common
    // region (xsltDefaultRegion).
    if languageTag.is_null() {
        return ptr::null_mut();
    }
    let tag = std::ffi::CStr::from_ptr(languageTag as *const c_char).to_bytes();
    let open = |name: &[u8]| {
        let mut z = name.to_vec();
        z.extend_from_slice(b".UTF-8\0");
        libc::newlocale(
            LC_COLLATE_MASK,
            z.as_ptr().cast::<c_char>(),
            ptr::null_mut(),
        )
    };
    let lang: Vec<u8> = tag
        .iter()
        .take(XSLTMAX_ISO639LANGLEN)
        .take_while(|c| c.is_ascii_alphabetic())
        .map(u8::to_ascii_lowercase)
        .collect();
    if lang.is_empty() {
        return ptr::null_mut();
    }
    let rest = &tag[lang.len()..];
    if !rest.is_empty() {
        let Some(country) = rest.strip_prefix(b"-") else {
            return ptr::null_mut();
        };
        let region: Vec<u8> = country
            .iter()
            .take(XSLTMAX_ISO3166CNTRYLEN)
            .take_while(|c| c.is_ascii_alphabetic())
            .map(u8::to_ascii_uppercase)
            .collect();
        if region.is_empty() || region.len() != country.len() {
            return ptr::null_mut();
        }
        let locale = open(&[lang.as_slice(), b"_", &region].concat());
        if !locale.is_null() {
            return locale;
        }
    }
    let locale = open(&lang);
    if !locale.is_null() {
        return locale;
    }
    if lang.len() != 2 {
        return ptr::null_mut();
    }
    match xslt_default_region(lang[0], lang[1]) {
        Some(region) => open(&[lang.as_slice(), b"_", region].concat()),
        None => ptr::null_mut(),
    }
}

/// `XSLTMAX_ISO639LANGLEN` and `XSLTMAX_ISO3166CNTRYLEN` (xsltlocale.c).
const XSLTMAX_ISO639LANGLEN: usize = 8;
const XSLTMAX_ISO3166CNTRYLEN: usize = 8;

/// `xsltDefaultRegion` (xsltlocale.c): the most common region of a
/// two-letter language, from the locales of glibc 2.3.3.
fn xslt_default_region(c0: u8, c: u8) -> Option<&'static [u8]> {
    let region: &[u8] = match (c0, c) {
        (b'a', b'a' | b'm') | (b'o', b'm') | (b's', b'o') => b"ET",
        (b'a', b'f') | (b's', b't') | (b'x', b'h') | (b'z', b'u') => b"ZA",
        (b'a', b'n') | (b'c', b'a') | (b'e', b's' | b'u') | (b'g', b'l') => b"ES",
        (b'a', b'r') => b"AE",
        (b'a', b'z') => b"AZ",
        (b'b', b'e') => b"BY",
        (b'b', b'g') => b"BG",
        (b'b', b'n') => b"BD",
        (b'b', b'r') | (b'f', b'r') => b"FR",
        (b'b', b's') => b"BA",
        (b'c', b's') => b"CZ",
        (b'c', b'y') | (b'g', b'v') | (b'k', b'w') => b"GB",
        (b'd', b'a') => b"DK",
        (b'd', b'e') => b"DE",
        (b'e', b'l') => b"GR",
        (b'e', b'n' | b'o') => b"US",
        (b'e', b't') => b"EE",
        (b'f', b'a') => b"IR",
        (b'f', b'i') => b"FI",
        (b'f', b'o') => b"FO",
        (b'g', b'a') => b"IE",
        (b'h', b'e') | (b'i', b'w') => b"IL",
        (b'h', b'i') | (b'm', b'l' | b'r') | (b'p', b'a') | (b't', b'a' | b'e') => b"IN",
        (b'h', b'r') => b"HT",
        (b'h', b'u') => b"HU",
        (b'i', b'd') => b"ID",
        (b'i', b's') => b"IS",
        (b'i', b't') => b"IT",
        (b'j', b'a') => b"JP",
        (b'k', b'l') => b"GL",
        (b'k', b'o') => b"KR",
        (b'l', b't') => b"LT",
        (b'l', b'v') => b"LV",
        (b'm', b'k') => b"MK",
        (b'm', b'n') => b"MN",
        (b'm', b's') => b"MY",
        (b'm', b't') => b"MT",
        (b'n', b'b' | b'n' | b'o') | (b's', b'e') => b"NO",
        (b'n', b'e') => b"NP",
        (b'n', b'l') => b"NL",
        (b'p', b'l') => b"PL",
        (b'p', b't') => b"PT",
        (b'r', b'o') => b"RO",
        (b'r', b'u') | (b't', b't') => b"RU",
        (b's', b'h') => b"YU",
        (b's', b'k') => b"SK",
        (b's', b'l') => b"SI",
        (b's', b'q') => b"AL",
        (b's', b'v') => b"SE",
        (b't', b'h') => b"TH",
        (b't', b'i') => b"ER",
        (b't', b'r') => b"TR",
        (b'u', b'k') => b"UA",
        (b'u', b'r') => b"PK",
        (b'v', b'i') => b"VN",
        (b'w', b'a') => b"BE",
        (b'z', b'h') => b"CN",
        _ => return None,
    };
    Some(region)
}

/// `xsltFreeLocale` (xsltlocale.c): free a locale created by
/// `xsltNewLocale`.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltFreeLocale(void *locale);
/// ```
pub unsafe extern "C" fn xsltFreeLocale(locale: *mut c_void) {
    if !locale.is_null() {
        libc::freelocale(locale as libc::locale_t);
    }
}



extern "C" {
    /// glibc's strxfrm_l (string.h, POSIX.1-2008), which the libc crate
    /// does not declare for this target.
    fn strxfrm_l(
        dest: *mut c_char,
        src: *const c_char,
        n: libc::size_t,
        locale: libc::locale_t,
    ) -> libc::size_t;
}

/// `xsltStrxfrm` (xsltlocale.c): the collation key of `string` in
/// `locale`, a string the caller frees with xmlFree; NULL on error.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xmlChar *xsltStrxfrm(void *locale, const xmlChar *string);
/// ```
pub unsafe extern "C" fn xsltStrxfrm(locale: *mut c_void, string: *const xmlChar) -> *mut xmlChar {
    if string.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: `locale` is a locale_t of xsltNewLocale and `string` a
    // NUL-terminated string (the callers' contract); strxfrm_l writes at
    // most `xstrlen` bytes into the buffer allocated for them.
    let xstrlen = strxfrm_l(ptr::null_mut(), string.cast::<c_char>(), 0, locale.cast()) + 1;
    let xstr = xmlMallocImpl(xstrlen).cast::<xmlChar>();
    if xstr.is_null() {
        crate::libxml2::xslt::errors::transform_error_msg(
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            b"xsltStrxfrm : out of memory error\n",
        );
        return ptr::null_mut();
    }
    let r = strxfrm_l(
        xstr.cast::<c_char>(),
        string.cast::<c_char>(),
        xstrlen,
        locale.cast(),
    );
    if r >= xstrlen {
        crate::libxml2::xslt::errors::transform_error_msg(
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            b"xsltStrxfrm : strxfrm failed\n",
        );
        crate::libxml2::abi::allocator::xmlFreeImpl(xstr.cast());
        return ptr::null_mut();
    }
    xstr
}

// ═══════════════════════════════════════════════════════════════════════════════
// Debugger hooks (debugxslt.c)
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// Profiling (profiler.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// `xsltSaveProfiling` (xsltutils.c): writes the profile of a transformation
/// run with profiling on to `output`: the templates called, by time spent,
/// then their call graph and an index.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// void xsltSaveProfiling(xsltTransformContextPtr ctxt, FILE *output);
/// ```
///
/// # Safety
///
/// `ctxt` must be NULL or a live transform context; `output` NULL or an
/// open `FILE`.
pub unsafe fn xsltSaveProfiling(
    ctxt: *mut _xsltTransformContext,
    output: *mut libc::FILE,
) {
    if output.is_null() || ctxt.is_null() || (*ctxt).profile == 0 {
        return;
    }
    save_profiling(ctxt, output);
}


/// xsltutils.c `MAX_TEMPLATES`: the most templates a profile lists.
const MAX_TEMPLATES: usize = 10000;

/// The bytes of the C string `s` (empty for NULL).
///
/// # Safety
///
/// `s` must be NULL or a valid NUL-terminated string.
unsafe fn c_bytes<'a>(s: *const xmlChar) -> &'a [u8] {
    if s.is_null() {
        b""
    } else {
        std::ffi::CStr::from_ptr(s.cast()).to_bytes()
    }
}

/// xsltutils.c `pretty_templ_match`: the template's match pattern without
/// its spaces, then `[mode]`, at most 1000 bytes in all.
///
/// # Safety
///
/// `templ` must be a live template.
unsafe fn pretty_templ_match(templ: *mut _xsltTemplate) -> std::ffi::CString {
    let src = c_bytes((*templ).r#match);
    let mut dst: Vec<u8> = Vec::new();
    let mut j = 0;
    while dst.len() < 1000 && j < src.len() {
        while j < src.len() && src[j] == b' ' {
            j += 1;
        }
        if j == src.len() {
            // C copies the terminating NUL here, which ends the string
            // whatever it appends after it.
            return std::ffi::CString::new(dst).unwrap_or_default();
        }
        dst.push(src[j]);
        j += 1;
    }
    if dst.len() < 998 && !(*templ).mode.is_null() {
        dst.push(b'[');
        for &b in c_bytes((*templ).mode) {
            if dst.len() >= 999 {
                break;
            }
            dst.push(b);
        }
        dst.push(b']');
    }
    std::ffi::CString::new(dst).unwrap_or_default()
}

/// A template's name, else its pretty match (`templ->name ? name :
/// pretty_templ_match(templ)`).
///
/// # Safety
///
/// `templ` must be a live template.
unsafe fn templ_label(templ: *mut _xsltTemplate) -> std::ffi::CString {
    if (*templ).name.is_null() {
        pretty_templ_match(templ)
    } else {
        std::ffi::CString::new(c_bytes((*templ).name)).unwrap_or_default()
    }
}

/// `snprintf(buf, 20, fmt, ...)` for one double, as xsltSaveProfiling
/// formats its columns.
fn fmt_f64(fmt: &std::ffi::CStr, v: f64) -> [c_char; 20] {
    let mut buf: [c_char; 20] = [0; 20];
    // SAFETY: buf holds 20 bytes; fmt takes one double.
    unsafe { libc::snprintf(buf.as_mut_ptr(), buf.len(), fmt.as_ptr(), v) };
    buf
}

/// `snprintf(buf, 20, "%6d/%d", a, b)`.
fn fmt_called(a: c_int, b: c_int) -> [c_char; 20] {
    let mut buf: [c_char; 20] = [0; 20];
    // SAFETY: buf holds 20 bytes; the format takes two ints.
    unsafe { libc::snprintf(buf.as_mut_ptr(), buf.len(), c"%6d/%d".as_ptr(), a, b) };
    buf
}

/// `(float)t / XSLT_TIMESTAMP_TICS_PER_SEC`, a float promoted to double.
#[allow(clippy::cast_precision_loss)]
fn tics_seconds(t: c_long) -> f64 {
    f64::from(t as f32 / XSLT_TIMESTAMP_TICS_PER_SEC as f32)
}

/// The body of `xsltSaveProfiling` (xsltutils.c), written with the C
/// library's `fprintf` and `snprintf` so the columns come out as C's.
///
/// # Safety
///
/// `ctxt` must be a live transform context, `output` an open `FILE`.
#[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
#[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
unsafe fn save_profiling(ctxt: *mut _xsltTransformContext, output: *mut libc::FILE) {
    let mut templates: Vec<*mut _xsltTemplate> = Vec::new();
    let mut style = (*ctxt).style;
    while !style.is_null() {
        let mut templ1 = (*style).templates;
        while !templ1.is_null() {
            if templates.len() >= MAX_TEMPLATES {
                break;
            }
            if (*templ1).nbCalls > 0 {
                templates.push(templ1);
            }
            templ1 = (*templ1).next;
        }
        style = crate::libxml2::abi::exports_xslt_apply::xsltNextImport(style);
    }
    let nb = templates.len();
    // C's exchange sort, ties included, so equal times keep its order.
    for i in 0..nb.saturating_sub(1) {
        for j in i + 1..nb {
            let (a, b) = (templates[i], templates[j]);
            if (*a).time <= (*b).time || ((*a).time == (*b).time && (*a).nbCalls <= (*b).nbCalls) {
                templates.swap(i, j);
            }
        }
    }

    // The flat profile.
    libc::fprintf(
        output,
        c"%6s%20s%20s%10s  Calls Tot 100us Avg\n\n".as_ptr(),
        c"number".as_ptr(),
        c"match".as_ptr(),
        c"name".as_ptr(),
        c"mode".as_ptr(),
    );
    let mut total: c_int = 0;
    let mut totalt: std::os::raw::c_ulong = 0;
    for (i, &templ1) in templates.iter().enumerate() {
        libc::fprintf(output, c"%5d ".as_ptr(), i as c_int);
        let columns = [
            ((*templ1).r#match.cast_const(), 20, c"%s\n%26s", c"%20s"),
            ((*templ1).name, 20, c"%s\n%46s", c"%20s"),
            ((*templ1).mode, 10, c"%s\n%56s", c"%10s"),
        ];
        for (text, width, long, short) in columns {
            if text.is_null() {
                libc::fprintf(output, short.as_ptr(), c"".as_ptr());
            } else if c_bytes(text).len() > width {
                libc::fprintf(output, long.as_ptr(), text.cast::<c_char>(), c"".as_ptr());
            } else {
                libc::fprintf(output, short.as_ptr(), text.cast::<c_char>());
            }
        }
        libc::fprintf(output, c" %6d".as_ptr(), (*templ1).nbCalls);
        libc::fprintf(
            output,
            c" %6ld %6ld\n".as_ptr(),
            (*templ1).time,
            (*templ1).time / ((*templ1).nbCalls as std::os::raw::c_ulong),
        );
        total = total.wrapping_add((*templ1).nbCalls);
        totalt = totalt.wrapping_add((*templ1).time);
    }
    libc::fprintf(
        output,
        c"\n%30s%26s %6d %6ld\n".as_ptr(),
        c"Total".as_ptr(),
        c"".as_ptr(),
        total,
        totalt,
    );

    // The call graph: each template's time in the templates it calls,
    // with one more slot for the transformation itself (a NULL caller).
    let called = |t: *mut _xsltTemplate| -> &[*mut _xsltTemplate] {
        let n = usize::try_from((*t).templNr).unwrap_or(0);
        if n == 0 || (*t).templCalledTab.is_null() {
            &[]
        } else {
            core::slice::from_raw_parts((*t).templCalledTab, n)
        }
    };
    let count = |t: *mut _xsltTemplate, l: usize| -> c_int { *(*t).templCountTab.add(l) };
    let mut childt: Vec<c_int> = vec![0; nb + 1];
    for (i, &templ1) in templates.iter().enumerate() {
        for &templ2 in &templates {
            for &c in called(templ2) {
                if c == templ1 {
                    childt[i] =
                        (childt[i] as std::os::raw::c_ulong).wrapping_add((*templ2).time) as c_int;
                }
            }
        }
    }
    libc::fprintf(
        output,
        c"\nindex %% time    self  children    called     name\n".as_ptr(),
    );
    for (i, &templ1) in templates.iter().enumerate() {
        // The callers.
        for (j, &templ2) in called(templ1).iter().enumerate() {
            let k = templates.iter().position(|&t| t == templ2).unwrap_or(nb);
            let t = if templ2.is_null() {
                totalt
            } else {
                (*templ2).time
            };
            let times = fmt_f64(c"%8.3f", tics_seconds(t as c_long));
            let timec = fmt_f64(c"%8.3f", tics_seconds(c_long::from(childt[k])));
            let calls = fmt_called(count(templ1, j), (*templ1).nbCalls);
            let label = if templ2.is_null() {
                std::ffi::CString::from(c"-")
            } else {
                templ_label(templ2)
            };
            libc::fprintf(
                output,
                c"             %-8s %-8s %-12s     %s [%d]\n".as_ptr(),
                times.as_ptr(),
                timec.as_ptr(),
                calls.as_ptr(),
                label.as_ptr(),
                k as c_int,
            );
        }
        // The template itself.
        let mut ix: [c_char; 20] = [0; 20];
        libc::snprintf(ix.as_mut_ptr(), ix.len(), c"[%d]".as_ptr(), i as c_int);
        let timep = fmt_f64(
            c"%6.2f",
            f64::from((*templ1).time as f32) * 100.0 / totalt as f64,
        );
        let times = fmt_f64(c"%8.3f", tics_seconds((*templ1).time as c_long));
        let timec = fmt_f64(c"%8.3f", tics_seconds(c_long::from(childt[i])));
        let label = templ_label(templ1);
        libc::fprintf(
            output,
            c"%-5s %-6s %-8s %-8s %6d     %s [%d]\n".as_ptr(),
            ix.as_ptr(),
            timep.as_ptr(),
            times.as_ptr(),
            timec.as_ptr(),
            (*templ1).nbCalls,
            label.as_ptr(),
            i as c_int,
        );
        // The callees: the templates whose callers include this one.
        let mut calls_out: c_int = 0;
        for &templ2 in &templates {
            for (l, &c) in called(templ2).iter().enumerate() {
                if c == templ1 {
                    calls_out = calls_out.wrapping_add(count(templ2, l));
                }
            }
        }
        for (k, &templ2) in templates.iter().enumerate() {
            for (l, &c) in called(templ2).iter().enumerate() {
                if c == templ1 {
                    let times = fmt_f64(c"%8.3f", tics_seconds((*templ2).time as c_long));
                    let timec = fmt_f64(c"%8.3f", tics_seconds(c_long::from(childt[k])));
                    let calls = fmt_called(count(templ2, l), calls_out);
                    let label = templ_label(templ2);
                    libc::fprintf(
                        output,
                        c"             %-8s %-8s %-12s     %s [%d]\n".as_ptr(),
                        times.as_ptr(),
                        timec.as_ptr(),
                        calls.as_ptr(),
                        label.as_ptr(),
                        k as c_int,
                    );
                }
            }
        }
        libc::fprintf(
            output,
            c"-----------------------------------------------\n".as_ptr(),
        );
    }

    libc::fprintf(output, c"\x0c\nIndex by function name\n".as_ptr());
    for (i, &templ1) in templates.iter().enumerate() {
        let label = templ_label(templ1);
        let url = (*(*(*templ1).style).doc).URL;
        libc::fprintf(
            output,
            c"[%d] %s (%s:%d)\n".as_ptr(),
            i as c_int,
            label.as_ptr(),
            url.cast::<c_char>(),
            c_int::from((*(*templ1).elem).line),
        );
    }
    libc::fprintf(output, c"\x0c\n".as_ptr());
}


// ═══════════════════════════════════════════════════════════════════════════════
// Serialization (xsltutils.c)
// ═══════════════════════════════════════════════════════════════════════════════


// ═══════════════════════════════════════════════════════════════════════════════
// Document list (documents.c)
// ═══════════════════════════════════════════════════════════════════════════════

/// `xsltNewDocument` (documents.c): wrap a document in a `_xsltDocument`
/// shell (the doc itself stays owned by the caller).
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xsltDocumentPtr xsltNewDocument(xsltTransformContextPtr ctxt,
///                                 xmlDocPtr doc);
/// ```
pub unsafe fn xsltNewDocument(
    ctxt: *mut _xsltTransformContext,
    doc: *mut _xmlDoc,
) -> *mut _xsltDocument {
    if ctxt.is_null() || doc.is_null() {
        return ptr::null_mut();
    }
    let wrapper = libc::calloc(1, size_of::<_xsltDocument>()) as *mut _xsltDocument;
    if wrapper.is_null() {
        return ptr::null_mut();
    }
    (*wrapper).doc = doc;
    // Chain onto the context's document list.
    (*wrapper).next = (*ctxt).docList;
    (*ctxt).docList = wrapper;
    wrapper
}


/// `xsltFindDocument` (documents.c): find the `_xsltDocument` wrapper for a
/// document in the context's lists.
///
/// # UPSTREAM-PARITY
///
/// ```c
/// xsltDocumentPtr xsltFindDocument(xsltTransformContextPtr ctxt,
///                                  xmlDocPtr doc);
/// ```
pub unsafe fn xsltFindDocument(
    ctxt: *mut _xsltTransformContext,
    doc: *mut _xmlDoc,
) -> *mut _xsltDocument {
    if ctxt.is_null() || doc.is_null() {
        return ptr::null_mut();
    }
    let mut cur = (*ctxt).docList;
    while !cur.is_null() {
        if (*cur).doc == doc {
            return cur;
        }
        cur = (*cur).next;
    }
    // documents.c: the stylesheet's own document gives the source
    // document's info.
    if !(*ctxt).style.is_null() && doc == (*(*ctxt).style).doc {
        return (*ctxt).document;
    }
    ptr::null_mut()
}

