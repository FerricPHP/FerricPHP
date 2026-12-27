// Derived from OpenSSL 3.0.13 crypto/rsa/rsa_ossl.c, rsa_pk1.c, rsa_oaep.c,
// rsa_none.c, rsa_pss.c, rsa_sign.c, rsa_gen.c, rsa_backend.c, rsa_ameth.c
// and providers/common/der/der_rsa_key.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! RSA keys and operations as libcrypto performs them for `ext/openssl`:
//! the raw public and private operations (CRT when the factors are known),
//! the PKCS#1 v1.5 (types 1 and 2), OAEP, PSS and no-padding schemes with
//! the errors each raises, PKCS#1 v1.5 signatures over a `DigestInfo`, and
//! key generation. The arithmetic is `crypto-bigint`'s (constant-time
//! Montgomery exponentiation); the primes come from `crypto-primes`.

use super::bn::{self, Bn};
use super::err::{self, lib};
use crate::evp::digest::{Md, MdAlg};

/// `RSA_R_*`.
pub mod reason {
    pub const BAD_E_VALUE: u32 = 101;
    pub const BAD_FIXED_HEADER_DECRYPT: u32 = 102;
    pub const BAD_PAD_BYTE_COUNT: u32 = 103;
    pub const BAD_SIGNATURE: u32 = 104;
    pub const MODULUS_TOO_LARGE: u32 = 105;
    pub const BLOCK_TYPE_IS_NOT_01: u32 = 106;
    pub const DATA_GREATER_THAN_MOD_LEN: u32 = 108;
    pub const DATA_TOO_LARGE: u32 = 109;
    pub const DATA_TOO_LARGE_FOR_KEY_SIZE: u32 = 110;
    pub const DIGEST_TOO_BIG_FOR_RSA_KEY: u32 = 112;
    pub const NULL_BEFORE_BLOCK_MISSING: u32 = 113;
    pub const PADDING_CHECK_FAILED: u32 = 114;
    pub const UNKNOWN_PADDING_TYPE: u32 = 118;
    pub const WRONG_SIGNATURE_LENGTH: u32 = 119;
    pub const KEY_SIZE_TOO_SMALL: u32 = 120;
    pub const OAEP_DECODING_ERROR: u32 = 121;
    pub const DATA_TOO_SMALL_FOR_KEY_SIZE: u32 = 122;
    pub const DATA_TOO_LARGE_FOR_MODULUS: u32 = 132;
    pub const FIRST_OCTET_INVALID: u32 = 133;
    pub const LAST_OCTET_INVALID: u32 = 134;
    pub const SLEN_RECOVERY_FAILED: u32 = 135;
    pub const SLEN_CHECK_FAILED: u32 = 136;
    pub const INVALID_PADDING: u32 = 138;
    pub const PKCS_DECODING_ERROR: u32 = 159;
    pub const MISSING_PRIVATE_KEY: u32 = 179;
    pub const INVALID_LENGTH: u32 = 181;
}

fn rsa_err(r: u32) {
    err::raise(lib::RSA, r);
}

/// `RSA_PKCS1_PADDING` and friends.
pub mod padding {
    pub const PKCS1: i32 = 1;
    pub const NONE: i32 = 3;
    pub const PKCS1_OAEP: i32 = 4;
    pub const X931: i32 = 5;
    pub const PKCS1_PSS: i32 = 6;
}

/// `OPENSSL_RSA_MAX_MODULUS_BITS`.
const MAX_MODULUS_BITS: u32 = 16384;
/// `OPENSSL_RSA_SMALL_MODULUS_BITS`.
const SMALL_MODULUS_BITS: u32 = 3072;
/// `OPENSSL_RSA_MAX_PUBEXP_BITS`.
const MAX_PUBEXP_BITS: u32 = 64;

/// An RSA key: what `RSA_set0_key`, `RSA_set0_factors` and
/// `RSA_set0_crt_params` store.
#[derive(Debug, Clone)]
pub struct RsaKey {
    pub n: Bn,
    pub e: Bn,
    pub d: Option<Bn>,
    pub p: Option<Bn>,
    pub q: Option<Bn>,
    pub dmp1: Option<Bn>,
    pub dmq1: Option<Bn>,
    pub iqmp: Option<Bn>,
    /// `RSA_FLAG_TYPE_RSA` or `RSA_FLAG_TYPE_RSASSAPSS`.
    pub kind: RsaKind,
}

/// `RSA_PSS_PARAMS_30`: what a restricted RSASSA-PSS key allows, as NIDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PssParams30 {
    pub md_nid: i32,
    pub mgf1_nid: i32,
    /// The minimum salt length.
    pub salt: i32,
    pub trailer: i32,
}

/// An RSA key's type: plain RSA, or RSASSA-PSS with its restrictions if
/// it has any.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RsaKind {
    #[default]
    Rsa,
    Pss(Option<PssParams30>),
}

/// `NID_sha1`.
const NID_SHA1: i32 = 64;
/// `NID_mgf1`.
const NID_MGF1: i32 = 911;
/// The digests `ossl_DER_w_RSASSA_PSS_params` writes, with their OIDs.
const PSS_DIGESTS: [(i32, &[u8]); 7] = [
    (64, &[0x2b, 0x0e, 0x03, 0x02, 0x1a]),
    (675, &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x04]),
    (672, &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01]),
    (673, &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02]),
    (674, &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03]),
    (
        1094,
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x05],
    ),
    (
        1095,
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x06],
    ),
];
const MGF1_OID: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x08];

