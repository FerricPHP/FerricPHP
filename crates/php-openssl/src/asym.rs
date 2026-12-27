// Derived in part from OpenSSL 3.0.13 providers/implementations/signature/
// rsa_sig.c, dsa_sig.c, ecdsa_sig.c, eddsa_sig.c and
// providers/common/securitycheck.c: the signature setup of `sign_init`, the
// RSASSA-PSS restrictions and salt checks, and the RSA provider operations.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port and the rest: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0 AND BSD-3-Clause
//! RSA encryption primitives, signatures and envelopes:
//! `openssl_{private,public}_{encrypt,decrypt}`, `openssl_sign`,
//! `openssl_verify`, `openssl_seal`, `openssl_open`.

use crate::args::KeyArg;
use crate::config::md_alg_from_algo;
use crate::constants::{
    OPENSSL_PKCS1_OAEP_PADDING, OPENSSL_PKCS1_PADDING, OPENSSL_PKCS1_PSS_PADDING,
    OPENSSL_RSA_PSS_SALTLEN_AUTO,
};
use crate::error::{PhpResult, Throw};
use crate::evp;
use crate::evp::digest::{Md, MdAlg};
use crate::pk::err::{self as perr, lib};
use crate::pk::{self, ffc, rsa, Key, Pkey};
use crate::OpenSsl;

/// A `string|int $algorithm` argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigestAlgo<'a> {
    /// A digest name such as `"sha256"`.
    Name(&'a [u8]),
    /// An `OPENSSL_ALGO_*` constant (0 = key default on OpenSSL 3).
    Id(i64),
}

impl Default for DigestAlgo<'_> {
    fn default() -> Self {
        DigestAlgo::Id(crate::constants::OPENSSL_ALGO_SHA1)
    }
}

/// Outputs of `openssl_seal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    /// Return value (sealed data length).
    pub length: i64,
    /// `$sealed_data`, `$encrypted_keys` and (when `$iv` was passed) `$iv`;
    /// `None` when the length is 0 and nothing is assigned.
    pub outputs: Option<SealOutputs>,
}

/// By-reference results of `openssl_seal`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealOutputs {
    /// `$sealed_data`.
    pub sealed_data: Vec<u8>,
    /// `$encrypted_keys` (list).
    pub encrypted_keys: Vec<Vec<u8>>,
    /// `$iv` (only when the argument was passed).
    pub iv: Option<Vec<u8>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RsaOp {
    PrivateEncrypt,
    PrivateDecrypt,
    PublicEncrypt,
    PublicDecrypt,
}

/// `EVP_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE`.
const EVP_R_OPERATION_NOT_SUPPORTED: u32 = 150;
/// `PROV_R_ILLEGAL_OR_UNSUPPORTED_PADDING_MODE`.
const PROV_R_ILLEGAL_PADDING: u32 = 165;
/// `ERR_R_RSA_LIB`, as the signature provider raises it after a failure.
const PROV_R_RSA_LIB: u32 = 4 | (0x2 << 18);
/// `PROV_R_INVALID_DIGEST`.
const PROV_R_INVALID_DIGEST: u32 = 122;
/// `PROV_R_DIGEST_NOT_ALLOWED`.
pub(crate) const PROV_R_DIGEST_NOT_ALLOWED: u32 = 174;
/// `PROV_R_INVALID_SALT_LENGTH`.
const PROV_R_INVALID_SALT_LENGTH: u32 = 112;
/// `PROV_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE`.
const PROV_R_NOT_FOR_THIS_KEYTYPE: u32 = 178;
/// `PROV_R_PSS_SALTLEN_TOO_SMALL`.
pub(crate) const PROV_R_PSS_SALTLEN_TOO_SMALL: u32 = 172;
/// `PROV_R_INVALID_DIGEST_LENGTH`.
const PROV_R_INVALID_DIGEST_LENGTH: u32 = 166;

