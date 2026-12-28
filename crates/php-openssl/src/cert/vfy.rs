// Derived from OpenSSL 3.0.13 crypto/x509/x509_vfy.c, crypto/x509/x509_lu.c,
// crypto/x509/by_file.c, crypto/x509/by_dir.c, crypto/x509/x509_trust.c,
// crypto/x509/v3_purp.c, crypto/x509/x509_cmp.c, crypto/x509/x509_d2.c,
// crypto/pem/pem_info.c, crypto/asn1/a_time.c, crypto/x509/x509_set.c,
// crypto/rsa/rsa_lib.c, crypto/rsa/rsa_ameth.c, crypto/bn/bn_lib.c,
// crypto/dsa/dsa_lib.c and crypto/ec/ec_ameth.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! `X509_verify_cert` as `php_openssl_check_cert` runs it: an `X509_STORE`
//! of CA files (`X509_LOOKUP_file`) and hashed directories
//! (`X509_LOOKUP_hash_dir`), the default verify parameters
//! (`X509_V_FLAG_TRUSTED_FIRST`, depth 100, no CRLs, policies, host checks
//! or DANE). [`verify_cert`] has security level -1 and no verify callback,
//! so the first failure ends verification; [`verify_cert_with`] takes the
//! level and callback `ssl_verify_cert_chain` sets.
//!
//! What is not ported here makes [`Unsupported`]: trust settings
//! (`TRUSTED CERTIFICATE`), CRLs and keys in CA files, files libcrypto
//! reports errors for, name constraints, RFC 3779 blocks, and keys or
//! signatures this crate does not hold. The caller then runs libcrypto's
//! verification instead, with the error queue as it was before.

use std::os::unix::ffi::OsStrExt;

use super::purpose::{Cache, Flags};
use super::{decode_canonical, text, verify, Cert, Name, Time};
use crate::pk::{err, pem, Key};

/// `X509_V_ERR_*`.
pub mod code {
    pub const OK: i32 = 0;
    pub const UNSPECIFIED: i32 = 1;
    pub const UNABLE_TO_GET_ISSUER_CERT: i32 = 2;
    pub const UNABLE_TO_DECODE_ISSUER_PUBLIC_KEY: i32 = 6;
    pub const CERT_SIGNATURE_FAILURE: i32 = 7;
    pub const CERT_NOT_YET_VALID: i32 = 9;
    pub const CERT_HAS_EXPIRED: i32 = 10;
    pub const ERROR_IN_CERT_NOT_BEFORE_FIELD: i32 = 13;
    pub const ERROR_IN_CERT_NOT_AFTER_FIELD: i32 = 14;
    pub const DEPTH_ZERO_SELF_SIGNED_CERT: i32 = 18;
    pub const SELF_SIGNED_CERT_IN_CHAIN: i32 = 19;
    pub const UNABLE_TO_GET_ISSUER_CERT_LOCALLY: i32 = 20;
    pub const UNABLE_TO_VERIFY_LEAF_SIGNATURE: i32 = 21;
    pub const CERT_CHAIN_TOO_LONG: i32 = 22;
    pub const CERT_REJECTED: i32 = 28;
    pub const PATH_LENGTH_EXCEEDED: i32 = 25;
    pub const INVALID_PURPOSE: i32 = 26;
    pub const KEYUSAGE_NO_CERTSIGN: i32 = 32;
    pub const UNHANDLED_CRITICAL_EXTENSION: i32 = 34;
    pub const INVALID_NON_CA: i32 = 37;
    pub const PROXY_PATH_LENGTH_EXCEEDED: i32 = 38;
    pub const KEYUSAGE_NO_DIGITAL_SIGNATURE: i32 = 39;
    pub const PROXY_CERTIFICATES_NOT_ALLOWED: i32 = 40;
    pub const EE_KEY_TOO_SMALL: i32 = 66;
    pub const CA_KEY_TOO_SMALL: i32 = 67;
    pub const CA_MD_TOO_WEAK: i32 = 68;
    pub const INVALID_CA: i32 = 79;
    pub const EC_KEY_EXPLICIT_PARAMS: i32 = 94;
}

/// `X509_R_UNKNOWN_PURPOSE_ID`.
const X509_R_UNKNOWN_PURPOSE_ID: u32 = 121;
/// `ERR_R_INTERNAL_ERROR`.
const R_INTERNAL_ERROR: u32 = err::R_INTERNAL_ERROR;

/// `nameConstraints`, `sbgp-ipAddrBlock`, `sbgp-autonomousSysNum`.
const UNPORTED_EXTENSIONS: [i32; 3] = [666, 290, 291];
/// `id-ecPublicKey`.
const NID_X9_62_ID_EC_PUBLIC_KEY: i32 = 408;

/// The depth of the default verify parameters.
const DEPTH: usize = 100;

const S_DOUNTRUSTED: u32 = 1;
const S_DOTRUSTED: u32 = 2;

const TRUST_TRUSTED: i32 = 1;
const TRUST_REJECTED: i32 = 2;
const TRUST_UNTRUSTED: i32 = 3;

/// Verification libcrypto must do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsupported;

type Res<T> = Result<T, Unsupported>;

/// A certificate of a store or of an untrusted list, with the extension
/// cache its `X509` keeps.
#[derive(Debug)]
pub struct Entry {
    cert: Cert,
    cache: Cache,
}

impl Entry {
    /// A fresh `X509` of `der`, which must be the canonical encoding.
    pub fn from_der(der: &[u8]) -> Res<Entry> {
        decode_canonical(der).map(Entry::new).ok_or(Unsupported)
    }

    fn new(cert: Cert) -> Entry {
        Entry {
            cert,
            cache: Cache::default(),
        }
    }

    /// The certificate and the extension cache of its `X509`.
    pub fn parts(&self) -> (&Cert, &Cache) {
        (&self.cert, &self.cache)
    }
}

/// `X509_STORE` with its file and hash-directory lookups.
#[derive(Debug, Default)]
pub struct Store {
    /// The objects, in the order added: the stable sort libcrypto keeps
    /// them in by subject leaves certificates of one subject in this order.
    certs: Vec<Entry>,
    /// The hash directories, in the order added.
    dirs: Vec<Vec<u8>>,
}

