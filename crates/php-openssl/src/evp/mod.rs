// Derived from OpenSSL 3.0.13 crypto/evp/evp_enc.c, crypto/err/err.c,
// providers/implementations/ciphers/ciphercommon.c, ciphercommon_block.c,
// ciphercommon_gcm.c, ciphercommon_ccm.c, cipher_chacha20.c,
// cipher_chacha20_poly1305.c, cipher_aes_wrp.c, cipher_aes_xts.c,
// cipher_aes_siv.c, cipher_aes_ocb.c, cipher_aes_cbc_hmac_sha.c,
// cipher_aes_cbc_hmac_sha1_hw.c, cipher_aes_cbc_hmac_sha256_hw.c,
// cipher_tdes_common.c, cipher_tdes_wrap.c and cipher_null.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Symmetric ciphers in safe Rust, with the behaviour `ext/openssl` sees
//! from libcrypto 3.0's EVP layer and default provider: the name lookup of
//! `php_openssl_get_evp_cipher_by_name`, `EVP_CipherInit_ex`,
//! `EVP_CIPHER_CTX_ctrl`, `EVP_CIPHER_CTX_set_key_length`/`set_padding`,
//! `EVP_CipherUpdate`/`Final`, and the errors each one raises.

pub mod digest;
mod modes;
mod names;

use std::cell::RefCell;

use modes::{BlockCipher, Ccm, Gcm};

/// `EVP_CIPH_*_MODE`.
pub mod mode {
    /// ECB.
    pub const ECB: u32 = 0x1;
    /// CBC.
    pub const CBC: u32 = 0x2;
    /// CFB.
    pub const CFB: u32 = 0x3;
    /// OFB.
    pub const OFB: u32 = 0x4;
    /// CTR.
    pub const CTR: u32 = 0x5;
    /// GCM.
    pub const GCM: u32 = 0x6;
}

/// The block cipher under a mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockAlg {
    Aes128,
    Aes192,
    Aes256,
    Aria128,
    Aria192,
    Aria256,
    Camellia128,
    Camellia192,
    Camellia256,
    Sm4,
    Tdes2,
    Tdes3,
}

/// A mode of operation of the generic, GCM and CCM providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Ecb,
    Cbc,
    Cfb,
    Cfb1,
    Cfb8,
    Ofb,
    Ctr,
    Gcm,
    Ccm,
    /// CBC with ciphertext stealing, variant CS1 (the default; PHP has no
    /// way to choose another).
    CbcCts,
}

/// What implements a provided cipher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alg {
    /// A block cipher in a mode, ported here.
    Block(BlockAlg, Mode),
    /// `ChaCha20`, ported here.
    ChaCha20,
    /// `ChaCha20-Poly1305`, ported here.
    ChaCha20Poly1305,
    /// The `NULL` cipher, ported here.
    Null,
    /// AES key wrap, with or without padding, the inverse variants keying
    /// the cipher the other way; ported here.
    Wrap {
        alg: BlockAlg,
        pad: bool,
        inverse: bool,
    },
    /// AES-XTS, `BlockAlg` being each half key's cipher; ported here.
    Xts(BlockAlg),
    /// AES-SIV, `BlockAlg` being each half key's cipher; ported here.
    Siv(BlockAlg),
    /// AES-OCB; ported here.
    Ocb(BlockAlg),
    /// AES-CBC-HMAC-SHA1 and -SHA256, the stitched TLS ciphers; ported
    /// here as PHP drives them, with no TLS AAD.
    CbcHmac(BlockAlg),
    /// The CMS triple-DES key wrap (RFC 3217); ported here.
    Tdes3Wrap,
}

/// A static `EVP_CIPHER` of `OBJ_NAME_TYPE_CIPHER_METH` (OpenSSL's legacy
/// table, which also names ciphers no loaded provider implements).
#[derive(Debug)]
pub struct Legacy {
    name: &'static str,
    nid: i32,
    mode: u32,
    key_len: u8,
    iv_len: u8,
    block_size: u8,
}

/// A cipher of the default provider.
#[derive(Debug)]
pub struct Provided {
    name: &'static str,
    nid: i32,
    mode: u32,
    key_len: u8,
    iv_len: u8,
    block_size: u8,
    names: &'static [&'static str],
    alg: Alg,
}

// ---------------------------------------------------------------------------
// The error queue
// ---------------------------------------------------------------------------

/// `ERR_LIB_EVP`.
const LIB_EVP: u32 = 6;
/// `ERR_LIB_PROV`.
const LIB_PROV: u32 = 57;

/// `EVP_R_*` and `PROV_R_*` reasons raised here.
mod reason {
    pub const EVP_INVALID_KEY_LENGTH: u32 = 130;
    pub const EVP_NO_CIPHER_SET: u32 = 131;
    pub const EVP_INVALID_OPERATION: u32 = 148;
    /// `ERR_R_UNSUPPORTED` (268 with `ERR_RFLAG_COMMON`).
    pub const UNSUPPORTED: u32 = 0x10c | (0x2 << 18);
    pub const PROV_BAD_DECRYPT: u32 = 100;
    pub const PROV_CIPHER_OPERATION_FAILED: u32 = 102;
    pub const PROV_FAILED_TO_GET_PARAMETER: u32 = 103;
    pub const PROV_FAILED_TO_SET_PARAMETER: u32 = 104;
    pub const PROV_INVALID_KEY_LENGTH: u32 = 105;
    pub const PROV_FAILED_TO_GENERATE_KEY: u32 = 121;
    pub const PROV_WRONG_FINAL_BLOCK_LENGTH: u32 = 107;
    pub const PROV_INVALID_IV_LENGTH: u32 = 109;
    pub const PROV_INVALID_TAG: u32 = 110;
    pub const PROV_NO_KEY_SET: u32 = 114;
    pub const PROV_INVALID_TAG_LENGTH: u32 = 118;
    pub const PROV_TAG_NOT_SET: u32 = 119;
    pub const PROV_TAG_NOT_NEEDED: u32 = 120;
    pub const PROV_INVALID_OUTPUT_LENGTH: u32 = 217;
    pub const PROV_INVALID_INPUT_LENGTH: u32 = 230;
    pub const EVP_UPDATE_ERROR: u32 = 189;
    pub const PROV_XTS_DATA_UNIT_IS_TOO_LARGE: u32 = 148;
    pub const PROV_XTS_DUPLICATED_KEYS: u32 = 149;
}

/// How many errors the queue holds: `ERR_STATE` is a ring of
/// `ERR_NUM_ERRORS` (16) slots, of which one stays empty.
const MAX_ERRORS: usize = 15;

/// `ERR_STATE`: the newest [`MAX_ERRORS`] errors, the oldest first. An array
/// as in C, not a collection: without a destructor it can still be used
/// while the thread ends (persistent connections say goodbye over TLS
/// then), and it takes no memory that `memory_get_usage()` counts.
#[derive(Clone, Copy)]
pub(crate) struct Errors {
    codes: [u64; MAX_ERRORS],
    len: usize,
    /// How many errors have left at the front: a mark is the number of
    /// errors ever queued before it.
    gone: usize,
}

impl Errors {
    const fn new() -> Self {
        Self {
            codes: [0; MAX_ERRORS],
            len: 0,
            gone: 0,
        }
    }

    fn as_slice(&self) -> &[u64] {
        &self.codes[..self.len]
    }

    fn push(&mut self, code: u64) {
        if self.len == MAX_ERRORS {
            self.drop_front(1);
        }
        self.codes[self.len] = code;
        self.len += 1;
    }

    fn drop_front(&mut self, n: usize) {
        self.codes.copy_within(n..self.len, 0);
        self.len -= n;
        self.gone += n;
    }

    fn pop_front(&mut self) -> Option<u64> {
        let code = self.as_slice().first().copied()?;
        self.drop_front(1);
        Some(code)
    }

    fn mark(&self) -> usize {
        self.gone + self.len
    }

    /// What was queued after `mark` and is still here.
    fn since(&self, mark: usize) -> &[u64] {
        &self.as_slice()[mark.saturating_sub(self.gone).min(self.len)..]
    }

    fn pop_to(&mut self, mark: usize) {
        self.len = mark.saturating_sub(self.gone).min(self.len);
    }
}

thread_local! {
    /// The errors raised here, in order, with any libcrypto raised before
    /// them moved in ahead (see [`raise`]).
    static ERRORS: RefCell<Errors> = const { RefCell::new(Errors::new()) };
}

/// `ERR_raise(lib, reason)`: `ERR_PACK(lib, 0, reason)` joins the queue.
/// libcrypto's own queue is moved in first, so the order of all errors
/// stays the order they were raised in.
pub(crate) fn raise(lib: u32, reason: u32) {
    let packed = (u64::from(lib & 0xff) << 23) | u64::from(reason & 0x7f_ffff);
    raise_packed(packed);
}

/// Queues an already packed error code (`ERR_PACK`, or a system error
/// with `ERR_SYSTEM_FLAG`).
pub(crate) fn raise_packed(packed: u64) {
    with_errors(|q| q.push(packed));
}

