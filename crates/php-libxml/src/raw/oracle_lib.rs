// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The libxml2 the oracle tests compare against: 2.9.14, the version C PHP
//! links on the reference system, loaded from its shared library.
//!
//! The oracle tests check the safe ports in [`crate::port`] against libxml2.
//! libxml2 is no longer linked into the crate (the `libxml2` module replaces
//! it and exports its symbols), so calling it through [`crate::ffi`] would
//! compare the ports with our own code. The oracles therefore load the
//! system library (`PHP_LIBXML_ORACLE`, else
//! `/usr/lib/x86_64-linux-gnu/libxml2.so.2`) with `RTLD_DEEPBIND`, so that
//! its own calls stay inside it, and call it through the symbols it exports.
//! A test whose library is missing, or is not 2.9.14, says so and passes
//! without comparing.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::OnceLock;

/// The loaded library.
pub(crate) struct Lib(*mut c_void);

// SAFETY: the handle is only used to look symbols up, which dlsym allows
// from any thread.
unsafe impl Send for Lib {}
// SAFETY: as for Send.
unsafe impl Sync for Lib {}

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

const RTLD_NOW: c_int = 2;
const RTLD_LOCAL: c_int = 0;
const RTLD_DEEPBIND: c_int = 8;

/// The version the oracles must be.
const WANTED: &str = "20914";

impl Lib {
    /// The address of `name` in the library.
    ///
    /// # Panics
    /// When the library does not export `name`.
    pub(crate) fn sym(&self, name: &str) -> *mut c_void {
        let c = CString::new(name).unwrap_or_default();
        // SAFETY: a live handle and a C string.
        let p = unsafe { dlsym(self.0, c.as_ptr()) };
        assert!(!p.is_null(), "libxml2 has no {name}");
        p
    }

    /// The function `name`, as a pointer of type `F`.
    ///
    /// # Safety
    /// `F` must be the function's C signature, as an `unsafe extern "C" fn`.
    pub(crate) unsafe fn func<F: Copy>(&self, name: &str) -> F {
        let p = self.sym(name);
        assert_eq!(size_of::<F>(), size_of::<*mut c_void>());
        // SAFETY: the caller gives the symbol's real signature.
        unsafe { std::mem::transmute_copy(&p) }
    }

    /// Frees memory the library allocated, through its `xmlFree`.
    ///
    /// # Safety
    /// `p` must be NULL or memory the library allocated.
    pub(crate) unsafe fn free(&self, p: *mut c_void) {
        if p.is_null() {
            return;
        }
        // SAFETY: xmlFree is a global holding the library's deallocator.
        unsafe {
            let slot = self
                .sym("xmlFree")
                .cast::<unsafe extern "C" fn(*mut c_void)>();
            (*slot)(p);
        }
    }

    /// The bytes of a string the library allocated, which is then freed.
    ///
    /// # Safety
    /// `p` must be NULL or a NUL-terminated string the library allocated.
    pub(crate) unsafe fn take(&self, p: *mut u8) -> Option<Vec<u8>> {
        if p.is_null() {
            return None;
        }
        // SAFETY: as the caller guarantees.
        let v = unsafe { CStr::from_ptr(p.cast()) }.to_bytes().to_vec();
        // SAFETY: as the caller guarantees.
        unsafe { self.free(p.cast()) };
        Some(v)
    }
}

/// Whether the oracle library is missing, for a test to return early.
pub(crate) fn absent() -> bool {
    lib().is_none()
}

/// libxml2 2.9.14.
///
/// # Panics
/// When it cannot be loaded: a test checks [`absent`] first.
pub(crate) fn c() -> &'static Lib {
    lib().expect("libxml2 2.9.14 is not loaded")
}