/// `EVP_get_digestbyobj` of an `AlgorithmIdentifier`: the digest's NID.
fn digest_nid_of(alg: &[u8]) -> Option<i32> {
    let mut r = super::asn1::Reader::new(alg).sequence().ok()?;
    let nid = crate::cert::obj2nid(r.oid().ok()?);
    let sn = crate::cert::nid2sn(nid)?;
    Md::get_digestbyname(&sn)?;
    Some(nid)
}

/// `ossl_rsa_pss_decode` + `ossl_rsa_sync_to_pss_params_30`: the
/// restrictions an RSASSA-PSS key's `RSASSA-PSS-params` encoding states.
pub fn pss_params_decode(der: &[u8]) -> Option<PssParams30> {
    use super::asn1::Reader;
    let mut s = Reader::new(der).sequence().ok()?;
    let mut field = |n: u8| -> Option<Option<&[u8]>> {
        match s.context(n).ok()? {
            Some(r) => Some(Some(r.rest())),
            None => Some(None),
        }
    };
    let hash = field(0)?;
    let mask = field(1)?;
    let salt = field(2)?;
    let trailer = field(3)?;
    let int_of = |der: &[u8]| -> Option<i32> {
        let t = Reader::new(der).expect(0x02).ok()?;
        i32::try_from(crate::cert::Int::decode(t.value)?.get()).ok()
    };
    let md_nid = match hash {
        Some(h) => digest_nid_of(h)?,
        None => NID_SHA1,
    };
    let mgf1_nid = match mask {
        Some(m) => {
            let mut r = Reader::new(m).sequence().ok()?;
            if crate::cert::obj2nid(r.oid().ok()?) != NID_MGF1 {
                return None;
            }
            digest_nid_of(r.any().ok()?.raw)?
        }
        None => NID_SHA1,
    };
    Some(PssParams30 {
        md_nid,
        mgf1_nid,
        salt: salt.map_or(Some(20), int_of)?,
        trailer: trailer.map_or(Some(1), int_of)?,
    })
}

/// `ossl_DER_w_RSASSA_PSS_params`: the `RSASSA-PSS-params` of a restricted
/// key, defaults left out; `None` for what it cannot write.
pub fn pss_params_encode(p: &PssParams30) -> Option<Vec<u8>> {
    if p.salt < 0 {
        err::raise(lib::RSA, 150); // RSA_R_INVALID_SALT_LENGTH
        return None;
    }
    if p.trailer != 1 {
        err::raise(lib::RSA, 139); // RSA_R_INVALID_TRAILER
        return None;
    }
    let oid_of = |nid: i32| PSS_DIGESTS.iter().find(|d| d.0 == nid).map(|d| d.1);
    let hash = oid_of(p.md_nid)?;
    let mgf1 = oid_of(p.mgf1_nid)?;
    let mut w = super::asn1::Writer::new();
    w.seq(|s| {
        if p.md_nid != NID_SHA1 {
            s.cons(0xa0, |c| {
                c.seq(|a| {
                    a.oid(hash).null();
                });
            });
        }
        if p.mgf1_nid != NID_SHA1 {
            s.cons(0xa1, |c| {
                c.seq(|a| {
                    a.oid(MGF1_OID).seq(|h| {
                        h.oid(mgf1).null();
                    });
                });
            });
        }
        if p.salt != 20 {
            s.cons(0xa2, |c| {
                c.small_uint(u64::try_from(p.salt).unwrap_or(0));
            });
        }
    });
    Some(w.finish())
}

impl RsaKey {
    /// Whether this is an RSASSA-PSS key.
    pub fn is_pss(&self) -> bool {
        matches!(self.kind, RsaKind::Pss(_))
    }

    /// An RSASSA-PSS key's restrictions.
    pub fn pss_restrictions(&self) -> Option<PssParams30> {
        match self.kind {
            RsaKind::Pss(r) => r,
            RsaKind::Rsa => None,
        }
    }

    /// The modulus length in bytes (`RSA_size`).
    pub fn size(&self) -> usize {
        bn::bytes(&self.n)
    }

    /// `RSA_bits`.
    pub fn bits(&self) -> u32 {
        bn::bits(&self.n)
    }

    /// Whether the private exponent is set.
    pub fn is_private(&self) -> bool {
        self.d.is_some()
    }

    /// The checks of `rsa_ossl_public_encrypt`/`_decrypt` on the key.
    fn check_public(&self) -> bool {
        if bn::bits(&self.n) > MAX_MODULUS_BITS {
            rsa_err(reason::MODULUS_TOO_LARGE);
            return false;
        }
        if bn::cmp(&self.n, &self.e) != std::cmp::Ordering::Greater {
            rsa_err(reason::BAD_E_VALUE);
            return false;
        }
        if bn::bits(&self.n) > SMALL_MODULUS_BITS && bn::bits(&self.e) > MAX_PUBEXP_BITS {
            rsa_err(reason::BAD_E_VALUE);
            return false;
        }
        true
    }

    /// `f^e mod n`, left-padded to the modulus length.
    fn public_op(&self, f: &Bn) -> Option<Vec<u8>> {
        let r = bn::mod_exp(f, &self.e, &self.n)?;
        bn::to_be_padded(&r, self.size())
    }