/// Runs `f` on the queue with libcrypto's errors moved in first. Whether
/// libcrypto's queue can hold any is asked before the queue is borrowed:
/// the first answer reads a configuration file, which may raise errors.
fn with_errors<R>(f: impl FnOnce(&mut Errors) -> R) -> R {
    let pull = crate::ffi::libcrypto_in_play();
    ERRORS.with(|q| {
        let mut q = q.borrow_mut();
        if pull {
            move_libcrypto_errors(&mut q);
        }
        f(&mut q)
    })
}

fn move_libcrypto_errors(q: &mut Errors) {
    loop {
        let code = crate::ffi::err_get_error();
        if code == 0 {
            break;
        }
        q.push(code);
    }
}

/// `ERR_set_mark()` over both queues: the mark to pop back to.
pub(crate) fn err_set_mark() -> usize {
    with_errors(|q| q.mark())
}

/// `ERR_pop_to_mark()`: drops what was raised after `mark`.
pub(crate) fn err_pop_to_mark(mark: usize) {
    with_errors(|q| q.pop_to(mark));
}

/// `ERR_clear_error()` over both queues.
pub(crate) fn err_clear() {
    with_errors(|q| q.drop_front(q.len));
}

/// The whole queue, libcrypto's errors moved in first: what
/// [`err_restore`] puts back.
pub(crate) fn err_snapshot() -> Errors {
    with_errors(|q| *q)
}

/// Makes the queue what [`err_snapshot`] took, dropping whatever was
/// raised or taken since.
pub(crate) fn err_restore(saved: Errors) {
    with_errors(|q| *q = saved);
}

/// `ERR_peek_last_error()`: the newest error, or 0.
pub(crate) fn err_peek_last_error() -> u64 {
    with_errors(|q| q.as_slice().last().copied().unwrap_or(0))
}

/// The errors raised since `mark`, the oldest first.
pub(crate) fn err_since(mark: usize) -> Vec<u64> {
    with_errors(|q| q.since(mark).to_vec())
}

/// `ERR_get_error()` over both queues: the oldest error, or 0.
pub(crate) fn err_get_error() -> u64 {
    let pull = crate::ffi::libcrypto_in_play();
    ERRORS.with(|q| {
        if let Some(code) = q.borrow_mut().pop_front() {
            return code;
        }
        if pull {
            crate::ffi::err_get_error()
        } else {
            0
        }
    })
}

fn evp_err(reason: u32) {
    raise(LIB_EVP, reason);
}

fn prov_err(reason: u32) {
    raise(LIB_PROV, reason);
}

// ---------------------------------------------------------------------------
// Ciphers
// ---------------------------------------------------------------------------

/// An `EVP_CIPHER`: a legacy table entry or a provided cipher.
#[derive(Debug, Clone, Copy)]
pub enum Cipher {
    /// From `OBJ_NAME_get`.
    Legacy(&'static Legacy),
    /// From `EVP_CIPHER_fetch`.
    Provided(&'static Provided),
}

/// `OBJ_NAME_get(name, OBJ_NAME_TYPE_CIPHER_METH)`, aliases resolved.
fn legacy_by_name(name: &str) -> Option<&'static Legacy> {
    let mut name = name.to_ascii_lowercase();
    for _ in 0..10 {
        if let Ok(i) = names::LEGACY.binary_search_by(|l| l.name.cmp(name.as_str())) {
            return Some(&names::LEGACY[i]);
        }
        let i = names::ALIASES
            .binary_search_by(|(a, _)| (*a).cmp(name.as_str()))
            .ok()?;
        names::ALIASES[i].1.clone_into(&mut name);
    }
    None
}

/// `EVP_CIPHER_fetch(NULL, name, NULL)` in the default provider.
fn provided_by_name(name: &str) -> Option<&'static Provided> {
    names::PROVIDED
        .iter()
        .find(|p| p.names.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

/// What `EVP_CipherInit_ex` fetches for a legacy cipher:
/// `OBJ_nid2sn(nid)`, which names the provided cipher with that NID.
fn provided_by_nid(nid: i32) -> Option<&'static Provided> {
    names::PROVIDED.iter().find(|p| p.nid == nid && nid != 0)
}

impl Cipher {
    /// `php_openssl_get_evp_cipher_by_name`: the legacy name table, then a
    /// fetch, which raises `unsupported` when nothing has the name.
    pub fn by_name(name: &[u8]) -> Option<Cipher> {
        // A name with a NUL ends there, as the C string does.
        let name = name.split(|&b| b == 0).next().unwrap_or_default();
        let name = String::from_utf8_lossy(name);
        if let Some(l) = legacy_by_name(&name) {
            return Some(Cipher::Legacy(l));
        }
        if let Some(p) = provided_by_name(&name) {
            return Some(Cipher::Provided(p));
        }
        evp_err(reason::UNSUPPORTED);
        None
    }

    /// `EVP_get_cipherbyname`: the legacy name table, then the provided
    /// names, raising nothing.
    pub fn by_name_quiet(name: &[u8]) -> Option<Cipher> {
        let name = String::from_utf8_lossy(name);
        legacy_by_name(&name)
            .map(Cipher::Legacy)
            .or_else(|| provided_by_name(&name).map(Cipher::Provided))
    }

    /// `EVP_CIPHER_get0_name`.
    pub fn name(self) -> &'static str {
        match self {
            Cipher::Legacy(l) => l.name,
            Cipher::Provided(p) => p.name,
        }
    }

    /// Whether a loaded provider implements the cipher (the legacy table
    /// also names ciphers only the legacy provider has, such as RC2).
    pub fn is_provided(self) -> bool {
        self.implementation().is_some()
    }

    /// The provider implementation `EVP_CipherInit_ex` uses.
    fn implementation(self) -> Option<&'static Provided> {
        match self {
            Cipher::Legacy(l) => provided_by_nid(l.nid),
            Cipher::Provided(p) => Some(p),
        }
    }

    /// `EVP_CIPHER_get_iv_length`.
    pub fn iv_length(self) -> i32 {
        i32::from(match self {
            Cipher::Legacy(l) => l.iv_len,
            Cipher::Provided(p) => p.iv_len,
        })
    }

    /// `EVP_CIPHER_get_key_length`.
    pub fn key_length(self) -> i32 {
        i32::from(match self {
            Cipher::Legacy(l) => l.key_len,
            Cipher::Provided(p) => p.key_len,
        })
    }

    /// `EVP_CIPHER_get_block_size`.
    pub fn block_size(self) -> i32 {
        i32::from(match self {
            Cipher::Legacy(l) => l.block_size,
            Cipher::Provided(p) => p.block_size,
        })
    }

    /// `EVP_CIPHER_get_mode`.
    pub fn mode(self) -> i32 {
        let m = match self {
            Cipher::Legacy(l) => l.mode,
            Cipher::Provided(p) => p.mode,
        };
        i32::try_from(m).unwrap_or(0)
    }

    /// `EVP_CIPHER_get_nid`.
    pub fn nid(self) -> i32 {
        match self {
            Cipher::Legacy(l) => l.nid,
            Cipher::Provided(p) => p.nid,
        }
    }

    /// What implements the cipher, when a loaded provider does.
    pub fn alg(self) -> Option<Alg> {
        self.implementation().map(|p| p.alg)
    }

    /// `EVP_CIPHER_get_flags(c) & EVP_CIPH_FLAG_AEAD_CIPHER`: the GCM,
    /// CCM, OCB and SIV modes, ChaCha20-Poly1305 and the stitched
    /// CBC-HMAC ciphers (and RC4-HMAC-MD5, which only the legacy provider
    /// implements).
    pub fn is_aead(self) -> bool {
        match self.alg() {
            Some(a) => matches!(
                a,
                Alg::Block(_, Mode::Gcm | Mode::Ccm)
                    | Alg::Ocb(_)
                    | Alg::Siv(_)
                    | Alg::ChaCha20Poly1305
                    | Alg::CbcHmac(_)
            ),
            None => self.name().eq_ignore_ascii_case("rc4-hmac-md5"),
        }
    }
}

/// `openssl_get_cipher_methods`'s names: each provided cipher's first
/// name, or all of them, lower-cased. Unsorted.
pub fn provided_cipher_names(aliases: bool) -> Vec<String> {
    let mut v = Vec::new();
    for p in names::PROVIDED {
        if aliases {
            v.extend(p.names.iter().map(|n| n.to_ascii_lowercase()));
        } else {
            v.push(p.name.to_ascii_lowercase());
        }
    }
    v
}

// ---------------------------------------------------------------------------
// Provider contexts
// ---------------------------------------------------------------------------

/// The GCM tag length before one is set or computed
/// (`UNINITIALISED_SIZET`).
const TAG_UNSET: usize = usize::MAX;

