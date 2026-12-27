// Derived from OpenSSL 3.0.13 crypto/pkcs7/pk7_smime.c (PKCS7_encrypt_ex,
// PKCS7_decrypt, PKCS7_final), crypto/pkcs7/pk7_lib.c (PKCS7_set_cipher,
// PKCS7_add_recipient, PKCS7_RECIP_INFO_set), crypto/pkcs7/pk7_doit.c
// (PKCS7_dataInit, PKCS7_dataDecode, PKCS7_dataFinal, pkcs7_encode_rinfo,
// pkcs7_decrypt_rinfo, pkcs7_cmp_ri), crypto/pkcs7/pk7_asn1.c,
// crypto/asn1/asn_mime.c (SMIME_write_ASN1_ex, asn1_output_data,
// B64_write_ASN1), crypto/asn1/bio_ndef.c, crypto/asn1/bio_asn1.c,
// crypto/evp/bio_enc.c, crypto/evp/evp_lib.c (EVP_CIPHER_get_type,
// EVP_CIPHER_get_asn1_iv, evp_cipher_asn1_to_param_ex),
// crypto/asn1/evp_asn1.c (ASN1_TYPE_get_octetstring) and crypto/bio/bf_buff.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Enveloped data: `PKCS7_encrypt` and `SMIME_write_PKCS7` of what it
//! made, and `PKCS7_decrypt` of what `SMIME_read_PKCS7` read.
//!
//! Recipients are RSA keys (`PKCS7_RECIP_INFO_set` refuses the others as
//! C does); the content cipher is a provided CBC cipher, or a legacy one
//! no loaded provider implements, which fails as it fails in C. With
//! `PKCS7_STREAM` the structure is written as `i2d_ASN1_bio_stream`
//! writes it: indefinite lengths, and one OCTET STRING for each piece the
//! cipher BIO passes on.

use crate::evp::{Cipher, CipherCtx};
use crate::pk::asn1::{tag, Reader, Tlv, Writer};
use crate::pk::{err, id, Key, Pkey};

use super::p7::LIB_PKCS7;
use super::smime::{self, flags, Source};
use super::{object_ok, spki, Cert, Int, Name};

/// `PKCS7_R_*` of encryption and decryption.
mod reason {
    pub const UNABLE_TO_FIND_MEM_BIO: u32 = 107;
    pub const UNSUPPORTED_CIPHER_TYPE: u32 = 111;
    pub const WRONG_CONTENT_TYPE: u32 = 113;
    pub const NO_RECIPIENT_MATCHES_CERTIFICATE: u32 = 115;
    pub const DECRYPT_ERROR: u32 = 119;
    pub const ERROR_ADDING_RECIPIENT: u32 = 120;
    pub const ERROR_SETTING_CIPHER: u32 = 121;
    pub const NO_CONTENT: u32 = 122;
    pub const PRIVATE_KEY_DOES_NOT_MATCH_CERTIFICATE: u32 = 127;
    pub const CIPHER_HAS_NO_OBJECT_IDENTIFIER: u32 = 144;
    pub const ENCRYPTION_NOT_SUPPORTED_FOR_THIS_KEY_TYPE: u32 = 150;
}

/// `ASN1_R_DATA_IS_WRONG`.
const ASN1_R_DATA_IS_WRONG: u32 = 109;
/// `EVP_R_CIPHER_PARAMETER_ERROR`.
const EVP_R_CIPHER_PARAMETER_ERROR: u32 = 122;

const NID_PKCS7_DATA: i32 = 21;
const NID_PKCS7_ENVELOPED: i32 = 23;
const NID_RSA_ENCRYPTION: i32 = 6;
const NID_RC2_CBC: i32 = 37;
const NID_RC2_40_CBC: i32 = 98;
const NID_RC2_64_CBC: i32 = 166;

/// `EVP_CIPH_CBC_MODE`.
const CBC_MODE: i32 = 2;

/// The writes the cipher BIO gets while streaming: `SMIME_crlf_copy`
/// writes through a buffer BIO of `DEFAULT_BUFFER_SIZE`, which passes on
/// each full buffer, and the cipher BIO encrypts up to `ENC_BLOCK_SIZE`
/// (as large) at a time.
const STREAM_CHUNK: usize = 4096;