/// The provider's RSA operation (`rsa_sig.c` for sign and verify-recover,
/// `rsa_enc.c` for encrypt and decrypt) under `pad`, with the OAEP digest
/// when one was set.
fn rsa_provider_op(
    pkey: &Pkey,
    op: RsaOp,
    pad: i32,
    oaep_md: Option<MdAlg>,
    data: &[u8],
) -> Option<Vec<u8>> {
    let Key::Rsa(k) = pkey.key() else {
        perr::raise(lib::EVP, EVP_R_OPERATION_NOT_SUPPORTED);
        return None;
    };
    // ossl_rsa_check_key, as seal and open reach it.
    if k.is_pss() && op != RsaOp::PrivateEncrypt {
        perr::raise(lib::PROV, PROV_R_NOT_FOR_THIS_KEYTYPE);
        return None;
    }
    if k.is_pss() {
        // rsa_set_ctx_params: an RSASSA-PSS key takes PSS padding alone,
        // over its restricted digest (SHA-1 when it has none).
        if pad != rsa::padding::PKCS1_PSS {
            perr::raise(lib::PROV, PROV_R_ILLEGAL_PADDING);
            return None;
        }
        let md = k
            .pss_restrictions()
            .and_then(|r| match md_of_nid(r.md_nid) {
                Some(Md::Provided(a)) => Some(a),
                _ => None,
            })
            .unwrap_or(MdAlg::Sha1);
        if data.len() != md.size() {
            perr::raise(lib::PROV, PROV_R_INVALID_DIGEST_LENGTH);
            return None;
        }
        let (mgf1, salt) = pss_key_mode(k, md)?;
        let r = k.sign_pss_mgf1(md, mgf1, data, salt);
        if r.is_none() {
            perr::raise(lib::PROV, PROV_R_RSA_LIB);
        }
        return r;
    }
    match op {
        RsaOp::PrivateEncrypt | RsaOp::PublicDecrypt => {
            // rsa_set_ctx_params (signature): OAEP never, PSS only for
            // sign and verify, PKCS#1, none and X9.31 always.
            let ok = match pad {
                rsa::padding::PKCS1 | rsa::padding::NONE | rsa::padding::X931 => true,
                rsa::padding::PKCS1_PSS => op == RsaOp::PrivateEncrypt,
                _ => false,
            };
            if !ok {
                perr::raise(lib::PROV, PROV_R_ILLEGAL_PADDING);
                return None;
            }
            let r = if op == RsaOp::PrivateEncrypt && pad == rsa::padding::PKCS1_PSS {
                // rsa_set_ctx_params gives PSS the default SHA-1; rsa_sign
                // then takes the data as a SHA-1 digest.
                if data.len() != MdAlg::Sha1.size() {
                    perr::raise(lib::PROV, PROV_R_INVALID_DIGEST_LENGTH);
                    return None;
                }
                k.sign_pss(MdAlg::Sha1, data, rsa::saltlen::AUTO)
            } else if op == RsaOp::PrivateEncrypt {
                k.private_encrypt(data, pad)
            } else {
                k.public_decrypt(data, pad)
            };
            if r.is_none() {
                perr::raise(lib::PROV, PROV_R_RSA_LIB);
            }
            r
        }
        RsaOp::PublicEncrypt | RsaOp::PrivateDecrypt => {
            // rsa_set_ctx_params (cipher): PSS is refused without an error.
            if pad == rsa::padding::PKCS1_PSS {
                return None;
            }
            let oaep = (pad == rsa::padding::PKCS1_OAEP).then(|| {
                let md = oaep_md.unwrap_or(MdAlg::Sha1);
                rsa::OaepParams { md, mgf1: md }
            });
            if op == RsaOp::PublicEncrypt {
                k.public_encrypt(data, pad, oaep)
            } else {
                k.private_decrypt(data, pad, oaep)
            }
        }
    }
}