/// `PROV_CIPHER_CTX` of the generic block and stream modes.
#[derive(Debug)]
struct GenericCtx {
    alg: BlockAlg,
    mode: Mode,
    keylen: usize,
    ivlen: usize,
    blocksize: usize,
    pad: bool,
    enc: bool,
    cipher: Option<BlockCipher>,
    iv: Vec<u8>,
    /// Input `update` has not yet passed to `final` (the C `buf`).
    pending: Vec<u8>,
    /// `ctx->updated`: CTS takes a single update.
    updated: bool,
}

/// `PROV_GCM_CTX`.
#[derive(Debug)]
struct GcmCtx {
    alg: BlockAlg,
    keylen: usize,
    ivlen: usize,
    enc: bool,
    taglen: usize,
    tag: [u8; 16],
    iv: Vec<u8>,
    /// `IV_STATE_BUFFERED`: an IV waits to start the next message.
    iv_buffered: bool,
    /// `IV_STATE_FINISHED`: the IV was used up (or its length changed).
    iv_finished: bool,
    cipher: Option<BlockCipher>,
    gcm: Option<Gcm>,
}

/// `PROV_CCM_CTX`.
#[allow(clippy::struct_excessive_bools)] // mirrors the C struct
#[derive(Debug)]
struct CcmCtx {
    alg: BlockAlg,
    keylen: usize,
    /// The length field's size L; the nonce is `15 - l` bytes.
    l: usize,
    /// The tag length M.
    m: usize,
    enc: bool,
    iv: Vec<u8>,
    iv_set: bool,
    len_set: bool,
    tag_set: bool,
    tag: [u8; 16],
    ccm: Option<Ccm>,
}

/// `PROV_CHACHA20_CTX`.
#[derive(Debug)]
struct ChaChaCtx {
    enc: bool,
    key: Option<[u32; 8]>,
    counter: [u32; 4],
}

/// `PROV_CHACHA20_POLY1305_CTX`.
#[derive(Debug)]
struct ChaChaPolyCtx {
    enc: bool,
    key: Option<[u32; 8]>,
    /// The nonce words, after the block counter.
    nonce: Option<[u32; 3]>,
    tag: [u8; 16],
    tag_len: usize,
    /// Poly1305 and what of the AAD and text it has seen.
    mac: Option<modes::Poly>,
}

/// `PROV_AES_WRAP_CTX`.
#[derive(Debug)]
struct WrapCtx {
    alg: BlockAlg,
    keylen: usize,
    ivlen: usize,
    pad: bool,
    inverse: bool,
    enc: bool,
    /// `ctx->iv` once `iv_set`.
    iv: Option<Vec<u8>>,
    /// The key schedule and the direction `ctx->block` runs it in.
    cipher: Option<(BlockCipher, modes::Dir)>,
}

impl WrapCtx {
    /// `aes_wrap_init`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.enc = enc;
        if let Some(iv) = iv {
            if iv.len() != self.ivlen {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                return false;
            }
            self.iv = Some(iv.to_vec());
        }
        if let Some(key) = key {
            if key.len() != self.keylen {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            // SP 800-38F 5.1: the inverse variants use the AES decryption
            // function to wrap.
            let forward = if self.inverse { !enc } else { enc };
            let Some(c) = BlockCipher::new(self.alg, key) else {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            };
            let dir = if forward {
                modes::Dir::Encrypt
            } else {
                modes::Dir::Decrypt
            };
            self.cipher = Some((c, dir));
        }
        true
    }

    /// `aes_wrap_cipher`: each update wraps or unwraps its whole input. A
    /// failure inside comes back as `(size_t)-1` output bytes, which
    /// `EVP_CipherUpdate` then refuses as an update error.
    fn cipher(&self, input: &[u8], out: &mut Vec<u8>) -> bool {
        if input.is_empty() {
            return true;
        }
        if let Some(v) = self.cipher_internal(input) {
            out.extend_from_slice(&v);
            true
        } else {
            evp_err(reason::EVP_UPDATE_ERROR);
            false
        }
    }

    /// `aes_wrap_cipher_internal`.
    fn cipher_internal(&self, input: &[u8]) -> Option<Vec<u8>> {
        let inlen = input.len();
        if (!self.enc && (inlen < 16 || inlen & 0x7 != 0)) || (!self.pad && inlen & 0x7 != 0) {
            prov_err(reason::PROV_INVALID_INPUT_LENGTH);
            return None;
        }
        let Some((c, dir)) = &self.cipher else {
            prov_err(reason::PROV_NO_KEY_SET);
            return None;
        };
        let iv = self.iv.as_deref();
        let r = match (self.pad, self.enc) {
            (false, true) => modes::wrap128(c, *dir, iv, input),
            (false, false) => modes::unwrap128(c, *dir, iv, input),
            (true, true) => modes::wrap128_pad(c, *dir, iv, input),
            (true, false) => modes::unwrap128_pad(c, *dir, iv, input),
        };
        let Some(r) = r else {
            prov_err(reason::PROV_CIPHER_OPERATION_FAILED);
            return None;
        };
        if i32::try_from(r.len()).is_err() {
            prov_err(reason::PROV_INVALID_OUTPUT_LENGTH);
            return None;
        }
        Some(r)
    }
}

/// `PROV_AES_XTS_CTX`.
#[derive(Debug)]
struct XtsCtx {
    alg: BlockAlg,
    keylen: usize,
    enc: bool,
    iv: Option<[u8; 16]>,
    /// `key1` with the direction `block1` was set up for, and `key2`.
    keys: Option<(BlockCipher, modes::Dir, BlockCipher)>,
}

/// `XTS_MAX_BLOCKS_PER_DATA_UNIT` × `AES_BLOCK_SIZE` (IEEE Std 1619-2018).
const XTS_MAX_DATA_UNIT: usize = (1 << 20) * 16;

impl XtsCtx {
    /// `aes_xts_init`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.enc = enc;
        if let Some(iv) = iv {
            let Ok(iv) = <[u8; 16]>::try_from(iv) else {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                return false;
            };
            self.iv = Some(iv);
        }
        if let Some(key) = key {
            if key.len() != self.keylen {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            let (k1, k2) = key.split_at(self.keylen / 2);
            // aes_xts_check_keys_differ: the default provider allows equal
            // halves when decrypting.
            if enc && k1 == k2 {
                prov_err(reason::PROV_XTS_DUPLICATED_KEYS);
                return false;
            }
            let (Some(c1), Some(c2)) = (
                BlockCipher::new(self.alg, k1),
                BlockCipher::new(self.alg, k2),
            ) else {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            };
            let dir = if enc {
                modes::Dir::Encrypt
            } else {
                modes::Dir::Decrypt
            };
            self.keys = Some((c1, dir, c2));
        }
        true
    }

    /// `aes_xts_stream_update`: one data unit per call.
    fn cipher(&self, input: &[u8], out: &mut Vec<u8>) -> bool {
        let r = match (&self.keys, &self.iv) {
            (Some((c1, dir, c2)), Some(iv)) if input.len() >= 16 => {
                if input.len() > XTS_MAX_DATA_UNIT {
                    prov_err(reason::PROV_XTS_DATA_UNIT_IS_TOO_LARGE);
                    None
                } else {
                    modes::xts128(c1, *dir, c2, iv, input, self.enc)
                }
            }
            _ => None,
        };
        if let Some(r) = r {
            out.extend_from_slice(&r);
            true
        } else {
            prov_err(reason::PROV_CIPHER_OPERATION_FAILED);
            false
        }
    }
}

/// `PROV_AES_SIV_CTX`.
#[derive(Debug)]
struct SivCtx {
    alg: BlockAlg,
    keylen: usize,
    enc: bool,
    /// `siv.tag` while no key is set.
    tag: [u8; 16],
    siv: Option<modes::Siv>,
}

impl SivCtx {
    /// `siv_init`: the IV is not used.
    fn init(&mut self, key: Option<&[u8]>, enc: bool) -> bool {
        self.enc = enc;
        if let Some(key) = key {
            if key.len() != self.keylen {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            // aes_siv_initkey: CMAC with the first half, CTR with the second.
            let (k1, k2) = key.split_at(self.keylen / 2);
            let (Some(mac), Some(ctr)) = (
                BlockCipher::new(self.alg, k1),
                BlockCipher::new(self.alg, k2),
            ) else {
                return false;
            };
            if let Some(s) = &self.siv {
                self.tag = s.tag;
            }
            self.siv = Some(modes::Siv::new(mac, ctr, self.tag));
        }
        true
    }

    /// `siv_cipher` with output: an empty call does nothing; failures
    /// raise nothing.
    fn cipher(&mut self, input: &[u8], out: &mut Vec<u8>) -> bool {
        if input.is_empty() {
            return true;
        }
        let Some(s) = self.siv.as_mut() else {
            return false;
        };
        let r = if self.enc {
            s.encrypt(input)
        } else {
            s.decrypt(input)
        };
        r.is_some_and(|r| {
            out.extend_from_slice(&r);
            true
        })
    }
}

/// `ctx->iv_state` of the OCB provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IvState {
    Uninitialised,
    Buffered,
    Copied,
    Finished,
}

