// Derived from OpenSSL 3.0.13 crypto/pkcs12/p12_decr.c, p12_p8e.c,
// crypto/asn1/p5_pbev2.c, crypto/evp/p5_crpt2.c and
// providers/implementations/encode_decode/decode_epki2pki.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Encrypted PKCS#8 (`EncryptedPrivateKeyInfo`) under PBES2 with PBKDF2:
//! what `PEM_write_bio_PrivateKey` writes with a passphrase (an 8-byte
//! salt, 2048 iterations, HMAC-SHA256) and what the decoders read back.

use super::asn1::{Reader, Writer};
use super::err::{self, lib};
use crate::evp::digest::{Md, MdAlg};
use crate::evp::{Cipher, CipherCtx};

const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
const PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c];
const HMAC_PREFIX: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02];

/// `PKCS5_DEFAULT_ITER`.
const DEFAULT_ITER: i32 = 2048;
/// `PKCS5_SALT_LEN`.
const SALT_LEN: usize = 8;

/// The block ciphers PHP can name for a private key (`OPENSSL_CIPHER_*`):
/// NID, OID and name.
const CIPHERS: &[(i32, &[u8], &str)] = &[
    (31, &[0x2b, 0x0e, 0x03, 0x02, 0x07], "DES-CBC"),
    (
        44,
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x07],
        "DES-EDE3-CBC",
    ),
    (
        37,
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x02],
        "RC2-CBC",
    ),
    (
        419,
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x02],
        "AES-128-CBC",
    ),
    (
        423,
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x16],
        "AES-192-CBC",
    ),
    (
        427,
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2a],
        "AES-256-CBC",
    ),
];

/// `EVP_CIPHER_get_type`: the RC2 variants share RC2-CBC's object.
fn cipher_type(nid: i32) -> i32 {
    match nid {
        98 | 166 => 37,
        n => n,
    }
}

/// The HMAC of a PBKDF2 PRF OID.
fn prf_md(oid: &[u8]) -> Option<MdAlg> {
    let last = oid.strip_prefix(HMAC_PREFIX)?;
    Some(match last {
        [7] => MdAlg::Sha1,
        [8] => MdAlg::Sha224,
        [9] => MdAlg::Sha256,
        [10] => MdAlg::Sha384,
        [11] => MdAlg::Sha512,
        [12] => MdAlg::Sha512_224,
        [13] => MdAlg::Sha512_256,
        _ => return None,
    })
}

/// `PKCS8_encrypt_ex(-1, cipher, pass, …)` + `i2d_X509_SIG`.
pub fn encrypt(p8: &[u8], cipher: Cipher, pass: &[u8]) -> Option<Vec<u8>> {
    let ty = cipher_type(cipher.nid());
    let Some(&(_, cipher_oid, _)) = CIPHERS.iter().find(|c| c.0 == ty) else {
        // ASN1_R_CIPHER_HAS_NO_OBJECT_IDENTIFIER
        err::raise(lib::ASN1, 112);
        return None;
    };
    let ivlen = usize::try_from(cipher.iv_length()).unwrap_or(0);
    let mut iv = vec![0u8; ivlen];
    let mut salt = [0u8; SALT_LEN];
    if getrandom::fill(&mut iv).is_err() || getrandom::fill(&mut salt).is_err() {
        return None;
    }
    let keylen = usize::try_from(cipher.key_length()).unwrap_or(0);
    let key = Md::Provided(MdAlg::Sha256).pbkdf2(pass, &salt, DEFAULT_ITER, keylen)?;
    let mut ctx = CipherCtx::new();
    if !ctx.init(Some(cipher), Some(&key), Some(&iv), true) {
        // PKCS12_R_PKCS12_ALGOR_CIPHERINIT_ERROR
        err::raise(lib::PKCS12, 106);
        return None;
    }
    let mut out = ctx.update(p8)?;
    if !ctx.finalize(true, &mut out) {
        // PKCS12_R_PKCS12_CIPHERFINAL_ERROR
        err::raise(lib::PKCS12, 116);
        return None;
    }
    let mut w = Writer::new();
    w.seq(|s| {
        s.seq(|a| {
            a.oid(PBES2);
            a.seq(|p| {
                p.seq(|k| {
                    k.oid(PBKDF2);
                    k.seq(|kp| {
                        kp.octets(&salt).small_uint(DEFAULT_ITER as u64);
                        if ty == 37 {
                            kp.small_uint(keylen as u64);
                        }
                        kp.seq(|prf| {
                            prf.oid(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x09])
                                .null();
                        });
                    });
                });
                p.seq(|e| {
                    e.oid(cipher_oid).octets(&iv);
                });
            });
        });
        s.octets(&out);
    });
    Some(w.finish())
}

/// The parts of an `EncryptedPrivateKeyInfo` under PBES2.
struct Pbes2<'a> {
    salt: &'a [u8],
    iter: i64,
    keylen: Option<i64>,
    prf: Option<&'a [u8]>,
    cipher_oid: &'a [u8],
    iv: &'a [u8],
    data: &'a [u8],
}