fn oid(nid: i32) -> &'static [u8] {
    crate::obj::nid2der(nid).unwrap_or_default()
}

/// A SET OF as `i2d` writes it: the encodings sorted.
pub(super) fn set_of(w: &mut Writer, items: &[Vec<u8>]) {
    let mut v: Vec<&Vec<u8>> = items.iter().collect();
    v.sort();
    w.cons(tag::SET, |w| {
        for i in v {
            w.raw(i);
        }
    });
}

/// `EVP_CIPHER_get_type`: the NID whose OID the algorithm carries, the
/// variants of RC2, RC4 and the CFB modes sharing one (triple DES's CFB
/// taking single DES's, as in C); `NID_undef` for a cipher without an
/// OID.
pub(super) fn cipher_type(c: Cipher) -> i32 {
    match c.nid() {
        NID_RC2_CBC | NID_RC2_40_CBC | NID_RC2_64_CBC => NID_RC2_CBC,
        // rc4, rc4-40.
        5 | 97 => 5,
        // aes-128-cfb, -cfb1, -cfb8, and the same for 192 and 256 bits.
        421 | 650 | 653 => 421,
        425 | 651 | 654 => 425,
        429 | 652 | 655 => 429,
        // des-cfb, -cfb1, -cfb8; des-ede3-cfb, -cfb1, -cfb8.
        30 | 656 | 657 | 61 | 658 | 659 => 30,
        n if n != 0 && crate::obj::nid2der(n).is_some_and(|d| !d.is_empty()) => n,
        _ => 0,
    }
}

/// A recipient of `PKCS7_add_recipient`: its certificate's issuer name
/// (the encoding read) and serial number (INTEGER contents), and its key.
#[derive(Debug, Clone)]
pub struct Recipient {
    issuer: Vec<u8>,
    serial: Vec<u8>,
    key: Pkey,
}

/// The recipients of `certs`, their keys decoded as `X509_get0_pubkey`
/// decodes them; `None`, raising nothing, when one does not decode here.
#[must_use]
pub fn recipients(certs: &[&Cert]) -> Option<Vec<Recipient>> {
    let mark = err::set_mark();
    let keys: Option<Vec<Pkey>> = certs.iter().map(|c| Pkey::from_spki(&c.spki)).collect();
    err::pop_to_mark(mark);
    Some(
        certs
            .iter()
            .zip(keys?)
            .map(|(c, key)| Recipient {
                issuer: c.issuer.der.clone(),
                serial: c.serial_der.clone(),
                key,
            })
            .collect(),
    )
}

/// What `PKCS7_dataInit` sets up for enveloped data: the cipher keyed
/// with a fresh key and IV, the content-encryption algorithm, and the
/// recipient infos with that key encrypted to each.
struct Init {
    ctx: CipherCtx,
    alg: Vec<u8>,
    rinfos: Vec<Vec<u8>>,
}

impl Init {
    /// The content through the cipher BIO, flushed.
    fn encrypt(&mut self, content: &[u8]) -> Option<Vec<u8>> {
        let mut out = self.ctx.update(content)?;
        self.ctx.finalize(true, &mut out).then_some(out)
    }

    /// `i2d_PKCS7` once `PKCS7_dataFinal` has put the encrypted content
    /// in.
    fn encode(&self, content: &[u8]) -> Vec<u8> {
        let mut w = Writer::new();
        w.seq(|w| {
            w.oid(oid(NID_PKCS7_ENVELOPED)).cons(0xa0, |w| {
                w.seq(|w| {
                    w.tlv(tag::INTEGER, &[0]);
                    set_of(w, &self.rinfos);
                    w.seq(|w| {
                        w.oid(oid(NID_PKCS7_DATA)).raw(&self.alg);
                        w.tlv(0x80, content);
                    });
                });
            });
        });
        w.finish()
    }