/// `PROV_AES_OCB_CTX`.
#[derive(Debug)]
struct OcbCtx {
    alg: BlockAlg,
    keylen: usize,
    ivlen: usize,
    taglen: usize,
    enc: bool,
    iv: Vec<u8>,
    iv_state: IvState,
    tag: [u8; 16],
    /// Set once a key is (`key_set`).
    ocb: Option<modes::Ocb>,
    aad_buf: Vec<u8>,
    data_buf: Vec<u8>,
}

impl OcbCtx {
    /// `aes_ocb_init`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.aad_buf.clear();
        self.data_buf.clear();
        self.enc = enc;
        if let Some(iv) = iv {
            if iv.len() != self.ivlen {
                if !(1..=15).contains(&iv.len()) {
                    prov_err(reason::PROV_INVALID_IV_LENGTH);
                    return false;
                }
                self.ivlen = iv.len();
            }
            self.iv = iv.to_vec();
            self.iv_state = IvState::Buffered;
        }
        if let Some(key) = key {
            if key.len() != self.keylen {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            let Some(c) = BlockCipher::new(self.alg, key) else {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            };
            self.ocb = Some(modes::Ocb::new(c));
        }
        true
    }

    /// `update_iv`.
    fn update_iv(&mut self) -> bool {
        match self.iv_state {
            IvState::Finished | IvState::Uninitialised => false,
            IvState::Copied => true,
            IvState::Buffered => {
                let Some(ocb) = self.ocb.as_mut() else {
                    return false;
                };
                if !ocb.setiv(&self.iv, self.taglen) {
                    return false;
                }
                self.iv_state = IvState::Copied;
                true
            }
        }
    }

    /// `aes_ocb_block_update`: whole blocks go through now, the rest at
    /// `final`; with no output it is AAD. Refusals raise nothing.
    fn update(&mut self, input: &[u8], out: Option<&mut Vec<u8>>) -> bool {
        if self.ocb.is_none() || !self.update_iv() {
            return false;
        }
        if input.is_empty() {
            return true;
        }
        let Some(ocb) = self.ocb.as_mut() else {
            return false;
        };
        let buf = if out.is_some() {
            &mut self.data_buf
        } else {
            &mut self.aad_buf
        };
        buf.extend_from_slice(input);
        let n = buf.len() / 16 * 16;
        let blocks: Vec<u8> = buf.drain(..n).collect();
        if let Some(out) = out {
            out.extend_from_slice(&ocb.cipher(self.enc, &blocks));
        } else {
            ocb.aad(&blocks);
        }
        true
    }

    /// `aes_ocb_block_final`: the partial blocks, then the tag.
    fn finalize(&mut self, out: &mut Vec<u8>) -> bool {
        if self.ocb.is_none() || !self.update_iv() {
            return false;
        }
        let Some(ocb) = self.ocb.as_mut() else {
            return false;
        };
        if !self.data_buf.is_empty() {
            let data = std::mem::take(&mut self.data_buf);
            out.extend_from_slice(&ocb.cipher(self.enc, &data));
        }
        if !self.aad_buf.is_empty() {
            let aad = std::mem::take(&mut self.aad_buf);
            ocb.aad(&aad);
        }
        if self.enc {
            let Some(t) = ocb.tag(self.taglen) else {
                return false;
            };
            self.tag[..self.taglen].copy_from_slice(&t[..self.taglen]);
        } else {
            if self.taglen == 0 {
                return false;
            }
            match ocb.tag(self.taglen) {
                Some(t) if memeq(&t[..self.taglen], &self.tag[..self.taglen]) => {}
                _ => return false,
            }
        }
        self.iv_state = IvState::Finished;
        true
    }
}

/// `PROV_AES_HMAC_SHA_CTX`. With no TLS AAD set (`payload_length` is
/// `NO_PAYLOAD_LENGTH`), `aesni_cbc_hmac_sha1_cipher` and its SHA-256
/// twin are AES-CBC over whole blocks, unpadded; the running hash of the
/// data only ever reaches a TLS MAC, which PHP never asks for.
#[derive(Debug)]
struct CbcHmacCtx {
    alg: BlockAlg,
    keylen: usize,
    enc: bool,
    /// The key schedule once `key_set`.
    cipher: Option<BlockCipher>,
    /// `ctx->oiv` once `iv_set`.
    oiv: Option<[u8; 16]>,
    iv: [u8; 16],
}

impl CbcHmacCtx {
    /// `aes_einit` / `aes_dinit`: `cipher_generic_init_internal`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.enc = enc;
        if let Some(iv) = iv {
            // ossl_cipher_generic_initiv
            let Ok(v) = <[u8; 16]>::try_from(iv) else {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                return false;
            };
            self.oiv = Some(v);
            self.iv = v;
        } else if let Some(v) = self.oiv {
            // A CBC IV starts over.
            self.iv = v;
        }
        if let Some(key) = key {
            if key.len() != self.keylen {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            let Some(c) = BlockCipher::new(self.alg, key) else {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            };
            self.cipher = Some(c);
        }
        true
    }

    /// `ossl_cipher_generic_stream_update` over the stitched cipher: input
    /// that is not whole blocks fails.
    fn cipher(&mut self, input: &[u8], out: &mut Vec<u8>) -> bool {
        if input.is_empty() {
            return true;
        }
        let Some(c) = self.cipher.as_ref().filter(|_| input.len() % 16 == 0) else {
            prov_err(reason::PROV_CIPHER_OPERATION_FAILED);
            return false;
        };
        let mut buf = input.to_vec();
        modes::block_mode(c, Mode::Cbc, self.enc, &mut self.iv, &mut buf);
        out.extend_from_slice(&buf);
        true
    }
}

/// `wrap_iv` of `cipher_tdes_wrap.c`: RFC 3217's IV2.
const TDES_WRAP_IV: [u8; 8] = [0x4a, 0xdd, 0xa2, 0x2c, 0x79, 0xe8, 0x21, 0x05];

/// `PROV_TDES_CTX` of `DES3-WRAP`, its `ctx->hw->cipher` being DES-EDE3 in
/// CBC mode in the direction of `enc`.
#[derive(Debug)]
struct Tdes3WrapCtx {
    enc: bool,
    /// The key schedule once `key_set`.
    cipher: Option<BlockCipher>,
}

impl Tdes3WrapCtx {
    /// `tdes_init`: the IV length is 0, so an IV changes nothing.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.enc = enc;
        if iv.is_some_and(|v| !v.is_empty()) {
            prov_err(reason::PROV_INVALID_IV_LENGTH);
            return false;
        }
        if let Some(key) = key {
            let Some(c) = BlockCipher::new(BlockAlg::Tdes3, key) else {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            };
            self.cipher = Some(c);
        }
        true
    }

    /// `tdes_wrap_update`: every failure inside is a cipher operation
    /// failure.
    fn update(&self, input: &[u8], out: &mut Vec<u8>) -> bool {
        if input.is_empty() {
            return true;
        }
        let r = if input.len() % 8 != 0 {
            None
        } else if self.enc {
            self.wrap(input)
        } else {
            self.unwrap(input)
        };
        let Some(r) = r else {
            prov_err(reason::PROV_CIPHER_OPERATION_FAILED);
            return false;
        };
        out.extend_from_slice(&r);
        true
    }

    /// `ctx->hw->cipher`: DES-EDE3-CBC, chaining through `iv`.
    fn cbc(&self, iv: &mut [u8; 8], data: &mut [u8]) -> Option<()> {
        let c = self.cipher.as_ref()?;
        modes::block_mode(c, Mode::Cbc, self.enc, iv, data);
        Some(())
    }

    /// `des_ede3_wrap`: IV ‖ data ‖ ICV, encrypted under a random IV,
    /// reversed, and encrypted again under `wrap_iv`.
    fn wrap(&self, input: &[u8]) -> Option<Vec<u8>> {
        use sha1::Digest as _;
        let mut iv = [0u8; 8];
        getrandom::fill(&mut iv).ok()?;
        let mut out = Vec::with_capacity(input.len() + 16);
        out.extend_from_slice(&iv);
        out.extend_from_slice(input);
        out.extend_from_slice(&sha1::Sha1::digest(input)[..8]);
        self.cbc(&mut iv, &mut out[8..])?;
        out.reverse();
        let mut wrap_iv = TDES_WRAP_IV;
        self.cbc(&mut wrap_iv, &mut out)?;
        Some(out)
    }

    /// `des_ede3_unwrap`.
    fn unwrap(&self, input: &[u8]) -> Option<Vec<u8>> {
        use sha1::Digest as _;
        let inl = input.len();
        if inl < 24 {
            return None;
        }
        // Decrypting under wrap_iv, as one chain: ICV ‖ data ‖ IV.
        let mut tmp = input.to_vec();
        let mut wrap_iv = TDES_WRAP_IV;
        self.cbc(&mut wrap_iv, &mut tmp)?;
        tmp.reverse();
        let (iv, rest) = tmp.split_at_mut(8);
        let mut iv: [u8; 8] = (&*iv).try_into().ok()?;
        // Decrypting the reversed data, then the ICV, again as one chain.
        self.cbc(&mut iv, rest)?;
        let (data, icv) = rest.split_at(inl - 16);
        (sha1::Sha1::digest(data)[..8] == *icv).then(|| data.to_vec())
    }
}

