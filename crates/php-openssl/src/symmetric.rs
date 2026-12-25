// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Symmetric ciphers, digests, PBKDF2, randomness and algorithm listings.

use crate::constants::{OPENSSL_DONT_ZERO_PAD_KEY, OPENSSL_RAW_DATA, OPENSSL_ZERO_PADDING};
use crate::error::{PhpResult, Throw};
use crate::evp;
use crate::ffi::{self, cipher_mode};
use crate::util::{base64_decode, base64_encode, bin2hex};
use crate::value::{PhpArray, PhpValue};
use crate::OpenSsl;

/// The `EVP_CIPHER` calls PHP makes, on libcrypto ([`ffi::Cipher`]) or on
/// the Rust ciphers ([`evp::Cipher`]).
trait EvpCipher {
    fn iv_length(&self) -> i32;
    fn key_length(&self) -> i32;
    fn block_size(&self) -> i32;
    fn mode(&self) -> i32;
    fn nid(&self) -> i32;
}

impl EvpCipher for ffi::Cipher {
    fn iv_length(&self) -> i32 {
        ffi::Cipher::iv_length(self)
    }
    fn key_length(&self) -> i32 {
        ffi::Cipher::key_length(self)
    }
    fn block_size(&self) -> i32 {
        ffi::Cipher::block_size(self)
    }
    fn mode(&self) -> i32 {
        ffi::Cipher::mode(self)
    }
    fn nid(&self) -> i32 {
        ffi::Cipher::nid(self)
    }
}

impl EvpCipher for evp::Cipher {
    fn iv_length(&self) -> i32 {
        evp::Cipher::iv_length(*self)
    }
    fn key_length(&self) -> i32 {
        evp::Cipher::key_length(*self)
    }
    fn block_size(&self) -> i32 {
        evp::Cipher::block_size(*self)
    }
    fn mode(&self) -> i32 {
        evp::Cipher::mode(*self)
    }
    fn nid(&self) -> i32 {
        evp::Cipher::nid(*self)
    }
}

/// The `EVP_CIPHER_CTX` calls PHP makes, on either backend.
trait EvpCtx {
    type Cipher: EvpCipher;
    fn init(
        &mut self,
        cipher: Option<&Self::Cipher>,
        key: Option<&[u8]>,
        iv: Option<&[u8]>,
        enc: bool,
    ) -> bool;
    fn ctrl(&mut self, t: i32, arg: i32) -> i32;
    fn ctrl_set_tag(&mut self, t: i32, tag: &[u8]) -> i32;
    fn ctrl_get_tag(&mut self, t: i32, len: i32) -> Option<Vec<u8>>;
    fn set_key_length(&mut self, len: i32) -> bool;
    fn set_padding(&mut self, pad: bool);
    fn update_len_only(&mut self, len: usize) -> bool;
    fn update_aad(&mut self, aad: &[u8]) -> bool;
    fn update(&mut self, input: &[u8], out_cap: usize) -> Option<Vec<u8>>;
    fn finalize(&mut self, enc: bool, out: &mut Vec<u8>) -> bool;
}

impl EvpCtx for ffi::CipherCtx {
    type Cipher = ffi::Cipher;
    fn init(
        &mut self,
        cipher: Option<&ffi::Cipher>,
        key: Option<&[u8]>,
        iv: Option<&[u8]>,
        enc: bool,
    ) -> bool {
        ffi::CipherCtx::init(self, cipher, key, iv, i32::from(enc))
    }
    fn ctrl(&mut self, t: i32, arg: i32) -> i32 {
        ffi::CipherCtx::ctrl(self, t, arg)
    }
    fn ctrl_set_tag(&mut self, t: i32, tag: &[u8]) -> i32 {
        ffi::CipherCtx::ctrl_set_tag(self, t, tag)
    }
    fn ctrl_get_tag(&mut self, t: i32, len: i32) -> Option<Vec<u8>> {
        ffi::CipherCtx::ctrl_get_tag(self, t, len)
    }
    fn set_key_length(&mut self, len: i32) -> bool {
        ffi::CipherCtx::set_key_length(self, len)
    }
    fn set_padding(&mut self, pad: bool) {
        ffi::CipherCtx::set_padding(self, pad);
    }
    fn update_len_only(&mut self, len: usize) -> bool {
        ffi::CipherCtx::update_len_only(self, len)
    }
    fn update_aad(&mut self, aad: &[u8]) -> bool {
        ffi::CipherCtx::update_aad(self, aad)
    }
    fn update(&mut self, input: &[u8], out_cap: usize) -> Option<Vec<u8>> {
        ffi::CipherCtx::update(self, input, out_cap)
    }
    fn finalize(&mut self, enc: bool, out: &mut Vec<u8>) -> bool {
        ffi::CipherCtx::finalize(self, enc, out)
    }
}