    /// What `i2d_ASN1_bio_stream` writes: the `ndef_prefix` (the
    /// structure with indefinite lengths, up to the encrypted content's),
    /// an OCTET STRING for each piece the cipher BIO passed on, and the
    /// `ndef_suffix` of end-of-contents octets. `content_len` is the
    /// length of the content that went in, `bs` the block size.
    fn encode_stream(&self, encrypted: &[u8], content_len: usize, bs: usize) -> Vec<u8> {
        let mut b = vec![0x30, 0x80];
        let mut w = Writer::new();
        w.oid(oid(NID_PKCS7_ENVELOPED));
        b.extend(w.finish());
        b.extend_from_slice(&[0xa0, 0x80, 0x30, 0x80, tag::INTEGER, 1, 0]);
        let mut w = Writer::new();
        set_of(&mut w, &self.rinfos);
        b.extend(w.finish());
        b.extend_from_slice(&[0x30, 0x80]);
        let mut w = Writer::new();
        w.oid(oid(NID_PKCS7_DATA)).raw(&self.alg);
        b.extend(w.finish());
        b.extend_from_slice(&[0xa0, 0x80]);
        for piece in stream_pieces(encrypted, content_len, bs) {
            let mut w = Writer::new();
            w.octets(piece);
            b.extend(w.finish());
        }
        // The content's, the encrypted content info's, the envelope's,
        // the explicit tag's and the content info's.
        b.extend_from_slice(&[0; 10]);
        b
    }
}

/// What the cipher BIO writes on as the content streams through it: each
/// `EVP_CipherUpdate` of a write gives its whole blocks, and the flush
/// gives the last, padded one.
pub(super) fn stream_pieces(encrypted: &[u8], content_len: usize, bs: usize) -> Vec<&[u8]> {
    let mut v = Vec::new();
    let (mut fed, mut done) = (0, 0);
    let bs = bs.max(1);
    while fed < content_len {
        fed += STREAM_CHUNK.min(content_len - fed);
        let upto = (fed / bs * bs).min(encrypted.len());
        if upto > done {
            v.push(&encrypted[done..upto]);
            done = upto;
        }
    }
    if done < encrypted.len() {
        v.push(&encrypted[done..]);
    }
    v
}

/// An enveloped-data `PKCS7` as `PKCS7_encrypt` made it.
#[derive(Debug, Clone)]
pub struct Enveloped {
    recips: Vec<Recipient>,
    cipher: Cipher,
    /// The encoding once `PKCS7_final` has run (not under `PKCS7_STREAM`).
    der: Option<Vec<u8>>,
}

/// `PKCS7_encrypt(certs, in, cipher, flags)`, `content` being what
/// `SMIME_crlf_copy` made of `in` (`None` for `PKCS7_STREAM`, which
/// leaves the encryption to the output): the structure, or `None` with
/// the errors raised.
#[must_use]
pub fn encrypt(
    recips: Vec<Recipient>,
    cipher: Cipher,
    content: Option<&[u8]>,
) -> Option<Enveloped> {
    // PKCS7_set_cipher.
    if cipher_type(cipher) == 0 {
        err::raise(LIB_PKCS7, reason::CIPHER_HAS_NO_OBJECT_IDENTIFIER);
        err::raise(LIB_PKCS7, reason::ERROR_SETTING_CIPHER);
        return None;
    }
    // PKCS7_add_recipient: PKCS7_RECIP_INFO_set takes RSA keys; it gives
    // up on RSASSA-PSS ones raising nothing, and the ASN.1 methods of the
    // others refuse ASN1_PKEY_CTRL_PKCS7_ENCRYPT.
    for r in &recips {
        match r.key.id() {
            id::RSA => {}
            id::RSA_PSS => {
                err::raise(LIB_PKCS7, reason::ERROR_ADDING_RECIPIENT);
                return None;
            }
            _ => {
                err::raise(
                    LIB_PKCS7,
                    reason::ENCRYPTION_NOT_SUPPORTED_FOR_THIS_KEY_TYPE,
                );
                err::raise(LIB_PKCS7, reason::ERROR_ADDING_RECIPIENT);
                return None;
            }
        }
    }
    let mut p7 = Enveloped {
        recips,
        cipher,
        der: None,
    };
    let Some(content) = content else {
        return Some(p7);
    };
    // PKCS7_final.
    let Some(mut init) = p7.data_init() else {
        err::raise(LIB_PKCS7, err::R_MALLOC_FAILURE);
        return None;
    };
    let encrypted = init.encrypt(content)?;
    p7.der = Some(init.encode(&encrypted));
    Some(p7)
}