/// libxml2 2.9.14, or None (with a note on stderr, once) when it cannot be
/// loaded.
pub(crate) fn lib() -> Option<&'static Lib> {
    static LIB: OnceLock<Option<Lib>> = OnceLock::new();
    LIB.get_or_init(|| {
        let path = std::env::var("PHP_LIBXML_ORACLE")
            .unwrap_or_else(|_| "/usr/lib/x86_64-linux-gnu/libxml2.so.2".to_owned());
        let c = CString::new(path.clone()).ok()?;
        // SAFETY: a C string path; RTLD_DEEPBIND keeps the library's own
        // calls on its own symbols rather than ours.
        let h = unsafe { dlopen(c.as_ptr(), RTLD_NOW | RTLD_LOCAL | RTLD_DEEPBIND) };
        if h.is_null() {
            eprintln!("oracle: {path} cannot be loaded; not comparing with libxml2 2.9.14");
            return None;
        }
        let lib = Lib(h);
        // SAFETY: xmlParserVersion is a `const char *` global.
        let version = unsafe {
            let slot = lib.sym("xmlParserVersion").cast::<*const c_char>();
            CStr::from_ptr(*slot).to_string_lossy().into_owned()
        };
        if version != WANTED {
            eprintln!("oracle: {path} is libxml2 {version}, not 2.9.14; not comparing");
            return None;
        }
        // SAFETY: xmlInitParser takes no arguments.
        unsafe { lib.func::<unsafe extern "C" fn()>("xmlInitParser")() };
        Some(lib)
    })
    .as_ref()
}

/// Calls the library's function `$name`, of C signature `fn($($t),*) ->
/// $r`, with the `$arg`s: `c_call!(lib, xmlFoo(a => *const u8, b => c_int)
/// -> c_int)`. The address is looked up once per call site.
macro_rules! c_call {
    ($lib:expr, $name:ident($($arg:expr => $t:ty),* $(,)?) $(-> $r:ty)?) => {{
        static ADDR: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let addr = *ADDR.get_or_init(|| $lib.sym(stringify!($name)) as usize);
        let f = std::mem::transmute::<usize, unsafe extern "C" fn($($t),*) $(-> $r)?>(addr);
        f($($arg),*)
    }};
}
pub(crate) use c_call;

/// 2.9.14's structured errors, passed on to ours without their parser
/// context, whose layout 2.9.14 does not share with us.
unsafe extern "C" fn trampoline(user: *mut c_void, err: *mut crate::ffi::xmlError) {
    if err.is_null() {
        return;
    }
    // SAFETY: 2.9.14 passes a live error record, whose layout is ours.
    let mut copy = unsafe { std::ptr::read(err) };
    copy.ctxt = std::ptr::null_mut();
    // SAFETY: a live record for the duration of the call.
    unsafe { super::errors::structured_trampoline(user, &raw mut copy) };
}

/// Runs `f`, a call into 2.9.14, with 2.9.14's errors seen as ours: each
/// one reaches our structured handler (so the internal-errors list gets
/// it as it would get ours), and its last error becomes our last error.
pub(crate) fn errors_of<R>(f: impl FnOnce() -> R) -> R {
    use crate::ffi;
    let lib = c();
    // SAFETY: plain calls into 2.9.14's per-thread state; its last-error
    // record has our layout, and xmlCopyError copies its strings.
    unsafe {
        type CStructuredErrorFunc = Option<unsafe extern "C" fn(*mut c_void, *mut ffi::xmlError)>;
        c_call!(lib, xmlResetLastError());
        c_call!(lib, xmlSetStructuredErrorFunc(std::ptr::null_mut() => *mut c_void, Some(trampoline) => CStructuredErrorFunc));
        let r = f();
        let e = c_call!(lib, xmlGetLastError() -> *mut ffi::xmlError);
        if e.is_null() || (*e).code == ffi::XML_ERR_OK {
            ffi::xmlResetLastError();
        } else {
            ffi::xmlCopyError(e, ffi::__xmlLastError());
        }
        r
    }
}