/// `d2i_X509_SIG` and the PBES2 parameters; `Err(true)` when the outer
/// structure is not an `X509_SIG` at all.
fn parse(der: &[u8]) -> Result<Pbes2<'_>, bool> {
    let mut r = Reader::new(der);
    let mut s = r.sequence().map_err(|_| true)?;
    let mut alg = s.sequence().map_err(|_| true)?;
    let data = s.octets().map_err(|_| true)?;
    let alg_oid = alg.oid().map_err(|_| true)?;
    if alg_oid != PBES2 {
        // EVP_R_UNKNOWN_PBE_ALGORITHM
        err::raise(lib::EVP, 121);
        return Err(false);
    }
    let mut inner = || -> Option<Pbes2<'_>> {
        let mut p = alg.sequence().ok()?;
        let mut kdf = p.sequence().ok()?;
        if kdf.oid().ok()? != PBKDF2 {
            // EVP_R_UNSUPPORTED_KEY_DERIVATION_FUNCTION
            err::raise(lib::EVP, 125);
            return None;
        }
        let mut kp = kdf.sequence().ok()?;
        let salt = kp.octets().ok()?;
        let iter = kp.small_int().ok()?;
        let keylen = if kp.peek_tag() == Some(0x02) {
            Some(kp.small_int().ok()?)
        } else {
            None
        };
        let prf = if kp.is_empty() {
            None
        } else {
            Some(kp.sequence().ok()?.oid().ok()?)
        };
        let mut enc = p.sequence().ok()?;
        let cipher_oid = enc.oid().ok()?;
        let iv = enc.octets().unwrap_or_default();
        Some(Pbes2 {
            salt,
            iter,
            keylen,
            prf,
            cipher_oid,
            iv,
            data,
        })
    };
    inner().ok_or(false)
}

/// `PKCS12_pbe_crypt_ex` decrypting under PBES2.
fn decrypt_parts(p: &Pbes2<'_>, pass: &[u8]) -> Option<Vec<u8>> {
    let cipher = CIPHERS
        .iter()
        .find(|c| c.1 == p.cipher_oid)
        .and_then(|c| Cipher::by_name_quiet(c.2.as_bytes()));
    let Some(cipher) = cipher else {
        // EVP_R_UNSUPPORTED_CIPHER, then the PKCS#12 failure.
        err::raise(lib::EVP, 107);
        err::raise(lib::PKCS12, 106);
        return None;
    };
    let md = match p.prf {
        None => MdAlg::Sha1,
        Some(o) => {
            if let Some(m) = prf_md(o) {
                m
            } else {
                err::raise(lib::EVP, 125); // EVP_R_UNSUPPORTED_PRF
                err::raise(lib::PKCS12, 106);
                return None;
            }
        }
    };
    let keylen = usize::try_from(cipher.key_length()).unwrap_or(0);
    if p.keylen
        .is_some_and(|k| usize::try_from(k).ok() != Some(keylen))
    {
        err::raise(lib::EVP, 123); // EVP_R_UNSUPPORTED_KEYLENGTH
        err::raise(lib::PKCS12, 106);
        return None;
    }
    let ivlen = usize::try_from(cipher.iv_length()).unwrap_or(0);
    if p.iv.len() != ivlen {
        err::raise(lib::EVP, 122); // EVP_R_CIPHER_PARAMETER_ERROR
        err::raise(lib::PKCS12, 106);
        return None;
    }
    let iter = i32::try_from(p.iter).unwrap_or(0);
    let key = Md::Provided(md).pbkdf2(pass, p.salt, iter, keylen)?;
    let mut ctx = CipherCtx::new();
    if !ctx.init(Some(cipher), Some(&key), Some(p.iv), false) {
        err::raise(lib::PKCS12, 106);
        return None;
    }
    let mut out = ctx.update(p.data)?;
    if !ctx.finalize(false, &mut out) {
        err::raise(lib::PKCS12, 116); // PKCS12_R_PKCS12_CIPHERFINAL_ERROR
        return None;
    }
    Some(out)
}

/// The passphrase, or "problems getting password" (`PEM_def_callback`
/// without a terminal).
fn passphrase(pass: Option<&[u8]>) -> Option<&[u8]> {
    if pass.is_none() {
        err::raise(lib::PEM, 109);
    }
    pass
}

/// The decoder path (`epki2pki`): an `EncryptedPrivateKeyInfo` decrypted
/// to its `PrivateKeyInfo`.
pub fn decrypt(der: &[u8], pass: Option<&[u8]>) -> Option<Vec<u8>> {
    let mark = err::set_mark();
    let p = match parse(der) {
        Ok(p) => p,
        Err(true) => {
            // Not an X509_SIG: passed on untouched, which nothing takes.
            err::pop_to_mark(mark);
            return None;
        }
        Err(false) => return None,
    };
    decrypt_parts(&p, passphrase(pass)?)
}

/// The legacy path (`d2i_X509_SIG` + `PKCS8_decrypt`).
pub fn decrypt_legacy(der: &[u8], pass: Option<&[u8]>) -> Option<Vec<u8>> {
    let p = match parse(der) {
        Ok(p) => p,
        Err(true) => {
            err::raise(lib::ASN1, 168);
            err::raise(lib::ASN1, err::R_NESTED_ASN1_ERROR);
            return None;
        }
        Err(false) => return None,
    };
    decrypt_parts(&p, passphrase(pass)?)
}