impl Enveloped {
    /// `PKCS7_dataInit`: a random IV and key, the key encrypted to each
    /// recipient (`EVP_PKEY_encrypt`, PKCS #1 v1.5 padding). `None` with
    /// the errors raised.
    fn data_init(&self) -> Option<Init> {
        let ivlen = usize::try_from(self.cipher.iv_length()).unwrap_or(0);
        let mut iv = vec![0u8; ivlen];
        if ivlen > 0 && getrandom::fill(&mut iv).is_err() {
            return None;
        }
        let mut ctx = CipherCtx::new();
        if !ctx.init(Some(self.cipher), None, None, true) {
            return None;
        }
        let key = ctx.rand_key()?;
        if !ctx.init(None, Some(&key), Some(&iv), true) {
            return None;
        }
        // EVP_CIPHER_param_to_asn1: the IV, as EVP_CIPHER_set_asn1_iv
        // writes it for the CBC ciphers.
        let mut alg = Writer::new();
        alg.seq(|a| {
            a.oid(oid(cipher_type(self.cipher)));
            if ivlen > 0 {
                a.octets(&iv);
            }
        });
        let mut rinfos = Vec::with_capacity(self.recips.len());
        for r in &self.recips {
            let Key::Rsa(k) = r.key.key() else {
                return None;
            };
            let ek = k.public_encrypt(&key, crate::pk::rsa::padding::PKCS1, None)?;
            let mut w = Writer::new();
            w.seq(|w| {
                w.tlv(tag::INTEGER, &[0]);
                w.seq(|w| {
                    w.raw(&r.issuer).tlv(tag::INTEGER, &r.serial);
                });
                w.seq(|w| {
                    w.oid(oid(NID_RSA_ENCRYPTION)).null();
                });
                w.octets(&ek);
            });
            rinfos.push(w.finish());
        }
        Some(Init {
            ctx,
            alg: alg.finish(),
            rinfos,
        })
    }

    /// `SMIME_write_PKCS7(out, p7, data, flags)`, appending to `out`:
    /// `data` reads the content again from its start (after
    /// `BIO_reset`). `false` once the errors are raised; what was
    /// written by then stays written.
    pub fn smime_write(
        &self,
        out: &mut Vec<u8>,
        flags: u32,
        data: impl FnOnce() -> Vec<u8>,
    ) -> bool {
        let w = flags ^ flags::OLDMIME;
        let smime_type = Some("enveloped-data");
        if w & flags::DETACHED != 0 {
            let Some(random) = smime::boundary_random() else {
                return false;
            };
            out.extend(smime::multipart_head(w, &[], &random));
            // asn1_output_data: ASN1_OP_DETACHED_PRE runs PKCS7_dataInit
            // again with the output as its BIO, so the encrypted content
            // goes straight out; PKCS7_dataFinal then finds no memory BIO
            // to take it from.
            let Some(mut init) = self.data_init() else {
                return false;
            };
            let content = smime::crlf_copy(Source::File, &data(), w);
            if let Some(e) = init.encrypt(&content) {
                out.extend(e);
            }
            err::raise(LIB_PKCS7, reason::UNABLE_TO_FIND_MEM_BIO);
            return false;
        }
        out.extend(smime::opaque_head(w, smime_type, "smime.p7m"));
        if w & flags::STREAM != 0 {
            // i2d_ASN1_bio_stream: BIO_new_NDEF runs PKCS7_dataInit
            // (ASN1_OP_STREAM_PRE).
            let Some(mut init) = self.data_init() else {
                err::raise(err::lib::ASN1, err::R_MALLOC_FAILURE);
                return false;
            };
            let content = smime::crlf_copy(Source::File, &data(), w);
            let Some(e) = init.encrypt(&content) else {
                return false;
            };
            let bs = usize::try_from(self.cipher.block_size()).unwrap_or(1);
            out.extend(smime::opaque_body(
                w,
                &init.encode_stream(&e, content.len(), bs),
            ));
            return true;
        }
        out.extend(smime::opaque_body(
            w,
            self.der.as_deref().unwrap_or_default(),
        ));
        true
    }
}

/// One `PKCS7_RECIP_INFO` as read.
#[derive(Debug, Clone)]
struct RecipInfo {
    issuer: Name,
    serial: Int,
    enc_key: Vec<u8>,
}

