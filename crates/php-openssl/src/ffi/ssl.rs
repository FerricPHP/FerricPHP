// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What the crate takes from libssl while TLS runs on rustls (the
//! `libssl-tls` feature off): the check of the `ssl` context's `ciphers`
//! list (`SSL_CTX_set_cipher_list`), the security level a new context
//! starts at (which `local_cert` and `dh_param` are judged by) and the
//! `SSL_SESSION` behind `Openssl\Session` (`d2i`/`i2d`, PEM and the getters
//! PHP reads). They are fallbacks, as C's code: libssl is not linked
//! (`build.rs` makes these symbols stubs that load it on their first call),
//! so a PHP process loads it only when a script reaches one of them.
//!
//! With `libssl-tls` on, the same declarations bind to the libssl the
//! `openssl` crate links.

use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr};
use std::ptr::{self, NonNull};

use super::{Bio, BIO};

#[cfg(not(feature = "libssl-tls"))]
include!(concat!(env!("OUT_DIR"), "/lazy_ssl.rs"));

opaque!(SSL_CTX, SSL_METHOD, SSL_SESSION, SSL_CIPHER);

type PemPasswordCb = unsafe extern "C" fn(*mut c_char, c_int, c_int, *mut c_void) -> c_int;

#[allow(clippy::upper_case_acronyms)]
extern "C" {
    fn TLS_method() -> *const SSL_METHOD;
    fn SSL_CTX_new(m: *const SSL_METHOD) -> *mut SSL_CTX;
    fn SSL_CTX_free(c: *mut SSL_CTX);
    fn SSL_CTX_set_cipher_list(c: *mut SSL_CTX, s: *const c_char) -> c_int;
    fn SSL_CTX_get_security_level(c: *const SSL_CTX) -> c_int;

    fn d2i_SSL_SESSION(
        a: *mut *mut SSL_SESSION,
        pp: *mut *const u8,
        len: c_long,
    ) -> *mut SSL_SESSION;
    fn i2d_SSL_SESSION(s: *const SSL_SESSION, pp: *mut *mut u8) -> c_int;
    fn PEM_read_bio_SSL_SESSION(
        bp: *mut BIO,
        x: *mut *mut SSL_SESSION,
        cb: Option<PemPasswordCb>,
        u: *mut c_void,
    ) -> *mut SSL_SESSION;
    fn PEM_write_bio_SSL_SESSION(bp: *mut BIO, x: *const SSL_SESSION) -> c_int;
    fn SSL_SESSION_free(s: *mut SSL_SESSION);
    fn SSL_SESSION_up_ref(s: *mut SSL_SESSION) -> c_int;
    fn SSL_SESSION_get_id(s: *const SSL_SESSION, len: *mut c_uint) -> *const u8;
    fn SSL_SESSION_is_resumable(s: *const SSL_SESSION) -> c_int;
    fn SSL_SESSION_get_timeout(s: *const SSL_SESSION) -> c_long;
    fn SSL_SESSION_get_time(s: *const SSL_SESSION) -> c_long;
    fn SSL_SESSION_get_protocol_version(s: *const SSL_SESSION) -> c_int;
    fn SSL_SESSION_get0_cipher(s: *const SSL_SESSION) -> *const SSL_CIPHER;
    fn SSL_CIPHER_get_name(c: *const SSL_CIPHER) -> *const c_char;
    fn SSL_SESSION_has_ticket(s: *const SSL_SESSION) -> c_int;
    fn SSL_SESSION_get_ticket_lifetime_hint(s: *const SSL_SESSION) -> c_ulong;
}

/// `SSL_CTX_set_cipher_list` on a fresh `SSL_CTX_new(TLS_method())`:
/// whether `list` (up to its first NUL, as C reads it) selects a cipher.
/// A list that selects none leaves libssl's errors on the queue
/// (`SSL_R_NO_CIPHER_MATCH`, ...), as C's call does.
pub fn cipher_list_selects(list: &[u8]) -> bool {
    let c = super::to_cstring(list);
    // SAFETY: a fresh context, freed below; `c` is NUL-terminated.
    unsafe {
        let ctx = SSL_CTX_new(TLS_method());
        if ctx.is_null() {
            return false;
        }
        let ok = SSL_CTX_set_cipher_list(ctx, c.as_ptr()) == 1;
        SSL_CTX_free(ctx);
        ok
    }
}

/// `SSL_CTX_get_security_level` of a fresh `SSL_CTX_new(TLS_method())`:
/// the level the build and the system configuration give a context (C's
/// contexts start with it; the configuration is read once a process, so
/// the first answer is kept); 1, OpenSSL's built-in default, if no context
/// can be made.
#[must_use]
pub fn default_security_level() -> i32 {
    static LEVEL: std::sync::OnceLock<i32> = std::sync::OnceLock::new();
    // SAFETY: a fresh context, freed below.
    *LEVEL.get_or_init(|| unsafe {
        let ctx = SSL_CTX_new(TLS_method());
        if ctx.is_null() {
            return 1;
        }
        let level = SSL_CTX_get_security_level(ctx);
        SSL_CTX_free(ctx);
        level
    })
}