impl OpenSsl {
    /// Shared body of the four RSA primitives.
    fn rsa_op(
        &mut self,
        op: RsaOp,
        data: &[u8],
        key: &KeyArg<'_>,
        padding: i64,
        digest_algo: Option<&[u8]>,
    ) -> PhpResult<Option<Vec<u8>>> {
        let public = matches!(op, RsaOp::PublicEncrypt | RsaOp::PublicDecrypt);
        let k = if public {
            self.pkey_from_arg(key, true, None, 3)?
        } else {
            self.pkey_from_arg(key, false, Some(b""), 3)?
        };
        let Some(pkey) = k else {
            self.warn(match op {
                RsaOp::PrivateEncrypt => "key param is not a valid private key",
                RsaOp::PrivateDecrypt => "key parameter is not a valid private key",
                RsaOp::PublicEncrypt | RsaOp::PublicDecrypt => {
                    "key parameter is not a valid public key"
                }
            });
            return Ok(None);
        };
        // ossl_rsa_check_key: no verify-recover, encryption or decryption
        // with an RSASSA-PSS key.
        if op != RsaOp::PrivateEncrypt && matches!(pkey.key(), Key::Rsa(k) if k.is_pss()) {
            perr::raise(lib::PROV, PROV_R_NOT_FOR_THIS_KEYTYPE);
            self.store_errors();
            return Ok(None);
        }
        #[allow(clippy::cast_possible_truncation)]
        let pad = padding as i32;
        let mut oaep_md = None;
        if matches!(op, RsaOp::PrivateDecrypt | RsaOp::PublicEncrypt) {
            if !matches!(pkey.key(), Key::Rsa(_)) {
                perr::raise(lib::EVP, EVP_R_OPERATION_NOT_SUPPORTED);
                self.store_errors();
                return Ok(None);
            }
            // php_openssl_set_rsa_padding_and_digest.
            if let Some(name) = digest_algo {
                let Some(md) = Md::by_name(name) else {
                    self.warn(format!(
                        "Unknown digest algorithm: {}",
                        php_runtime::message::text(name)
                    ));
                    self.store_errors();
                    return Ok(None);
                };
                if padding == OPENSSL_PKCS1_OAEP_PADDING && pad != rsa::padding::PKCS1_PSS {
                    let Md::Provided(alg) = md else {
                        perr::raise(lib::EVP, perr::R_UNSUPPORTED);
                        self.store_errors();
                        return Ok(None);
                    };
                    oaep_md = Some(alg);
                }
            }
        }
        let out = rsa_provider_op(&pkey, op, pad, oaep_md, data);
        if out.is_none() {
            self.store_errors();
        }
        Ok(out)
    }

    /// `openssl_private_encrypt()`: `$encrypted_data` or `None` (false).
    pub fn private_encrypt(
        &mut self,
        data: &[u8],
        private_key: &KeyArg<'_>,
        padding: i64,
    ) -> PhpResult<Option<Vec<u8>>> {
        self.rsa_op(RsaOp::PrivateEncrypt, data, private_key, padding, None)
    }

    /// `openssl_private_decrypt()`.
    pub fn private_decrypt(
        &mut self,
        data: &[u8],
        private_key: &KeyArg<'_>,
        padding: i64,
        digest_algo: Option<&[u8]>,
    ) -> PhpResult<Option<Vec<u8>>> {
        self.rsa_op(
            RsaOp::PrivateDecrypt,
            data,
            private_key,
            padding,
            digest_algo,
        )
    }

    /// `openssl_public_encrypt()`.
    pub fn public_encrypt(
        &mut self,
        data: &[u8],
        public_key: &KeyArg<'_>,
        padding: i64,
        digest_algo: Option<&[u8]>,
    ) -> PhpResult<Option<Vec<u8>>> {
        self.rsa_op(RsaOp::PublicEncrypt, data, public_key, padding, digest_algo)
    }

    /// `openssl_public_decrypt()`.
    pub fn public_decrypt(
        &mut self,
        data: &[u8],
        public_key: &KeyArg<'_>,
        padding: i64,
    ) -> PhpResult<Option<Vec<u8>>> {
        self.rsa_op(RsaOp::PublicDecrypt, data, public_key, padding, None)
    }

