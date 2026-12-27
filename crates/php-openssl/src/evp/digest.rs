// Derived from OpenSSL 3.0.13 crypto/evp/digest.c, crypto/objects/o_names.c,
// crypto/hmac/hmac.c, crypto/evp/p5_crpt2.c, crypto/sha/sha3.c,
// providers/implementations/digests/sha3_prov.c and
// providers/implementations/kdfs/pbkdf2.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Message digests in safe Rust, as `ext/openssl` reaches them through
//! libcrypto 3.0: `php_openssl_get_evp_md_by_name` (`OBJ_NAME_get`, then
//! `EVP_MD_fetch`), `EVP_DigestInit`/`Update`/`Final` for
//! `openssl_digest()`, `PKCS5_PBKDF2_HMAC` for `openssl_pbkdf2()` and the
//! `OBJ_NAME_TYPE_MD_METH` listing of `openssl_get_md_methods()`. The
//! compression functions are `RustCrypto`'s; the Keccak sponge, HMAC and
//! PBKDF2 are ports. Signing still takes its digests from libcrypto.

use digest::Digest;

use super::{evp_err, prov_err, reason};

/// A digest of the default provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdAlg {
    Md5,
    Sha1,
    Sha224,
    Sha256,
    Sha384,
    Sha512,
    Sha512_224,
    Sha512_256,
    Sha3_224,
    Sha3_256,
    Sha3_384,
    Sha3_512,
    Shake128,
    Shake256,
    KeccakKmac128,
    KeccakKmac256,
    Blake2b512,
    Blake2s256,
    Sm3,
    Ripemd160,
    Md5Sha1,
    Null,
}

/// One `OBJ_NAME_TYPE_MD_METH` entry.
#[derive(Clone, Copy, Debug)]
pub enum LegacyMd {
    /// An alias: `OBJ_NAME_get` looks the target up in turn.
    Alias(&'static str),
    /// A legacy `EVP_MD` whose name the default provider also implements.
    Md(MdAlg),
    /// A legacy `EVP_MD` no loaded provider implements (MD4, whirlpool):
    /// found by name, but `EVP_DigestInit` cannot fetch it.
    Unprovided,
}

include!("md_names.rs");

/// The longest digest here (SHA-512, SHA3-512, BLAKE2b-512, KMAC-256).
const MAX_MD_SIZE: usize = 64;
/// `HMAC_MAX_MD_CBLOCK_SIZE`.
const HMAC_MAX_MD_CBLOCK_SIZE: usize = 144;

/// `EVP_R_INITIALIZATION_ERROR`.
const EVP_INITIALIZATION_ERROR: u32 = 134;
/// `PROV_R_INVALID_ITERATION_COUNT`.
const PROV_INVALID_ITERATION_COUNT: u32 = 123;

impl MdAlg {
    /// `EVP_MD_get_size`.
    #[must_use]
    pub fn size(self) -> usize {
        match self {
            MdAlg::Md5 | MdAlg::Shake128 => 16,
            MdAlg::Sha1 | MdAlg::Ripemd160 => 20,
            MdAlg::Sha224 | MdAlg::Sha512_224 | MdAlg::Sha3_224 => 28,
            MdAlg::Sha256
            | MdAlg::Sha512_256
            | MdAlg::Sha3_256
            | MdAlg::Shake256
            | MdAlg::KeccakKmac128
            | MdAlg::Blake2s256
            | MdAlg::Sm3 => 32,
            MdAlg::Md5Sha1 => 36,
            MdAlg::Sha384 | MdAlg::Sha3_384 => 48,
            MdAlg::Sha512 | MdAlg::Sha3_512 | MdAlg::KeccakKmac256 | MdAlg::Blake2b512 => 64,
            MdAlg::Null => 0,
        }
    }