    /// `f^d mod n`, through the CRT when the factors are set.
    fn private_op(&self, f: &Bn) -> Option<Vec<u8>> {
        let num = self.size();
        if let (Some(p), Some(q), Some(dmp1), Some(dmq1), Some(iqmp)) =
            (&self.p, &self.q, &self.dmp1, &self.dmq1, &self.iqmp)
        {
            // rsa_ossl_mod_exp: m1 = c^dmq1 mod q, r0 = c^dmp1 mod p,
            // r0 = (r0 - m1) * iqmp mod p, r0 = r0 * q + m1.
            let m1 = bn::mod_exp(f, dmq1, q)?;
            let r0 = bn::mod_exp(f, dmp1, p)?;
            let h = bn::mod_mul(&bn::mod_sub(&r0, &m1, p)?, iqmp, p)?;
            let r = bn::add(&bn::mul(&h, q), &m1);
            // The check rsa_ossl_mod_exp makes: r^e must give f back,
            // else the plain exponent is used.
            let back = bn::mod_exp(&r, &self.e, &self.n)?;
            if bn::cmp(&back, &bn::rem(f, &self.n)?) == std::cmp::Ordering::Equal {
                return bn::to_be_padded(&r, num);
            }
        }
        let Some(d) = &self.d else {
            rsa_err(reason::MISSING_PRIVATE_KEY);
            return None;
        };
        let r = bn::mod_exp(f, d, &self.n)?;
        bn::to_be_padded(&r, num)
    }

    /// `RSA_public_encrypt` (`rsa_ossl_public_encrypt`).
    pub fn public_encrypt(
        &self,
        from: &[u8],
        pad: i32,
        oaep: Option<OaepParams>,
    ) -> Option<Vec<u8>> {
        if !self.check_public() {
            return None;
        }
        let num = self.size();
        let buf = match pad {
            padding::PKCS1 => padding_add_pkcs1_type_2(num, from)?,
            padding::PKCS1_OAEP => {
                let o = oaep.unwrap_or_default();
                padding_add_oaep(num, from, o)?
            }
            padding::NONE => padding_add_none(num, from)?,
            _ => {
                rsa_err(reason::UNKNOWN_PADDING_TYPE);
                return None;
            }
        };
        let f = bn::from_be(&buf);
        if bn::cmp(&f, &self.n) != std::cmp::Ordering::Less {
            rsa_err(reason::DATA_TOO_LARGE_FOR_MODULUS);
            return None;
        }
        self.public_op(&f)
    }

    /// `RSA_private_encrypt` (`rsa_ossl_private_encrypt`).
    pub fn private_encrypt(&self, from: &[u8], pad: i32) -> Option<Vec<u8>> {
        let num = self.size();
        let buf = match pad {
            padding::PKCS1 => padding_add_pkcs1_type_1(num, from)?,
            padding::NONE => padding_add_none(num, from)?,
            _ => {
                rsa_err(reason::UNKNOWN_PADDING_TYPE);
                return None;
            }
        };
        let f = bn::from_be(&buf);
        if bn::cmp(&f, &self.n) != std::cmp::Ordering::Less {
            rsa_err(reason::DATA_TOO_LARGE_FOR_MODULUS);
            return None;
        }
        self.private_op(&f)
    }

    /// `RSA_private_decrypt` (`rsa_ossl_private_decrypt`).
    pub fn private_decrypt(
        &self,
        from: &[u8],
        pad: i32,
        oaep: Option<OaepParams>,
    ) -> Option<Vec<u8>> {
        let num = self.size();
        if from.len() > num {
            rsa_err(reason::DATA_GREATER_THAN_MOD_LEN);
            return None;
        }
        let f = bn::from_be(from);
        if bn::cmp(&f, &self.n) != std::cmp::Ordering::Less {
            rsa_err(reason::DATA_TOO_LARGE_FOR_MODULUS);
            return None;
        }
        // derive_kdk: implicit rejection for PKCS#1 v1.5 (OpenSSL 3.2's,
        // which Ubuntu's 3.0.13 carries).
        let kdk = if pad == padding::PKCS1 {
            let Some(d) = &self.d else {
                rsa_err(reason::MISSING_PRIVATE_KEY);
                return None;
            };
            Some(derive_kdk(from, d, num)?)
        } else {
            None
        };
        let buf = self.private_op(&f)?;
        if let Some(kdk) = kdk {
            return Some(padding_check_pkcs1_type_2_implicit(&buf, num, &kdk));
        }
        let r = match pad {
            padding::PKCS1 => padding_check_pkcs1_type_2(&buf, num),
            // rsa_enc.c decrypts OAEP without padding and checks it after:
            // no RSA_R_PADDING_CHECK_FAILED follows its error.
            padding::PKCS1_OAEP => {
                let o = oaep.unwrap_or_default();
                return padding_check_oaep(&buf, num, o);
            }
            padding::NONE => Some(buf),
            _ => {
                rsa_err(reason::UNKNOWN_PADDING_TYPE);
                return None;
            }
        };
        if r.is_none() {
            rsa_err(reason::PADDING_CHECK_FAILED);
        }
        r
    }

    /// `RSA_private_decrypt` under `RSA_PKCS1_NO_IMPLICIT_REJECT_PADDING`:
    /// the provider's decryption once `rsa_pkcs1_implicit_rejection` is 0,
    /// as `PKCS7_dataDecode` sets it, so a bad block fails instead of
    /// giving a synthetic message.
    pub fn private_decrypt_pkcs1_explicit(&self, from: &[u8]) -> Option<Vec<u8>> {
        let num = self.size();
        if from.len() > num {
            rsa_err(reason::DATA_GREATER_THAN_MOD_LEN);
            return None;
        }
        let f = bn::from_be(from);
        if bn::cmp(&f, &self.n) != std::cmp::Ordering::Less {
            rsa_err(reason::DATA_TOO_LARGE_FOR_MODULUS);
            return None;
        }
        let buf = self.private_op(&f)?;
        let r = padding_check_pkcs1_type_2(&buf, num);
        if r.is_none() {
            rsa_err(reason::PADDING_CHECK_FAILED);
        }
        r
    }