/// An algorithm context (`ctx->algctx`).
#[derive(Debug)]
enum ProvCtx {
    Generic(Box<GenericCtx>),
    Gcm(Box<GcmCtx>),
    Ccm(Box<CcmCtx>),
    ChaCha(Box<ChaChaCtx>),
    ChaChaPoly(Box<ChaChaPolyCtx>),
    Wrap(Box<WrapCtx>),
    Xts(Box<XtsCtx>),
    Siv(Box<SivCtx>),
    Ocb(Box<OcbCtx>),
    CbcHmac(Box<CbcHmacCtx>),
    Tdes3Wrap(Box<Tdes3WrapCtx>),
    Null { enc: bool },
}

impl ProvCtx {
    /// `newctx`.
    fn new(p: &Provided) -> ProvCtx {
        match p.alg {
            Alg::Block(alg, Mode::Gcm) => ProvCtx::Gcm(Box::new(GcmCtx {
                alg,
                keylen: usize::from(p.key_len),
                // EVP_GCM_TLS_FIXED_IV_LEN + EVP_GCM_TLS_EXPLICIT_IV_LEN
                ivlen: 12,
                enc: false,
                taglen: TAG_UNSET,
                tag: [0; 16],
                iv: Vec::new(),
                iv_buffered: false,
                iv_finished: false,
                cipher: None,
                gcm: None,
            })),
            Alg::Block(alg, Mode::Ccm) => ProvCtx::Ccm(Box::new(CcmCtx {
                alg,
                keylen: usize::from(p.key_len),
                l: 8,
                m: 12,
                enc: false,
                iv: Vec::new(),
                iv_set: false,
                len_set: false,
                tag_set: false,
                tag: [0; 16],
                ccm: None,
            })),
            Alg::ChaCha20 => ProvCtx::ChaCha(Box::new(ChaChaCtx {
                enc: false,
                key: None,
                counter: [0; 4],
            })),
            Alg::ChaCha20Poly1305 => ProvCtx::ChaChaPoly(Box::new(ChaChaPolyCtx {
                enc: false,
                key: None,
                nonce: None,
                tag: [0; 16],
                // OPENSSL_zalloc'd: no tag length until one is set.
                tag_len: 0,
                mac: None,
            })),
            Alg::Block(alg, mode) => ProvCtx::Generic(Box::new(GenericCtx {
                alg,
                mode,
                keylen: usize::from(p.key_len),
                ivlen: usize::from(p.iv_len),
                blocksize: usize::from(p.block_size),
                pad: true,
                enc: false,
                cipher: None,
                iv: Vec::new(),
                pending: Vec::new(),
                updated: false,
            })),
            Alg::Wrap { alg, pad, inverse } => ProvCtx::Wrap(Box::new(WrapCtx {
                alg,
                keylen: usize::from(p.key_len),
                ivlen: usize::from(p.iv_len),
                pad,
                inverse,
                enc: false,
                iv: None,
                cipher: None,
            })),
            Alg::Xts(alg) => ProvCtx::Xts(Box::new(XtsCtx {
                alg,
                keylen: usize::from(p.key_len),
                enc: false,
                iv: None,
                keys: None,
            })),
            Alg::Siv(alg) => ProvCtx::Siv(Box::new(SivCtx {
                alg,
                keylen: usize::from(p.key_len),
                enc: false,
                tag: [0; 16],
                siv: None,
            })),
            Alg::Ocb(alg) => ProvCtx::Ocb(Box::new(OcbCtx {
                alg,
                keylen: usize::from(p.key_len),
                ivlen: usize::from(p.iv_len),
                taglen: 16,
                enc: false,
                iv: Vec::new(),
                iv_state: IvState::Uninitialised,
                tag: [0; 16],
                ocb: None,
                aad_buf: Vec::new(),
                data_buf: Vec::new(),
            })),
            Alg::CbcHmac(alg) => ProvCtx::CbcHmac(Box::new(CbcHmacCtx {
                alg,
                keylen: usize::from(p.key_len),
                enc: false,
                cipher: None,
                oiv: None,
                iv: [0; 16],
            })),
            Alg::Tdes3Wrap => ProvCtx::Tdes3Wrap(Box::new(Tdes3WrapCtx {
                enc: false,
                cipher: None,
            })),
            Alg::Null => ProvCtx::Null { enc: false },
        }
    }

    /// The `keylen` context parameter.
    fn keylen(&self) -> usize {
        match self {
            ProvCtx::Generic(c) => c.keylen,
            ProvCtx::Gcm(c) => c.keylen,
            ProvCtx::Ccm(c) => c.keylen,
            ProvCtx::ChaCha(_) | ProvCtx::ChaChaPoly(_) => 32,
            ProvCtx::Wrap(c) => c.keylen,
            ProvCtx::Xts(c) => c.keylen,
            ProvCtx::Siv(c) => c.keylen,
            ProvCtx::Ocb(c) => c.keylen,
            ProvCtx::CbcHmac(c) => c.keylen,
            ProvCtx::Tdes3Wrap(_) => 24,
            ProvCtx::Null { .. } => 0,
        }
    }

    /// The `ivlen` context parameter.
    fn ivlen(&self) -> usize {
        match self {
            ProvCtx::Generic(c) => c.ivlen,
            ProvCtx::Gcm(c) => c.ivlen,
            ProvCtx::Ccm(c) => 15 - c.l,
            ProvCtx::ChaCha(_) | ProvCtx::Xts(_) | ProvCtx::CbcHmac(_) => 16,
            ProvCtx::ChaChaPoly(_) => 12,
            ProvCtx::Wrap(c) => c.ivlen,
            ProvCtx::Ocb(c) => c.ivlen,
            ProvCtx::Siv(_) | ProvCtx::Tdes3Wrap(_) | ProvCtx::Null { .. } => 0,
        }
    }

    /// `einit` / `dinit`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        match self {
            ProvCtx::Generic(c) => c.init(key, iv, enc),
            ProvCtx::Gcm(c) => c.init(key, iv, enc),
            ProvCtx::Ccm(c) => c.init(key, iv, enc),
            ProvCtx::ChaCha(c) => c.init(key, iv, enc),
            ProvCtx::ChaChaPoly(c) => c.init(key, iv, enc),
            ProvCtx::Wrap(c) => c.init(key, iv, enc),
            ProvCtx::Xts(c) => c.init(key, iv, enc),
            ProvCtx::Siv(c) => c.init(key, enc),
            ProvCtx::Ocb(c) => c.init(key, iv, enc),
            ProvCtx::CbcHmac(c) => c.init(key, iv, enc),
            ProvCtx::Tdes3Wrap(c) => c.init(key, iv, enc),
            ProvCtx::Null { enc: e } => {
                // null_einit sets enc; null_dinit leaves it.
                if enc {
                    *e = true;
                }
                true
            }
        }
    }
}

impl GenericCtx {
    /// `cipher_generic_init_internal`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.pending.clear();
        self.updated = false;
        self.enc = enc;
        if let Some(iv) = iv.filter(|_| self.mode != Mode::Ecb) {
            // ossl_cipher_generic_initiv: EVP passes the context's length.
            if iv.len() != self.ivlen {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                return false;
            }
            self.iv = iv.to_vec();
        }
        if let Some(key) = key {
            if key.len() != self.keylen {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            let Some(cipher) = BlockCipher::new(self.alg, key) else {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            };
            self.cipher = Some(cipher);
        }
        true
    }

    /// `ossl_cipher_generic_block_update` / `_stream_update`.
    fn update(&mut self, input: &[u8], out: &mut Vec<u8>) -> bool {
        let Some(cipher) = &self.cipher else {
            prov_err(reason::PROV_NO_KEY_SET);
            return false;
        };
        match self.mode {
            Mode::Ecb | Mode::Cbc => {
                // Whole blocks go out; the rest waits for `final`, and on
                // padded decryption so does the last whole block.
                self.pending.extend_from_slice(input);
                let bs = self.blocksize;
                let mut n = self.pending.len() / bs * bs;
                if !self.enc && self.pad && n == self.pending.len() {
                    n = n.saturating_sub(bs);
                }
                let mut blocks: Vec<u8> = self.pending.drain(..n).collect();
                modes::block_mode(cipher, self.mode, self.enc, &mut self.iv, &mut blocks);
                out.extend_from_slice(&blocks);
            }
            Mode::CbcCts => {
                // ossl_cipher_cbc_cts_block_update: at least one block, one
                // update only; both refusals raise nothing.
                if input.len() < 16 || self.updated {
                    return false;
                }
                let r = if self.enc {
                    modes::cts128_cs1_encrypt(cipher, &mut self.iv, input)
                } else {
                    modes::cts128_cs1_decrypt(cipher, &mut self.iv, input)
                };
                out.extend_from_slice(&r);
                self.updated = true;
            }
            _ => {
                let mut data = input.to_vec();
                modes::stream_mode(cipher, self.mode, self.enc, &mut self.iv, &mut data);
                out.extend_from_slice(&data);
            }
        }
        true
    }