    /// Digest lookup for sign/verify; `Err(())` = "Unknown digest algorithm".
    fn sign_md(algo: DigestAlgo<'_>) -> Result<Option<Md>, ()> {
        let (md, id) = match algo {
            DigestAlgo::Name(n) => (Md::by_name(n), crate::constants::OPENSSL_ALGO_SHA1),
            DigestAlgo::Id(i) => (md_alg_from_algo(i), i),
        };
        if md.is_none() && id != 0 {
            return Err(());
        }
        Ok(md)
    }

    /// `php_openssl_setup_rsa_padding` + `php_openssl_setup_rsa_pss_salt_length`:
    /// the PSS salt length, `Some(None)` for PKCS#1 v1.5, `None` on failure.
    #[allow(clippy::option_option)] // None: failed; Some(None): PKCS#1 v1.5
    fn setup_rsa(&mut self, pkey: &Pkey, padding: i64, salt_length: i32) -> Option<Option<i32>> {
        let mut pss = false;
        if padding != 0 {
            if pkey.type_of_id() != pk::id::RSA {
                self.warn("Padding parameter is only supported for RSA keys");
                return None;
            }
            if padding == OPENSSL_PKCS1_PSS_PADDING {
                pss = true;
            } else if padding != OPENSSL_PKCS1_PADDING {
                self.warn("Unknown padding type");
                return None;
            }
        }
        if !pss {
            return Some(None);
        }
        if i64::from(salt_length) == OPENSSL_RSA_PSS_SALTLEN_AUTO {
            return Some(Some(rsa::saltlen::AUTO));
        }
        // rsa_set_ctx_params: below -3 is refused.
        if salt_length < rsa::saltlen::MAX {
            perr::raise(lib::PROV, 112); // PROV_R_INVALID_SALT_LENGTH
            self.store_errors();
            self.warn("Could not set RSA-PSS salt length");
            return None;
        }
        Some(Some(salt_length))
    }

    /// `openssl_sign()`: `$signature` or `None` (false).
    pub fn sign(
        &mut self,
        data: &[u8],
        private_key: &KeyArg<'_>,
        algorithm: DigestAlgo<'_>,
        padding: i64,
        salt_length: i64,
    ) -> PhpResult<Option<Vec<u8>>> {
        let salt = i32::try_from(salt_length).map_err(|_| Throw::ArgumentValueError {
            arg: 6,
            message: "salt_length is too long".into(),
        })?;
        let Some(pkey) = self.pkey_from_arg(private_key, false, Some(b""), 3)? else {
            self.warn("Supplied key param cannot be coerced into a private key");
            return Ok(None);
        };
        let Ok(md) = Self::sign_md(algorithm) else {
            self.warn("Unknown digest algorithm");
            return Ok(None);
        };
        let sig = (|| {
            let md = sign_init(md, &pkey)?;
            let pss = self.setup_rsa(&pkey, padding, salt)?;
            digest_sign(md, &pkey, data, pss)
        })();
        if sig.is_none() {
            self.store_errors();
        }
        Ok(sig)
    }

    /// `openssl_verify()`: 1, 0, -1, or `None` for `false`.
    pub fn verify(
        &mut self,
        data: &[u8],
        signature: &[u8],
        public_key: &KeyArg<'_>,
        algorithm: DigestAlgo<'_>,
        padding: i64,
        salt_length: i64,
    ) -> PhpResult<Option<i64>> {
        let salt = i32::try_from(salt_length).map_err(|_| Throw::ArgumentValueError {
            arg: 6,
            message: "salt_length is too long".into(),
        })?;
        let Ok(md) = Self::sign_md(algorithm) else {
            self.warn("Unknown digest algorithm");
            return Ok(None);
        };
        let Some(pkey) = self.pkey_from_arg(public_key, true, None, 3)? else {
            self.warn("Supplied key param cannot be coerced into a public key");
            return Ok(None);
        };
        let Some(md) = sign_init(md, &pkey) else {
            self.store_errors();
            return Ok(Some(-1));
        };
        let Some(pss) = self.setup_rsa(&pkey, padding, salt) else {
            self.store_errors();
            return Ok(Some(-1));
        };
        let r = digest_verify(md, &pkey, signature, data, pss);
        if r < 0 {
            self.store_errors();
        }
        Ok(Some(i64::from(r)))
    }