/// The certificates of a PEM file, as `PEM_X509_INFO_read_bio` reads
/// them: plain `CERTIFICATE` blocks only, each the canonical encoding of
/// one certificate. Blocks of names it does not know are skipped.
fn read_infos(data: &[u8]) -> Res<Vec<Cert>> {
    let mut lines = pem::Lines::new(data);
    let mut out = Vec::new();
    loop {
        let mark = err::set_mark();
        let block = pem::read_block(&mut lines);
        let raised = err::first_since(mark).is_some();
        let last = err::peek_last();
        err::pop_to_mark(mark);
        let Some(b) = block else {
            return if raised && err::reason_of(last) == pem::reason::NO_START_LINE {
                Ok(out)
            } else {
                Err(Unsupported)
            };
        };
        match b.name.as_str() {
            "CERTIFICATE" | "X509 CERTIFICATE" if b.header.is_empty() => {
                out.push(decode_canonical(&b.data).ok_or(Unsupported)?);
            }
            "CERTIFICATE" | "X509 CERTIFICATE" | "TRUSTED CERTIFICATE" | "X509 CRL" => {
                return Err(Unsupported);
            }
            n if n.contains("PRIVATE KEY") => return Err(Unsupported),
            _ => {}
        }
    }
}

/// The certificates of a file `X509_load_cert_file(lookup, path,
/// X509_FILETYPE_PEM)` loads: `PEM_read_bio_X509_AUX` until the input
/// ends, which reads `CERTIFICATE`, `X509 CERTIFICATE` and `TRUSTED
/// CERTIFICATE` blocks and skips others. Only plain blocks whose data is
/// exactly one canonical certificate are read here, and at least one.
fn read_aux_certs(data: &[u8]) -> Res<Vec<Cert>> {
    let mut lines = pem::Lines::new(data);
    let mut out = Vec::new();
    loop {
        let mark = err::set_mark();
        let block = pem::read_block(&mut lines);
        let raised = err::first_since(mark).is_some();
        let last = err::peek_last();
        err::pop_to_mark(mark);
        let Some(b) = block else {
            return if raised
                && err::reason_of(last) == pem::reason::NO_START_LINE
                && !out.is_empty()
            {
                Ok(out)
            } else {
                Err(Unsupported)
            };
        };
        match b.name.as_str() {
            "CERTIFICATE" | "X509 CERTIFICATE" if b.header.is_empty() => {
                out.push(decode_canonical(&b.data).ok_or(Unsupported)?);
            }
            "CERTIFICATE" | "X509 CERTIFICATE" | "TRUSTED CERTIFICATE" => {
                return Err(Unsupported);
            }
            _ => {}
        }
    }
}

fn read_file(path: &[u8]) -> Res<Vec<u8>> {
    std::fs::read(std::ffi::OsStr::from_bytes(path)).map_err(|_| Unsupported)
}

impl Store {
    /// `X509_STORE_new`.
    pub fn new() -> Store {
        Store::default()
    }

    /// DER-encoded subject names of the certificates currently loaded in the
    /// store (for TLS `CertificateRequest` `certificate_authorities` hints).
    #[must_use]
    pub fn subject_ders(&self) -> Vec<Vec<u8>> {
        self.certs
            .iter()
            .map(|e| e.cert.subject.der.clone())
            .collect()
    }

    /// `X509_LOOKUP_load_file(lookup, path, X509_FILETYPE_PEM)` succeeding:
    /// every block of the file read here, and at least one certificate.
    pub fn load_file(&mut self, path: &[u8]) -> Res<()> {
        let certs = read_infos(&read_file(path)?)?;
        if certs.is_empty() {
            return Err(Unsupported);
        }
        for c in certs {
            self.add_cert(Entry::new(c));
        }
        Ok(())
    }

    /// `X509_STORE_add_cert` of each certificate block of `pem` that
    /// decodes (`php_openssl_load_stream_cafile`): how many.
    pub fn add_pem(&mut self, pem: &[u8]) -> usize {
        let mut added = 0;
        for block in crate::tls::cafile_pem_blocks(pem) {
            if let Ok(certs) = read_infos(block) {
                for c in certs {
                    self.add_cert(Entry::new(c));
                    added += 1;
                }
            }
        }
        added
    }

    /// `X509_LOOKUP_add_dir(lookup, dir, X509_FILETYPE_PEM)`: each
    /// `:`-separated directory not yet listed.
    pub fn add_dir(&mut self, dir: &[u8]) -> Res<()> {
        if dir.is_empty() {
            return Err(Unsupported);
        }
        for d in dir.split(|&c| c == b':') {
            if !d.is_empty() && !self.dirs.iter().any(|e| e == d) {
                self.dirs.push(d.to_vec());
            }
        }
        Ok(())
    }

    /// `X509_STORE_add_cert`: an equal certificate already held is kept
    /// instead (`X509_OBJECT_retrieve_match`, whose `X509_cmp` caches the
    /// extensions of both).
    fn add_cert(&mut self, e: Entry) {
        for o in self
            .certs
            .iter()
            .filter(|o| o.cert.subject.cmp_name(&e.cert.subject).is_eq())
        {
            o.cache.flags(&o.cert);
            e.cache.flags(&e.cert);
            if o.cert.der == e.cert.der {
                return;
            }
        }
        self.certs.push(e);
    }

    fn by_subject(&self, name: &Name) -> Vec<usize> {
        (0..self.certs.len())
            .filter(|&i| self.certs[i].cert.subject.cmp_name(name).is_eq())
            .collect()
    }

    /// `X509_STORE_CTX_get_by_subject` for certificates, with the
    /// matches it leaves in the store: those held, else what the hash
    /// directories hold (`get_cert_by_subject`).
    fn lookup(&mut self, name: &Name) -> Res<Vec<usize>> {
        let held = self.by_subject(name);
        if !held.is_empty() {
            return Ok(held);
        }
        let hash = name.hash();
        for di in 0..self.dirs.len() {
            for k in 0.. {
                let mut path = self.dirs[di].clone();
                path.extend_from_slice(format!("/{hash:08x}.{k}").as_bytes());
                if std::fs::metadata(std::ffi::OsStr::from_bytes(&path)).is_err() {
                    break;
                }
                for c in read_aux_certs(&read_file(&path)?)? {
                    self.add_cert(Entry::new(c));
                }
            }
            let found = self.by_subject(name);
            if !found.is_empty() {
                // "Clear any errors that might have been raised processing
                // empty or malformed files."
                crate::evp::err_clear();
                return Ok(found);
            }
        }
        Ok(Vec::new())
    }
}

/// `X509_STORE_CTX_set_purpose` on the default parameters: the purpose and
/// trust it sets, or `None` with `X509_R_UNKNOWN_PURPOSE_ID` raised.
pub fn set_purpose(purpose: i32) -> Option<(i32, i32)> {
    let trust = match purpose {
        0 | 7 => 0,
        1 => 2,
        2 | 3 => 3,
        4 | 5 => 4,
        6 | 8 => 1,
        9 => 8,
        _ => {
            err::raise(err::lib::X509, X509_R_UNKNOWN_PURPOSE_ID);
            return None;
        }
    };
    Some((purpose, trust))
}