    /// `ossl_cipher_generic_block_final` / `_stream_final`.
    fn finalize(&mut self, out: &mut Vec<u8>) -> bool {
        let Some(cipher) = &self.cipher else {
            prov_err(reason::PROV_NO_KEY_SET);
            return false;
        };
        // Stream modes, and ossl_cipher_cbc_cts_block_final, output nothing.
        if !matches!(self.mode, Mode::Ecb | Mode::Cbc) {
            return true;
        }
        let bs = self.blocksize;
        let mut buf = std::mem::take(&mut self.pending);
        if self.enc {
            if self.pad {
                // ossl_cipher_padblock
                let n = bs - buf.len();
                buf.resize(bs, u8::try_from(n).unwrap_or(0));
            } else if buf.is_empty() {
                return true;
            } else if buf.len() != bs {
                prov_err(reason::PROV_WRONG_FINAL_BLOCK_LENGTH);
                return false;
            }
            modes::block_mode(cipher, self.mode, true, &mut self.iv, &mut buf);
            out.extend_from_slice(&buf);
            return true;
        }
        if buf.len() != bs {
            if buf.is_empty() && !self.pad {
                return true;
            }
            prov_err(reason::PROV_WRONG_FINAL_BLOCK_LENGTH);
            return false;
        }
        modes::block_mode(cipher, self.mode, false, &mut self.iv, &mut buf);
        if self.pad {
            // ossl_cipher_unpadblock
            let pad = usize::from(buf[bs - 1]);
            if pad == 0 || pad > bs || buf[bs - pad..].iter().any(|&b| usize::from(b) != pad) {
                prov_err(reason::PROV_BAD_DECRYPT);
                return false;
            }
            buf.truncate(bs - pad);
        }
        out.extend_from_slice(&buf);
        true
    }
}

impl GcmCtx {
    /// `gcm_init`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.enc = enc;
        if let Some(iv) = iv {
            if iv.is_empty() || iv.len() > modes::GCM_IV_MAX_SIZE {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                return false;
            }
            self.iv = iv.to_vec();
            self.iv_buffered = true;
            self.iv_finished = false;
        }
        if let Some(key) = key {
            if key.len() != self.keylen {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            let Some(cipher) = BlockCipher::new(self.alg, key) else {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            };
            self.cipher = Some(cipher);
        }
        true
    }

    /// `gcm_cipher_internal` up to the IV: `None` when it fails.
    fn started(&mut self) -> Option<&mut Gcm> {
        let cipher = self.cipher.as_ref()?;
        if self.iv_finished {
            return None;
        }
        if self.iv_buffered {
            self.gcm = Some(Gcm::new(cipher, &self.iv));
            self.iv_buffered = false;
        }
        // IV_STATE_UNINITIALISED: gcm_iv_generate needs an IV length of 12
        // or more and is only for encryption; PHP always sets an IV, so a
        // missing one fails.
        self.gcm.as_mut()
    }

    /// `ossl_gcm_stream_update`.
    fn update(&mut self, input: &[u8], out: Option<&mut Vec<u8>>) -> bool {
        if input.is_empty() {
            return true;
        }
        let enc = self.enc;
        let Some(gcm) = self.started() else {
            prov_err(reason::PROV_CIPHER_OPERATION_FAILED);
            return false;
        };
        match out {
            None => gcm.aad(input),
            Some(out) => {
                let mut data = input.to_vec();
                gcm.crypt(enc, &mut data);
                out.extend_from_slice(&data);
            }
        }
        true
    }

    /// `ossl_gcm_stream_final`: no error is raised when it fails.
    fn finalize(&mut self) -> bool {
        let (enc, taglen) = (self.enc, self.taglen);
        let Some(gcm) = self.started() else {
            return false;
        };
        // Decrypting with no tag set fails, as above with no error.
        if !enc && taglen == TAG_UNSET {
            return false;
        }
        let tag = gcm.tag();
        self.iv_finished = true;
        self.gcm = None;
        if enc {
            self.tag = tag;
            self.taglen = 16;
            true
        } else {
            // CRYPTO_gcm128_finish: CRYPTO_memcmp of the tag length.
            memeq(&tag[..taglen], &self.tag[..taglen])
        }
    }
}

impl CcmCtx {
    /// `ccm_init`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.enc = enc;
        if let Some(iv) = iv {
            if iv.len() != 15 - self.l {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                return false;
            }
            self.iv = iv.to_vec();
            self.iv_set = true;
        }
        if let Some(key) = key {
            if key.len() != self.keylen {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            // ossl_ccm_generic_setkey: CRYPTO_ccm128_init with M and L now.
            let Some(cipher) = BlockCipher::new(self.alg, key) else {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            };
            self.ccm = Some(Ccm::new(self.m, self.l, &cipher));
        }
        true
    }

    /// `ccm_set_iv`.
    fn set_iv(&mut self, mlen: usize) -> bool {
        let Some(ccm) = self.ccm.as_mut() else {
            return false;
        };
        if !ccm.setiv(&self.iv, mlen) {
            return false;
        }
        self.len_set = true;
        true
    }

    /// `ccm_cipher_internal` for the length-only call (`len`), AAD
    /// (`out` = `None`) or data; `false` raises in `ossl_ccm_stream_update`.
    fn cipher(&mut self, input: Option<&[u8]>, len: usize, out: Option<&mut Vec<u8>>) -> bool {
        if self.ccm.is_none() || !self.iv_set {
            return false;
        }
        match (input, out) {
            (None, None) => self.set_iv(len),
            (Some(aad), None) => {
                if !self.len_set && !aad.is_empty() {
                    return false;
                }
                if let Some(ccm) = self.ccm.as_mut() {
                    ccm.aad(aad);
                }
                true
            }
            (Some(data), Some(out)) => {
                if !self.len_set && !self.set_iv(data.len()) {
                    return false;
                }
                if !self.enc && !self.tag_set {
                    return false;
                }
                let mut buf = data.to_vec();
                let (enc, m, tag) = (self.enc, self.m, self.tag);
                let Some(ccm) = self.ccm.as_mut() else {
                    return false;
                };
                if !ccm.crypt(enc, &mut buf) {
                    return false;
                }
                if enc {
                    self.tag_set = true;
                } else {
                    // ossl_ccm_generic_auth_decrypt
                    if ccm.tag(m).is_none_or(|t| !memeq(&t[..], &tag[..m])) {
                        return false;
                    }
                    self.iv_set = false;
                    self.tag_set = false;
                    self.len_set = false;
                }
                out.extend_from_slice(&buf);
                true
            }
            (None, Some(_)) => true,
        }
    }
}

impl ChaChaCtx {
    /// `ossl_chacha20_einit` / `dinit`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.enc = enc;
        if let Some(iv) = iv {
            if iv.len() != 16 {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                return false;
            }
            // chacha20_initiv
            self.counter = modes::le_words(iv);
        }
        if let Some(key) = key {
            if key.len() != 32 {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            self.key = Some(modes::le_words(key));
        }
        true
    }
}