impl EvpCtx for evp::CipherCtx {
    type Cipher = evp::Cipher;
    fn init(
        &mut self,
        cipher: Option<&evp::Cipher>,
        key: Option<&[u8]>,
        iv: Option<&[u8]>,
        enc: bool,
    ) -> bool {
        evp::CipherCtx::init(self, cipher.copied(), key, iv, enc)
    }
    fn ctrl(&mut self, t: i32, arg: i32) -> i32 {
        evp::CipherCtx::ctrl(self, t, arg)
    }
    fn ctrl_set_tag(&mut self, t: i32, tag: &[u8]) -> i32 {
        evp::CipherCtx::ctrl_set_tag(self, t, tag)
    }
    fn ctrl_get_tag(&mut self, t: i32, len: i32) -> Option<Vec<u8>> {
        evp::CipherCtx::ctrl_get_tag(self, t, len)
    }
    fn set_key_length(&mut self, len: i32) -> bool {
        evp::CipherCtx::set_key_length(self, len)
    }
    fn set_padding(&mut self, pad: bool) {
        evp::CipherCtx::set_padding(self, pad);
    }
    fn update_len_only(&mut self, len: usize) -> bool {
        evp::CipherCtx::update_len_only(self, len)
    }
    fn update_aad(&mut self, aad: &[u8]) -> bool {
        evp::CipherCtx::update_aad(self, aad)
    }
    fn update(&mut self, input: &[u8], _out_cap: usize) -> Option<Vec<u8>> {
        evp::CipherCtx::update(self, input)
    }
    fn finalize(&mut self, enc: bool, out: &mut Vec<u8>) -> bool {
        evp::CipherCtx::finalize(self, enc, out)
    }
}

/// `struct php_openssl_cipher_mode`.
#[allow(clippy::struct_excessive_bools)] // mirrors the C struct
#[derive(Debug, Clone, Copy, Default)]
struct CipherMode {
    is_aead: bool,
    is_single_run_aead: bool,
    set_tag_length_always: bool,
    set_tag_length_when_encrypting: bool,
    aad_supports_vector: bool,
}

impl CipherMode {
    /// `php_openssl_load_cipher_mode`.
    fn load(cipher: &impl EvpCipher) -> Self {
        let mode = cipher.mode();
        let mut m = CipherMode::default();
        match mode {
            cipher_mode::GCM | cipher_mode::CCM | cipher_mode::SIV | cipher_mode::OCB => {
                m.set_tag_length_always = mode == cipher_mode::OCB;
                m.is_aead = true;
                m.set_tag_length_when_encrypting = mode == cipher_mode::CCM;
                m.is_single_run_aead = mode == cipher_mode::CCM;
                m.aad_supports_vector = mode == cipher_mode::SIV;
            }
            _ => {
                if cipher.nid() == ffi::NID_CHACHA20_POLY1305 {
                    m.is_aead = true;
                }
            }
        }
        m
    }
}

/// The by-reference `$tag` result of `openssl_encrypt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagOut {
    /// `$tag` untouched (not passed, or the call failed).
    Untouched,
    /// `$tag = null` (non-AEAD cipher).
    Null,
    /// The authentication tag.
    Tag(Vec<u8>),
}

/// Result of [`OpenSsl::encrypt`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Encrypted {
    /// Ciphertext (base64 unless `OPENSSL_RAW_DATA`).
    pub data: Vec<u8>,
    /// What to assign to `$tag`.
    pub tag: TagOut,
}

/// Arguments of `openssl_encrypt`.
#[derive(Debug, Clone, Copy)]
pub struct EncryptArgs<'a> {
    /// `$data`.
    pub data: &'a [u8],
    /// `$cipher_algo`.
    pub method: &'a [u8],
    /// `$passphrase` (the key).
    pub passphrase: &'a [u8],
    /// `$options`.
    pub options: i64,
    /// `$iv`.
    pub iv: &'a [u8],
    /// Whether `$tag` was passed (argument count ≥ 6).
    pub tag_requested: bool,
    /// `$aad` (`None` = PHP `null`).
    pub aad: Option<&'a [u8]>,
    /// `$tag_length`.
    pub tag_length: i64,
}

/// Arguments of `openssl_decrypt`.
#[derive(Debug, Clone, Copy)]
pub struct DecryptArgs<'a> {
    /// `$data`.
    pub data: &'a [u8],
    /// `$cipher_algo`.
    pub method: &'a [u8],
    /// `$passphrase`.
    pub passphrase: &'a [u8],
    /// `$options`.
    pub options: i64,
    /// `$iv`.
    pub iv: &'a [u8],
    /// `$tag` (`None` = null).
    pub tag: Option<&'a [u8]>,
    /// `$aad` (`None` = null).
    pub aad: Option<&'a [u8]>,
}