/// An enveloped-data `PKCS7` as `d2i_PKCS7` reads it.
#[derive(Debug, Clone)]
pub struct Received {
    rinfos: Vec<RecipInfo>,
    /// The content-encryption algorithm's OID contents, and its parameter
    /// (the TLV read), if any.
    alg: Vec<u8>,
    param: Option<Vec<u8>>,
    /// The encrypted content; `None` when absent.
    content: Option<Vec<u8>>,
}

/// An `X509_ALGOR` as read: its OID contents, its parameter's TLV and its
/// `i2d` encoding.
pub(super) type Algor = (Vec<u8>, Option<Vec<u8>>, Vec<u8>);

/// An `X509_ALGOR`.
pub(super) fn algor(r: &mut Reader<'_>) -> Option<Algor> {
    let mut a = r.sequence().ok()?;
    let o = a.oid().ok()?;
    if !object_ok(o) {
        return None;
    }
    let param = if a.is_empty() {
        None
    } else {
        let t = a.any().ok()?;
        // The template decoder raises d2i's errors, which libcrypto raises
        // again once this gives up.
        let mark = err::set_mark();
        let any = spki::any(t.raw);
        err::pop_to_mark(mark);
        let (used, enc) = any?;
        if used != t.raw.len() {
            return None;
        }
        Some((t.raw.to_vec(), enc))
    };
    if !a.is_empty() {
        return None;
    }
    let mut w = Writer::new();
    w.seq(|w| {
        w.oid(o);
        if let Some((_, p)) = &param {
            w.raw(p);
        }
    });
    Some((o.to_vec(), param.map(|p| p.0), w.finish()))
}

/// A `PKCS7_RECIP_INFO` and its `i2d` encoding.
fn recip_info(r: &mut Reader<'_>) -> Option<(RecipInfo, Vec<u8>)> {
    let mut ri = r.sequence().ok()?;
    let version = ri.expect(tag::INTEGER).ok()?.value;
    Int::decode(version)?;
    let mut ias = ri.sequence().ok()?;
    let name: Tlv<'_> = ias.any().ok()?;
    let issuer = Name::decode(&name)?;
    let serial_c = ias.expect(tag::INTEGER).ok()?.value;
    let serial = Int::decode(serial_c)?;
    if !ias.is_empty() {
        return None;
    }
    let (_, _, kalg) = algor(&mut ri)?;
    let enc_key = ri.octets().ok()?.to_vec();
    if !ri.is_empty() {
        return None;
    }
    let mut w = Writer::new();
    w.seq(|w| {
        w.tlv(tag::INTEGER, version);
        // The name keeps the encoding it was read from.
        w.seq(|w| {
            w.raw(name.raw).tlv(tag::INTEGER, serial_c);
        });
        w.raw(&kalg).octets(&enc_key);
    });
    Some((
        RecipInfo {
            issuer,
            serial,
            enc_key,
        },
        w.finish(),
    ))
}

impl Received {
    /// `d2i_PKCS7` of `der`, an enveloped-data structure `i2d_PKCS7`
    /// encodes as `der`; `None` (nothing raised) for anything else.
    #[must_use]
    pub fn decode(der: &[u8]) -> Option<Received> {
        let mut top = Reader::new(der);
        let ci = top.expect(tag::SEQUENCE).ok()?;
        let mut ci = Reader::new(ci.value);
        if ci.oid().ok()? != oid(NID_PKCS7_ENVELOPED) {
            return None;
        }
        let mut c = ci.context(0).ok()??;
        let mut env = c.sequence().ok()?;
        if !top.is_empty() || !ci.is_empty() || !c.is_empty() {
            return None;
        }
        let version = env.expect(tag::INTEGER).ok()?.value;
        Int::decode(version)?;
        let mut set = Reader::new(env.expect(tag::SET).ok()?.value);
        let (mut rinfos, mut ri_enc) = (Vec::new(), Vec::new());
        while !set.is_empty() {
            let (ri, e) = recip_info(&mut set)?;
            rinfos.push(ri);
            ri_enc.push(e);
        }
        let mut ec = env.sequence().ok()?;
        let content_type = ec.oid().ok()?;
        if !object_ok(content_type) {
            return None;
        }
        let (alg, param, alg_enc) = algor(&mut ec)?;
        let content = if ec.peek_tag() == Some(0x80) {
            Some(ec.any().ok()?.value.to_vec())
        } else {
            None
        };
        if !ec.is_empty() || !env.is_empty() {
            return None;
        }
        let mut w = Writer::new();
        w.seq(|w| {
            w.oid(oid(NID_PKCS7_ENVELOPED)).cons(0xa0, |w| {
                w.seq(|w| {
                    w.tlv(tag::INTEGER, version);
                    set_of(w, &ri_enc);
                    w.seq(|w| {
                        w.oid(content_type).raw(&alg_enc);
                        if let Some(c) = &content {
                            w.tlv(0x80, c);
                        }
                    });
                });
            });
        });
        if w.finish() != der {
            return None;
        }
        Some(Received {
            rinfos,
            alg,
            param,
            content,
        })
    }
}