    /// `EVP_MD_get_block_size`.
    #[must_use]
    pub fn block_size(self) -> usize {
        match self {
            MdAlg::Md5
            | MdAlg::Sha1
            | MdAlg::Sha224
            | MdAlg::Sha256
            | MdAlg::Blake2s256
            | MdAlg::Sm3
            | MdAlg::Ripemd160
            | MdAlg::Md5Sha1 => 64,
            MdAlg::Sha384
            | MdAlg::Sha512
            | MdAlg::Sha512_224
            | MdAlg::Sha512_256
            | MdAlg::Blake2b512 => 128,
            MdAlg::Sha3_224 => 144,
            MdAlg::Sha3_256 | MdAlg::Shake256 | MdAlg::KeccakKmac256 => 136,
            MdAlg::Sha3_384 => 104,
            MdAlg::Sha3_512 => 72,
            MdAlg::Shake128 | MdAlg::KeccakKmac128 => 168,
            MdAlg::Null => 0,
        }
    }

    /// `EVP_MD_FLAG_XOF`.
    fn xof(self) -> bool {
        matches!(
            self,
            MdAlg::Shake128 | MdAlg::Shake256 | MdAlg::KeccakKmac128 | MdAlg::KeccakKmac256
        )
    }

    /// A fresh `dinit`'d context.
    fn state(self) -> State {
        match self {
            MdAlg::Md5 => State::Md5(md5::Md5::new()),
            MdAlg::Sha1 => State::Sha1(sha1::Sha1::new()),
            MdAlg::Sha224 => State::Sha224(sha2::Sha224::new()),
            MdAlg::Sha256 => State::Sha256(sha2::Sha256::new()),
            MdAlg::Sha384 => State::Sha384(sha2::Sha384::new()),
            MdAlg::Sha512 => State::Sha512(sha2::Sha512::new()),
            MdAlg::Sha512_224 => State::Sha512_224(sha2::Sha512_224::new()),
            MdAlg::Sha512_256 => State::Sha512_256(sha2::Sha512_256::new()),
            // sha3_prov.c: SHA-3 pads with 0x06, SHAKE with 0x1f and
            // KECCAK-KMAC with 0x04 (`ossl_keccak_kmac_init`, which also
            // doubles the output length).
            MdAlg::Sha3_224 => State::Keccak(Keccak::new(0x06, 224, 28)),
            MdAlg::Sha3_256 => State::Keccak(Keccak::new(0x06, 256, 32)),
            MdAlg::Sha3_384 => State::Keccak(Keccak::new(0x06, 384, 48)),
            MdAlg::Sha3_512 => State::Keccak(Keccak::new(0x06, 512, 64)),
            MdAlg::Shake128 => State::Keccak(Keccak::new(0x1f, 128, 16)),
            MdAlg::Shake256 => State::Keccak(Keccak::new(0x1f, 256, 32)),
            MdAlg::KeccakKmac128 => State::Keccak(Keccak::new(0x04, 128, 32)),
            MdAlg::KeccakKmac256 => State::Keccak(Keccak::new(0x04, 256, 64)),
            MdAlg::Blake2b512 => State::Blake2b(blake2::Blake2b512::new()),
            MdAlg::Blake2s256 => State::Blake2s(blake2::Blake2s256::new()),
            MdAlg::Sm3 => State::Sm3(sm3::Sm3::new()),
            MdAlg::Ripemd160 => State::Ripemd160(ripemd::Ripemd160::new()),
            MdAlg::Md5Sha1 => State::Md5Sha1(md5::Md5::new(), sha1::Sha1::new()),
            MdAlg::Null => State::Null,
        }
    }

    /// `EVP_Digest` of the concatenated `parts`.
    #[must_use]
    pub fn digest_of(self, parts: &[&[u8]]) -> Vec<u8> {
        let mut out = [0u8; MAX_MD_SIZE];
        let n = self.digest_into(parts, &mut out);
        out[..n].to_vec()
    }

    /// `HMAC(md, key, data)`; `None` for an XOF.
    #[must_use]
    pub fn hmac(self, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
        let h = Hmac::new(self, key)?;
        let mut out = [0u8; MAX_MD_SIZE];
        h.mac(&[data], &mut out);
        Some(out[..self.size()].to_vec())
    }