impl OpenSsl {
    /// `php_openssl_validate_iv`; returns the IV to use.
    fn validate_iv(
        &mut self,
        iv: &[u8],
        required: usize,
        ctx: &mut impl EvpCtx,
        mode: CipherMode,
    ) -> Option<Vec<u8>> {
        if mode.is_aead {
            if ctx.ctrl(
                ffi::EVP_CTRL_AEAD_SET_IVLEN,
                i32::try_from(iv.len()).unwrap_or(i32::MAX),
            ) <= 0
            {
                self.warn("Setting of IV length for AEAD mode failed");
                return None;
            }
            return Some(iv.to_vec());
        }
        if iv.len() == required {
            return Some(iv.to_vec());
        }
        let mut out = vec![0u8; required];
        if iv.is_empty() {
            return Some(out);
        }
        if iv.len() < required {
            self.warn(format!(
                "IV passed is only {} bytes long, cipher expects an IV of precisely {} bytes, padding with \\0",
                iv.len(),
                required
            ));
            out[..iv.len()].copy_from_slice(iv);
            return Some(out);
        }
        self.warn(format!(
            "IV passed is {} bytes long which is longer than the {} expected by selected cipher, truncating",
            iv.len(),
            required
        ));
        out.copy_from_slice(&iv[..required]);
        Some(out)
    }

    /// `php_openssl_cipher_init`.
    #[allow(clippy::too_many_arguments)]
    fn cipher_init<X: EvpCtx>(
        &mut self,
        cipher: &X::Cipher,
        ctx: &mut X,
        mode: CipherMode,
        password: &[u8],
        iv: &[u8],
        tag: Option<&[u8]>,
        tag_len: i32,
        options: i64,
        enc: bool,
    ) -> bool {
        let max_iv_len = usize::try_from(cipher.iv_length()).unwrap_or(0);
        if enc && iv.is_empty() && max_iv_len > 0 && !mode.is_aead {
            self.warn("Using an empty Initialization Vector (iv) is potentially insecure and not recommended");
        }
        if !ctx.init(Some(cipher), None, None, enc) {
            self.store_errors();
            return false;
        }
        let Some(iv) = self.validate_iv(iv, max_iv_len, ctx, mode) else {
            return false;
        };
        if (mode.set_tag_length_always || (enc && mode.set_tag_length_when_encrypting))
            && ctx.ctrl(ffi::EVP_CTRL_AEAD_SET_TAG, tag_len) <= 0
        {
            self.warn("Setting tag length for AEAD cipher failed");
            return false;
        }
        if !enc {
            if let Some(t) = tag.filter(|t| !t.is_empty()) {
                if !mode.is_aead {
                    self.warn(
                        "The tag cannot be used because the cipher algorithm does not support AEAD",
                    );
                } else if ctx.ctrl_set_tag(ffi::EVP_CTRL_AEAD_SET_TAG, t) <= 0 {
                    self.warn("Setting tag for AEAD cipher decryption failed");
                    return false;
                }
            }
        }
        let key_len = usize::try_from(cipher.key_length()).unwrap_or(0);
        let key: Vec<u8> = if key_len > password.len() {
            if options & OPENSSL_DONT_ZERO_PAD_KEY != 0
                && !ctx.set_key_length(i32::try_from(password.len()).unwrap_or(i32::MAX))
            {
                self.store_errors();
                self.warn("Key length cannot be set for the cipher algorithm");
                return false;
            }
            let mut k = vec![0u8; key_len];
            k[..password.len()].copy_from_slice(password);
            k
        } else {
            if password.len() > key_len
                && !ctx.set_key_length(i32::try_from(password.len()).unwrap_or(i32::MAX))
            {
                self.store_errors();
            }
            password.to_vec()
        };
        // OpenSSL may read up to its (possibly adjusted) key/IV length;
        // pad generously so short inputs never cause out-of-bounds reads.
        let mut key_buf = key;
        key_buf.resize(key_buf.len().max(key_len).max(64), 0);
        let mut iv_buf = iv;
        iv_buf.resize(iv_buf.len().max(64), 0);
        if !ctx.init(None, Some(&key_buf), Some(&iv_buf), enc) {
            self.store_errors();
            return false;
        }
        if options & OPENSSL_ZERO_PADDING != 0 {
            ctx.set_padding(false);
        }
        true
    }