/// An owned reference to an `SSL_SESSION`.
pub struct Session(NonNull<SSL_SESSION>);

// SAFETY: `SSL_SESSION` is reference counted with atomic counts; the
// getters used here only read it.
unsafe impl Send for Session {}
// SAFETY: as above.
unsafe impl Sync for Session {}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Session({:p})", self.0.as_ptr())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: one reference, released once.
        unsafe { SSL_SESSION_free(self.0.as_ptr()) };
    }
}

impl Clone for Session {
    fn clone(&self) -> Self {
        // SAFETY: a live session; the new reference is released by Drop.
        unsafe { SSL_SESSION_up_ref(self.0.as_ptr()) };
        Session(self.0)
    }
}

impl Session {
    /// `d2i_SSL_SESSION(NULL, &p, len)`.
    pub fn from_der(der: &[u8]) -> Option<Self> {
        let mut p = der.as_ptr();
        let len = c_long::try_from(der.len()).unwrap_or(c_long::MAX);
        // SAFETY: `p` points at `len` readable bytes.
        NonNull::new(unsafe { d2i_SSL_SESSION(ptr::null_mut(), &raw mut p, len) }).map(Session)
    }

    /// `PEM_read_bio_SSL_SESSION(BIO_new_mem_buf(data), NULL, NULL, NULL)`;
    /// `None` also when the BIO cannot be made.
    pub fn from_pem(data: &[u8]) -> Option<Self> {
        let bio = Bio::mem_buf(data)?;
        // SAFETY: a valid BIO; no callback, as PHP passes none.
        let s = unsafe {
            PEM_read_bio_SSL_SESSION(bio.as_ptr(), ptr::null_mut(), None, ptr::null_mut())
        };
        NonNull::new(s).map(Session)
    }

    /// `i2d_SSL_SESSION`; `None` when it gives no bytes.
    pub fn to_der(&self) -> Option<Vec<u8>> {
        // SAFETY: the first call measures, the second writes exactly that
        // many bytes into `out`.
        unsafe {
            let len = usize::try_from(i2d_SSL_SESSION(self.0.as_ptr(), ptr::null_mut()))
                .ok()
                .filter(|&l| l > 0)?;
            let mut out = vec![0u8; len];
            let mut p = out.as_mut_ptr();
            i2d_SSL_SESSION(self.0.as_ptr(), &raw mut p);
            Some(out)
        }
    }

    /// `PEM_write_bio_SSL_SESSION` into a memory BIO; `None` when the BIO
    /// cannot be made or the write fails.
    pub fn to_pem(&self) -> Option<Vec<u8>> {
        let bio = Bio::mem()?;
        // SAFETY: valid BIO and session.
        if unsafe { PEM_write_bio_SSL_SESSION(bio.as_ptr(), self.0.as_ptr()) } == 0 {
            return None;
        }
        Some(bio.contents())
    }

    /// `SSL_SESSION_get_id`.
    pub fn id(&self) -> Vec<u8> {
        let mut len: c_uint = 0;
        // SAFETY: the id lives in the session, `len` bytes long.
        unsafe {
            let p = SSL_SESSION_get_id(self.0.as_ptr(), &raw mut len);
            if p.is_null() || len == 0 {
                return Vec::new();
            }
            std::slice::from_raw_parts(p, len as usize).to_vec()
        }
    }

    /// `SSL_SESSION_is_resumable`.
    pub fn is_resumable(&self) -> bool {
        // SAFETY: a live session; the getter only reads it.
        unsafe { SSL_SESSION_is_resumable(self.0.as_ptr()) != 0 }
    }

    /// `SSL_SESSION_get_timeout`.
    #[allow(clippy::useless_conversion)] // `c_long` is 32 bits on some targets
    pub fn timeout(&self) -> i64 {
        // SAFETY: as above.
        i64::from(unsafe { SSL_SESSION_get_timeout(self.0.as_ptr()) })
    }

    /// `SSL_SESSION_get_time`.
    #[allow(clippy::useless_conversion)] // as above
    pub fn time(&self) -> i64 {
        // SAFETY: as above.
        i64::from(unsafe { SSL_SESSION_get_time(self.0.as_ptr()) })
    }

    /// `SSL_SESSION_get_protocol_version`.
    pub fn protocol_version(&self) -> i32 {
        // SAFETY: as above.
        unsafe { SSL_SESSION_get_protocol_version(self.0.as_ptr()) }
    }