    /// The digest of `parts`, written into `out`; its length.
    fn digest_into(self, parts: &[&[u8]], out: &mut [u8; MAX_MD_SIZE]) -> usize {
        let mut st = self.state();
        for p in parts {
            st.update(p);
        }
        st.finish(out)
    }
}

/// A running digest.
#[derive(Clone)]
enum State {
    Md5(md5::Md5),
    Sha1(sha1::Sha1),
    Sha224(sha2::Sha224),
    Sha256(sha2::Sha256),
    Sha384(sha2::Sha384),
    Sha512(sha2::Sha512),
    Sha512_224(sha2::Sha512_224),
    Sha512_256(sha2::Sha512_256),
    Keccak(Keccak),
    Blake2b(blake2::Blake2b512),
    Blake2s(blake2::Blake2s256),
    Sm3(sm3::Sm3),
    Ripemd160(ripemd::Ripemd160),
    /// `md5_sha1.c`: both digests of the same input, concatenated.
    Md5Sha1(md5::Md5, sha1::Sha1),
    Null,
}

/// Copies a finished `RustCrypto` digest into `out`.
fn put(out: &mut [u8; MAX_MD_SIZE], d: &[u8]) -> usize {
    out[..d.len()].copy_from_slice(d);
    d.len()
}

impl State {
    fn update(&mut self, data: &[u8]) {
        match self {
            State::Md5(d) => d.update(data),
            State::Sha1(d) => d.update(data),
            State::Sha224(d) => d.update(data),
            State::Sha256(d) => d.update(data),
            State::Sha384(d) => d.update(data),
            State::Sha512(d) => d.update(data),
            State::Sha512_224(d) => d.update(data),
            State::Sha512_256(d) => d.update(data),
            State::Keccak(k) => k.update(data),
            State::Blake2b(d) => d.update(data),
            State::Blake2s(d) => d.update(data),
            State::Sm3(d) => d.update(data),
            State::Ripemd160(d) => d.update(data),
            State::Md5Sha1(m, s) => {
                m.update(data);
                s.update(data);
            }
            State::Null => {}
        }
    }

    /// `EVP_DigestFinal`: the digest (an XOF's default length) into `out`.
    fn finish(self, out: &mut [u8; MAX_MD_SIZE]) -> usize {
        match self {
            State::Md5(d) => put(out, &d.finalize()),
            State::Sha1(d) => put(out, &d.finalize()),
            State::Sha224(d) => put(out, &d.finalize()),
            State::Sha256(d) => put(out, &d.finalize()),
            State::Sha384(d) => put(out, &d.finalize()),
            State::Sha512(d) => put(out, &d.finalize()),
            State::Sha512_224(d) => put(out, &d.finalize()),
            State::Sha512_256(d) => put(out, &d.finalize()),
            State::Keccak(k) => k.finish(out),
            State::Blake2b(d) => put(out, &d.finalize()),
            State::Blake2s(d) => put(out, &d.finalize()),
            State::Sm3(d) => put(out, &d.finalize()),
            State::Ripemd160(d) => put(out, &d.finalize()),
            State::Md5Sha1(m, s) => {
                out[..16].copy_from_slice(&m.finalize());
                out[16..36].copy_from_slice(&s.finalize());
                36
            }
            State::Null => 0,
        }
    }
}

/// `KECCAK1600_CTX` with `ossl_sha3_update`/`ossl_sha3_final` over the
/// Keccak-f\[1600\] permutation.
#[derive(Clone)]
struct Keccak {
    a: [u64; 25],
    buf: [u8; 168],
    num: usize,
    block_size: usize,
    md_size: usize,
    pad: u8,
}

impl Keccak {
    /// `ossl_sha3_init(ctx, pad, bitlen)`, with the output length given.
    fn new(pad: u8, bitlen: usize, md_size: usize) -> Self {
        Keccak {
            a: [0; 25],
            buf: [0; 168],
            num: 0,
            block_size: (1600 - bitlen * 2) / 8,
            md_size,
            pad,
        }
    }

