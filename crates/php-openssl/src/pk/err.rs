// Derived from OpenSSL 3.0.13 crypto/err/err.c and include/openssl/err.h.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! The error codes the key code raises, packed as `ERR_PACK(lib, 0,
//! reason)`, onto the queue `evp/` keeps for `openssl_error_string()`.

/// `ERR_LIB_*`.
pub mod lib {
    pub const BN: u32 = 3;
    pub const RSA: u32 = 4;
    pub const DH: u32 = 5;
    pub const EVP: u32 = 6;
    pub const OBJ: u32 = 8;
    pub const PEM: u32 = 9;
    pub const DSA: u32 = 10;
    pub const X509: u32 = 11;
    pub const SSL: u32 = 20;
    pub const ASN1: u32 = 13;
    pub const CRYPTO: u32 = 15;
    pub const EC: u32 = 16;
    pub const BIO: u32 = 32;
    pub const X509V3: u32 = 34;
    pub const PKCS12: u32 = 35;
    pub const RAND: u32 = 36;
    pub const PROV: u32 = 57;
    pub const ENCODER: u32 = 59;
    pub const DECODER: u32 = 60;
}

/// `ERR_RFLAG_COMMON`.
pub const COMMON: u32 = 0x2 << 18;
/// `ERR_R_FATAL`.
const FATAL: u32 = (0x1 << 18) | COMMON;
/// `ERR_R_NESTED_ASN1_ERROR`.
pub const R_NESTED_ASN1_ERROR: u32 = 0x10A | COMMON;
/// `ERR_R_UNSUPPORTED`.
pub const R_UNSUPPORTED: u32 = 0x10C | COMMON;
/// `ERR_R_ASN1_LIB`.
pub const R_ASN1_LIB: u32 = 0xD | COMMON;
/// `ERR_R_EC_LIB`.
pub const R_EC_LIB: u32 = 0x10 | COMMON;
/// `ERR_R_DSA_LIB`.
pub const R_DSA_LIB: u32 = 0xA | COMMON;
/// `ERR_R_SYS_LIB`.
pub const R_SYS_LIB: u32 = 0x2 | COMMON;
/// `ERR_R_PEM_LIB`.
pub const R_PEM_LIB: u32 = 0x9 | COMMON;
/// `ERR_R_PASSED_NULL_PARAMETER`.
pub const R_PASSED_NULL_PARAMETER: u32 = 0x102 | FATAL;
/// `ERR_R_INTERNAL_ERROR`.
pub const R_INTERNAL_ERROR: u32 = 0x103 | FATAL;
/// `ERR_R_MALLOC_FAILURE`.
pub const R_MALLOC_FAILURE: u32 = 0x100 | FATAL;

/// `ERR_raise(lib, reason)`.
pub fn raise(lib: u32, reason: u32) {
    crate::evp::raise(lib, reason);
}

/// `ERR_raise(ERR_LIB_SYS, errno)`: a system error, `ERR_SYSTEM_FLAG` set.
pub fn raise_sys(errno: i32) {
    let e = u64::from(u32::try_from(errno).unwrap_or(0) & 0x7fff_ffff);
    crate::evp::raise_packed(0x8000_0000 | e);
}

/// `ERR_clear_error()`.
pub fn clear() {
    crate::evp::err_clear();
}

/// `ERR_set_mark()`.
pub fn set_mark() -> usize {
    crate::evp::err_set_mark()
}

/// `ERR_pop_to_mark()`.
pub fn pop_to_mark(mark: usize) {
    crate::evp::err_pop_to_mark(mark);
}

/// The oldest error raised since `mark`, if any (`ERR_peek_error` within
/// one operation).
pub fn first_since(mark: usize) -> Option<u64> {
    crate::evp::err_at(mark)
}

/// `ERR_peek_last_error()`.
pub fn peek_last() -> u64 {
    crate::evp::err_peek_last_error()
}

/// `ERR_GET_REASON`.
pub fn reason_of(code: u64) -> u32 {
    (code & 0x7f_ffff) as u32
}

/// `ERR_get_error()` (tests).
#[cfg(test)]
pub fn get_error() -> u64 {
    crate::evp::err_get_error()
}