    /// `php_openssl_cipher_update`.
    fn cipher_update<X: EvpCtx>(
        &mut self,
        cipher: &X::Cipher,
        ctx: &mut X,
        mode: CipherMode,
        data: &[u8],
        aad: Option<&[u8]>,
    ) -> Option<Vec<u8>> {
        let aad = if !mode.aad_supports_vector && aad.is_none() {
            Some(&b""[..])
        } else {
            aad
        };
        if mode.is_single_run_aead && !ctx.update_len_only(data.len()) {
            self.store_errors();
            self.warn("Setting of data length failed");
            return None;
        }
        if mode.is_aead {
            if let Some(a) = aad {
                if !ctx.update_aad(a) {
                    self.store_errors();
                    self.warn("Setting of additional application data failed");
                    return None;
                }
            }
        }
        let block = usize::try_from(cipher.block_size()).unwrap_or(0);
        let mut cap = data.len() + block;
        if cipher.mode() == cipher_mode::WRAP {
            cap += block;
        }
        let out = ctx.update(data, cap + 64);
        if out.is_none() {
            self.store_errors();
        }
        out
    }

    /// `openssl_encrypt()`. `Ok(None)` = `false`.
    pub fn encrypt(&mut self, a: &EncryptArgs<'_>) -> PhpResult<Option<Encrypted>> {
        let tag_len = i32::try_from(a.tag_length)
            .map_err(|_| Throw::ValueError("tag_len is too long".into()))?;
        if evp::Cipher::handles(a.method) {
            let Some(cipher) = evp::Cipher::by_name(a.method) else {
                self.warn("Unknown cipher algorithm");
                return Ok(None);
            };
            return Ok(self.encrypt_with(&cipher, &mut evp::CipherCtx::new(), a, tag_len));
        }
        let Some(cipher) = ffi::cipher_by_name(a.method) else {
            self.warn("Unknown cipher algorithm");
            return Ok(None);
        };
        let Some(mut ctx) = ffi::CipherCtx::new() else {
            self.warn("Failed to create cipher context");
            return Ok(None);
        };
        Ok(self.encrypt_with(&cipher, &mut ctx, a, tag_len))
    }

    /// `openssl_encrypt()` once the cipher and context exist.
    fn encrypt_with<X: EvpCtx>(
        &mut self,
        cipher: &X::Cipher,
        ctx: &mut X,
        a: &EncryptArgs<'_>,
        tag_len: i32,
    ) -> Option<Encrypted> {
        let mode = CipherMode::load(cipher);
        if !self.cipher_init(
            cipher,
            ctx,
            mode,
            a.passphrase,
            a.iv,
            None,
            tag_len,
            a.options,
            true,
        ) {
            return None;
        }
        let mut out = self.cipher_update(cipher, ctx, mode, a.data, a.aad)?;
        if !ctx.finalize(true, &mut out) {
            self.store_errors();
            return None;
        }
        let data = if a.options & OPENSSL_RAW_DATA != 0 {
            out
        } else {
            base64_encode(&out)
        };
        let tag = if mode.is_aead && a.tag_requested {
            if let Some(t) = ctx.ctrl_get_tag(ffi::EVP_CTRL_AEAD_GET_TAG, tag_len) {
                TagOut::Tag(t)
            } else {
                self.warn("Retrieving verification tag failed");
                return None;
            }
        } else if a.tag_requested {
            TagOut::Null
        } else if mode.is_aead {
            self.warn("A tag should be provided when using AEAD mode");
            return None;
        } else {
            TagOut::Untouched
        };
        Some(Encrypted { data, tag })
    }

    /// `openssl_decrypt()`. `Ok(None)` = `false`.
    pub fn decrypt(&mut self, a: &DecryptArgs<'_>) -> PhpResult<Option<Vec<u8>>> {
        if a.method.is_empty() {
            return Err(Throw::ArgumentMustNotBeEmpty { arg: 2 });
        }
        let tag_len = a
            .tag
            .map_or(0, |t| i32::try_from(t.len()).unwrap_or(i32::MAX));
        if evp::Cipher::handles(a.method) {
            let Some(cipher) = evp::Cipher::by_name(a.method) else {
                self.warn("Unknown cipher algorithm");
                return Ok(None);
            };
            return Ok(self.decrypt_with(&cipher, &mut evp::CipherCtx::new(), a, tag_len));
        }
        let Some(cipher) = ffi::cipher_by_name(a.method) else {
            self.warn("Unknown cipher algorithm");
            return Ok(None);
        };
        let Some(mut ctx) = ffi::CipherCtx::new() else {
            self.warn("Failed to create cipher context");
            return Ok(None);
        };
        Ok(self.decrypt_with(&cipher, &mut ctx, a, tag_len))
    }