    /// `SHA3_absorb` of one block.
    fn absorb(a: &mut [u64; 25], block: &[u8]) {
        let (words, _) = block.as_chunks::<8>();
        for (lane, w) in a.iter_mut().zip(words) {
            *lane ^= u64::from_le_bytes(*w);
        }
        keccak::f1600(a);
    }

    /// `ossl_sha3_update`.
    fn update(&mut self, mut inp: &[u8]) {
        let bsz = self.block_size;
        if self.num != 0 {
            let rem = bsz - self.num;
            if inp.len() < rem {
                self.buf[self.num..self.num + inp.len()].copy_from_slice(inp);
                self.num += inp.len();
                return;
            }
            self.buf[self.num..bsz].copy_from_slice(&inp[..rem]);
            inp = &inp[rem..];
            Self::absorb(&mut self.a, &self.buf[..bsz]);
            self.num = 0;
        }
        while inp.len() >= bsz {
            Self::absorb(&mut self.a, &inp[..bsz]);
            inp = &inp[bsz..];
        }
        self.buf[..inp.len()].copy_from_slice(inp);
        self.num = inp.len();
    }

    /// [`Keccak::finish`] for any output length.
    fn squeeze(mut self) -> Vec<u8> {
        let bsz = self.block_size;
        self.buf[self.num..bsz].fill(0);
        self.buf[self.num] = self.pad;
        self.buf[bsz - 1] |= 0x80;
        let block = self.buf;
        Self::absorb(&mut self.a, &block[..bsz]);
        let mut out = Vec::with_capacity(self.md_size);
        loop {
            for lane in &self.a[..bsz / 8] {
                for b in lane.to_le_bytes() {
                    if out.len() == self.md_size {
                        return out;
                    }
                    out.push(b);
                }
            }
            keccak::f1600(&mut self.a);
        }
    }

    /// `ossl_sha3_final`: pad, absorb, squeeze `md_size` bytes.
    fn finish(mut self, out: &mut [u8; MAX_MD_SIZE]) -> usize {
        let bsz = self.block_size;
        self.buf[self.num..bsz].fill(0);
        self.buf[self.num] = self.pad;
        self.buf[bsz - 1] |= 0x80;
        let block = self.buf;
        Self::absorb(&mut self.a, &block[..bsz]);
        let mut done = 0;
        loop {
            for lane in &self.a[..bsz / 8] {
                for b in lane.to_le_bytes() {
                    if done == self.md_size {
                        return done;
                    }
                    out[done] = b;
                    done += 1;
                }
            }
            keccak::f1600(&mut self.a);
        }
    }
}

/// SHAKE256 of `parts`, squeezed to `len` bytes (`EVP_DigestFinalXOF`).
#[must_use]
pub fn shake256(parts: &[&[u8]], len: usize) -> Vec<u8> {
    let mut k = Keccak::new(0x1f, 256, len);
    for p in parts {
        k.update(p);
    }
    k.squeeze()
}

/// What `php_openssl_get_evp_md_by_name` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Md {
    /// A digest the default provider implements.
    Provided(MdAlg),
    /// A legacy table entry nothing implements.
    Unprovided,
}

/// `OBJ_NAME_get(name, OBJ_NAME_TYPE_MD_METH)`: a case-insensitive lookup
/// that follows up to ten aliases.
fn obj_name_get(name: &str) -> Option<Md> {
    let mut name = name;
    let mut aliases = 0;
    loop {
        let (_, entry) = LEGACY.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))?;
        match *entry {
            LegacyMd::Alias(target) => {
                aliases += 1;
                if aliases > 10 {
                    return None;
                }
                name = target;
            }
            LegacyMd::Md(alg) => return Some(Md::Provided(alg)),
            LegacyMd::Unprovided => return Some(Md::Unprovided),
        }
    }
}

/// `EVP_MD_fetch(NULL, name, NULL)` against the default provider.
fn fetch(name: &str) -> Option<MdAlg> {
    PROVIDED
        .iter()
        .find(|(_, names)| names.iter().any(|n| n.eq_ignore_ascii_case(name)))
        .map(|(alg, _)| *alg)
}