    /// `RSA_public_decrypt` (`rsa_ossl_public_decrypt`).
    pub fn public_decrypt(&self, from: &[u8], pad: i32) -> Option<Vec<u8>> {
        if !self.check_public() {
            return None;
        }
        let num = self.size();
        if from.len() > num {
            rsa_err(reason::DATA_GREATER_THAN_MOD_LEN);
            return None;
        }
        let f = bn::from_be(from);
        if bn::cmp(&f, &self.n) != std::cmp::Ordering::Less {
            rsa_err(reason::DATA_TOO_LARGE_FOR_MODULUS);
            return None;
        }
        let buf = self.public_op(&f)?;
        let r = match pad {
            padding::PKCS1 => padding_check_pkcs1_type_1(&buf, num, num),
            padding::NONE => Some(buf),
            _ => {
                rsa_err(reason::UNKNOWN_PADDING_TYPE);
                return None;
            }
        };
        if r.is_none() {
            rsa_err(reason::PADDING_CHECK_FAILED);
        }
        r
    }

    /// `RSA_sign` with PKCS#1 v1.5 padding over the `DigestInfo` of `md`
    /// (or the bare 36 bytes of MD5-SHA1).
    pub fn sign_pkcs1(&self, md: MdAlg, digest: &[u8]) -> Option<Vec<u8>> {
        let encoded = digest_info(md, digest)?;
        if encoded.len() + 11 > self.size() {
            rsa_err(reason::DIGEST_TOO_BIG_FOR_RSA_KEY);
            return None;
        }
        self.private_encrypt(&encoded, padding::PKCS1)
    }

    /// `RSA_verify` with PKCS#1 v1.5 padding: `Some(true)` on a match.
    pub fn verify_pkcs1(&self, md: MdAlg, digest: &[u8], sig: &[u8]) -> bool {
        if sig.len() != self.size() {
            rsa_err(reason::WRONG_SIGNATURE_LENGTH);
            return false;
        }
        let Some(dec) = self.public_decrypt(sig, padding::PKCS1) else {
            return false;
        };
        let Some(expected) = digest_info(md, digest) else {
            return false;
        };
        if dec != expected {
            rsa_err(reason::BAD_SIGNATURE);
            return false;
        }
        true
    }

    /// `RSA_padding_add_PKCS1_PSS_mgf1` + the private operation.
    pub fn sign_pss(&self, md: MdAlg, digest: &[u8], salt_len: i32) -> Option<Vec<u8>> {
        self.sign_pss_mgf1(md, md, digest, salt_len)
    }

    /// [`Self::sign_pss`] with its own MGF1 digest.
    pub fn sign_pss_mgf1(
        &self,
        md: MdAlg,
        mgf1_md: MdAlg,
        digest: &[u8],
        salt_len: i32,
    ) -> Option<Vec<u8>> {
        let em = padding_add_pss(self, md, mgf1_md, digest, salt_len)?;
        self.private_encrypt(&em, padding::NONE)
    }

    /// The public operation + `RSA_verify_PKCS1_PSS_mgf1`.
    pub fn verify_pss(&self, md: MdAlg, digest: &[u8], sig: &[u8], salt_len: i32) -> bool {
        self.verify_pss_mgf1(md, md, digest, sig, salt_len)
    }

    /// [`Self::verify_pss`] with its own MGF1 digest.
    pub fn verify_pss_mgf1(
        &self,
        md: MdAlg,
        mgf1_md: MdAlg,
        digest: &[u8],
        sig: &[u8],
        salt_len: i32,
    ) -> bool {
        // rsa_verify (the provider) has no length check for PSS: a short
        // signature goes to RSA_public_decrypt as a smaller number.
        let Some(em) = self.public_decrypt(sig, padding::NONE) else {
            return false;
        };
        verify_pss(self, md, mgf1_md, digest, &em, salt_len)
    }

    /// `RSA_check_key`-lite as `EVP_PKEY_check` runs it on import.
    pub fn pairwise_ok(&self) -> bool {
        let (Some(p), Some(q)) = (&self.p, &self.q) else {
            return true;
        };
        bn::cmp(&bn::mul(p, q), &self.n) == std::cmp::Ordering::Equal
    }
}

/// OAEP parameters (`EVP_PKEY_CTX_set_rsa_oaep_md`, `_mgf1_md`, label).
#[derive(Debug, Clone, Copy)]
pub struct OaepParams {
    /// The OAEP digest (SHA-1 by default).
    pub md: MdAlg,
    /// The MGF1 digest (the OAEP digest by default).
    pub mgf1: MdAlg,
}

impl Default for OaepParams {
    fn default() -> Self {
        OaepParams {
            md: MdAlg::Sha1,
            mgf1: MdAlg::Sha1,
        }
    }
}

fn md_digest(md: MdAlg, parts: &[&[u8]]) -> Vec<u8> {
    let joined: Vec<u8> = parts.concat();
    Md::Provided(md).digest(&joined).unwrap_or_default()
}

/// `PKCS1_MGF1`.
fn mgf1(md: MdAlg, seed: &[u8], len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 64);
    let mut counter = 0u32;
    while out.len() < len {
        out.extend_from_slice(&md_digest(md, &[seed, &counter.to_be_bytes()]));
        counter += 1;
    }
    out.truncate(len);
    out
}

fn random_bytes(n: usize) -> Option<Vec<u8>> {
    let mut v = vec![0u8; n];
    getrandom::fill(&mut v).ok()?;
    Some(v)
}