    /// `openssl_seal()`. `iv_passed` tells whether the `$iv` argument was
    /// given. `Ok(None)` = `false`.
    pub fn seal(
        &mut self,
        data: &[u8],
        public_keys: &[KeyArg<'_>],
        cipher_algo: &[u8],
        iv_passed: bool,
    ) -> PhpResult<Option<Sealed>> {
        if public_keys.is_empty() {
            return Err(Throw::ArgumentMustNotBeEmpty { arg: 4 });
        }
        let Some(cipher) = evp::Cipher::by_name(cipher_algo) else {
            self.warn("Unknown cipher algorithm");
            return Ok(None);
        };
        let iv_len = usize::try_from(cipher.iv_length()).unwrap_or(0);
        if !iv_passed && iv_len > 0 {
            return Err(Throw::ArgumentValueError {
                arg: 6,
                message: "cannot be null for the chosen cipher algorithm".into(),
            });
        }
        let mut keys = Vec::with_capacity(public_keys.len());
        for (i, k) in public_keys.iter().enumerate() {
            let Some(pk) = self.pkey_from_arg(k, true, None, 4)? else {
                self.warn(format!("Not a public key ({}th member of pubkeys)", i + 1));
                return Ok(None);
            };
            keys.push(pk);
        }
        // EVP_EncryptInit(ctx, cipher, NULL, NULL), then a reset context.
        if !evp::CipherCtx::new().init(Some(cipher), None, None, true) {
            self.store_errors();
            return Ok(None);
        }
        let Some(SealParts {
            data,
            encrypted_keys,
            iv,
        }) = seal_with(cipher, &keys, data)
        else {
            self.store_errors();
            return Ok(None);
        };
        let length = i64::try_from(data.len()).unwrap_or(i64::MAX);
        let outputs = (!data.is_empty()).then(|| SealOutputs {
            sealed_data: data,
            encrypted_keys,
            iv: iv_passed.then_some(iv),
        });
        Ok(Some(Sealed { length, outputs }))
    }

    /// `openssl_open()`: `$output` or `None` (false).
    pub fn open(
        &mut self,
        data: &[u8],
        encrypted_key: &[u8],
        private_key: &KeyArg<'_>,
        cipher_algo: &[u8],
        iv: Option<&[u8]>,
    ) -> PhpResult<Option<Vec<u8>>> {
        let Some(pkey) = self.pkey_from_arg(private_key, false, Some(b""), 4)? else {
            self.warn("Unable to coerce parameter 4 into a private key");
            return Ok(None);
        };
        let Some(cipher) = evp::Cipher::by_name(cipher_algo) else {
            self.warn("Unknown cipher algorithm");
            return Ok(None);
        };
        let iv_len = usize::try_from(cipher.iv_length()).unwrap_or(0);
        let iv_buf = if iv_len > 0 {
            let Some(iv) = iv else {
                return Err(Throw::ArgumentValueError {
                    arg: 6,
                    message: "cannot be null for the chosen cipher algorithm".into(),
                });
            };
            if iv.len() != iv_len {
                self.warn("IV length is invalid");
                return Ok(None);
            }
            Some(iv)
        } else {
            None
        };
        let out = open_with(cipher, encrypted_key, iv_buf, &pkey, data);
        match out {
            Some(o) if !o.is_empty() => Ok(Some(o)),
            _ => {
                self.store_errors();
                Ok(None)
            }
        }
    }
}

/// What [`seal_with`] produces.
struct SealParts {
    data: Vec<u8>,
    encrypted_keys: Vec<Vec<u8>>,
    iv: Vec<u8>,
}

/// `EVP_PKEY_encrypt_init` + `EVP_PKEY_encrypt` of a session key.
fn seal_key(pkey: &Pkey, key: &[u8]) -> Option<Vec<u8>> {
    rsa_provider_op(pkey, RsaOp::PublicEncrypt, rsa::padding::PKCS1, None, key)
}

/// `EVP_SealInit` + `EVP_SealUpdate` + `EVP_SealFinal` as `openssl_seal`
/// drives them: a random key and IV, the key encrypted under each public
/// key.
fn seal_with(cipher: evp::Cipher, keys: &[Pkey], data: &[u8]) -> Option<SealParts> {
    let mut ctx = evp::CipherCtx::new();
    if !ctx.init(Some(cipher), None, None, true) {
        return None;
    }
    let key = ctx.rand_key()?;
    // RAND_priv_bytes for the IV.
    let mut iv = vec![0u8; usize::try_from(cipher.iv_length()).unwrap_or(0)];
    getrandom::fill(&mut iv).ok()?;
    if !ctx.init(None, Some(&key), Some(&iv), true) {
        return None;
    }
    let eks = keys
        .iter()
        .map(|k| seal_key(k, &key))
        .collect::<Option<Vec<_>>>()?;
    let mut out = ctx.update(data)?;
    // EVP_SealFinal re-initialises the context once finished.
    if !ctx.finalize(true, &mut out) || !ctx.init(None, None, None, true) {
        return None;
    }
    Some(SealParts {
        data: out,
        encrypted_keys: eks,
        iv,
    })
}

/// `EVP_OpenInit` + `EVP_OpenUpdate` + `EVP_OpenFinal` as `openssl_open`
/// drives them.
fn open_with(
    cipher: evp::Cipher,
    ek: &[u8],
    iv: Option<&[u8]>,
    pkey: &Pkey,
    data: &[u8],
) -> Option<Vec<u8>> {
    let mut ctx = evp::CipherCtx::new();
    if !ctx.init(Some(cipher), None, None, false) {
        return None;
    }
    let key = rsa_provider_op(pkey, RsaOp::PrivateDecrypt, rsa::padding::PKCS1, None, ek)?;
    if !ctx.set_key_length(i32::try_from(key.len()).ok()?) || !ctx.init(None, Some(&key), iv, false)
    {
        return None;
    }
    let mut out = ctx.update(data)?;
    // EVP_OpenFinal re-initialises the context once finished.
    if !ctx.finalize(false, &mut out) || !ctx.init(None, None, None, false) {
        return None;
    }
    Some(out)
}

/// `EVP_DigestSignInit`/`EVP_DigestVerifyInit`: the digest the key's
/// signature implementation accepts (its default when none is given), or
/// `None` with the error raised. Ed25519 and Ed448 take none.
#[allow(clippy::option_option)] // None: failed; Some(None): no digest (EdDSA)
pub(crate) fn sign_init(md: Option<Md>, pkey: &Pkey) -> Option<Option<MdAlg>> {
    // do_sigver_init: a key type without a signature fails the fetch, and
    // EdDSA's init refuses any digest, before any digest is fetched.
    match pkey.key() {
        Key::Ecx(k) if matches!(k.kind, pk::ecx::EcxKind::Ed25519 | pk::ecx::EcxKind::Ed448) => {
            if md.is_some() {
                perr::raise(lib::PROV, PROV_R_INVALID_DIGEST);
                return None;
            }
            return Some(None);
        }
        Key::Dh { .. } | Key::Ecx(_) => {
            perr::raise(lib::EVP, EVP_R_OPERATION_NOT_SUPPORTED);
            return None;
        }
        _ => {}
    }
    let alg = match md {
        None => None,
        Some(Md::Provided(a)) => Some(a),
        Some(Md::Unprovided) => {
            // The signature's setup_md fetch fails: PROV_R_INVALID_DIGEST,
            // and rsa_setup_md's nid check adds PROV_R_DIGEST_NOT_ALLOWED.
            perr::raise(lib::EVP, perr::R_UNSUPPORTED);
            match pkey.key() {
                Key::Rsa(_) => {
                    perr::raise(lib::PROV, PROV_R_INVALID_DIGEST);
                    perr::raise(lib::PROV, PROV_R_DIGEST_NOT_ALLOWED);
                }
                Key::Dsa(_) | Key::Ec { .. } => perr::raise(lib::PROV, PROV_R_INVALID_DIGEST),
                _ => {}
            }
            return None;
        }
    };
    match pkey.key() {
        Key::Rsa(k) => {
            let restricted = match k.pss_restrictions() {
                Some(r) => Some(pss_restrictions_init(k, r)?),
                None => None,
            };
            let a = alg.or(restricted).unwrap_or(MdAlg::Sha256);
            // ossl_digest_rsa_sign_get_md_nid: MD5, MD5-SHA1, MD2, MD4,
            // MDC2, RIPEMD-160, SHA-1, SHA-2 and SHA-3 only (SM3 has a
            // DigestInfo but is not on the list).
            if !rsa_md_allowed(a) {
                perr::raise(lib::PROV, PROV_R_DIGEST_NOT_ALLOWED);
                return None;
            }
            // rsa_check_padding: a restricted key takes its own digest only.
            if restricted.is_some_and(|r| r != a) {
                perr::raise(lib::PROV, PROV_R_DIGEST_NOT_ALLOWED);
                return None;
            }
            Some(Some(a))
        }
        // dsa_setup_md/ecdsa_setup_md take any digest that fetches: the
        // default provider's security checks are off, so
        // ossl_digest_get_approved_nid_with_sha1 never refuses one.
        Key::Dsa(_) | Key::Ec { .. } => Some(Some(alg.unwrap_or(MdAlg::Sha256))),
        Key::Dh { .. } | Key::Ecx(_) => None,
    }
}

/// `ossl_digest_rsa_sign_get_md_nid` accepts the digest.
fn rsa_md_allowed(a: MdAlg) -> bool {
    a != MdAlg::Sm3 && (rsa::digest_oid(a).is_some() || a == MdAlg::Md5Sha1)
}

/// `EVP_get_digestbynid`.
fn md_of_nid(nid: i32) -> Option<Md> {
    Md::get_digestbyname(&crate::cert::nid2sn(nid)?)
}

/// `rsa_signverify_init` for a restricted RSASSA-PSS key: the MGF1 digest
/// and the digest the restrictions name, and their minimum salt length
/// checked against the key size. The restricted digest, or `None` once
/// the error is raised.
fn pss_restrictions_init(k: &rsa::RsaKey, r: rsa::PssParams30) -> Option<MdAlg> {
    setup_mgf1_md(md_of_nid(r.mgf1_nid)?)?;
    let Some(Md::Provided(a)) = md_of_nid(r.md_nid) else {
        perr::raise(lib::EVP, perr::R_UNSUPPORTED);
        perr::raise(lib::PROV, PROV_R_INVALID_DIGEST);
        return None;
    };
    if !rsa_md_allowed(a) {
        perr::raise(lib::PROV, PROV_R_DIGEST_NOT_ALLOWED);
        return None;
    }
    // rsa_check_parameters.
    let mut max = i64::try_from(k.size()).unwrap_or(0) - i64::try_from(a.size()).unwrap_or(0);
    if k.bits() & 7 == 1 {
        max -= 1;
    }
    if r.salt < 0 || i64::from(r.salt) > max {
        perr::raise(lib::PROV, PROV_R_INVALID_SALT_LENGTH);
        return None;
    }
    Some(a)
}

/// The PSS digest of MGF1 and salt length an RSASSA-PSS key signs with
/// when nothing sets them: its restrictions', else the digest's and
/// "auto". `None` for a plain RSA key.
pub(crate) fn pss_key_mode(k: &rsa::RsaKey, md: MdAlg) -> Option<(MdAlg, i32)> {
    if !k.is_pss() {
        return None;
    }
    Some(match k.pss_restrictions() {
        Some(r) => match md_of_nid(r.mgf1_nid) {
            Some(Md::Provided(m)) => (m, r.salt),
            _ => (md, r.salt),
        },
        None => (md, rsa::saltlen::AUTO),
    })
}

/// `EVP_DigestSign` once initialised.
pub(crate) fn digest_sign(
    md: Option<MdAlg>,
    pkey: &Pkey,
    data: &[u8],
    pss: Option<i32>,
) -> Option<Vec<u8>> {
    let digest = |a: MdAlg| Md::Provided(a).digest(data);
    match (pkey.key(), md) {
        (Key::Rsa(k), Some(a)) => {
            let h = digest(a)?;
            let r = match (pss, pss_key_mode(k, a)) {
                (_, Some((mgf1, salt))) => k.sign_pss_mgf1(a, mgf1, &h, salt),
                (Some(salt), None) => k.sign_pss(a, &h, salt),
                (None, None) => k.sign_pkcs1(a, &h),
            };
            if r.is_none() {
                perr::raise(lib::PROV, PROV_R_RSA_LIB);
            }
            r
        }
        (Key::Dsa(k), Some(a)) => ffc::dsa_sign(k, &digest(a)?),
        (Key::Ec { key, .. }, Some(a)) => key.sign(&digest(a)?),
        (Key::Ecx(k), None) => k.sign(data),
        _ => None,
    }
}

/// `EVP_DigestVerify` once initialised: 1, 0 or -1.
pub(crate) fn digest_verify(
    md: Option<MdAlg>,
    pkey: &Pkey,
    sig: &[u8],
    data: &[u8],
    pss: Option<i32>,
) -> i32 {
    let digest = |a: MdAlg| Md::Provided(a).digest(data);
    match (pkey.key(), md) {
        (Key::Rsa(k), Some(a)) => {
            let Some(h) = digest(a) else { return -1 };
            let ok = match (pss, pss_key_mode(k, a)) {
                (_, Some((mgf1, salt))) => k.verify_pss_mgf1(a, mgf1, &h, sig, salt),
                (Some(salt), None) => k.verify_pss(a, &h, sig, salt),
                (None, None) => k.verify_pkcs1(a, &h, sig),
            };
            if !ok {
                perr::raise(lib::PROV, PROV_R_RSA_LIB);
            }
            i32::from(ok)
        }
        (Key::Dsa(k), Some(a)) => {
            let Some(h) = digest(a) else { return -1 };
            ffc::dsa_verify(k, &h, sig)
        }
        (Key::Ec { key, .. }, Some(a)) => {
            let Some(h) = digest(a) else { return -1 };
            key.verify(&h, sig)
        }
        (Key::Ecx(k), None) => k.verify(data, sig),
        _ => -1,
    }
}

/// `rsa_setup_mgf1_md` as `EVP_PKEY_CTX_set_rsa_mgf1_md` reaches it for
/// verification: the fetch, then the digests RSA signs (SHA-1 allowed).
pub(crate) fn setup_mgf1_md(md: Md) -> Option<MdAlg> {
    let Md::Provided(a) = md else {
        perr::raise(lib::EVP, perr::R_UNSUPPORTED);
        perr::raise(lib::PROV, PROV_R_INVALID_DIGEST);
        return None;
    };
    if a == MdAlg::Sm3 || (rsa::digest_oid(a).is_none() && a != MdAlg::Md5Sha1) {
        perr::raise(lib::PROV, PROV_R_DIGEST_NOT_ALLOWED);
        return None;
    }
    Some(a)
}

/// `EVP_DigestVerify` of an RSASSA-PSS signature whose MGF1 digest is
/// `mgf1`: 1 or 0.
pub(crate) fn verify_pss_mgf1(
    md: Option<MdAlg>,
    mgf1: MdAlg,
    pkey: &Pkey,
    sig: &[u8],
    data: &[u8],
    salt: i32,
) -> i32 {
    let (Key::Rsa(k), Some(a)) = (pkey.key(), md) else {
        return -1;
    };
    let Some(h) = Md::Provided(a).digest(data) else {
        return -1;
    };
    let ok = k.verify_pss_mgf1(a, mgf1, &h, sig, salt);
    if !ok {
        perr::raise(lib::PROV, PROV_R_RSA_LIB);
    }
    i32::from(ok)
}