impl Md {
    /// `php_openssl_get_evp_md_by_name`. A failed fetch raises
    /// "unsupported", as libcrypto's does.
    #[must_use]
    pub fn by_name(name: &[u8]) -> Option<Md> {
        // A name with a NUL ends there, as the C string does.
        let name = name.split(|&b| b == 0).next().unwrap_or_default();
        let name = String::from_utf8_lossy(name);
        if let Some(md) = obj_name_get(&name) {
            return Some(md);
        }
        if let Some(alg) = fetch(&name) {
            return Some(Md::Provided(alg));
        }
        evp_err(reason::UNSUPPORTED);
        None
    }

    /// `EVP_get_digestbyname`: the legacy name table alone, no fetch and
    /// no error.
    #[must_use]
    pub fn get_digestbyname(name: &str) -> Option<Md> {
        obj_name_get(name)
    }

    /// `EVP_DigestInit` + `EVP_DigestUpdate` + `EVP_DigestFinal`. A legacy
    /// digest without a provider fails its implicit fetch at init.
    #[must_use]
    pub fn digest(self, data: &[u8]) -> Option<Vec<u8>> {
        let Md::Provided(alg) = self else {
            evp_err(reason::UNSUPPORTED);
            evp_err(EVP_INITIALIZATION_ERROR);
            return None;
        };
        let mut out = [0u8; MAX_MD_SIZE];
        let n = alg.digest_into(&[data], &mut out);
        Some(out[..n].to_vec())
    }

    /// `ossl_asn1_item_digest_ex`'s digest of an encoding, as
    /// `X509_digest` makes it: a legacy digest without a provider fails
    /// its explicit fetch, raising "unsupported" alone.
    #[must_use]
    pub fn item_digest(self, data: &[u8]) -> Option<Vec<u8>> {
        if self == Md::Unprovided {
            evp_err(reason::UNSUPPORTED);
            return None;
        }
        self.digest(data)
    }

    /// `PKCS5_PBKDF2_HMAC`: the PBKDF2 KDF with PKCS#5 bounds (no
    /// SP 800-132 lower limits), parameters checked in the provider's order.
    #[must_use]
    pub fn pbkdf2(self, pass: &[u8], salt: &[u8], iter: i32, keylen: usize) -> Option<Vec<u8>> {
        // ossl_prov_digest_load_from_params: the digest is fetched by name.
        let Md::Provided(alg) = self else {
            evp_err(reason::UNSUPPORTED);
            return None;
        };
        // OSSL_PARAM_get_uint64 refuses a negative int without an error.
        let iter = u64::try_from(iter).ok()?;
        if iter < 1 {
            prov_err(PROV_INVALID_ITERATION_COUNT);
            return None;
        }
        let mdlen = alg.size();
        if mdlen == 0 {
            return None;
        }
        let hmac = Hmac::new(alg, pass)?;
        let mut key = vec![0u8; keylen];
        let mut digtmp = [0u8; MAX_MD_SIZE];
        for (i, block) in (1u32..).zip(key.chunks_mut(mdlen)) {
            hmac.mac(&[salt, &i.to_be_bytes()], &mut digtmp);
            block.copy_from_slice(&digtmp[..block.len()]);
            for _ in 1..iter {
                let prev = digtmp;
                hmac.mac(&[&prev[..mdlen]], &mut digtmp);
                for (k, d) in block.iter_mut().zip(&digtmp) {
                    *k ^= d;
                }
            }
        }
        Some(key)
    }
}

/// `HMAC_CTX` after `HMAC_Init_ex`: the inner and outer digests with the
/// padded key absorbed.
struct Hmac {
    alg: MdAlg,
    inner: State,
    outer: State,
}