    /// `openssl_decrypt()` once the cipher and context exist.
    fn decrypt_with<X: EvpCtx>(
        &mut self,
        cipher: &X::Cipher,
        ctx: &mut X,
        a: &DecryptArgs<'_>,
        tag_len: i32,
    ) -> Option<Vec<u8>> {
        let mode = CipherMode::load(cipher);
        let decoded;
        let data = if a.options & OPENSSL_RAW_DATA == 0 {
            decoded = base64_decode(a.data);
            &decoded[..]
        } else {
            a.data
        };
        if !self.cipher_init(
            cipher,
            ctx,
            mode,
            a.passphrase,
            a.iv,
            a.tag,
            tag_len,
            a.options,
            false,
        ) {
            return None;
        }
        let mut out = self.cipher_update(cipher, ctx, mode, data, a.aad)?;
        if mode.is_single_run_aead || ctx.finalize(false, &mut out) {
            Some(out)
        } else {
            self.store_errors();
            None
        }
    }

    /// `openssl_cipher_iv_length()`.
    pub fn cipher_iv_length(&mut self, method: &[u8]) -> PhpResult<Option<i64>> {
        if method.is_empty() {
            return Err(Throw::ArgumentMustNotBeEmpty { arg: 1 });
        }
        if evp::Cipher::handles(method) {
            let Some(c) = evp::Cipher::by_name(method) else {
                self.warn("Unknown cipher algorithm");
                return Ok(None);
            };
            return Ok(Some(i64::from(c.iv_length())));
        }
        let Some(c) = ffi::cipher_by_name(method) else {
            self.warn("Unknown cipher algorithm");
            return Ok(None);
        };
        Ok(Some(i64::from(c.iv_length())))
    }

    /// `openssl_cipher_key_length()`.
    pub fn cipher_key_length(&mut self, method: &[u8]) -> PhpResult<Option<i64>> {
        if method.is_empty() {
            return Err(Throw::ArgumentMustNotBeEmpty { arg: 1 });
        }
        if evp::Cipher::handles(method) {
            let Some(c) = evp::Cipher::by_name(method) else {
                self.warn("Unknown cipher algorithm");
                return Ok(None);
            };
            return Ok(Some(i64::from(c.key_length())));
        }
        let Some(c) = ffi::cipher_by_name(method) else {
            self.warn("Unknown cipher algorithm");
            return Ok(None);
        };
        Ok(Some(i64::from(c.key_length())))
    }

    /// `openssl_random_pseudo_bytes()`; the bool is `$strong_result`.
    pub fn random_pseudo_bytes(&mut self, length: i64) -> PhpResult<(Vec<u8>, bool)> {
        if length <= 0 {
            return Err(Throw::ArgumentValueError {
                arg: 1,
                message: "must be greater than 0".into(),
            });
        }
        if length > i64::from(i32::MAX) {
            return Err(Throw::ArgumentValueError {
                arg: 1,
                message: format!("must be less than or equal to {}", i32::MAX),
            });
        }
        // RAND_bytes is a DRBG seeded from getrandom(2); the bytes come
        // from getrandom(2) directly here.
        let mut b = vec![0u8; usize::try_from(length).unwrap_or(0)];
        if getrandom::fill(&mut b).is_ok() {
            Ok((b, true))
        } else {
            self.store_errors();
            Err(Throw::Exception("Error reading from source device".into()))
        }
    }

    /// `openssl_pbkdf2()`. `Ok(None)` = `false`.
    pub fn pbkdf2(
        &mut self,
        password: &[u8],
        salt: &[u8],
        key_length: i64,
        iterations: i64,
        digest_algo: &[u8],
    ) -> PhpResult<Option<Vec<u8>>> {
        let too_long = |arg: u32, name: &str| Throw::ArgumentValueError {
            arg,
            message: format!("{name} is too long"),
        };
        if i32::try_from(password.len()).is_err() {
            return Err(too_long(1, "password"));
        }
        if i32::try_from(salt.len()).is_err() {
            return Err(too_long(2, "salt"));
        }
        let key_length_i = i32::try_from(key_length).map_err(|_| too_long(3, "key"))?;
        let iterations = i32::try_from(iterations).map_err(|_| too_long(4, "iterations"))?;
        if key_length_i <= 0 {
            return Err(Throw::ArgumentValueError {
                arg: 3,
                message: "must be greater than 0".into(),
            });
        }
        let md = if digest_algo.is_empty() {
            evp::digest::Md::by_name(b"SHA1")
        } else {
            evp::digest::Md::by_name(digest_algo)
        };
        let Some(md) = md else {
            self.warn("Unknown digest algorithm");
            return Ok(None);
        };
        let out = md.pbkdf2(
            password,
            salt,
            iterations,
            usize::try_from(key_length_i).unwrap_or(0),
        );
        if out.is_none() {
            self.store_errors();
        }
        Ok(out)
    }