fn random_nonzero(n: usize) -> Option<Vec<u8>> {
    let mut v = random_bytes(n)?;
    for b in &mut v {
        while *b == 0 {
            let mut one = [0u8; 1];
            getrandom::fill(&mut one).ok()?;
            *b = one[0];
        }
    }
    Some(v)
}

/// `RSA_padding_add_PKCS1_type_1`.
fn padding_add_pkcs1_type_1(tlen: usize, from: &[u8]) -> Option<Vec<u8>> {
    if from.len() + 11 > tlen {
        rsa_err(reason::DATA_TOO_LARGE_FOR_KEY_SIZE);
        return None;
    }
    let mut to = Vec::with_capacity(tlen);
    to.push(0);
    to.push(1);
    to.resize(tlen - 1 - from.len(), 0xff);
    to.push(0);
    to.extend_from_slice(from);
    Some(to)
}

/// `ossl_rsa_padding_add_PKCS1_type_2_ex`.
fn padding_add_pkcs1_type_2(tlen: usize, from: &[u8]) -> Option<Vec<u8>> {
    if from.len() + 11 > tlen {
        rsa_err(reason::DATA_TOO_LARGE_FOR_KEY_SIZE);
        return None;
    }
    let mut to = Vec::with_capacity(tlen);
    to.push(0);
    to.push(2);
    to.extend_from_slice(&random_nonzero(tlen - 3 - from.len())?);
    to.push(0);
    to.extend_from_slice(from);
    Some(to)
}

/// `RSA_padding_add_none`.
fn padding_add_none(tlen: usize, from: &[u8]) -> Option<Vec<u8>> {
    if from.len() > tlen {
        rsa_err(reason::DATA_TOO_LARGE_FOR_KEY_SIZE);
        return None;
    }
    if from.len() < tlen {
        rsa_err(reason::DATA_TOO_SMALL_FOR_KEY_SIZE);
        return None;
    }
    Some(from.to_vec())
}

/// `RSA_padding_check_PKCS1_type_1`.
fn padding_check_pkcs1_type_1(from: &[u8], num: usize, tlen: usize) -> Option<Vec<u8>> {
    if num < 11 {
        return None;
    }
    let mut p = from;
    let mut flen = from.len();
    if num == flen {
        if p[0] != 0 {
            rsa_err(reason::INVALID_PADDING);
            return None;
        }
        p = &p[1..];
        flen -= 1;
    }
    if num != flen + 1 || p.first() != Some(&1) {
        rsa_err(reason::BLOCK_TYPE_IS_NOT_01);
        return None;
    }
    p = &p[1..];
    let j = flen - 1;
    let mut i = 0;
    while i < j {
        if p[i] != 0xff {
            if p[i] == 0 {
                break;
            }
            rsa_err(reason::BAD_FIXED_HEADER_DECRYPT);
            return None;
        }
        i += 1;
    }
    if i == j {
        rsa_err(reason::NULL_BEFORE_BLOCK_MISSING);
        return None;
    }
    if i < 8 {
        rsa_err(reason::BAD_PAD_BYTE_COUNT);
        return None;
    }
    let data = &p[i + 1..];
    if data.len() > tlen {
        rsa_err(reason::DATA_TOO_LARGE);
        return None;
    }
    Some(data.to_vec())
}

/// HMAC-SHA256 over the concatenation of `parts`.
fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut h = Sha256::new();
    h.update(ipad);
    for p in parts {
        h.update(p);
    }
    let inner = h.finalize();
    let mut h = Sha256::new();
    h.update(opad);
    h.update(inner);
    h.finalize().into()
}

/// `derive_kdk`: HMAC-SHA256 keyed by SHA-256 of `d` (padded to the
/// modulus size) over the ciphertext (left-padded likewise).
fn derive_kdk(from: &[u8], d: &Bn, num: usize) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let dbytes = bn::to_be_padded(d, num)?;
    let d_hash = Sha256::digest(&dbytes);
    let zeros = vec![0u8; num.saturating_sub(from.len())];
    Some(hmac_sha256(&d_hash, &[&zeros, from]))
}

/// `ossl_rsa_prf`: `tlen` bytes of HMAC-SHA256(kdk, iter || label || bitlen).
fn rsa_prf(kdk: &[u8; 32], label: &[u8], tlen: usize) -> Vec<u8> {
    let bitlen = u16::try_from(tlen * 8).unwrap_or(u16::MAX);
    let mut out = Vec::with_capacity(tlen + 32);
    let mut iter: u16 = 0;
    while out.len() < tlen {
        out.extend_from_slice(&hmac_sha256(
            kdk,
            &[&iter.to_be_bytes(), label, &bitlen.to_be_bytes()],
        ));
        iter = iter.wrapping_add(1);
    }
    out.truncate(tlen);
    out
}