impl Hmac {
    /// `HMAC_Init_ex(ctx, key, len, md, NULL)`. An XOF is refused without
    /// an error.
    fn new(alg: MdAlg, key: &[u8]) -> Option<Hmac> {
        if alg.xof() {
            return None;
        }
        let block = alg.block_size();
        if block > HMAC_MAX_MD_CBLOCK_SIZE {
            return None;
        }
        let mut keytmp = [0u8; HMAC_MAX_MD_CBLOCK_SIZE];
        if key.len() > block {
            let mut d = [0u8; MAX_MD_SIZE];
            let n = alg.digest_into(&[key], &mut d);
            keytmp[..n].copy_from_slice(&d[..n]);
        } else {
            keytmp[..key.len()].copy_from_slice(key);
        }
        let mut pad = [0u8; HMAC_MAX_MD_CBLOCK_SIZE];
        let mut keyed = |x: u8| {
            for (p, k) in pad.iter_mut().zip(&keytmp[..block]) {
                *p = k ^ x;
            }
            let mut st = alg.state();
            st.update(&pad[..block]);
            st
        };
        let inner = keyed(0x36);
        let outer = keyed(0x5c);
        Some(Hmac { alg, inner, outer })
    }

    /// `HMAC_CTX_copy` + `HMAC_Update`s + `HMAC_Final`.
    fn mac(&self, parts: &[&[u8]], out: &mut [u8; MAX_MD_SIZE]) {
        let mut inner = self.inner.clone();
        for p in parts {
            inner.update(p);
        }
        let n = inner.finish(out);
        let mut outer = self.outer.clone();
        outer.update(&out[..n]);
        let m = outer.finish(out);
        debug_assert_eq!(m, self.alg.size());
    }
}

/// A running digest (`EVP_DigestInit_ex` … `EVP_DigestFinal_ex`), which
/// can be copied midway (`EVP_MD_CTX_copy_ex`): TLS transcript hashes.
#[derive(Clone)]
pub struct Running {
    alg: MdAlg,
    state: State,
}

impl std::fmt::Debug for Running {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Running")
            .field("alg", &self.alg)
            .finish_non_exhaustive()
    }
}

impl Running {
    /// A fresh context of `alg`; `None` for an XOF.
    #[must_use]
    pub fn new(alg: MdAlg) -> Option<Running> {
        (!alg.xof()).then(|| Running {
            alg,
            state: alg.state(),
        })
    }

    /// `EVP_DigestUpdate`.
    pub fn update(&mut self, data: &[u8]) {
        self.state.update(data);
    }

    /// `EVP_DigestFinal_ex`.
    #[must_use]
    pub fn finish(self) -> Vec<u8> {
        let mut out = [0u8; MAX_MD_SIZE];
        let n = self.state.finish(&mut out);
        out[..n].to_vec()
    }

    /// The digest.
    #[must_use]
    pub fn alg(&self) -> MdAlg {
        self.alg
    }
}

/// An HMAC key (`HMAC_Init_ex` once, then a copy per message).
pub struct HmacKey(Hmac);

impl std::fmt::Debug for HmacKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("HmacKey").field(&self.0.alg).finish()
    }
}

impl HmacKey {
    /// `HMAC_Init_ex(ctx, key, len, md, NULL)`; `None` for an XOF.
    #[must_use]
    pub fn new(alg: MdAlg, key: &[u8]) -> Option<HmacKey> {
        Hmac::new(alg, key).map(HmacKey)
    }

    /// The MAC of the concatenated `parts`.
    #[must_use]
    pub fn sign(&self, parts: &[&[u8]]) -> Vec<u8> {
        let mut out = [0u8; MAX_MD_SIZE];
        self.0.mac(parts, &mut out);
        out[..self.0.alg.size()].to_vec()
    }
}

/// `OBJ_NAME_do_all_sorted(OBJ_NAME_TYPE_MD_METH, …)` for
/// `openssl_get_md_methods`: every entry, or only the non-aliases.
#[must_use]
pub fn md_names(aliases: bool) -> Vec<String> {
    LEGACY
        .iter()
        .filter(|(_, e)| aliases || !matches!(e, LegacyMd::Alias(_)))
        .map(|(n, _)| (*n).to_string())
        .collect()
}