    /// `openssl_digest()`. `Ok(None)` = `false`.
    pub fn digest(&mut self, data: &[u8], digest_algo: &[u8], binary: bool) -> Option<Vec<u8>> {
        let Some(md) = evp::digest::Md::by_name(digest_algo) else {
            self.warn("Unknown digest algorithm");
            return None;
        };
        if let Some(d) = md.digest(data) {
            Some(if binary { d } else { bin2hex(&d) })
        } else {
            self.store_errors();
            None
        }
    }

    /// `openssl_get_md_methods()`.
    pub fn get_md_methods(&mut self, aliases: bool) -> Vec<String> {
        evp::digest::md_names(aliases)
    }

    /// `openssl_get_cipher_methods()`: provided ciphers, lower-cased and
    /// sorted (`zend_hash_sort` with `string_compare_function`).
    pub fn get_cipher_methods(&mut self, aliases: bool) -> Vec<String> {
        let mut v = evp::provided_cipher_names(aliases);
        v.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        v
    }

    /// `openssl_get_curve_names()`.
    pub fn get_curve_names(&mut self) -> Vec<String> {
        ffi::builtin_curve_names()
    }

    /// `openssl_get_cert_locations()`.
    pub fn get_cert_locations(&mut self) -> PhpArray {
        let mut a = PhpArray::new();
        for (k, v) in ffi::default_cert_locations() {
            a.set(k, PhpValue::str(v));
        }
        a.set("ini_cafile", PhpValue::Str(self.ini_cafile.clone()));
        a.set("ini_capath", PhpValue::Str(self.ini_capath.clone()));
        a
    }
}

#[cfg(test)]
mod evp_oracle {
    //! The Rust ciphers of `evp` against libcrypto, over PHP's own call
    //! sequence: results, tags, warnings and queued errors must match.
    use super::*;

    fn bytes(n: usize, seed: usize) -> Vec<u8> {
        (0..n)
            .map(|i| u8::try_from((i * 31 + seed * 17 + 7) & 0xff).unwrap_or(0))
            .collect()
    }

    /// What one call leaves behind: its result, warnings and errors.
    fn outcome<T: std::fmt::Debug>(o: &mut OpenSsl, r: &T) -> String {
        use std::fmt::Write as _;
        let mut s = format!("{r:?}");
        for d in o.take_diagnostics() {
            let _ = write!(s, " W:{}", d.message);
        }
        while let Some(e) = o.error_string() {
            let _ = write!(s, " E:{e}");
        }
        s
    }

    /// `DES3-WRAP` wraps under a random IV, so only the length of its
    /// output can match; `rust_ciphers_match_libcrypto` checks the bytes
    /// by having libcrypto unwrap what Rust wrapped.
    fn random_output(method: &[u8]) -> bool {
        [
            &b"des3-wrap"[..],
            b"id-smime-alg-cms3deswrap",
            b"1.2.840.113549.1.9.16.3.6",
        ]
        .iter()
        .any(|n| method.eq_ignore_ascii_case(n))
    }

    fn encrypt_both(a: &EncryptArgs<'_>) -> (String, String) {
        let mask = |r: Option<Encrypted>| {
            r.map(|mut e| {
                if random_output(a.method) {
                    e.data = vec![0; e.data.len()];
                }
                e
            })
        };
        let mut o = OpenSsl::new();
        let tl = i32::try_from(a.tag_length).unwrap_or(16);
        let c = evp::Cipher::by_name(a.method).expect("rust cipher");
        let r = mask(o.encrypt_with(&c, &mut evp::CipherCtx::new(), a, tl));
        let rust = outcome(&mut o, &r);
        let c = ffi::cipher_by_name(a.method).expect("libcrypto cipher");
        let mut ctx = ffi::CipherCtx::new().expect("ctx");
        let r = mask(o.encrypt_with(&c, &mut ctx, a, tl));
        (rust, outcome(&mut o, &r))
    }

    fn decrypt_both(a: &DecryptArgs<'_>) -> (String, String) {
        let mut o = OpenSsl::new();
        let tl = a.tag.map_or(0, |t| i32::try_from(t.len()).unwrap_or(0));
        let c = evp::Cipher::by_name(a.method).expect("rust cipher");
        let r = o.decrypt_with(&c, &mut evp::CipherCtx::new(), a, tl);
        let rust = outcome(&mut o, &r);
        let c = ffi::cipher_by_name(a.method).expect("libcrypto cipher");
        let mut ctx = ffi::CipherCtx::new().expect("ctx");
        let r = o.decrypt_with(&c, &mut ctx, a, tl);
        (rust, outcome(&mut o, &r))
    }