/// `X509_cmp_time(t, &now)`: -1 when `t` is at or before `now`, 1 after
/// it, 0 when `t` is not the strict RFC 5280 form.
fn cmp_time(t: &Time, now: i64) -> i32 {
    let want = match t.kind {
        super::vt::UTCTIME => 13,
        super::vt::GENERALIZEDTIME => 15,
        _ => return 0,
    };
    let d = &t.data;
    if d.len() != want || !d[..want - 1].iter().all(u8::is_ascii_digit) || d[want - 1] != b'Z' {
        return 0;
    }
    match text::time_to_epoch(t) {
        Some(s) if now - s >= 0 => -1,
        Some(_) => 1,
        None => 0,
    }
}

/// `ASN1_TIME_compare(a, b) > 0`.
fn later(a: &Time, b: &Time) -> bool {
    matches!((text::time_to_epoch(a), text::time_to_epoch(b)), (Some(x), Some(y)) if x > y)
}

/// `minbits_table`: the security bits of each level.
const MINBITS: [i32; 5] = [80, 112, 128, 192, 256];

/// The level's row of [`MINBITS`] (`level` > 0; levels past 5 are 5).
fn level_index(level: i32) -> usize {
    usize::try_from(level.clamp(1, 5) - 1).unwrap_or(0)
}

/// `BN_security_bits(L, N)`.
pub(crate) fn bn_security_bits(l: u32, n: Option<u32>) -> i32 {
    let secbits = match l {
        15360.. => 256,
        7680.. => 192,
        3072.. => 128,
        2048.. => 112,
        1024.. => 80,
        _ => return 0,
    };
    let Some(n) = n else {
        return secbits;
    };
    let bits = i32::try_from(n / 2).unwrap_or(i32::MAX);
    if bits < 80 {
        return 0;
    }
    bits.min(secbits)
}

/// `ossl_ifc_ffc_compute_security_bits`: the strength of an `n`-bit RSA
/// modulus (NIST SP 800-56B rev 2 Appendix D), in fixed point.
fn ifc_security_bits(n: u32) -> i32 {
    const SCALE: u64 = 1 << 18;
    const CBRT_SCALE: u64 = 1 << (2 * 18 / 3);
    const LOG_2: u64 = 0x0002_c5c8;
    const LOG_E: u64 = 0x0005_c551;
    const C1_923: u64 = 0x0007_b126;
    const C4_690: u64 = 0x0012_c28f;
    let mul2 = |a: u64, b: u64| a.wrapping_mul(b) / SCALE;
    let icbrt64 = |mut x: u64| {
        let mut r: u64 = 0;
        let mut s: i32 = 63;
        while s >= 0 {
            r <<= 1;
            let b = 3 * r * (r + 1) + 1;
            if (x >> s) >= b {
                x -= b << s;
                r += 1;
            }
            s -= 3;
        }
        r * CBRT_SCALE
    };
    let ilog_e = |mut v: u64| {
        let mut r: u64 = 0;
        while v >= 2 * SCALE {
            v >>= 1;
            r += SCALE;
        }
        let mut i = SCALE / 2;
        while i != 0 {
            v = mul2(v, v);
            if v >= 2 * SCALE {
                v >>= 1;
                r += i;
            }
            i /= 2;
        }
        (r * SCALE) / LOG_E
    };
    match n {
        2048 => return 112,
        3072 => return 128,
        4096 => return 152,
        6144 => return 176,
        7680 => return 192,
        8192 => return 200,
        15360 => return 256,
        687_737.. => return 1200,
        0..=7 => return 0,
        _ => {}
    }
    let cap: u64 = match n {
        0..=7680 => 192,
        7681..=15360 => 256,
        _ => 1200,
    };
    let x = u64::from(n) * LOG_2;
    let lx = ilog_e(x);
    // The (uint16_t) cast of C.
    let y = ((mul2(C1_923, icbrt64(mul2(mul2(x, lx), lx))).wrapping_sub(C4_690)) / LOG_2) & 0xffff;
    let y = (y + 4) & !7;
    i32::try_from(y.min(cap)).unwrap_or(0)
}

/// `EVP_PKEY_get_security_bits`.
pub(crate) fn security_bits(k: &crate::pk::Pkey) -> Res<i32> {
    Ok(match k.key() {
        Key::Rsa(_) => ifc_security_bits(k.bits()),
        Key::Dsa(f) => {
            let Some(q) = f.params.q.as_ref() else {
                return Ok(-1);
            };
            bn_security_bits(
                crate::pk::bn::bits(&f.params.p),
                Some(crate::pk::bn::bits(q)),
            )
        }
        Key::Ec { key, .. } => match key.group.order_bits() {
            512.. => 256,
            384.. => 192,
            256.. => 128,
            224.. => 112,
            160.. => 80,
            b => i32::try_from(b / 2).unwrap_or(0),
        },
        Key::Ecx(x) => match x.kind {
            crate::pk::ecx::EcxKind::X25519 | crate::pk::ecx::EcxKind::Ed25519 => 128,
            crate::pk::ecx::EcxKind::X448 | crate::pk::ecx::EcxKind::Ed448 => 224,
        },
        Key::Dh { .. } => return Err(Unsupported),
    })
}