/// `ossl_rsa_padding_check_PKCS1_type_2` with implicit rejection: the
/// message, or a synthetic one derived from the key and ciphertext when
/// the padding is bad. Never an error. Uses branchless bitmasks on the
/// decrypted block so padding validity and separator position do not
/// create a Marvin (CVE-2024-2408) timing side channel.
fn padding_check_pkcs1_type_2_implicit(from: &[u8], num: usize, kdk: &[u8; 32]) -> Vec<u8> {
    const MAX_LEN_GEN_TRIES: usize = 128;
    let flen = from.len();
    let synthetic = rsa_prf(kdk, b"message", flen);
    let candidates = rsa_prf(kdk, b"length", MAX_LEN_GEN_TRIES * 2);
    let max_sep_offset = u16::try_from(flen.saturating_sub(10)).unwrap_or(u16::MAX);
    let mut len_mask = max_sep_offset;
    len_mask |= len_mask >> 1;
    len_mask |= len_mask >> 2;
    len_mask |= len_mask >> 4;
    len_mask |= len_mask >> 8;
    let mut synthetic_length = 0usize;
    for c in candidates.as_chunks::<2>().0 {
        let cand = (u16::from(c[0]) << 8 | u16::from(c[1])) & len_mask;
        let lt = usize::from(cand < max_sep_offset).wrapping_neg();
        synthetic_length = (usize::from(cand) & lt) | (synthetic_length & !lt);
    }
    let synth_msg_index = flen - synthetic_length;

    // Constant-time checks: all masks are 0 (false) or usize::MAX (true).
    let ct_eq_u8 = |a: u8, b: u8| -> usize {
        let diff = usize::from(a ^ b);
        let nonzero = (diff | diff.wrapping_neg()) >> (usize::BITS - 1);
        nonzero.wrapping_sub(1)
    };
    let ct_ge = |a: usize, b: usize| -> usize {
        // True iff a >= b (safe for lengths < usize::MAX / 2).
        let borrow = a.wrapping_sub(b) >> (usize::BITS - 1);
        borrow.wrapping_sub(1)
    };

    let b0 = from.first().copied().unwrap_or(1);
    let b1 = from.get(1).copied().unwrap_or(0);
    let mut good = ct_eq_u8(b0, 0) & ct_eq_u8(b1, 2) & ct_ge(flen, 11);
    let mut zero_index = 0usize;
    let mut found = 0usize;
    for (i, &b) in from.iter().enumerate().skip(2) {
        let is_zero = ct_eq_u8(b, 0);
        let first_zero = is_zero & !found;
        zero_index = (i & first_zero) | (zero_index & !first_zero);
        found |= is_zero;
    }
    good &= found & ct_ge(zero_index, 2 + 8);
    let candidate_index = zero_index + 1;
    good &= ct_ge(num, num.saturating_sub(candidate_index));
    let good = core::hint::black_box(good);
    let msg_index = ((candidate_index & good) | (synth_msg_index & !good)).min(flen);
    #[allow(clippy::cast_possible_truncation)]
    let good_u8 = (good & 0xFF) as u8;
    // Branchless byte selection over the full decrypted buffer before slicing.
    let mut out = Vec::with_capacity(flen.saturating_sub(msg_index));
    for i in msg_index..flen {
        let a = from[i];
        let b = synthetic[i];
        out.push((a & good_u8) | (b & !good_u8));
    }
    out
}

/// `RSA_padding_check_PKCS1_type_2` (the constant-time scan; the result
/// and the error are what C's gives).
fn padding_check_pkcs1_type_2(em: &[u8], num: usize) -> Option<Vec<u8>> {
    if num < 11 || em.len() != num {
        rsa_err(reason::PKCS_DECODING_ERROR);
        return None;
    }
    let mut good = em[0] == 0 && em[1] == 2;
    let mut zero_index = 0usize;
    let mut found = false;
    for (i, &b) in em.iter().enumerate().skip(2) {
        let is_zero = b == 0;
        if is_zero && !found {
            zero_index = i;
            found = true;
        }
    }
    good &= found && zero_index >= 2 + 8;
    if !good {
        rsa_err(reason::PKCS_DECODING_ERROR);
        return None;
    }
    Some(em[zero_index + 1..].to_vec())
}

/// `RSA_padding_add_PKCS1_OAEP_mgf1_ex` with an empty label.
fn padding_add_oaep(tlen: usize, from: &[u8], o: OaepParams) -> Option<Vec<u8>> {
    let mdlen = o.md.size();
    if tlen < 2 * mdlen + 2 {
        rsa_err(reason::KEY_SIZE_TOO_SMALL);
        return None;
    }
    let emlen = tlen - 1;
    if from.len() > emlen - 2 * mdlen - 1 {
        rsa_err(reason::DATA_TOO_LARGE_FOR_KEY_SIZE);
        return None;
    }
    let lhash = md_digest(o.md, &[b""]);
    let seed = random_bytes(mdlen)?;
    let mut db = lhash;
    db.resize(emlen - mdlen - from.len() - 1, 0);
    db.push(1);
    db.extend_from_slice(from);
    let dbmask = mgf1(o.mgf1, &seed, db.len());
    for (d, m) in db.iter_mut().zip(&dbmask) {
        *d ^= m;
    }
    let seedmask = mgf1(o.mgf1, &db, mdlen);
    let mut out = Vec::with_capacity(tlen);
    out.push(0);
    out.extend(seed.iter().zip(&seedmask).map(|(a, b)| a ^ b));
    out.extend_from_slice(&db);
    Some(out)
}

/// `RSA_padding_check_PKCS1_OAEP_mgf1` with an empty label.
fn padding_check_oaep(em: &[u8], num: usize, o: OaepParams) -> Option<Vec<u8>> {
    let mdlen = o.md.size();
    if num < em.len() || num < 2 * mdlen + 2 {
        rsa_err(reason::OAEP_DECODING_ERROR);
        return None;
    }
    let good0 = em[0] == 0;
    let masked_seed = &em[1..=mdlen];
    let masked_db = &em[1 + mdlen..];
    let seedmask = mgf1(o.mgf1, masked_db, mdlen);
    let seed: Vec<u8> = masked_seed
        .iter()
        .zip(&seedmask)
        .map(|(a, b)| a ^ b)
        .collect();
    let dbmask = mgf1(o.mgf1, &seed, masked_db.len());
    let db: Vec<u8> = masked_db.iter().zip(&dbmask).map(|(a, b)| a ^ b).collect();
    let lhash = md_digest(o.md, &[b""]);
    let good1 = db[..mdlen] == lhash[..];
    let rest = &db[mdlen..];
    let one = rest.iter().position(|&b| b != 0);
    let ok = good0 && good1 && one.is_some_and(|i| rest[i] == 1);
    if !ok {
        rsa_err(reason::OAEP_DECODING_ERROR);
        return None;
    }
    let i = one.unwrap_or(0);
    Some(rest[i + 1..].to_vec())
}