impl ChaChaPolyCtx {
    /// `chacha20_poly1305_einit` / `dinit`.
    fn init(&mut self, key: Option<&[u8]>, iv: Option<&[u8]>, enc: bool) -> bool {
        self.enc = enc;
        if let Some(iv) = iv {
            if iv.len() != 12 {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                return false;
            }
        }
        if let Some(key) = key {
            if key.len() != 32 {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            // chacha20_poly1305_initkey
            self.key = Some(modes::le_words(key));
            self.mac = None;
        }
        if let Some(iv) = iv {
            // chacha20_poly1305_initiv
            self.nonce = Some(modes::le_words(iv));
            self.mac = None;
        }
        true
    }

    /// `chacha20_poly1305_aead_cipher`: AAD (`out` = `None`), text, or
    /// the end (`input` = `None`).
    fn cipher(&mut self, input: Option<&[u8]>, out: Option<&mut Vec<u8>>) -> bool {
        let (Some(key), Some(nonce)) = (self.key, self.nonce) else {
            return false;
        };
        let enc = self.enc;
        let mac = self
            .mac
            .get_or_insert_with(|| modes::Poly::new(&key, &nonce));
        match (input, out) {
            (Some(aad), None) => {
                mac.aad(aad);
                true
            }
            (Some(data), Some(out)) => {
                let mut buf = data.to_vec();
                mac.text(enc, &key, &mut buf);
                out.extend_from_slice(&buf);
                true
            }
            (None, _) => {
                let tag = mac.finish();
                self.mac = None;
                if enc {
                    self.tag = tag;
                    true
                } else {
                    memeq(&tag[..self.tag_len], &self.tag[..self.tag_len])
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// EVP_CIPHER_CTX
// ---------------------------------------------------------------------------

/// `CRYPTO_memcmp(a, b, len) == 0`: equal slices, in time that depends on
/// the length only (tag checks).
fn memeq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `EVP_CTRL_AEAD_SET_IVLEN`.
pub const EVP_CTRL_AEAD_SET_IVLEN: i32 = 0x9;
/// `EVP_CTRL_AEAD_GET_TAG`.
pub const EVP_CTRL_AEAD_GET_TAG: i32 = 0x10;
/// `EVP_CTRL_AEAD_SET_TAG`.
pub const EVP_CTRL_AEAD_SET_TAG: i32 = 0x11;

/// `EVP_CIPHER_CTX`.
#[derive(Debug, Default)]
pub struct CipherCtx {
    encrypt: bool,
    cipher: Option<&'static Provided>,
    algctx: Option<ProvCtx>,
    /// `EVP_CIPH_NO_PADDING` in `ctx->flags`.
    no_padding: bool,
}

impl CipherCtx {
    /// `EVP_CIPHER_CTX_new`.
    pub fn new() -> Self {
        CipherCtx::default()
    }

    /// `EVP_CIPHER_CTX_rand_key`: random bytes of the key length. The
    /// triple-DES ciphers (`EVP_CIPH_RAND_KEY`) answer through their
    /// provider, `tdes_generatekey` giving each DES key odd parity; a
    /// cipher with no key fails silently.
    pub fn rand_key(&self) -> Option<Vec<u8>> {
        let p = self.cipher?;
        let des = matches!(
            p.alg,
            Alg::Block(BlockAlg::Tdes2 | BlockAlg::Tdes3, _) | Alg::Tdes3Wrap
        );
        let kl = self.algctx.as_ref().map_or(0, ProvCtx::keylen);
        if kl == 0 {
            return None;
        }
        let mut key = vec![0u8; kl];
        if getrandom::fill(&mut key).is_err() {
            if des {
                prov_err(reason::PROV_FAILED_TO_GENERATE_KEY);
            }
            return None;
        }
        if des {
            // DES_set_odd_parity on each of the (up to three) DES keys.
            for b in key.iter_mut().take(24) {
                let v = *b & 0xfe;
                *b = if v.count_ones() % 2 == 0 { v | 1 } else { v };
            }
        }
        Some(key)
    }

    /// `EVP_CipherInit_ex(ctx, cipher, NULL, key, iv, enc)`. The key and IV
    /// buffers may be longer than the cipher needs: as in C, only the
    /// context's key and IV lengths are read.
    pub fn init(
        &mut self,
        cipher: Option<Cipher>,
        key: Option<&[u8]>,
        iv: Option<&[u8]>,
        enc: bool,
    ) -> bool {
        self.encrypt = enc;
        if let Some(c) = cipher {
            // A legacy cipher is fetched by its short name.
            let Some(p) = c.implementation() else {
                evp_err(reason::UNSUPPORTED);
                return false;
            };
            self.cipher = Some(p);
            self.algctx = None;
        }
        let Some(p) = self.cipher else {
            evp_err(reason::EVP_NO_CIPHER_SET);
            return false;
        };
        if self.algctx.is_none() {
            self.algctx = Some(ProvCtx::new(p));
        }
        if self.no_padding {
            self.set_padding(false);
        }
        let Some(ctx) = self.algctx.as_mut() else {
            return false;
        };
        let key = key.map(|k| &k[..ctx.keylen().min(k.len())]);
        let iv = iv.map(|v| &v[..ctx.ivlen().min(v.len())]);
        ctx.init(key, iv, enc)
    }

    /// `EVP_CIPHER_CTX_ctrl(ctx, type, arg, NULL)`.
    pub fn ctrl(&mut self, t: i32, arg: i32) -> i32 {
        match t {
            EVP_CTRL_AEAD_SET_IVLEN => {
                let Ok(len) = usize::try_from(arg) else {
                    return 0;
                };
                self.set_ivlen(len)
            }
            EVP_CTRL_AEAD_SET_TAG => {
                // `size_t sz = arg`: a negative length is a huge one.
                let len = usize::try_from(arg).unwrap_or(usize::MAX);
                self.set_tag(len, None)
            }
            _ => {
                evp_err(reason::EVP_INVALID_OPERATION);
                0
            }
        }
    }

    /// The `ivlen` (= `aead-ivlen`) context parameter.
    fn set_ivlen(&mut self, len: usize) -> i32 {
        match self.algctx.as_mut() {
            Some(ProvCtx::Ocb(c)) => {
                // aes_ocb_set_ctx_params: out of range is refused silently.
                if !(1..=15).contains(&len) {
                    return 0;
                }
                if c.ivlen != len {
                    c.ivlen = len;
                    c.iv_state = IvState::Uninitialised;
                }
                1
            }
            Some(ProvCtx::Gcm(c)) => {
                if len == 0 || len > modes::GCM_IV_MAX_SIZE {
                    prov_err(reason::PROV_INVALID_IV_LENGTH);
                    return 0;
                }
                if c.ivlen != len {
                    if c.iv_buffered || c.gcm.is_some() {
                        c.iv_finished = true;
                    }
                    c.ivlen = len;
                }
                1
            }
            Some(ProvCtx::Ccm(c)) => {
                // ossl_ccm_set_ctx_params: L = 15 - the nonce length.
                let l = 15usize.wrapping_sub(len);
                if !(2..=8).contains(&l) {
                    prov_err(reason::PROV_INVALID_IV_LENGTH);
                    return 0;
                }
                if c.l != l {
                    c.l = l;
                    c.iv_set = false;
                }
                1
            }
            Some(ProvCtx::ChaCha(_)) if len != 16 => {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                0
            }
            Some(ProvCtx::ChaChaPoly(_)) if len != 12 => {
                prov_err(reason::PROV_INVALID_IV_LENGTH);
                0
            }
            // The generic and NULL contexts ignore the parameter.
            Some(_) => 1,
            None => 0,
        }
    }

    /// The `tag` context parameter; `tag` is `None` for a length only.
    fn set_tag(&mut self, len: usize, tag: Option<&[u8]>) -> i32 {
        match self.algctx.as_mut() {
            Some(ProvCtx::Gcm(c)) => {
                // OSSL_PARAM_get_octet_string into the 16-byte buffer.
                if len > 16 {
                    prov_err(reason::PROV_FAILED_TO_GET_PARAMETER);
                    return 0;
                }
                if len == 0 || c.enc {
                    prov_err(reason::PROV_INVALID_TAG);
                    return 0;
                }
                if let Some(t) = tag {
                    c.tag[..len].copy_from_slice(&t[..len]);
                }
                c.taglen = len;
                1
            }
            Some(ProvCtx::Ocb(c)) => {
                // aes_ocb_set_ctx_params: refusals raise nothing.
                if let Some(t) = tag {
                    if len != c.taglen || c.enc {
                        return 0;
                    }
                    c.tag[..len].copy_from_slice(&t[..len]);
                } else {
                    if len > 16 {
                        return 0;
                    }
                    c.taglen = len;
                }
                1
            }
            Some(ProvCtx::Siv(c)) => {
                // aes_siv_set_ctx_params: ignored when encrypting; the tag
                // is exactly SIV_LEN bytes.
                if c.enc {
                    return 1;
                }
                let Some(t) = tag.filter(|_| len == 16) else {
                    prov_err(reason::PROV_FAILED_TO_GET_PARAMETER);
                    return 0;
                };
                c.tag.copy_from_slice(&t[..16]);
                if let Some(s) = c.siv.as_mut() {
                    s.tag = c.tag;
                }
                1
            }
            Some(ProvCtx::Ccm(c)) => {
                if len & 1 != 0 || !(4..=16).contains(&len) {
                    prov_err(reason::PROV_INVALID_TAG_LENGTH);
                    return 0;
                }
                if let Some(t) = tag {
                    if c.enc {
                        prov_err(reason::PROV_TAG_NOT_NEEDED);
                        return 0;
                    }
                    c.tag[..len].copy_from_slice(&t[..len]);
                    c.tag_set = true;
                }
                c.m = len;
                1
            }
            Some(ProvCtx::ChaChaPoly(c)) => {
                if len == 0 || len > 16 {
                    prov_err(reason::PROV_INVALID_TAG_LENGTH);
                    return 0;
                }
                if let Some(t) = tag {
                    if c.enc {
                        prov_err(reason::PROV_TAG_NOT_NEEDED);
                        return 0;
                    }
                    c.tag[..len].copy_from_slice(&t[..len]);
                }
                c.tag_len = len;
                1
            }
            Some(_) => 1,
            None => 0,
        }
    }

    /// `EVP_CIPHER_CTX_ctrl(ctx, SET_TAG, len, tag)`.
    pub fn ctrl_set_tag(&mut self, t: i32, tag: &[u8]) -> i32 {
        if t != EVP_CTRL_AEAD_SET_TAG {
            return self.ctrl(t, 0);
        }
        self.set_tag(tag.len(), Some(tag))
    }

    /// `EVP_CIPHER_CTX_ctrl(ctx, GET_TAG, len, buf)`.
    pub fn ctrl_get_tag(&mut self, t: i32, len: i32) -> Option<Vec<u8>> {
        if t != EVP_CTRL_AEAD_GET_TAG {
            self.ctrl(t, len);
            return None;
        }
        let len = usize::try_from(len).unwrap_or(0);
        match self.algctx.as_mut() {
            Some(ProvCtx::Ocb(c)) => {
                // aes_ocb_get_ctx_params
                if !c.enc || len != c.taglen {
                    prov_err(reason::PROV_INVALID_TAG_LENGTH);
                    return None;
                }
                Some(c.tag[..len].to_vec())
            }
            Some(ProvCtx::Siv(c)) => {
                // aes_siv_get_ctx_params
                if !c.enc || len != 16 {
                    prov_err(reason::PROV_FAILED_TO_SET_PARAMETER);
                    return None;
                }
                Some(c.siv.as_ref().map_or(c.tag, |s| s.tag).to_vec())
            }
            Some(ProvCtx::Gcm(c)) => {
                if len == 0 || len > 16 || !c.enc || c.taglen == TAG_UNSET {
                    prov_err(reason::PROV_INVALID_TAG);
                    return None;
                }
                Some(c.tag[..len].to_vec())
            }
            Some(ProvCtx::Ccm(c)) => {
                if !c.enc || !c.tag_set {
                    prov_err(reason::PROV_TAG_NOT_SET);
                    return None;
                }
                // CRYPTO_ccm128_tag fails, raising nothing, unless the
                // length is M.
                let tag = c.ccm.as_ref()?.tag(len)?;
                c.tag_set = false;
                c.iv_set = false;
                c.len_set = false;
                Some(tag)
            }
            Some(ProvCtx::ChaChaPoly(c)) => {
                if !c.enc {
                    prov_err(reason::PROV_TAG_NOT_SET);
                    return None;
                }
                if len == 0 || len > 16 {
                    prov_err(reason::PROV_INVALID_TAG_LENGTH);
                    return None;
                }
                Some(c.tag[..len].to_vec())
            }
            // Generic contexts have no tag parameter to get: the buffer
            // comes back untouched.
            Some(_) => Some(vec![0; len]),
            None => None,
        }
    }

    /// `EVP_CIPHER_CTX_set_key_length`: of the ciphers ported here only
    /// `ChaCha20`, OCB, CBC-HMAC, XTS and SIV list the key length as
    /// settable, and they take only their own. `ChaCha20`, OCB and
    /// CBC-HMAC raise an error; the others refuse silently.
    pub fn set_key_length(&mut self, len: i32) -> bool {
        let current = self.algctx.as_ref().map_or(0, ProvCtx::keylen);
        if usize::try_from(len).is_ok_and(|l| l == current) {
            return true;
        }
        match self.algctx {
            Some(ProvCtx::ChaCha(_) | ProvCtx::Ocb(_) | ProvCtx::CbcHmac(_)) => {
                prov_err(reason::PROV_INVALID_KEY_LENGTH);
                return false;
            }
            Some(ProvCtx::Xts(_) | ProvCtx::Siv(_)) => return false,
            _ => {}
        }
        evp_err(reason::EVP_INVALID_KEY_LENGTH);
        false
    }

    /// `EVP_CIPHER_CTX_set_padding`.
    pub fn set_padding(&mut self, pad: bool) {
        self.no_padding = !pad;
        if let Some(ProvCtx::Generic(c)) = self.algctx.as_mut() {
            c.pad = pad;
        }
    }

    /// `EVP_CipherUpdate(ctx, NULL, &i, NULL, len)`: only CCM uses it.
    pub fn update_len_only(&mut self, len: usize) -> bool {
        match self.algctx.as_mut() {
            Some(ProvCtx::Ccm(c)) => {
                let ok = c.cipher(None, len, None);
                if !ok {
                    prov_err(reason::PROV_CIPHER_OPERATION_FAILED);
                }
                ok
            }
            _ => true,
        }
    }

    /// `EVP_CipherUpdate(ctx, NULL, &i, aad, len)`.
    pub fn update_aad(&mut self, aad: &[u8]) -> bool {
        match self.algctx.as_mut() {
            Some(ProvCtx::Gcm(c)) => c.update(aad, None),
            Some(ProvCtx::Ccm(c)) => {
                let ok = c.cipher(Some(aad), aad.len(), None);
                if !ok {
                    prov_err(reason::PROV_CIPHER_OPERATION_FAILED);
                }
                ok
            }
            Some(ProvCtx::ChaChaPoly(c)) => aad.is_empty() || c.cipher(Some(aad), None),
            Some(ProvCtx::Ocb(c)) => c.update(aad, None),
            // aes_siv_cipher with no output: even empty AAD is a component.
            Some(ProvCtx::Siv(c)) => c.siv.as_mut().is_some_and(|s| {
                s.aad(aad);
                true
            }),
            // The generic block update has no NULL-output form: it would
            // cipher into NULL. Stream modes and NULL ignore empty input.
            Some(_) => aad.is_empty(),
            None => {
                evp_err(reason::EVP_NO_CIPHER_SET);
                false
            }
        }
    }

    /// `EVP_CipherUpdate` into a fresh buffer.
    pub fn update(&mut self, input: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(input.len() + 16);
        let ok = match self.algctx.as_mut() {
            Some(ProvCtx::Generic(c)) => c.update(input, &mut out),
            Some(ProvCtx::Gcm(c)) => c.update(input, Some(&mut out)),
            Some(ProvCtx::Ccm(c)) => {
                let ok = c.cipher(Some(input), input.len(), Some(&mut out));
                if !ok {
                    prov_err(reason::PROV_CIPHER_OPERATION_FAILED);
                }
                ok
            }
            Some(ProvCtx::ChaCha(c)) => {
                // ossl_cipher_generic_stream_update
                if let Some(key) = c.key {
                    let mut buf = input.to_vec();
                    modes::chacha20_xor(&key, &mut c.counter, &mut buf);
                    out.extend_from_slice(&buf);
                    true
                } else {
                    prov_err(reason::PROV_NO_KEY_SET);
                    false
                }
            }
            Some(ProvCtx::ChaChaPoly(c)) => {
                input.is_empty() || c.cipher(Some(input), Some(&mut out))
            }
            Some(ProvCtx::Wrap(c)) => c.cipher(input, &mut out),
            Some(ProvCtx::Xts(c)) => c.cipher(input, &mut out),
            Some(ProvCtx::Siv(c)) => c.cipher(input, &mut out),
            Some(ProvCtx::Ocb(c)) => c.update(input, Some(&mut out)),
            Some(ProvCtx::CbcHmac(c)) => c.cipher(input, &mut out),
            Some(ProvCtx::Tdes3Wrap(c)) => c.update(input, &mut out),
            Some(ProvCtx::Null { .. }) => {
                out.extend_from_slice(input);
                true
            }
            None => {
                evp_err(reason::EVP_NO_CIPHER_SET);
                false
            }
        };
        ok.then_some(out)
    }

    /// `EVP_EncryptFinal_ex` / `EVP_DecryptFinal_ex`, appending to `out`.
    pub fn finalize(&mut self, enc: bool, out: &mut Vec<u8>) -> bool {
        if enc != self.encrypt {
            evp_err(reason::EVP_INVALID_OPERATION);
            return false;
        }
        match self.algctx.as_mut() {
            Some(ProvCtx::Generic(c)) => c.finalize(out),
            Some(ProvCtx::Gcm(c)) => c.finalize(),
            // ossl_ccm_stream_final with no input finishes nothing.
            Some(ProvCtx::Ccm(c)) => c.ccm.is_some(),
            Some(ProvCtx::ChaCha(c)) => {
                if c.key.is_none() {
                    prov_err(reason::PROV_NO_KEY_SET);
                }
                c.key.is_some()
            }
            Some(ProvCtx::ChaChaPoly(c)) => c.cipher(None, None),
            Some(ProvCtx::Ocb(c)) => c.finalize(out),
            // ossl_cipher_generic_stream_final
            Some(ProvCtx::CbcHmac(c)) => {
                if c.cipher.is_none() {
                    prov_err(reason::PROV_NO_KEY_SET);
                }
                c.cipher.is_some()
            }
            Some(ProvCtx::Tdes3Wrap(c)) => {
                if c.cipher.is_none() {
                    prov_err(reason::PROV_NO_KEY_SET);
                }
                c.cipher.is_some()
            }
            // siv_stream_final: a message must have gone through.
            Some(ProvCtx::Siv(c)) => c.siv.as_ref().is_some_and(|s| s.final_ret == 0),
            // aes_wrap_final and aes_xts_stream_final: no output.
            Some(ProvCtx::Wrap(_) | ProvCtx::Xts(_) | ProvCtx::Null { .. }) => true,
            None => {
                evp_err(reason::EVP_NO_CIPHER_SET);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests;