/// The failure of a DER decode, as `ASN1_item_d2i` reports it: the reason,
/// then "nested asn1 error".
pub fn asn1_decode_failed(e: super::asn1::DerError) {
    use super::asn1::DerError;
    let r = match e {
        DerError::WrongTag => 168,
        DerError::TooLong => 155,
        DerError::HeaderTooLong => 123,
        DerError::Bad => 0,
    };
    if r != 0 {
        raise(lib::ASN1, r);
    }
    raise(lib::ASN1, R_NESTED_ASN1_ERROR);
}

/// Creates a file as `BIO_new_file(path, "w")` does, raising the system
/// and BIO errors libcrypto raises when it cannot.
pub fn create_file(path: &[u8]) -> Option<std::fs::File> {
    use std::os::unix::ffi::OsStrExt;
    match std::fs::File::create(std::ffi::OsStr::from_bytes(path)) {
        Ok(f) => Some(f),
        Err(e) => {
            let errno = e.raw_os_error().unwrap_or(0);
            raise_sys(errno);
            if errno == 2 || errno == 6 {
                raise(lib::BIO, 128);
            } else {
                raise(lib::BIO, 2 | COMMON);
            }
            None
        }
    }
}

/// Reads a file as `BIO_new_file(path, "r")` does, raising the system and
/// BIO errors libcrypto raises when it cannot.
pub fn read_file(path: &[u8]) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    let p = std::ffi::OsStr::from_bytes(path);
    match std::fs::read(p) {
        Ok(d) => Some(d),
        Err(e) => {
            raise_fopen(&e);
            None
        }
    }
}

/// Reads a file as a file BIO opened by `BIO_read_filename` reads it:
/// when `fopen` fails, the system error, then `ERR_R_SYS_LIB` in
/// `ERR_LIB_BIO` (`BIO_R_NO_SUCH_FILE` is `BIO_new_file`'s alone). A file
/// that opens but cannot be read (a directory) reads as empty, as its
/// `FILE *` gives nothing.
pub fn read_filename(path: &[u8]) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    match std::fs::File::open(std::ffi::OsStr::from_bytes(path)) {
        Ok(mut f) => Some(read_all(&mut f).unwrap_or_default()),
        Err(e) => {
            raise_sys(e.raw_os_error().unwrap_or(0));
            raise(lib::BIO, R_SYS_LIB);
            None
        }
    }
}

/// The errors `BIO_new_file` raises when `fopen` fails with `e`.
fn raise_fopen(e: &std::io::Error) {
    let errno = e.raw_os_error().unwrap_or(0);
    raise_sys(errno);
    // BIO_R_NO_SUCH_FILE for ENOENT and ENXIO, else ERR_R_SYS_LIB.
    if errno == 2 || errno == 6 {
        raise(lib::BIO, 128);
    } else {
        raise(lib::BIO, 2 | COMMON);
    }
}

/// `BIO_new_file(path, mode)` for a mode of `"r"`/`"rb"` (`write` false)
/// or `"w"`/`"wb"`: the file, or `None` with its errors raised.
pub fn fopen(path: &[u8], write: bool) -> Option<std::fs::File> {
    use std::os::unix::ffi::OsStrExt;
    let p = std::ffi::OsStr::from_bytes(path);
    let r = if write {
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(p)
    } else {
        std::fs::File::open(p)
    };
    r.map_err(|e| raise_fopen(&e)).ok()
}

/// The whole of a file, or `None` at a read error.
pub fn read_all(f: &mut std::fs::File) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    f.read_to_end(&mut data).ok()?;
    Some(data)
}

/// The errors raised since `mark`, taken off the queue.
pub fn take_since(mark: usize) -> Vec<u64> {
    let all = crate::evp::err_snapshot();
    let taken = all.get(mark..).map(<[u64]>::to_vec).unwrap_or_default();
    pop_to_mark(mark);
    taken
}

/// Raises again the errors [`take_since`] took.
pub fn raise_all(codes: &[u64]) {
    for &c in codes {
        crate::evp::raise_packed(c);
    }
}

/// What `BIO_read` reads from a file until it stops: a read error ends
/// the input as the end of the file does.
pub fn read_rest(f: &mut std::fs::File) -> Vec<u8> {
    use std::io::Read;
    let mut data = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match f.read(&mut chunk) {
            Ok(n) if n > 0 => data.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            _ => return data,
        }
    }
}