/// `RSA_PSS_SALTLEN_DIGEST`, `_AUTO`, `_MAX`.
pub mod saltlen {
    pub const DIGEST: i32 = -1;
    pub const AUTO: i32 = -2;
    pub const MAX: i32 = -3;
}

/// `RSA_padding_add_PKCS1_PSS_mgf1`.
fn padding_add_pss(
    key: &RsaKey,
    md: MdAlg,
    mgf1_md: MdAlg,
    m_hash: &[u8],
    s_len: i32,
) -> Option<Vec<u8>> {
    let hlen = md.size();
    let mod_bits = bn::bits(&key.n);
    let mut em_len = key.size();
    let msbits = (mod_bits - 1) & 0x7;
    let mut s_len = s_len;
    let mut lead = false;
    if msbits == 0 {
        lead = true;
        em_len -= 1;
    }
    if em_len < hlen + 2 {
        rsa_err(reason::DATA_TOO_LARGE_FOR_KEY_SIZE);
        return None;
    }
    let max = i32::try_from(em_len - hlen - 2).ok()?;
    if s_len == saltlen::DIGEST {
        s_len = i32::try_from(hlen).ok()?;
    } else if s_len == saltlen::MAX || s_len == saltlen::AUTO {
        s_len = max;
    } else if s_len < saltlen::MAX {
        rsa_err(reason::SLEN_CHECK_FAILED);
        return None;
    }
    if s_len > max {
        rsa_err(reason::DATA_TOO_LARGE_FOR_KEY_SIZE);
        return None;
    }
    let s_len = usize::try_from(s_len).ok()?;
    let salt = random_bytes(s_len)?;
    let h = md_digest(md, &[&[0u8; 8], m_hash, &salt]);
    let db_len = em_len - hlen - 1;
    let mut db = vec![0u8; db_len];
    db[db_len - s_len - 1] = 1;
    db[db_len - s_len..].copy_from_slice(&salt);
    let mask = mgf1(mgf1_md, &h, db_len);
    for (d, m) in db.iter_mut().zip(&mask) {
        *d ^= m;
    }
    if msbits != 0 {
        db[0] &= 0xff >> (8 - msbits);
    }
    let mut em = Vec::with_capacity(key.size());
    if lead {
        em.push(0);
    }
    em.extend_from_slice(&db);
    em.extend_from_slice(&h);
    em.push(0xbc);
    Some(em)
}

/// `RSA_verify_PKCS1_PSS_mgf1`.
fn verify_pss(
    key: &RsaKey,
    md: MdAlg,
    mgf1_md: MdAlg,
    m_hash: &[u8],
    em: &[u8],
    s_len: i32,
) -> bool {
    let hlen = md.size();
    let mut s_len = s_len;
    if s_len == saltlen::DIGEST {
        s_len = i32::try_from(hlen).unwrap_or(0);
    } else if s_len < saltlen::MAX {
        rsa_err(reason::SLEN_CHECK_FAILED);
        return false;
    }
    let mod_bits = bn::bits(&key.n);
    let msbits = (mod_bits - 1) & 0x7;
    let mut em = em;
    if em[0] & (0xffu8 << msbits) != 0 {
        rsa_err(reason::FIRST_OCTET_INVALID);
        return false;
    }
    let mut em_len = key.size();
    if msbits == 0 {
        em = &em[1..];
        em_len -= 1;
    }
    if em_len < hlen + 2 {
        rsa_err(reason::DATA_TOO_LARGE);
        return false;
    }
    if s_len == saltlen::MAX {
        s_len = i32::try_from(em_len - hlen - 2).unwrap_or(0);
    }
    if s_len > i32::try_from(em_len - hlen - 2).unwrap_or(0) {
        rsa_err(reason::DATA_TOO_LARGE);
        return false;
    }
    if em[em_len - 1] != 0xbc {
        rsa_err(reason::LAST_OCTET_INVALID);
        return false;
    }
    let mask_len = em_len - hlen - 1;
    let h = &em[mask_len..mask_len + hlen];
    let mut db: Vec<u8> = mgf1(mgf1_md, h, mask_len);
    for (d, m) in db.iter_mut().zip(&em[..mask_len]) {
        *d ^= m;
    }
    if msbits != 0 {
        db[0] &= 0xff >> (8 - msbits);
    }
    let i = db.iter().position(|&b| b != 0);
    let Some(i) = i.filter(|&i| db[i] == 1) else {
        rsa_err(reason::SLEN_RECOVERY_FAILED);
        return false;
    };
    let i = i + 1;
    if s_len != saltlen::AUTO && s_len >= 0 && (mask_len - i) != usize::try_from(s_len).unwrap_or(0)
    {
        rsa_err(reason::SLEN_CHECK_FAILED);
        return false;
    }
    let h2 = md_digest(md, &[&[0u8; 8], m_hash, &db[i..]]);
    if h2 != h {
        rsa_err(reason::BAD_SIGNATURE);
        return false;
    }
    true
}