    #[test]
    fn rust_ciphers_match_libcrypto() {
        let mut checked = 0;
        for name in evp::provided_cipher_names(true) {
            if !evp::Cipher::handles(name.as_bytes()) {
                continue;
            }
            let c = evp::Cipher::by_name(name.as_bytes()).expect("cipher");
            let (kl, ivl) = (
                usize::try_from(c.key_length()).unwrap_or(0),
                usize::try_from(c.iv_length()).unwrap_or(0),
            );
            for (dl, klen, ivlen, opt) in [
                (0, kl, ivl, 1),
                (1, kl, ivl, 1),
                (15, kl, ivl, 1),
                (16, kl, ivl, 1),
                (17, kl, ivl, 1),
                (33, kl, ivl, 1),
                (16, kl, ivl, 3),
                (17, kl, ivl, 3),
                (20, kl.saturating_sub(3), ivl, 1),
                (20, kl + 5, ivl, 1),
                (20, kl.saturating_sub(3), ivl, 5),
                (20, kl, ivl.saturating_sub(3), 1),
                (20, kl, ivl + 4, 1),
                (20, kl, 0, 1),
                (20, kl, ivl, 0),
            ] {
                let (data, key, iv) = (bytes(dl, 1), bytes(klen, 2), bytes(ivlen, 3));
                for tag_length in [16, 12, 4, 17] {
                    let e = EncryptArgs {
                        data: &data,
                        method: name.as_bytes(),
                        passphrase: &key,
                        options: opt,
                        iv: &iv,
                        tag_requested: true,
                        aad: Some(b"aad"),
                        tag_length,
                    };
                    let (rust, c) = encrypt_both(&e);
                    assert_eq!(
                        rust, c,
                        "encrypt {name} {dl} {klen} {ivlen} {opt} {tag_length}"
                    );
                    let mut o = OpenSsl::new();
                    let tl = i32::try_from(tag_length).unwrap_or(0);
                    let rc = evp::Cipher::by_name(name.as_bytes()).expect("cipher");
                    let enc = o.encrypt_with(&rc, &mut evp::CipherCtx::new(), &e, tl);
                    // Leave no error behind for the next case.
                    let _ = outcome(&mut o, &());
                    let Some(enc) = enc else {
                        continue;
                    };
                    let tag = match &enc.tag {
                        TagOut::Tag(t) => Some(t.clone()),
                        _ => None,
                    };
                    let mut bad = enc.data.clone();
                    if let Some(b) = bad.last_mut() {
                        *b ^= 0x55;
                    }
                    let short = &enc.data[..enc.data.len().saturating_sub(1)];
                    let mut bad_tag = tag.clone();
                    if let Some(b) = bad_tag.as_mut().and_then(|t| t.first_mut()) {
                        *b ^= 1;
                    }
                    for (ct, tg, aad) in [
                        (&enc.data[..], tag.as_deref(), Some(&b"aad"[..])),
                        (&bad[..], tag.as_deref(), Some(&b"aad"[..])),
                        (short, tag.as_deref(), Some(&b"aad"[..])),
                        (&enc.data[..], bad_tag.as_deref(), Some(&b"aad"[..])),
                        (&enc.data[..], tag.as_deref(), Some(&b"AAD"[..])),
                        (&enc.data[..], None, None),
                        (&enc.data[..], Some(&b"tagx"[..]), None),
                    ] {
                        let d = DecryptArgs {
                            data: ct,
                            method: name.as_bytes(),
                            passphrase: &key,
                            options: opt,
                            iv: &iv,
                            tag: tg,
                            aad,
                        };
                        let (rust, c) = decrypt_both(&d);
                        assert_eq!(rust, c, "decrypt {name} {dl} {klen} {ivlen} {opt}");
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked > 1000, "{checked}");
    }

    #[test]
    fn lengths_and_unknown_names_match_libcrypto() {
        let mut names = evp::provided_cipher_names(true);
        names.extend(
            [
                "AES128",
                "Aes-256-Gcm",
                "des3",
                "DES-EDE3",
                "bf-cbc",
                "rc4",
                "nonexistent",
                "aes-128-cbc\0x",
            ]
            .map(String::from),
        );
        for name in names {
            let n = name.as_bytes();
            if !evp::Cipher::handles(n) {
                continue;
            }
            let mut o = OpenSsl::new();
            let c = ffi::cipher_by_name(n).map(|c| (c.iv_length(), c.key_length()));
            let c = outcome(&mut o, &c);
            let rust = evp::Cipher::by_name(n).map(|c| (c.iv_length(), c.key_length()));
            assert_eq!(outcome(&mut o, &rust), c, "{name}");
        }
    }

    #[test]
    fn cipher_methods_match_libcrypto() {
        for aliases in [false, true] {
            let mut rust = evp::provided_cipher_names(aliases);
            let mut c = ffi::provided_cipher_names(aliases);
            rust.sort();
            c.sort();
            assert_eq!(rust, c);
        }
    }

    /// `openssl_digest()` as it ran on libcrypto.
    fn digest_libcrypto(o: &mut OpenSsl, data: &[u8], algo: &[u8]) -> Option<Vec<u8>> {
        let Some(md) = ffi::md_by_name(algo) else {
            o.warn("Unknown digest algorithm");
            return None;
        };
        let r = ffi::digest(&md, data);
        if r.is_none() {
            o.store_errors();
        }
        r
    }

    /// `openssl_pbkdf2()` as it ran on libcrypto, past the argument checks.
    fn pbkdf2_libcrypto(
        o: &mut OpenSsl,
        pass: &[u8],
        salt: &[u8],
        keylen: usize,
        iter: i32,
        algo: &[u8],
    ) -> Option<Vec<u8>> {
        let md = ffi::md_by_name(if algo.is_empty() { b"SHA1" } else { algo });
        let Some(md) = md else {
            o.warn("Unknown digest algorithm");
            return None;
        };
        let r = ffi::pbkdf2(pass, salt, iter, &md, keylen);
        if r.is_none() {
            o.store_errors();
        }
        r
    }

    /// Every digest name of both tables, case variants, and names that
    /// fail in each way.
    fn md_test_names() -> Vec<Vec<u8>> {
        let mut v: Vec<Vec<u8>> = Vec::new();
        for (n, _) in evp::digest::LEGACY {
            v.push(n.as_bytes().to_vec());
            v.push(n.to_ascii_uppercase().into_bytes());
        }
        for (_, names) in evp::digest::PROVIDED {
            for n in *names {
                v.push(n.as_bytes().to_vec());
                v.push(n.to_ascii_lowercase().into_bytes());
            }
        }
        for n in [
            &b""[..],
            b"nope",
            b"md2",
            b"mdc2",
            b"SHA512/224",
            b"sha256 ",
            b" sha256",
            b"sha256\0junk",
            b"sha\xff256",
            b"KECCAK-KMAC-512",
        ] {
            v.push(n.to_vec());
        }
        v
    }

    #[test]
    fn rust_digests_match_libcrypto() {
        let lens = [
            0usize, 1, 3, 55, 56, 63, 64, 65, 71, 72, 73, 103, 104, 105, 111, 112, 127, 128, 129,
            135, 136, 137, 143, 144, 145, 167, 168, 169, 300, 1000,
        ];
        for name in md_test_names() {
            for &len in &lens {
                let data = bytes(len, len);
                let mut o = OpenSsl::new();
                let r = o.digest(&data, &name, true);
                let rust = outcome(&mut o, &r);
                let r = digest_libcrypto(&mut o, &data, &name);
                let c = outcome(&mut o, &r);
                assert_eq!(rust, c, "{} len {len}", String::from_utf8_lossy(&name));
            }
        }
    }

    #[test]
    fn rust_pbkdf2_matches_libcrypto() {
        let cases: [(usize, usize, usize, i32); 9] = [
            (0, 0, 1, 1),
            (2, 4, 20, 3),
            (8, 16, 64, 2),
            (64, 8, 65, 2),
            (65, 8, 33, 1),
            (129, 70, 100, 2),
            (145, 3, 7, 4),
            (300, 1, 130, 2),
            (5, 5, 5, 0),
        ];
        for name in md_test_names() {
            for &(pl, sl, kl, it) in &cases {
                let (pass, salt) = (bytes(pl, 1), bytes(sl, 2));
                let mut o = OpenSsl::new();
                let r = o.pbkdf2(
                    &pass,
                    &salt,
                    i64::try_from(kl).unwrap_or(1),
                    i64::from(it),
                    &name,
                );
                let rust = outcome(&mut o, &r.ok().flatten());
                let r = pbkdf2_libcrypto(&mut o, &pass, &salt, kl, it, &name);
                let c = outcome(&mut o, &r);
                assert_eq!(
                    rust,
                    c,
                    "{} {pl}/{sl}/{kl}/{it}",
                    String::from_utf8_lossy(&name)
                );
            }
        }
        for it in [-1, i32::MIN] {
            let mut o = OpenSsl::new();
            let r = o.pbkdf2(b"p", b"s", 4, i64::from(it), b"sha256");
            let rust = outcome(&mut o, &r.ok().flatten());
            let r = pbkdf2_libcrypto(&mut o, b"p", b"s", 4, it, b"sha256");
            assert_eq!(rust, outcome(&mut o, &r), "iter {it}");
        }
    }

    #[test]
    fn md_methods_match_libcrypto() {
        for aliases in [false, true] {
            assert_eq!(
                evp::digest::md_names(aliases),
                ffi::md_names(aliases),
                "aliases {aliases}"
            );
        }
    }
}