    /// `SSL_CIPHER_get_name(SSL_SESSION_get0_cipher(s))`; `None` without a
    /// cipher.
    pub fn cipher_name(&self) -> Option<Vec<u8>> {
        // SAFETY: the cipher is one of the library's static table entries
        // (or NULL); its name is a static NUL-terminated string.
        unsafe {
            let c = SSL_SESSION_get0_cipher(self.0.as_ptr());
            if c.is_null() {
                return None;
            }
            let name = SSL_CIPHER_get_name(c);
            (!name.is_null()).then(|| CStr::from_ptr(name).to_bytes().to_vec())
        }
    }

    /// `SSL_SESSION_has_ticket`.
    pub fn has_ticket(&self) -> bool {
        // SAFETY: as above.
        unsafe { SSL_SESSION_has_ticket(self.0.as_ptr()) != 0 }
    }

    /// `SSL_SESSION_get_ticket_lifetime_hint`.
    // `c_ulong` is `u32` on some targets.
    #[allow(clippy::useless_conversion)]
    pub fn ticket_lifetime_hint(&self) -> u64 {
        // SAFETY: as above.
        u64::from(unsafe { SSL_SESSION_get_ticket_lifetime_hint(self.0.as_ptr()) })
    }

    /// The `SSL_SESSION *` with this value's reference, for the libssl TLS
    /// path, which releases it.
    #[cfg(feature = "libssl-tls")]
    #[must_use]
    pub fn into_ptr(self) -> *mut c_void {
        let p = self.0.as_ptr().cast();
        std::mem::forget(self);
        p
    }

    /// Takes a new reference to `p`.
    ///
    /// # Safety
    /// `p` must be a live `SSL_SESSION` of the libssl this crate binds.
    #[cfg(feature = "libssl-tls")]
    pub unsafe fn from_ptr_ref(p: *mut c_void) -> Option<Self> {
        let p = NonNull::new(p.cast::<SSL_SESSION>())?;
        // SAFETY: per contract; the reference is released by Drop.
        unsafe { SSL_SESSION_up_ref(p.as_ptr()) };
        Some(Session(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A TLS 1.2 session `openssl s_client -sess_out` wrote (OpenSSL
    /// 3.0.13): ECDHE-RSA-AES256-GCM-SHA384, a ticket, the peer's
    /// certificate.
    const SAMPLE: &[u8] = include_bytes!("testdata/session_tls12.pem");

    #[test]
    fn the_default_security_level_is_the_systems() {
        let c = openssl::ssl::SslContext::builder(openssl::ssl::SslMethod::tls())
            .expect("context")
            .build();
        let want = i32::try_from(c.security_level()).expect("level");
        assert_eq!(default_security_level(), want);
    }

    #[test]
    fn cipher_lists_are_judged_by_libssl() {
        for bad in [&b"bogus"[..], b"!ALL", b"", b"TLS_AES_128_GCM_SHA256"] {
            assert!(!cipher_list_selects(bad), "{bad:?}");
        }
        for good in [
            &b"HIGH:bogus"[..],
            b"AES128-SHA",
            b"DEFAULT",
            b"kEECDH+aRSA+AES",
        ] {
            assert!(cipher_list_selects(good), "{good:?}");
        }
        // C reads up to the first NUL.
        assert!(cipher_list_selects(b"DEFAULT\0bogus"));
        super::super::err_clear();
    }

    #[test]
    fn sessions_round_trip() {
        let s = Session::from_pem(SAMPLE).expect("pem");
        assert_eq!(s.to_pem().as_deref(), Some(SAMPLE));
        let der = s.to_der().expect("der");
        let t = Session::from_der(&der).expect("der back");
        assert_eq!(t.to_der(), Some(der));
        assert_eq!(
            s.id(),
            hex(b"A950242E38EE012193144871F042551BE8F940D4AB466FF41D11854EB9C888BA")
        );
        assert_eq!(s.protocol_version(), 0x0303);
        assert_eq!(
            s.cipher_name().as_deref(),
            Some(&b"ECDHE-RSA-AES256-GCM-SHA384"[..])
        );
        assert_eq!(s.timeout(), 7200);
        assert_eq!(s.time(), 1_798_257_468);
        assert!(s.is_resumable());
        assert!(s.has_ticket());
        assert_eq!(s.ticket_lifetime_hint(), 7200);
        let c = s.clone();
        drop(s);
        assert_eq!(c.time(), 1_798_257_468);
        assert!(Session::from_pem(b"invalid").is_none());
        assert!(Session::from_der(b"invalid").is_none());
        super::super::err_clear();
    }

    fn hex(h: &[u8]) -> Vec<u8> {
        h.chunks(2)
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap_or("0"), 16).unwrap_or(0))
            .collect()
    }
}