/// `X509_get_signature_info(cert, …, &secbits, …)` (`x509_sig_info_init`).
pub(crate) fn sig_security_bits(c: &Cert) -> Res<i32> {
    const NID_MD5: i32 = 4;
    const NID_SHA1: i32 = 64;
    const NID_ED25519: i32 = 1087;
    const NID_ED448: i32 = 1088;
    let sig = super::obj2nid(&c.sig_alg.0);
    let Some((md, pk)) = verify::find_sigid_algs(sig) else {
        return Err(Unsupported);
    };
    if pk == 0 {
        return Err(Unsupported);
    }
    Ok(match md {
        0 => match pk {
            NID_ED25519 => 128,
            NID_ED448 => 224,
            // RSASSA-PSS reads its parameters: not ported.
            _ => return Err(Unsupported),
        },
        NID_SHA1 => 63,
        NID_MD5 => 39,
        _ => {
            let alg = super::p7verify::md_of_nid(md).ok_or(Unsupported)?;
            i32::try_from(alg.size() * 4).unwrap_or(0)
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Node {
    Leaf,
    Untrusted(usize),
    Store(usize),
}

struct Ctx<'a, 'c> {
    store: &'a mut Store,
    leaf: &'a Cert,
    leaf_cache: &'a Cache,
    untrusted: &'a [Entry],
    has_untrusted: bool,
    purpose: i32,
    trust: i32,
    now: i64,
    chain: Vec<Node>,
    num_untrusted: usize,
    error: i32,
    error_depth: usize,
    /// `ctx->param->auth_level`.
    auth_level: i32,
    /// `ctx->verify_cb`; `None` is `null_callback`.
    cb: Option<VerifyCb<'c>>,
}

/// A verify callback (`X509_STORE_CTX_set_verify_cb`): called with the
/// `ok` of the check, the context's error (which it may change) and the
/// error depth; whether verification goes on.
pub type VerifyCb<'a> = &'a mut dyn FnMut(bool, &mut i32, usize) -> bool;

/// The result of [`verify_cert`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verified {
    /// `X509_verify_cert`: 1, 0 or -1.
    pub result: i32,
    /// `X509_STORE_CTX_get_error`.
    pub error: i32,
}

/// `X509_verify_cert` of `leaf` (`leaf_cache` the extension cache of its
/// `X509`), with `untrusted` the chain given to `X509_STORE_CTX_init` and
/// `purpose` what [`set_purpose`] set, at the time `now`.
///
/// # Errors
///
/// [`Unsupported`] when libcrypto must verify; the error queue may then
/// hold errors raised here, and the caller restores it.
pub fn verify_cert(
    store: &mut Store,
    leaf: &Cert,
    leaf_cache: &Cache,
    untrusted: Option<&[Entry]>,
    purpose: (i32, i32),
    now: i64,
) -> Res<Verified> {
    verify_cert_with(store, leaf, leaf_cache, untrusted, purpose, now, -1, None)
}

/// [`verify_cert`] with `auth_level` the security level
/// (`X509_VERIFY_PARAM_set_auth_level`) and `cb` the verify callback.
///
/// # Errors
///
/// As [`verify_cert`].
#[allow(clippy::too_many_arguments)]
pub fn verify_cert_with(
    store: &mut Store,
    leaf: &Cert,
    leaf_cache: &Cache,
    untrusted: Option<&[Entry]>,
    purpose: (i32, i32),
    now: i64,
    auth_level: i32,
    cb: Option<VerifyCb<'_>>,
) -> Res<Verified> {
    let mut ctx = Ctx {
        store,
        leaf,
        leaf_cache,
        untrusted: untrusted.unwrap_or(&[]),
        has_untrusted: untrusted.is_some(),
        purpose: purpose.0,
        trust: purpose.1,
        now,
        chain: vec![Node::Leaf],
        num_untrusted: 1,
        error: code::OK,
        error_depth: 0,
        auth_level,
        cb,
    };
    // "If the peer's public key is too weak, we can stop early."
    let result = if !ctx.check_key_level(Node::Leaf)? && ctx.fail(0, code::EE_KEY_TOO_SMALL) == 0 {
        0
    } else {
        ctx.verify_chain()?
    };
    if result <= 0 && ctx.error == code::OK {
        ctx.error = code::UNSPECIFIED;
    }
    Ok(Verified {
        result,
        error: ctx.error,
    })
}

impl Ctx<'_, '_> {
    fn cert(&self, n: Node) -> &Cert {
        match n {
            Node::Leaf => self.leaf,
            Node::Untrusted(i) => &self.untrusted[i].cert,
            Node::Store(i) => &self.store.certs[i].cert,
        }
    }

    /// `ossl_x509v3_cache_extensions`.
    fn flags(&self, n: Node) -> Flags {
        match n {
            Node::Leaf => self.leaf_cache.flags(self.leaf),
            Node::Untrusted(i) => self.untrusted[i].cache.flags(&self.untrusted[i].cert),
            Node::Store(i) => self.store.certs[i].cache.flags(&self.store.certs[i].cert),
        }
    }

    fn check_purpose_of(&self, n: Node, id: i32, ca: bool) -> i32 {
        match n {
            Node::Leaf => self.leaf_cache.check_purpose(self.leaf, id, ca),
            Node::Untrusted(i) => {
                self.untrusted[i]
                    .cache
                    .check_purpose(&self.untrusted[i].cert, id, ca)
            }
            Node::Store(i) => {
                self.store.certs[i]
                    .cache
                    .check_purpose(&self.store.certs[i].cert, id, ca)
            }
        }
    }

    /// `X509_get0_pubkey`, when this crate decodes the key.
    fn pubkey(&self, n: Node) -> Res<crate::pk::Pkey> {
        let mark = err::set_mark();
        let k = verify::get0_pubkey(self.cert(n));
        err::pop_to_mark(mark);
        k.ok_or(Unsupported)
    }

    /// `ctx->verify_cb(ok, ctx)`: 0 ends verification.
    fn call_cb(&mut self, ok: bool) -> i32 {
        match self.cb.as_mut() {
            None => i32::from(ok),
            Some(cb) => {
                let mut e = self.error;
                let go_on = cb(ok, &mut e, self.error_depth);
                self.error = e;
                i32::from(go_on)
            }
        }
    }

    /// `verify_cb_cert(ctx, x, depth, e)`: the callback told of a failure;
    /// 0 ends verification.
    fn fail(&mut self, depth: usize, e: i32) -> i32 {
        self.error_depth = depth;
        if e != code::OK {
            self.error = e;
        }
        self.call_cb(false)
    }

    /// `check_key_level`: the key's security bits reach the level's floor.
    fn check_key_level(&self, n: Node) -> Res<bool> {
        if self.auth_level <= 0 {
            return Ok(true);
        }
        let k = self.pubkey(n)?;
        Ok(security_bits(&k)? >= MINBITS[level_index(self.auth_level)])
    }

    /// `check_sig_level`: the signature's security bits reach the floor.
    fn check_sig_level(&self, n: Node) -> Res<bool> {
        if self.auth_level <= 0 {
            return Ok(true);
        }
        Ok(sig_security_bits(self.cert(n))? >= MINBITS[level_index(self.auth_level)])
    }

    /// `check_auth_level`.
    fn check_auth_level(&mut self) -> Res<i32> {
        if self.auth_level <= 0 {
            return Ok(1);
        }
        let num = self.chain.len();
        for i in 0..num {
            let n = self.chain[i];
            if i > 0 && !self.check_key_level(n)? && self.fail(i, code::CA_KEY_TOO_SMALL) == 0 {
                return Ok(0);
            }
            if i + 1 < num && !self.check_sig_level(n)? && self.fail(i, code::CA_MD_TOO_WEAK) == 0 {
                return Ok(0);
            }
        }
        Ok(1)
    }

    /// `X509_self_signed(cert, 0)`.
    fn self_signed(&self, n: Node) -> Res<i32> {
        self.pubkey(n)?;
        let f = self.flags(n);
        if f.invalid() {
            return Ok(-1);
        }
        Ok(i32::from(f.self_signed()))
    }

    /// `X509_cmp(a, b) == 0`.
    fn same(&self, a: Node, b: Node) -> bool {
        if a == b {
            return true;
        }
        self.flags(a);
        self.flags(b);
        self.cert(a).der == self.cert(b).der
    }

    /// `ossl_x509_likely_issued(issuer, x) == X509_V_OK`.
    fn check_issued(&self, x: Node, issuer: Node) -> Res<bool> {
        let (xc, ic) = (self.cert(x), self.cert(issuer));
        if ic.subject.cmp_name(&xc.issuer).is_ne() {
            return Ok(false);
        }
        if self.flags(issuer).invalid() || self.flags(x).invalid() {
            return Ok(false);
        }
        if !super::purpose::akid_ok(ic, xc) {
            return Ok(false);
        }
        self.pubkey(issuer)?;
        Ok(verify::sig_alg_matches(
            &ic.spki,
            super::obj2nid(&xc.tbs_sig_alg.0),
        ))
    }

    /// `ossl_x509_check_cert_time(ctx, x, depth)`; `None` depth only asks.
    fn check_cert_time(&mut self, n: Node, depth: Option<usize>) -> bool {
        let c = self.cert(n);
        let i = cmp_time(&c.not_before, self.now);
        if i >= 0 && depth.is_none() {
            return false;
        }
        let j = cmp_time(&c.not_after, self.now);
        let Some(d) = depth else {
            return j > 0;
        };
        if i == 0 && self.fail(d, code::ERROR_IN_CERT_NOT_BEFORE_FIELD) == 0 {
            return false;
        }
        if i > 0 && self.fail(d, code::CERT_NOT_YET_VALID) == 0 {
            return false;
        }
        if j == 0 && self.fail(d, code::ERROR_IN_CERT_NOT_AFTER_FIELD) == 0 {
            return false;
        }
        !(j < 0 && self.fail(d, code::CERT_HAS_EXPIRED) == 0)
    }

    /// `X509_STORE_CTX_get1_issuer`: a currently valid issuer if there is
    /// one, else the one expiring last.
    fn get1_issuer(&mut self, x: Node) -> Res<Option<Node>> {
        let issuer_name = self.cert(x).issuer.clone();
        let found = self.store.lookup(&issuer_name)?;
        let Some(&first) = found.first() else {
            return Ok(None);
        };
        if self.check_issued(x, Node::Store(first))?
            && self.check_cert_time(Node::Store(first), None)
        {
            return Ok(Some(Node::Store(first)));
        }
        let mut best: Option<usize> = None;
        for &i in &found {
            if self.check_issued(x, Node::Store(i))? {
                if self.check_cert_time(Node::Store(i), None) {
                    return Ok(Some(Node::Store(i)));
                }
                if best.is_none_or(|b| {
                    later(
                        &self.store.certs[i].cert.not_after,
                        &self.store.certs[b].cert.not_after,
                    )
                }) {
                    best = Some(i);
                }
            }
        }
        Ok(best.map(Node::Store))
    }

    /// `find_issuer` over the untrusted certificates not yet used.
    fn find_issuer(&mut self, pool: &[usize], x: Node) -> Res<Option<usize>> {
        let mut rv: Option<usize> = None;
        for &i in pool {
            let n = Node::Untrusted(i);
            if !self.check_issued(x, n)? {
                continue;
            }
            if (self.flags(x).self_issued() && self.chain.len() == 1)
                || !self.chain.iter().any(|&c| self.same(c, n))
            {
                if self.check_cert_time(n, None) {
                    return Ok(Some(i));
                }
                if rv.is_none_or(|r| {
                    later(
                        &self.untrusted[i].cert.not_after,
                        &self.untrusted[r].cert.not_after,
                    )
                }) {
                    rv = Some(i);
                }
            }
        }
        Ok(rv)
    }

    /// `X509_check_trust(x, ctx->param->trust, 0)` for a certificate with
    /// no trust settings: `trust_compat`, except for the two trusts that
    /// need an explicit setting.
    fn check_trust_of(&self, n: Node) -> i32 {
        if matches!(self.trust, 6 | 7) {
            return TRUST_UNTRUSTED;
        }
        // X509_check_purpose(x, -1, 0) != 1: an invalid certificate.
        let f = self.flags(n);
        if f.invalid() {
            return TRUST_UNTRUSTED;
        }
        if f.self_signed() {
            TRUST_TRUSTED
        } else {
            TRUST_UNTRUSTED
        }
    }

    /// `check_trust` without partial chains or DANE.
    fn check_trust(&self, num_untrusted: usize) -> i32 {
        for i in num_untrusted..self.chain.len() {
            let t = self.check_trust_of(self.chain[i]);
            if t == TRUST_TRUSTED {
                return TRUST_TRUSTED;
            }
        }
        TRUST_UNTRUSTED
    }

    fn int_err(&mut self) -> i32 {
        err::raise(err::lib::X509, R_INTERNAL_ERROR);
        self.error = code::UNSPECIFIED;
        -1
    }

    /// `build_chain`, trusted first, without alternate chains or DANE.
    fn build_chain(&mut self) -> Res<i32> {
        let mut search = if self.has_untrusted { S_DOUNTRUSTED } else { 0 };
        search |= S_DOTRUSTED;
        let mut pool: Vec<usize> = (0..self.untrusted.len()).collect();
        let max_depth = DEPTH + 1;
        let mut trust = TRUST_UNTRUSTED;
        while search != 0 {
            let mut num = self.chain.len();
            self.error_depth = num - 1;
            if search & S_DOTRUSTED != 0 {
                let curr = self.chain[num - 1];
                let issuer = if num > max_depth {
                    None
                } else {
                    self.get1_issuer(curr)?
                };
                let mut ok = issuer.is_some();
                if let Some(issuer) = issuer {
                    let mut self_signed = self.self_signed(curr)?;
                    if self_signed < 0 {
                        return Ok(self.int_err());
                    }
                    if self_signed == 0 {
                        self.chain.push(issuer);
                        self_signed = self.self_signed(issuer)?;
                        if self_signed < 0 {
                            return Ok(self.int_err());
                        }
                    } else if !self.same(curr, issuer) {
                        // A self-signed untrusted mimic.
                        ok = false;
                    } else {
                        num -= 1;
                        self.num_untrusted = num;
                        self.chain[num] = issuer;
                    }
                    if ok {
                        search &= !S_DOUNTRUSTED;
                        trust = self.check_trust(num);
                        if trust != TRUST_UNTRUSTED {
                            break;
                        }
                        if self_signed == 0 {
                            continue;
                        }
                    }
                }
                if search & S_DOUNTRUSTED == 0 {
                    break;
                }
            }
            if search & S_DOUNTRUSTED != 0 {
                let num = self.chain.len();
                let curr = self.chain[num - 1];
                let issuer = if self.self_signed(curr)? > 0 || num > max_depth {
                    None
                } else {
                    self.find_issuer(&pool, curr)?
                };
                let Some(issuer) = issuer else {
                    search &= !S_DOUNTRUSTED;
                    search |= S_DOTRUSTED;
                    continue;
                };
                pool.retain(|&i| i != issuer);
                self.chain.push(Node::Untrusted(issuer));
                self.num_untrusted += 1;
            }
        }
        let num = self.chain.len();
        if num <= max_depth && trust == TRUST_UNTRUSTED && num == self.num_untrusted {
            trust = self.check_trust(num);
        }
        match trust {
            TRUST_TRUSTED => return Ok(1),
            TRUST_REJECTED => return Ok(0),
            _ => {}
        }
        match self.error {
            code::ERROR_IN_CERT_NOT_BEFORE_FIELD
            | code::CERT_NOT_YET_VALID
            | code::ERROR_IN_CERT_NOT_AFTER_FIELD
            | code::CERT_HAS_EXPIRED => return Ok(0),
            code::OK => {}
            e => return Ok(self.fail(num - 1, e)),
        }
        if num > max_depth && self.fail(num - 1, code::CERT_CHAIN_TOO_LONG) == 0 {
            return Ok(0);
        }
        if self.self_signed(self.chain[num - 1])? > 0 {
            let e = if num == 1 {
                code::DEPTH_ZERO_SELF_SIGNED_CERT
            } else {
                code::SELF_SIGNED_CERT_IN_CHAIN
            };
            return Ok(self.fail(num - 1, e));
        }
        let e = if self.num_untrusted < num {
            code::UNABLE_TO_GET_ISSUER_CERT
        } else {
            code::UNABLE_TO_GET_ISSUER_CERT_LOCALLY
        };
        Ok(self.fail(num - 1, e))
    }

    /// `check_curve`: 0 for an EC key read from explicit parameters
    /// (`OSSL_PKEY_PARAM_EC_DECODED_FROM_EXPLICIT_PARAMS`).
    fn check_curve(&self, n: Node) -> Res<i32> {
        let k = self.pubkey(n)?;
        if verify::key_type(&k) != NID_X9_62_ID_EC_PUBLIC_KEY {
            return Ok(1);
        }
        Ok(match k.key() {
            Key::Ec { explicit, .. } => i32::from(!*explicit),
            _ => 1,
        })
    }

    /// `check_extensions` without proxy certificates allowed or
    /// `X509_V_FLAG_X509_STRICT`.
    fn check_extensions(&mut self) -> Res<i32> {
        let num = self.chain.len();
        let purpose = self.purpose;
        let mut must_be_ca: i32 = -1;
        let mut plen: i64 = 0;
        let mut proxy_path_length: i64 = 0;
        for i in 0..num {
            let n = self.chain[i];
            let f = self.flags(n);
            if f.critical() && self.fail(i, code::UNHANDLED_CRITICAL_EXTENSION) == 0 {
                return Ok(0);
            }
            if f.proxy() && self.fail(i, code::PROXY_CERTIFICATES_NOT_ALLOWED) == 0 {
                return Ok(0);
            }
            let ret = f.x509_check_ca();
            let bad = match must_be_ca {
                -1 => None,
                0 => (ret != 0).then_some(code::INVALID_NON_CA),
                _ => (ret == 0 || (i + 1 < num && ret != 1)).then_some(code::INVALID_CA),
            };
            if let Some(e) = bad {
                if self.fail(i, e) == 0 {
                    return Ok(0);
                }
            }
            if num > 1 {
                let r = self.check_curve(n)?;
                if r < 0 && self.fail(i, code::UNSPECIFIED) == 0 {
                    return Ok(0);
                }
                if r == 0 && self.fail(i, code::EC_KEY_EXPLICIT_PARAMS) == 0 {
                    return Ok(0);
                }
            }
            if purpose > 0 && !self.check_purpose(n, purpose, i, must_be_ca) {
                return Ok(0);
            }
            let pathlen = f.pathlen();
            if i > 1
                && pathlen != -1
                && plen > pathlen + proxy_path_length
                && self.fail(i, code::PATH_LENGTH_EXCEEDED) == 0
            {
                return Ok(0);
            }
            if i > 0 && !f.self_issued() {
                plen += 1;
            }
            if f.proxy() {
                let pc = f.proxy_pathlen();
                if pc != -1 {
                    if proxy_path_length > pc && self.fail(i, code::PROXY_PATH_LENGTH_EXCEEDED) == 0
                    {
                        return Ok(0);
                    }
                    proxy_path_length = pc;
                }
                proxy_path_length += 1;
                must_be_ca = 0;
            } else {
                must_be_ca = 1;
            }
        }
        Ok(1)
    }

    /// `check_purpose`: certificates with no trust settings fall to
    /// `X509_check_purpose`, whose errors pass outside strict mode.
    fn check_purpose(&mut self, n: Node, purpose: i32, depth: usize, must_be_ca: i32) -> bool {
        if self.check_purpose_of(n, purpose, must_be_ca > 0) != 0 {
            return true;
        }
        self.fail(depth, code::INVALID_PURPOSE) != 0
    }

    /// `X509_get_pubkey_parameters(NULL, chain)`: the leaf's key holds its
    /// parameters, as every key decoded here does.
    fn pubkey_parameters(&self) -> Res<()> {
        self.pubkey(self.chain[0]).map(drop)
    }

    /// `internal_verify`: signatures and validity times, from the top.
    fn internal_verify(&mut self) -> Res<i32> {
        let mut n = self.chain.len() - 1;
        let mut xi = self.chain[n];
        let mut xs = xi;
        self.error_depth = n;
        // ossl_x509_likely_issued(xi, xi): the top certificate is self-issued.
        let likely = self.check_issued(xi, xi)?;
        if !likely {
            if n > 0 {
                n -= 1;
                self.error_depth = n;
                xs = self.chain[n];
            } else if self.fail(0, code::UNABLE_TO_VERIFY_LEAF_SIGNATURE) == 0 {
                return Ok(0);
            }
        }
        loop {
            if xs != xi {
                let issuer_depth = n + 1;
                let fi = self.flags(xi);
                let allowed = if self.flags(xs).proxy() {
                    if fi.ku_reject_digital_signature() {
                        code::KEYUSAGE_NO_DIGITAL_SIGNATURE
                    } else {
                        code::OK
                    }
                } else if fi.may_sign_certs() {
                    code::OK
                } else {
                    code::KEYUSAGE_NO_CERTSIGN
                };
                if allowed != code::OK && self.fail(issuer_depth, allowed) == 0 {
                    return Ok(0);
                }
                let pkey = self.pubkey(xi)?;
                let ok = verify::x509_verify(self.cert(xs), &pkey).ok_or(Unsupported)?;
                if ok <= 0 && self.fail(n, code::CERT_SIGNATURE_FAILURE) == 0 {
                    return Ok(0);
                }
            }
            if !self.check_cert_time(xs, Some(n)) {
                return Ok(0);
            }
            // "Signal success at this depth."
            self.error_depth = n;
            if self.call_cb(true) == 0 {
                return Ok(0);
            }
            if n == 0 {
                break;
            }
            n -= 1;
            xi = xs;
            xs = self.chain[n];
        }
        Ok(1)
    }

    /// `verify_chain`.
    fn verify_chain(&mut self) -> Res<i32> {
        let ok = self.build_chain()?;
        if ok <= 0 {
            return Ok(ok);
        }
        let ok = self.check_extensions()?;
        if ok <= 0 {
            return Ok(ok);
        }
        let ok = self.check_auth_level()?;
        if ok <= 0 {
            return Ok(ok);
        }
        // check_id passes: no hosts, e-mail or IP address are set.
        self.pubkey_parameters()?;
        // check_revocation passes without X509_V_FLAG_CRL_CHECK, and
        // X509_chain_check_suiteb without the Suite B flags.
        let ok = self.internal_verify()?;
        if ok <= 0 {
            return Ok(ok);
        }
        // check_name_constraints, X509v3_asid_validate_path and
        // X509v3_addr_validate_path: not ported.
        for k in 0..self.chain.len() {
            let c = self.cert(self.chain[k]);
            if c.extensions
                .iter()
                .any(|e| UNPORTED_EXTENSIONS.contains(&e.nid()))
            {
                return Err(Unsupported);
            }
        }
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi::{self, Bio, CheckCert, X509Cert, X509Store};

    fn dir() -> String {
        format!("{}/src/cert/testdata/vfy/", env!("CARGO_MANIFEST_DIR"))
    }

    fn drain() -> Vec<u64> {
        let mut v = Vec::new();
        loop {
            let e = crate::evp::err_get_error();
            if e == 0 {
                return v;
            }
            v.push(e);
        }
    }

    /// A scratch directory holding `Root` under its hash, and an empty one.
    fn hash_dirs() -> (String, String) {
        let base = std::env::temp_dir().join(format!("php-openssl-vfy-{}", std::process::id()));
        let hashed = base.join("hashed");
        let empty = base.join("empty");
        std::fs::create_dir_all(&hashed).unwrap();
        std::fs::create_dir_all(&empty).unwrap();
        let root = std::fs::read(format!("{}root.pem", dir())).unwrap();
        let c = read_infos(&root).unwrap().remove(0);
        std::fs::write(hashed.join(format!("{:08x}.0", c.subject.hash())), &root).unwrap();
        (
            hashed.to_string_lossy().into_owned(),
            empty.to_string_lossy().into_owned(),
        )
    }

    /// libcrypto's verification: the result, the error code and the queue.
    fn libcrypto(
        files: &[String],
        dirs: &[String],
        leaf: &str,
        untrusted: Option<&str>,
        purpose: i32,
    ) -> (i32, i32, Vec<u64>) {
        let store = X509Store::new().unwrap();
        for f in files {
            assert!(store.load_file(Some(f.as_bytes())), "{f}");
        }
        for d in dirs {
            assert!(store.add_dir(Some(d.as_bytes())));
        }
        let bio = Bio::file(leaf.as_bytes(), "r").unwrap();
        let x = X509Cert::read_pem(&bio).unwrap();
        let sk = untrusted
            .map(|u| ffi::read_x509_infos(&Bio::file(u.as_bytes(), "r").unwrap()).unwrap());
        drain();
        let CheckCert::Verified { result, error, .. } =
            ffi::check_cert(&store, &x, sk.as_ref(), purpose)
        else {
            panic!("verification did not run");
        };
        (result, error, drain())
    }

    fn here(
        files: &[String],
        dirs: &[String],
        leaf: &str,
        untrusted: Option<&str>,
        purpose: i32,
    ) -> (i32, i32, Vec<u64>) {
        let mut store = Store::new();
        for f in files {
            store.load_file(f.as_bytes()).unwrap();
        }
        for d in dirs {
            store.add_dir(d.as_bytes()).unwrap();
        }
        let der = |p: &str| -> Vec<Vec<u8>> {
            let sk = ffi::read_x509_infos(&Bio::file(p.as_bytes(), "r").unwrap()).unwrap();
            sk.ders().unwrap()
        };
        let leaf = decode_canonical(&der(leaf)[0]).unwrap();
        let cache = Cache::default();
        let entries = untrusted.map(|u| {
            der(u)
                .iter()
                .map(|d| Entry::from_der(d).unwrap())
                .collect::<Vec<_>>()
        });
        drain();
        let params = if purpose < 0 {
            (0, 0)
        } else {
            set_purpose(purpose).unwrap_or((0, 0))
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let v = verify_cert(
            &mut store,
            &leaf,
            &cache,
            entries.as_deref(),
            params,
            i64::try_from(now).unwrap(),
        )
        .unwrap();
        (v.result, v.error, drain())
    }

    /// CA files, directory kind, leaf, untrusted file, (result, error).
    type Case<'a> = (&'a [&'a str], &'a str, &'a str, Option<&'a str>, (i32, i32));

    #[test]
    fn verifies_as_libcrypto() {
        let d = dir();
        let (hashed, empty) = hash_dirs();
        let f = |n: &str| format!("{d}{n}");
        // CA files, directories; leaf, untrusted; the (result, error) for
        // purpose 2 that libcrypto gives (X509_V_ERR_*).
        let cases: &[Case] = &[
            (&["root.pem"], "", "leaf.pem", Some("inter.pem"), (1, 0)),
            (&["root.pem"], "", "leaf.pem", Some("chain.pem"), (1, 0)),
            (&["root.pem"], "", "leaf.pem", None, (0, 20)),
            (&["chain.pem", "root.pem"], "", "leaf.pem", None, (1, 0)),
            (
                &["root.pem"],
                "",
                "leaf.pem",
                Some("inter_expired.pem"),
                (0, 10),
            ),
            (&["roots.pem"], "", "leaf.pem", Some("inter.pem"), (1, 0)),
            (
                &["other_root.pem"],
                "h",
                "leaf.pem",
                Some("inter.pem"),
                (1, 0),
            ),
            (&["root.pem"], "", "leaf_root.pem", None, (1, 0)),
            (&["roots.pem"], "", "leaf_root.pem", None, (1, 0)),
            (&["rootx.pem"], "", "leaf_root.pem", None, (0, 10)),
            (&["other_root.pem"], "h", "leaf_root.pem", None, (1, 0)),
            (&["root.pem", "root.pem"], "", "leaf_root.pem", None, (1, 0)),
            (&["root.pem"], "", "leaf_email.pem", None, (0, 26)),
            (&["root.pem"], "", "leaf_expired.pem", None, (0, 10)),
            (&["root.pem"], "", "leaf_future.pem", None, (0, 9)),
            (&["root.pem"], "", "leaf_badsig.pem", None, (0, 7)),
            (&["root.pem"], "", "leaf_crit.pem", None, (0, 34)),
            (&["root.pem"], "", "leaf_akid.pem", None, (0, 20)),
            (
                &["root.pem"],
                "",
                "leaf_noca.pem",
                Some("inter_noca.pem"),
                (0, 79),
            ),
            (
                &["root_pl0.pem"],
                "",
                "leaf_pl.pem",
                Some("inter_pl.pem"),
                (0, 25),
            ),
            (
                &["root.pem", "root_pl0.pem"],
                "",
                "leaf_pl.pem",
                Some("chain.pem"),
                (0, 25),
            ),
            (
                &["root.pem"],
                "",
                "leaf_noku.pem",
                Some("inter_noku.pem"),
                (0, 79),
            ),
            (&["self.pem"], "", "self.pem", None, (1, 0)),
            (&["root.pem"], "", "self.pem", None, (0, 18)),
            (&["root.pem"], "", "root.pem", None, (0, 26)),
            (&["rootx.pem"], "", "root.pem", None, (0, 18)),
            (&["root.pem"], "", "inter.pem", None, (0, 26)),
        ];
        let mut wrong = Vec::new();
        for &(files, dirs, leaf, untrusted, want) in cases {
            let files: Vec<String> = files.iter().map(|n| f(n)).collect();
            let dirs = vec![if dirs == "h" {
                hashed.clone()
            } else {
                empty.clone()
            }];
            let leaf = f(leaf);
            let untrusted = untrusted.map(f);
            for purpose in -1..=10 {
                let c = libcrypto(&files, &dirs, &leaf, untrusted.as_deref(), purpose);
                let r = here(&files, &dirs, &leaf, untrusted.as_deref(), purpose);
                assert_eq!(r, c, "{files:?} {leaf} {untrusted:?} purpose {purpose}");
                if purpose == 2 && (r.0, r.1) != want {
                    wrong.push(format!("{files:?} {leaf} {untrusted:?}: {:?}", (r.0, r.1)));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
        let _ = std::fs::remove_dir_all(std::path::Path::new(&hashed).parent().unwrap());
    }

    #[test]
    fn reads_only_what_it_holds() {
        let d = dir();
        let root = std::fs::read(format!("{d}root.pem")).unwrap();
        let text = String::from_utf8(root.clone()).unwrap();
        assert_eq!(read_infos(&root).unwrap().len(), 1);
        assert_eq!(read_infos(b"").unwrap().len(), 0);
        let mut two = root.clone();
        two.extend_from_slice(b"junk between\n-----BEGIN FOO-----\nAAAA\n-----END FOO-----\n");
        two.extend_from_slice(&root);
        assert_eq!(read_infos(&two).unwrap().len(), 2);
        for bad in [
            text.replace("CERTIFICATE", "TRUSTED CERTIFICATE"),
            text.replace("CERTIFICATE", "X509 CRL"),
            format!("{text}-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n"),
            text.replacen("-----\n", "-----\nProc-Type: 4,ENCRYPTED\n\n", 1),
            text[..200].to_owned(),
        ] {
            assert_eq!(
                read_infos(bad.as_bytes()).map(|v| v.len()),
                Err(Unsupported),
                "{bad}"
            );
        }
        // A hashed file needs a certificate, and no data after it.
        assert_eq!(read_aux_certs(&root).unwrap().len(), 1);
        assert_eq!(read_aux_certs(b"junk\n").map(|v| v.len()), Err(Unsupported));
        // Directories as add_cert_dir splits them.
        let mut s = Store::new();
        s.add_dir(b"/a::/b:/a").unwrap();
        assert_eq!(s.dirs, [b"/a".to_vec(), b"/b".to_vec()]);
        assert_eq!(s.add_dir(b""), Err(Unsupported));
        // The system's CA bundle, where there is one, is read here.
        let bundle = b"/usr/lib/ssl/cert.pem";
        if std::path::Path::new(std::ffi::OsStr::from_bytes(bundle)).exists() {
            let mut s = Store::new();
            assert_eq!(s.load_file(bundle), Ok(()));
            assert!(s.certs.len() > 50, "{}", s.certs.len());
        }
    }

    #[test]
    fn times_as_x509_cmp_time() {
        let t = |kind, s: &str| Time {
            kind,
            data: s.as_bytes().to_vec(),
        };
        let utc = super::super::vt::UTCTIME;
        let gen = super::super::vt::GENERALIZEDTIME;
        // 2000-01-01 00:00:00 is 946684800.
        assert_eq!(cmp_time(&t(utc, "000101000000Z"), 946_684_800), -1);
        assert_eq!(cmp_time(&t(utc, "000101000001Z"), 946_684_800), 1);
        assert_eq!(cmp_time(&t(gen, "20000101000000Z"), 946_684_799), 1);
        assert_eq!(cmp_time(&t(gen, "20000101000000Z"), 946_684_800), -1);
        // Not RFC 5280's form: an error (0).
        assert_eq!(cmp_time(&t(utc, "0001010000Z"), 0), 0);
        assert_eq!(cmp_time(&t(utc, "000101000000+0100"), 0), 0);
        assert_eq!(cmp_time(&t(gen, "20000101000000.5Z"), 0), 0);
        assert_eq!(cmp_time(&t(utc, "001301000000Z"), 0), 0);
        assert!(later(&t(gen, "20500101000000Z"), &t(utc, "491231235959Z")));
        assert!(!later(&t(utc, "491231235959Z"), &t(utc, "491231235959Z")));
        assert_eq!(set_purpose(10), None);
        assert_eq!(
            crate::evp::err_get_error() & 0x7f_ffff,
            u64::from(X509_R_UNKNOWN_PURPOSE_ID)
        );
        assert_eq!(set_purpose(7), Some((7, 0)));
        assert_eq!(set_purpose(9), Some((9, 8)));
    }
}