/// A decryption whose porting is left to libcrypto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsupported;

/// `PKCS7_decrypt(p7, pkey, cert, out, PKCS7_DETACHED)` of the structure
/// `d2i_PKCS7` reads from `der`: whether it succeeded (the errors raised
/// when not), and what it wrote to `out`, which stays written either way.
///
/// # Errors
///
/// [`Unsupported`], raising nothing, for a key other than RSA, a
/// structure other than signed or enveloped data as read here, and a
/// provided content cipher other than a CBC one.
pub fn decrypt(der: &[u8], key: &Pkey, cert: &Cert) -> Result<(bool, Vec<u8>), Unsupported> {
    let fail = |reasons: &[(u32, u32)]| {
        for &(lib, r) in reasons {
            err::raise(lib, r);
        }
        Ok((false, Vec::new()))
    };
    let Key::Rsa(rsa) = key.key() else {
        return Err(Unsupported);
    };
    if rsa.is_pss() {
        return Err(Unsupported);
    }
    if super::pkcs7::decode_signed(der).is_some() {
        return fail(&[(LIB_PKCS7, reason::WRONG_CONTENT_TYPE)]);
    }
    let p7 = Received::decode(der).ok_or(Unsupported)?;
    // PKCS7_dataDecode fetches the cipher by the algorithm's long name
    // (EVP_CIPHER_fetch raising "unsupported" when it fails), then looks
    // it up in the legacy table.
    let nid = crate::obj::obj2nid(&p7.alg);
    let name = match crate::obj::nid2ln(nid).or_else(|| crate::obj::nid2sn(nid)) {
        Some(n) if nid != 0 => n.to_string(),
        _ => crate::pk::asn1::oid_to_dotted(&p7.alg).unwrap_or_default(),
    };
    let cipher = Cipher::by_name_quiet(name.as_bytes());
    if let Some(c) = cipher {
        if c.is_provided() && c.mode() != CBC_MODE {
            return Err(Unsupported);
        }
    }
    // PKCS7_decrypt.
    if !super::verify::check_private_key(cert, key) {
        return fail(&[(LIB_PKCS7, reason::PRIVATE_KEY_DOES_NOT_MATCH_CERTIFICATE)]);
    }
    let decrypt_error = (LIB_PKCS7, reason::DECRYPT_ERROR);
    let Some(cipher) = cipher else {
        // The failed fetch's error stays: ERR_clear_last_mark.
        return fail(&[
            (err::lib::EVP, err::R_UNSUPPORTED),
            (LIB_PKCS7, reason::UNSUPPORTED_CIPHER_TYPE),
            decrypt_error,
        ]);
    };
    let Some(content) = &p7.content else {
        return fail(&[(LIB_PKCS7, reason::NO_CONTENT), decrypt_error]);
    };
    // pkcs7_cmp_ri: X509_NAME_cmp, then ASN1_INTEGER_cmp.
    let Some(ri) = p7
        .rinfos
        .iter()
        .find(|ri| ri.issuer.cmp_name(&cert.issuer).is_eq() && ri.serial == cert.serial)
    else {
        return fail(&[
            (LIB_PKCS7, reason::NO_RECIPIENT_MATCHES_CERTIFICATE),
            decrypt_error,
        ]);
    };
    // pkcs7_decrypt_rinfo, with implicit rejection off: a failure only
    // leaves the key unset.
    let mut ek = rsa
        .private_decrypt_pkcs1_explicit(&ri.enc_key)
        .filter(|k| !k.is_empty());
    err::clear();
    let mut ctx = CipherCtx::new();
    if !ctx.init(Some(cipher), None, None, false) {
        return fail(&[decrypt_error]);
    }
    // EVP_CIPHER_asn1_to_param: EVP_CIPHER_get_asn1_iv, which leaves the
    // IV as it is (zeros) without a parameter.
    let ivlen = usize::try_from(cipher.iv_length()).unwrap_or(0);
    let iv = match &p7.param {
        None => vec![0u8; ivlen],
        Some(t) if t.first() == Some(&tag::OCTET_STRING) => {
            let v = Reader::new(t)
                .any()
                .map(|t| t.value.to_vec())
                .unwrap_or_default();
            if v.len() != ivlen {
                return fail(&[(err::lib::EVP, EVP_R_CIPHER_PARAMETER_ERROR), decrypt_error]);
            }
            v
        }
        Some(_) => {
            return fail(&[
                (err::lib::ASN1, ASN1_R_DATA_IS_WRONG),
                (err::lib::EVP, EVP_R_CIPHER_PARAMETER_ERROR),
                decrypt_error,
            ]);
        }
    };
    // A random key as the MMA defence, used when the recipient's did not
    // decrypt, or decrypted to a length the cipher does not take.
    let Some(tkey) = ctx.rand_key() else {
        return fail(&[decrypt_error]);
    };
    let keylen = tkey.len();
    let mut key = ek.take().unwrap_or_else(|| tkey.clone());
    if key.len() != keylen && !ctx.set_key_length(i32::try_from(key.len()).unwrap_or(-1)) {
        key = tkey;
    }
    err::clear();
    if !ctx.init(None, Some(&key), Some(&iv), false) {
        return fail(&[decrypt_error]);
    }
    // The cipher BIO's reads: the blocks as they decrypt, then the last
    // one once its padding checks.
    let Some(mut out) = ctx.update(content) else {
        return Ok((false, Vec::new()));
    };
    let ok = ctx.finalize(false, &mut out);
    Ok((ok, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_pieces_as_the_cipher_bio_writes() {
        let ct = vec![0u8; 10016];
        let sizes = |len, bs| -> Vec<usize> {
            stream_pieces(&ct[..(len / bs + 1) * bs], len, bs)
                .iter()
                .map(|p| p.len())
                .collect()
        };
        // From openssl_pkcs7_encrypt under /usr/bin/php8.5 with
        // PKCS7_STREAM: 10000 bytes under AES, 8056 under triple DES.
        assert_eq!(sizes(10000, 16), [4096, 4096, 1808, 16]);
        assert_eq!(sizes(8056, 8), [4096, 3960, 8]);
        assert_eq!(sizes(14, 16), [16]);
        assert_eq!(sizes(0, 16), [16]);
        assert_eq!(sizes(4096, 16), [4096, 16]);
        assert_eq!(sizes(4100, 16), [4096, 16]);
    }

    #[test]
    fn cipher_types_as_evp_cipher_get_type() {
        for (name, ty) in [
            ("aes-128-cfb8", "AES-128-CFB"),
            ("aes-192-cfb1", "AES-192-CFB"),
            ("aes-256-cfb8", "AES-256-CFB"),
            ("des-ede3-cfb8", "DES-CFB"),
            ("des-cfb1", "DES-CFB"),
            ("rc4-40", "RC4"),
            ("aes-128-gcm", "id-aes128-GCM"),
        ] {
            let c = Cipher::by_name_quiet(name.as_bytes()).unwrap_or_else(|| panic!("{name}"));
            let nid = crate::obj::sn2nid(ty);
            assert!(nid != 0, "{ty}");
            assert_eq!(cipher_type(c), nid, "{name}");
        }
        for name in [
            "aes-128-ctr",
            "chacha20-poly1305",
            "aes-128-ocb",
            "des-ede3",
            "null",
        ] {
            let c = Cipher::by_name_quiet(name.as_bytes()).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(cipher_type(c), 0, "{name}");
        }
    }

    #[test]
    fn rc2_carries_the_rc2_cbc_oid() {
        for (name, nid) in [
            (&b"RC2-40-CBC"[..], NID_RC2_CBC),
            (b"RC2-64-CBC", NID_RC2_CBC),
            (b"AES-128-CBC", 419),
            (b"DES-EDE3-CBC", 44),
        ] {
            let c = Cipher::by_name_quiet(name).unwrap_or_else(|| panic!("{name:?}"));
            assert_eq!(cipher_type(c), nid);
        }
    }
}