/// The DER of an AlgorithmIdentifier-free OID for the digests RSA signs.
pub fn digest_oid(md: MdAlg) -> Option<&'static [u8]> {
    Some(match md {
        MdAlg::Md5 => &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x05],
        MdAlg::Sha1 => &[0x2b, 0x0e, 0x03, 0x02, 0x1a],
        MdAlg::Sha224 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x04],
        MdAlg::Sha256 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01],
        MdAlg::Sha384 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02],
        MdAlg::Sha512 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03],
        MdAlg::Sha512_224 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x05],
        MdAlg::Sha512_256 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x06],
        MdAlg::Sha3_224 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x07],
        MdAlg::Sha3_256 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x08],
        MdAlg::Sha3_384 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x09],
        MdAlg::Sha3_512 => &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x0a],
        MdAlg::Ripemd160 => &[0x2b, 0x24, 0x03, 0x02, 0x01],
        MdAlg::Sm3 => &[0x2a, 0x81, 0x1c, 0xcf, 0x55, 0x01, 0x83, 0x11],
        _ => return None,
    })
}

/// `encode_pkcs1`: the `DigestInfo` RSA signs.
fn digest_info(md: MdAlg, digest: &[u8]) -> Option<Vec<u8>> {
    if md == MdAlg::Md5Sha1 {
        return Some(digest.to_vec());
    }
    let Some(oid) = digest_oid(md) else {
        rsa_err(117); // RSA_R_UNKNOWN_ALGORITHM_TYPE
        return None;
    };
    let mut w = super::asn1::Writer::new();
    w.seq(|w| {
        w.seq(|w| {
            w.oid(oid).null();
        })
        .octets(digest);
    });
    Some(w.finish())
}

/// `RSA_generate_key_ex(bits, 65537)` as the default provider runs it:
/// two primes with their top two bits set, `p > q`, and `d` modulo
/// lcm(p-1, q-1) from 2048 bits on (SP 800-56B), modulo (p-1)(q-1) below.
pub fn generate(bits: u32) -> Option<RsaKey> {
    if bits < 512 {
        err::raise(lib::PROV, 171); // PROV_R_KEY_SIZE_TOO_SMALL
        return None;
    }
    let e = bn::from_u64(65537);
    let one = bn::from_u64(1);
    let qbits = bits / 2;
    let pbits = bits - qbits;
    loop {
        let p = random_prime_two_msb(pbits)?;
        let pm1 = bn::sub(&p, &one)?;
        if !bn::is_one(&bn::gcd(&pm1, &e)) {
            continue;
        }
        let q = random_prime_two_msb(qbits)?;
        let qm1 = bn::sub(&q, &one)?;
        if !bn::is_one(&bn::gcd(&qm1, &e)) || bn::cmp(&p, &q) == std::cmp::Ordering::Equal {
            continue;
        }
        let (p, q, pm1, qm1) = if bn::cmp(&p, &q) == std::cmp::Ordering::Less {
            (q, p, qm1, pm1)
        } else {
            (p, q, pm1, qm1)
        };
        let n = bn::mul(&p, &q);
        if bn::bits(&n) != bits {
            continue;
        }
        let phi = bn::mul(&pm1, &qm1);
        let modulus = if bits >= 2048 {
            bn::div_rem(&phi, &bn::gcd(&pm1, &qm1))?.0
        } else {
            phi
        };
        let Some(d) = bn::mod_inv(&e, &modulus) else {
            continue;
        };
        let dmp1 = bn::rem(&d, &pm1)?;
        let dmq1 = bn::rem(&d, &qm1)?;
        let iqmp = bn::mod_inv(&q, &p)?;
        return Some(RsaKey {
            n,
            e,
            d: Some(d),
            p: Some(p),
            q: Some(q),
            dmp1: Some(dmp1),
            dmq1: Some(dmq1),
            iqmp: Some(iqmp),
            kind: RsaKind::Rsa,
        });
    }
}

/// A random prime of exactly `bits` bits with the two top bits set.
fn random_prime_two_msb(bits: u32) -> Option<Bn> {
    use crypto_primes::hazmat::{SetBits, SmallFactorsSieveFactory};
    let mut rng = super::OsRng;
    let factory =
        SmallFactorsSieveFactory::new(crypto_primes::Flavor::Any, bits, SetBits::TwoMsb).ok()?;
    let p: Bn = crypto_primes::sieve_and_find(&mut rng, factory, |_r, c: &Bn| {
        crypto_primes::is_prime(crypto_primes::Flavor::Any, c)
    })
    .ok()??;
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_and_roundtrip() {
        let k = generate(512).unwrap();
        assert_eq!(k.bits(), 512);
        assert_eq!(
            bn::cmp(k.p.as_ref().unwrap(), k.q.as_ref().unwrap()),
            std::cmp::Ordering::Greater
        );
        let c = k.public_encrypt(b"hello", padding::PKCS1, None).unwrap();
        assert_eq!(
            k.private_decrypt(&c, padding::PKCS1, None).unwrap(),
            b"hello"
        );
        let c = k
            .public_encrypt(b"hello", padding::PKCS1_OAEP, None)
            .unwrap();
        assert_eq!(
            k.private_decrypt(&c, padding::PKCS1_OAEP, None).unwrap(),
            b"hello"
        );
        let s = k.private_encrypt(b"sig", padding::PKCS1).unwrap();
        assert_eq!(k.public_decrypt(&s, padding::PKCS1).unwrap(), b"sig");
        let d = Md::Provided(MdAlg::Sha256).digest(b"x").unwrap();
        let s = k.sign_pkcs1(MdAlg::Sha256, &d).unwrap();
        assert!(k.verify_pkcs1(MdAlg::Sha256, &d, &s));
        let s = k.sign_pss(MdAlg::Sha256, &d, saltlen::AUTO).unwrap();
        assert!(k.verify_pss(MdAlg::Sha256, &d, &s, saltlen::AUTO));
    }
}
