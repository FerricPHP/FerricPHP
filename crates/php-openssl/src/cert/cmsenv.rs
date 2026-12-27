// Derived from OpenSSL 3.0.13 crypto/cms/cms_smime.c (CMS_encrypt_ex,
// CMS_final, CMS_decrypt, CMS_decrypt_set1_pkey_and_peer, check_content,
// cms_copy_content), crypto/cms/cms_env.c (CMS_EnvelopedData_create_ex,
// CMS_AuthEnvelopedData_create_ex, CMS_add1_recipient,
// cms_RecipientInfo_ktri_init, cms_RecipientInfo_ktri_encrypt,
// cms_RecipientInfo_ktri_decrypt, CMS_RecipientInfo_ktri_cert_cmp,
// cms_env_set_version, ossl_cms_EnvelopedData_init_bio,
// ossl_cms_AuthEnvelopedData_init_bio, ossl_cms_AuthEnvelopedData_final,
// ossl_cms_pkey_get_ri_type), crypto/cms/cms_enc.c
// (ossl_cms_EncryptedContent_init_bio), crypto/cms/cms_lib.c
// (CMS_dataInit, ossl_cms_DataFinal, CMS_set_detached, CMS_stream,
// cms_content_bio, ossl_cms_set1_SignerIdentifier,
// ossl_cms_SignerIdentifier_cert_cmp, ossl_cms_ias_cert_cmp,
// ossl_cms_keyid_cert_cmp), crypto/cms/cms_rsa.c (rsa_cms_encrypt,
// rsa_cms_decrypt), crypto/cms/cms_asn1.c, crypto/cms/cms_io.c
// (SMIME_write_CMS, PEM_write_bio_CMS_stream), crypto/evp/evp_lib.c
// (evp_cipher_param_to_asn1_ex, evp_cipher_asn1_to_param_ex,
// EVP_CIPHER_set_asn1_iv, EVP_CIPHER_get_asn1_iv,
// evp_cipher_set_asn1_aead_params, evp_cipher_get_asn1_aead_params),
// crypto/asn1/evp_asn1.c, crypto/asn1/asn_mime.c (SMIME_write_ASN1_ex,
// asn1_output_data, B64_write_ASN1), crypto/asn1/asn1_lib.c,
// crypto/asn1/bio_ndef.c, crypto/asn1/bio_asn1.c and crypto/pem/pem_lib.c
// (PEM_write_bio_ASN1_stream).
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! CMS enveloped and authenticated-enveloped data: `CMS_encrypt` and the
//! writes `openssl_cms_encrypt` makes of what it made (`SMIME_write_CMS`,
//! `i2d_CMS_bio`, `PEM_write_bio_CMS{,_stream}`), and `CMS_decrypt`.
//!
//! Recipients take key transport (`ossl_cms_pkey_get_ri_type` gives
//! `CMS_RECIPINFO_TRANS`): RSA keys encrypt the content key, and the other
//! key-transport keys fail as they fail in C. Key agreement (EC and DH
//! keys) is left to libcrypto. The content ciphers are the provided ones in
//! a mode whose parameter is the IV (ECB, CBC, CFB, OFB, CTR), GCM (the
//! one AEAD mode CMS writes), and the legacy ones no loaded provider
//! implements, which fail as in C.

use crate::evp::{Alg, Cipher, CipherCtx, Mode, EVP_CTRL_AEAD_SET_TAG};
use crate::pk::asn1::{tag, Reader, Writer};
use crate::pk::{err, id, Key, Pkey};

use super::p7enc::{algor, cipher_type, set_of, Algor};
use super::smime::{self, flags, Source};
use super::{object_ok, purpose, Cert, Int, Name};

/// `ERR_LIB_CMS`.
pub const LIB_CMS: u32 = 46;

/// `CMS_R_*` of enveloping.
mod reason {
    pub const CIPHER_INITIALISATION_ERROR: u32 = 101;
    pub const CIPHER_PARAMETER_INITIALISATION_ERROR: u32 = 102;
    pub const CMS_DATAFINAL_ERROR: u32 = 103;
    pub const CMS_LIB: u32 = 104;
    pub const ERROR_SETTING_RECIPIENTINFO: u32 = 116;
    pub const NOT_SUPPORTED_FOR_THIS_KEY_TYPE: u32 = 125;
    pub const NO_CONTENT: u32 = 127;
    pub const NO_MATCHING_RECIPIENT: u32 = 132;
    pub const RECIPIENT_ERROR: u32 = 137;
    pub const CERTIFICATE_HAS_NO_KEYID: u32 = 160;
    pub const UNKNOWN_CIPHER: u32 = 148;
    pub const CIPHER_AEAD_SET_TAG_ERROR: u32 = 184;
    pub const CIPHER_GET_TAG: u32 = 185;
    pub const UNSUPPORTED_CONTENT_ENCRYPTION_ALGORITHM: u32 = 194;
}

/// `ASN1_R_DATA_IS_WRONG`.
const ASN1_R_DATA_IS_WRONG: u32 = 109;
/// `ASN1_R_ILLEGAL_ZERO_CONTENT`.
const ASN1_R_ILLEGAL_ZERO_CONTENT: u32 = 222;
/// `EVP_R_CIPHER_PARAMETER_ERROR`.
const EVP_R_CIPHER_PARAMETER_ERROR: u32 = 122;
/// `EVP_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE`.
const EVP_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE: u32 = 150;
/// `ERR_LIB_PROV`.
const LIB_PROV: u32 = 57;
/// `PROV_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE`.
const PROV_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE: u32 = 178;

const NID_PKCS7_DATA: i32 = 21;
const NID_PKCS7_ENVELOPED: i32 = 23;
const NID_AUTH_ENVELOPED: i32 = 1059;
const NID_RSA_ENCRYPTION: i32 = 6;
const NID_RSAES_OAEP: i32 = 919;

/// `EVP_CIPH_GCM_MODE`.
const GCM_MODE: i32 = 6;
/// The GCM tag length CMS writes (`EVP_CIPHER_CTX_get_tag_length` of a
/// context no tag length was set on).
const GCM_TAG_LEN: u8 = 16;
/// The GCM IV length (`EVP_CIPHER_get_iv_length`), the one read here.
const GCM_IV_LEN: usize = 12;

fn oid(nid: i32) -> &'static [u8] {
    crate::obj::nid2der(nid).unwrap_or_default()
}

/// Whether the content cipher's handling is ported: see the module notes.
fn cipher_ported(c: Cipher) -> bool {
    match c.alg() {
        None => !c.is_aead(),
        Some(Alg::Block(
            _,
            Mode::Ecb
            | Mode::Cbc
            | Mode::Cfb
            | Mode::Cfb1
            | Mode::Cfb8
            | Mode::Ofb
            | Mode::Ctr
            | Mode::Gcm,
        )) => true,
        Some(_) => false,
    }
}

/// A recipient as `CMS_add1_recipient_cert` adds a key-transport one.
#[derive(Debug, Clone)]
struct Recipient {
    /// 0 for the issuer and serial number, 2 for the key identifier.
    version: u8,
    /// The `RecipientIdentifier` encoding.
    rid: Vec<u8>,
    key: Pkey,
}

impl Recipient {
    /// `cms_RecipientInfo_ktri_encrypt` of `key`: the
    /// `KeyTransRecipientInfo` encoding, or `None` with the errors raised.
    fn encrypt(&self, key: &[u8]) -> Option<Vec<u8>> {
        let ek = match self.key.key() {
            Key::Rsa(k) if !k.is_pss() => {
                k.public_encrypt(key, crate::pk::rsa::padding::PKCS1, None)?
            }
            // EVP_PKEY_encrypt_init: the RSA provider refuses an RSA-PSS
            // key; the other key types have no encryption.
            Key::Rsa(_) => {
                err::raise(LIB_PROV, PROV_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE);
                return None;
            }
            _ => {
                err::raise(
                    err::lib::EVP,
                    EVP_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE,
                );
                return None;
            }
        };
        let mut w = Writer::new();
        w.seq(|w| {
            w.tlv(tag::INTEGER, &[self.version]).raw(&self.rid);
            // rsa_cms_encrypt: PKCS #1 v1.5 padding.
            w.seq(|w| {
                w.oid(oid(NID_RSA_ENCRYPTION)).null();
            });
            w.octets(&ek);
        });
        Some(w.finish())
    }
}

/// The keys of `certs` when the encryption of `cipher` to them under
/// `flags` is ported: each decodes here and takes key transport (or none:
/// DSA), and, with `CMS_USE_KEYID`, each certificate's extensions are
/// valid. `None`, raising nothing, leaves it to libcrypto.
#[must_use]
pub fn plan(certs: &[&Cert], cipher: Cipher, flags: u32) -> Option<Vec<Pkey>> {
    if !cipher_ported(cipher) {
        return None;
    }
    let mark = err::set_mark();
    let keys: Option<Vec<Pkey>> = certs.iter().map(|c| Pkey::from_spki(&c.spki)).collect();
    let keyids_ok =
        flags & flags::USE_KEYID == 0 || certs.iter().all(|c| purpose::subject_key_id(c).is_ok());
    err::pop_to_mark(mark);
    let keys = keys?;
    let transport = keys.iter().all(|k| {
        matches!(
            k.id(),
            id::RSA | id::RSA_PSS | id::DSA | id::ED25519 | id::ED448 | id::X25519 | id::X448
        )
    });
    (transport && keyids_ok).then_some(keys)
}

/// `CMS_add1_recipient(cms, cert, NULL, NULL, flags)`; `None` with the
/// error raised.
fn add_recipient(cert: &Cert, key: Pkey, flags: u32) -> Option<Recipient> {
    // ossl_cms_pkey_get_ri_type: DSA keys have no recipient type.
    if key.id() == id::DSA {
        err::raise(LIB_CMS, reason::NOT_SUPPORTED_FOR_THIS_KEY_TYPE);
        return None;
    }
    let mut w = Writer::new();
    let version = if flags & flags::USE_KEYID != 0 {
        let Ok(Some(keyid)) = purpose::subject_key_id(cert) else {
            err::raise(LIB_CMS, reason::CERTIFICATE_HAS_NO_KEYID);
            return None;
        };
        w.tlv(0x80, &keyid);
        2
    } else {
        w.seq(|w| {
            w.raw(&cert.issuer.der).tlv(tag::INTEGER, &cert.serial_der);
        });
        0
    };
    Some(Recipient {
        version,
        rid: w.finish(),
        key,
    })
}

/// What `ossl_cms_EncryptedContent_init_bio` and the recipient infos'
/// encryption set up: the keyed cipher, the content-encryption algorithm,
/// the recipient infos and the version.
struct Init {
    ctx: CipherCtx,
    alg: Vec<u8>,
    rinfos: Vec<Vec<u8>>,
    version: u8,
}

impl Init {
    /// The content through the cipher BIO, flushed: `None` when the
    /// cipher fails, which raises nothing more.
    fn encrypt(&mut self, content: &[u8]) -> Option<Vec<u8>> {
        let mut out = self.ctx.update(content)?;
        self.ctx.finalize(true, &mut out).then_some(out)
    }

    /// `ossl_cms_AuthEnvelopedData_final`: the tag, or `None` with the
    /// error raised.
    fn tag(&mut self) -> Option<Vec<u8>> {
        let t = self
            .ctx
            .ctrl_get_tag(crate::evp::EVP_CTRL_AEAD_GET_TAG, i32::from(GCM_TAG_LEN));
        if t.is_none() {
            err::raise(LIB_CMS, reason::CIPHER_GET_TAG);
        }
        t
    }
}

/// The structure once `CMS_final` has run.
#[derive(Debug, Clone)]
struct Done {
    alg: Vec<u8>,
    rinfos: Vec<Vec<u8>>,
    version: u8,
    /// The encrypted content; `None` when detached.
    content: Option<Vec<u8>>,
    /// The authenticated-enveloped data's MAC.
    mac: Option<Vec<u8>>,
}

/// A `CMS_ContentInfo` of (authenticated-)enveloped data as
/// `CMS_encrypt` made it.
#[derive(Debug, Clone)]
pub struct Envelope {
    /// `CMS_AuthEnvelopedData_create_ex` for an AEAD cipher.
    auth: bool,
    cipher: Cipher,
    recips: Vec<Recipient>,
    /// `CMS_DETACHED`: no content (until a stream writes it).
    detached: bool,
    /// Set by `CMS_final`, which also clears the cipher, so that a later
    /// `CMS_dataInit` decrypts.
    done: Option<Done>,
}

/// `CMS_encrypt(certs, in, cipher, flags)`, `data` being what the input
/// BIO reads (`None` under `CMS_STREAM` or `CMS_PARTIAL`, which leave the
/// content to the output): the structure, or `None` with the errors
/// raised. `keys` are what [`plan`] returned.
#[must_use]
pub fn encrypt(
    certs: &[&Cert],
    keys: Vec<Pkey>,
    cipher: Cipher,
    flags: u32,
    data: Option<&[u8]>,
) -> Option<Envelope> {
    let mut recips = Vec::with_capacity(keys.len());
    for (c, key) in certs.iter().zip(keys) {
        let Some(r) = add_recipient(c, key, flags) else {
            err::raise(LIB_CMS, reason::RECIPIENT_ERROR);
            return None;
        };
        recips.push(r);
    }
    let mut env = Envelope {
        auth: cipher.is_aead(),
        cipher,
        recips,
        detached: flags & flags::DETACHED != 0,
        done: None,
    };
    match data {
        Some(d) if flags & (flags::STREAM | flags::PARTIAL) == 0 => {
            env.final_(d, flags).then_some(env)
        }
        _ => Some(env),
    }
}

impl Envelope {
    fn content_oid(&self) -> &'static [u8] {
        oid(if self.auth {
            NID_AUTH_ENVELOPED
        } else {
            NID_PKCS7_ENVELOPED
        })
    }

    /// `ossl_cms_EncryptedContent_init_bio` for encryption, then each
    /// recipient info's encryption of the key and the version
    /// (`cms_env_set_version`): `None` with the errors raised.
    fn data_init(&self) -> Option<Init> {
        let mut ctx = CipherCtx::new();
        if !ctx.init(Some(self.cipher), None, None, true) {
            err::raise(LIB_CMS, reason::CIPHER_INITIALISATION_ERROR);
            return None;
        }
        let ty = cipher_type(self.cipher);
        if ty == 0 {
            err::raise(LIB_CMS, reason::UNSUPPORTED_CONTENT_ENCRYPTION_ALGORITHM);
            return None;
        }
        let ivlen = usize::try_from(self.cipher.iv_length()).unwrap_or(0);
        let mut iv = vec![0u8; ivlen];
        if ivlen > 0 && getrandom::fill(&mut iv).is_err() {
            return None;
        }
        let key = ctx.rand_key()?;
        if !ctx.init(None, Some(&key), (ivlen > 0).then_some(&iv[..]), true) {
            err::raise(LIB_CMS, reason::CIPHER_INITIALISATION_ERROR);
            return None;
        }
        // evp_cipher_param_to_asn1_ex: GCM's parameters, else the IV
        // (empty for ECB).
        let mut alg = Writer::new();
        alg.seq(|a| {
            a.oid(oid(ty));
            if self.cipher.mode() == GCM_MODE {
                a.seq(|p| {
                    p.octets(&iv).small_uint(u64::from(GCM_TAG_LEN));
                });
            } else {
                a.octets(&iv);
            }
        });
        let mut rinfos = Vec::with_capacity(self.recips.len());
        for r in &self.recips {
            let Some(ri) = r.encrypt(&key) else {
                err::raise(LIB_CMS, reason::ERROR_SETTING_RECIPIENTINFO);
                return None;
            };
            rinfos.push(ri);
        }
        let version = if !self.auth && self.recips.iter().any(|r| r.version != 0) {
            2
        } else {
            0
        };
        Some(Init {
            ctx,
            alg: alg.finish(),
            rinfos,
            version,
        })
    }

    /// `CMS_final(cms, data, NULL, flags)`: `false` with the errors
    /// raised.
    pub fn final_(&mut self, data: &[u8], flags: u32) -> bool {
        let Some(mut init) = self.data_init() else {
            err::raise(LIB_CMS, reason::CMS_LIB);
            return false;
        };
        let content = smime::crlf_copy(Source::File, data, flags);
        let Some(encrypted) = init.encrypt(&content) else {
            return false;
        };
        let mac = if self.auth {
            let Some(t) = init.tag() else {
                err::raise(LIB_CMS, reason::CMS_DATAFINAL_ERROR);
                return false;
            };
            Some(t)
        } else {
            None
        };
        self.done = Some(Done {
            alg: init.alg,
            rinfos: init.rinfos,
            version: init.version,
            content: (!self.detached).then_some(encrypted),
            mac,
        });
        true
    }

    /// `i2d_CMS_bio`: the DER, or `None` with the errors raised for a
    /// structure `CMS_final` has not run on.
    #[must_use]
    pub fn to_der(&self) -> Option<Vec<u8>> {
        let Some(d) = &self.done else {
            err::raise(err::lib::ASN1, ASN1_R_ILLEGAL_ZERO_CONTENT);
            err::raise(err::lib::ASN1, err::R_MALLOC_FAILURE);
            return None;
        };
        Some(self.encode(d))
    }

    fn encode(&self, d: &Done) -> Vec<u8> {
        let mut w = Writer::new();
        w.seq(|w| {
            w.oid(self.content_oid()).cons(0xa0, |w| {
                w.seq(|w| {
                    w.tlv(tag::INTEGER, &[d.version]);
                    set_of(w, &d.rinfos);
                    w.seq(|w| {
                        w.oid(oid(NID_PKCS7_DATA)).raw(&d.alg);
                        if let Some(c) = &d.content {
                            w.tlv(0x80, c);
                        }
                    });
                    if let Some(m) = &d.mac {
                        w.octets(m);
                    }
                });
            });
        });
        w.finish()
    }

    /// `i2d_ASN1_bio_stream(out, cms, in, flags)` under `CMS_STREAM`: the
    /// content `data` reads encrypted as it streams through
    /// (`BIO_new_NDEF` runs `CMS_dataInit`). `None` when it fails: once
    /// the errors are raised, or, with nothing raised, when nothing came
    /// out of the cipher.
    fn stream(&mut self, data: &[u8], flags: u32) -> Option<Vec<u8>> {
        // BIO_new_NDEF raises the malloc failure when the callback fails.
        let Some(mut init) = self.data_init() else {
            err::raise(err::lib::ASN1, err::R_MALLOC_FAILURE);
            return None;
        };
        let content = smime::crlf_copy(Source::File, data, flags);
        let encrypted = init.encrypt(&content)?;
        let bs = usize::try_from(self.cipher.block_size()).unwrap_or(1);
        let pieces = super::p7enc::stream_pieces(&encrypted, content.len(), bs);
        // The ASN.1 BIO writes the prefix with the first piece: with none,
        // its flush writes nothing and returns 0, so SMIME_crlf_copy fails.
        if pieces.is_empty() {
            return None;
        }
        // ndef_suffix runs CMS_dataFinal first.
        let mac = if self.auth { Some(init.tag()?) } else { None };
        let mut b = vec![0x30, 0x80];
        let mut w = Writer::new();
        w.oid(self.content_oid());
        b.extend(w.finish());
        b.extend_from_slice(&[0xa0, 0x80, 0x30, 0x80, tag::INTEGER, 1, init.version]);
        let mut w = Writer::new();
        set_of(&mut w, &init.rinfos);
        b.extend(w.finish());
        b.extend_from_slice(&[0x30, 0x80]);
        let mut w = Writer::new();
        w.oid(oid(NID_PKCS7_DATA)).raw(&init.alg);
        b.extend(w.finish());
        b.extend_from_slice(&[0xa0, 0x80]);
        for piece in pieces {
            let mut w = Writer::new();
            w.octets(piece);
            b.extend(w.finish());
        }
        // The content's and the encrypted content info's ends.
        b.extend_from_slice(&[0; 4]);
        if let Some(m) = mac {
            let mut w = Writer::new();
            w.octets(&m);
            b.extend(w.finish());
        }
        // The envelope's, the explicit tag's and the content info's.
        b.extend_from_slice(&[0; 6]);
        Some(b)
    }

    /// `PEM_write_bio_CMS_stream(out, cms, in, flags)` under `CMS_STREAM`,
    /// appending to `out`: `false` when the stream fails, with the PEM
    /// lines written around nothing.
    pub fn pem_stream(&mut self, out: &mut Vec<u8>, flags: u32, data: &[u8]) -> bool {
        let s = self.stream(data, flags);
        let body = s.as_deref().unwrap_or_default();
        out.extend(crate::pk::pem::write_block("CMS", b"", body));
        s.is_some()
    }

    /// `SMIME_write_CMS(out, cms, data, flags)`, appending to `out`:
    /// `data` reads the content again from its start (after `BIO_reset`).
    /// `false` once the errors are raised; what was written by then stays
    /// written.
    pub fn smime_write(
        &mut self,
        out: &mut Vec<u8>,
        flags: u32,
        data: impl FnOnce() -> Vec<u8>,
    ) -> bool {
        if flags & flags::DETACHED != 0 {
            return self.smime_write_detached(out, flags, &data());
        }
        let smime_type = (!self.auth).then_some("enveloped-data");
        out.extend(smime::opaque_head(flags, smime_type, "smime.p7m"));
        if flags & flags::STREAM != 0 {
            let Some(s) = self.stream(&data(), flags) else {
                return false;
            };
            out.extend(smime::opaque_body(flags, &s));
            return true;
        }
        // B64_write_ASN1 does not check what ASN1_item_i2d_bio did.
        let der = self.to_der();
        out.extend(smime::opaque_body(
            flags,
            der.as_deref().unwrap_or_default(),
        ));
        true
    }

    /// The `multipart/signed` `SMIME_write_ASN1_ex` writes for
    /// `SMIME_DETACHED`: `asn1_output_data` runs `CMS_dataInit` with the
    /// output as the content, which encrypts when `CMS_final` has not run,
    /// and otherwise decrypts, with a random key, what is copied through.
    fn smime_write_detached(&mut self, out: &mut Vec<u8>, flags: u32, data: &[u8]) -> bool {
        let Some(random) = smime::boundary_random() else {
            return false;
        };
        out.extend(smime::multipart_head(flags, &[], &random));
        let content = smime::crlf_copy(Source::File, data, flags);
        if let Some(d) = &self.done {
            let alg = Reader::new(&d.alg)
                .sequence()
                .ok()
                .and_then(|mut r| algor_of(&mut r));
            let Some(alg) = alg else {
                return false;
            };
            let (ok, plain) = decrypt_content(&alg, d.mac.as_deref(), None, &content);
            out.extend(plain);
            if !ok {
                return false;
            }
            let der = self.encode(d);
            out.extend(smime::multipart_tail(flags, &der, &random));
            return true;
        }
        let Some(mut init) = self.data_init() else {
            return false;
        };
        let Some(encrypted) = init.encrypt(&content) else {
            return false;
        };
        out.extend(encrypted);
        // CMS_dataFinal: the detached content stays absent.
        let mac = if self.auth {
            let Some(t) = init.tag() else {
                return false;
            };
            Some(t)
        } else {
            None
        };
        let d = Done {
            alg: init.alg,
            rinfos: init.rinfos,
            version: init.version,
            content: None,
            mac,
        };
        let der = self.encode(&d);
        self.done = Some(d);
        out.extend(smime::multipart_tail(flags, &der, &random));
        true
    }
}

/// An algorithm read inside a SEQUENCE already opened: what [`algor`]
/// reads from the SEQUENCE's own reader.
fn algor_of(r: &mut Reader<'_>) -> Option<Algor> {
    let o = r.oid().ok()?;
    let param = if r.is_empty() {
        None
    } else {
        Some(r.any().ok()?.raw.to_vec())
    };
    r.is_empty().then(|| (o.to_vec(), param, Vec::new()))
}

/// `EVP_get_cipherbyobj`: the legacy table's cipher with the OID's short
/// name.
fn cipher_by_obj(o: &[u8]) -> Option<Cipher> {
    let nid = crate::obj::obj2nid(o);
    if nid == 0 {
        return None;
    }
    let sn = crate::obj::nid2sn(nid)?;
    Cipher::by_name_quiet(sn.as_bytes())
}

/// The IV of GCM's `GCMParameters` as `evp_cipher_get_asn1_aead_params`
/// reads it, for the shape read here: a SEQUENCE of a 12-octet nonce and
/// an INTEGER.
fn gcm_iv(param: &[u8]) -> Option<Vec<u8>> {
    let mut r = Reader::new(param);
    let mut s = r.sequence().ok()?;
    let iv = s.octets().ok()?;
    let icv = s.expect(tag::INTEGER).ok()?.value;
    (r.is_empty() && s.is_empty() && iv.len() == GCM_IV_LEN && !icv.is_empty() && icv.len() <= 3)
        .then(|| iv.to_vec())
}

/// Whether the decryption of content under `alg` is ported: a cipher the
/// legacy table does not have, one no loaded provider implements, or a
/// provided one [`cipher_ported`] takes (GCM with parameters of the shape
/// [`gcm_iv`] reads, or none).
fn decryption_ported(alg: &Algor) -> bool {
    let Some(c) = cipher_by_obj(&alg.0) else {
        return true;
    };
    if !cipher_ported(c) {
        return false;
    }
    c.mode() != GCM_MODE || alg.1.as_deref().is_none_or(|p| gcm_iv(p).is_some())
}

/// The content decrypted as `CMS_dataInit` for decryption, then
/// `cms_copy_content`, decrypt it: `ossl_cms_EncryptedContent_init_bio`
/// with the algorithm `alg`, the authenticated data's `tag` and the
/// recipient's `key` (`None` for a random one). Whether it succeeded (the
/// errors raised when not), and what was read.
fn decrypt_content(
    alg: &Algor,
    tag: Option<&[u8]>,
    key: Option<Vec<u8>>,
    content: &[u8],
) -> (bool, Vec<u8>) {
    let fail = |reasons: &[(u32, u32)]| {
        for &(lib, r) in reasons {
            err::raise(lib, r);
        }
        (false, Vec::new())
    };
    let Some(cipher) = cipher_by_obj(&alg.0) else {
        return fail(&[(LIB_CMS, reason::UNKNOWN_CIPHER)]);
    };
    let mut ctx = CipherCtx::new();
    if !ctx.init(Some(cipher), None, None, false) {
        return fail(&[(LIB_CMS, reason::CIPHER_INITIALISATION_ERROR)]);
    }
    let param_error = (LIB_CMS, reason::CIPHER_PARAMETER_INITIALISATION_ERROR);
    let evp_param_error = (err::lib::EVP, EVP_R_CIPHER_PARAMETER_ERROR);
    let ivlen = usize::try_from(cipher.iv_length()).unwrap_or(0);
    let iv = if cipher.mode() == GCM_MODE {
        let Some(iv) = alg.1.as_deref().and_then(gcm_iv) else {
            return fail(&[evp_param_error, param_error]);
        };
        if let Some(t) = tag.filter(|t| !t.is_empty()) {
            if ctx.ctrl_set_tag(EVP_CTRL_AEAD_SET_TAG, t) <= 0 {
                return fail(&[(LIB_CMS, reason::CIPHER_AEAD_SET_TAG_ERROR)]);
            }
        }
        iv
    } else {
        // EVP_CIPHER_get_asn1_iv, which leaves the IV as it is (zeros)
        // without a parameter.
        match alg.1.as_deref() {
            None => vec![0u8; ivlen],
            Some(t) if t.first() == Some(&tag::OCTET_STRING) => {
                let v = Reader::new(t)
                    .any()
                    .map(|t| t.value.to_vec())
                    .unwrap_or_default();
                if v.len() != ivlen {
                    return fail(&[evp_param_error, param_error]);
                }
                v
            }
            Some(_) => {
                return fail(&[
                    (err::lib::ASN1, ASN1_R_DATA_IS_WRONG),
                    evp_param_error,
                    param_error,
                ]);
            }
        }
    };
    // A random key as the MMA defence, used when the recipient's did not
    // decrypt, or decrypted to a length the cipher does not take.
    let Some(tkey) = ctx.rand_key() else {
        return (false, Vec::new());
    };
    let mut k = key.unwrap_or_else(|| {
        err::clear();
        tkey.clone()
    });
    if k.len() != tkey.len() && !ctx.set_key_length(i32::try_from(k.len()).unwrap_or(-1)) {
        k = tkey;
        err::clear();
    }
    let iv = (ivlen > 0).then_some(&iv[..]);
    if !ctx.init(None, Some(&k), iv, false) {
        return fail(&[(LIB_CMS, reason::CIPHER_INITIALISATION_ERROR)]);
    }
    // The cipher BIO's reads: the blocks as they decrypt, then the last
    // ones once the final checks them.
    let Some(mut out) = ctx.update(content) else {
        return (false, Vec::new());
    };
    let ok = ctx.finalize(false, &mut out);
    (ok, out)
}

/// A `RecipientIdentifier` as read.
#[derive(Debug, Clone)]
enum Rid {
    IssuerSerial(Name, Int),
    KeyId(Vec<u8>),
}

/// A `KeyTransRecipientInfo` as read.
#[derive(Debug, Clone)]
struct Ktri {
    rid: Rid,
    /// The key-encryption algorithm's OID contents.
    alg: Vec<u8>,
    enc_key: Vec<u8>,
}

impl Ktri {
    /// `CMS_RecipientInfo_ktri_cert_cmp(ri, cert) == 0`; `Err` for a
    /// certificate whose extensions are invalid.
    fn matches(&self, cert: &Cert) -> Result<bool, Unsupported> {
        Ok(match &self.rid {
            Rid::IssuerSerial(issuer, serial) => {
                issuer.cmp_name(&cert.issuer).is_eq() && *serial == cert.serial
            }
            Rid::KeyId(k) => {
                let mark = err::set_mark();
                let skid = purpose::subject_key_id(cert);
                err::pop_to_mark(mark);
                skid.map_err(|_| Unsupported)?.as_deref() == Some(&k[..])
            }
        })
    }
}

/// A `KeyTransRecipientInfo` and its `i2d` encoding; `None` for another
/// kind of recipient info.
fn ktri(r: &mut Reader<'_>) -> Option<(Ktri, Vec<u8>)> {
    let mut ri = r.sequence().ok()?;
    let version = ri.expect(tag::INTEGER).ok()?.value;
    Int::decode(version)?;
    if version.len() > 4 {
        return None;
    }
    let mut w = Writer::new();
    let rid = match ri.peek_tag()? {
        tag::SEQUENCE => {
            let mut ias = ri.sequence().ok()?;
            let name = ias.any().ok()?;
            let issuer = Name::decode(&name)?;
            let serial_c = ias.expect(tag::INTEGER).ok()?.value;
            let serial = Int::decode(serial_c)?;
            if !ias.is_empty() {
                return None;
            }
            // The name keeps the encoding it was read from.
            w.seq(|w| {
                w.raw(name.raw).tlv(tag::INTEGER, serial_c);
            });
            Rid::IssuerSerial(issuer, serial)
        }
        0x80 => {
            let k = ri.any().ok()?.value.to_vec();
            w.tlv(0x80, &k);
            Rid::KeyId(k)
        }
        _ => return None,
    };
    let (alg, _, alg_enc) = algor(&mut ri)?;
    let enc_key = ri.octets().ok()?.to_vec();
    if !ri.is_empty() {
        return None;
    }
    let rid_enc = w.finish();
    let mut w = Writer::new();
    w.seq(|w| {
        w.tlv(tag::INTEGER, version)
            .raw(&rid_enc)
            .raw(&alg_enc)
            .octets(&enc_key);
    });
    Some((Ktri { rid, alg, enc_key }, w.finish()))
}

/// An (authenticated-)enveloped `CMS_ContentInfo` as `d2i_CMS_bio` reads
/// it.
#[derive(Debug, Clone)]
struct Received {
    rinfos: Vec<Ktri>,
    alg: Algor,
    content: Option<Vec<u8>>,
    mac: Option<Vec<u8>>,
}

impl Received {
    /// `d2i` of `der` for the structures `i2d` encodes as `der`, whose
    /// recipient infos are all key transport ones and which carry no
    /// originator info or attributes; `None` (nothing raised) for anything
    /// else.
    fn decode(der: &[u8]) -> Option<Received> {
        let mut top = Reader::new(der);
        let mut ci = top.sequence().ok()?;
        let ty = ci.oid().ok()?;
        let auth = if ty == oid(NID_AUTH_ENVELOPED) {
            true
        } else if ty == oid(NID_PKCS7_ENVELOPED) {
            false
        } else {
            return None;
        };
        let mut c = ci.context(0).ok()??;
        let mut env = c.sequence().ok()?;
        if !top.is_empty() || !ci.is_empty() || !c.is_empty() {
            return None;
        }
        let version = env.expect(tag::INTEGER).ok()?.value;
        Int::decode(version)?;
        if version.len() > 4 {
            return None;
        }
        let mut set = Reader::new(env.expect(tag::SET).ok()?.value);
        let (mut rinfos, mut ri_enc) = (Vec::new(), Vec::new());
        while !set.is_empty() {
            let (ri, e) = ktri(&mut set)?;
            rinfos.push(ri);
            ri_enc.push(e);
        }
        let mut ec = env.sequence().ok()?;
        let content_type = ec.oid().ok()?;
        if !object_ok(content_type) {
            return None;
        }
        let alg = algor(&mut ec)?;
        let content = if ec.peek_tag() == Some(0x80) {
            Some(ec.any().ok()?.value.to_vec())
        } else {
            None
        };
        let mac = if auth {
            Some(env.octets().ok()?.to_vec())
        } else {
            None
        };
        if !ec.is_empty() || !env.is_empty() {
            return None;
        }
        let mut w = Writer::new();
        w.seq(|w| {
            w.oid(ty).cons(0xa0, |w| {
                w.seq(|w| {
                    w.tlv(tag::INTEGER, version);
                    set_of(w, &ri_enc);
                    w.seq(|w| {
                        w.oid(content_type).raw(&alg.2);
                        if let Some(c) = &content {
                            w.tlv(0x80, c);
                        }
                    });
                    if let Some(m) = &mac {
                        w.octets(m);
                    }
                });
            });
        });
        if w.finish() != der {
            return None;
        }
        Some(Received {
            rinfos,
            alg,
            content,
            mac,
        })
    }
}

/// A decryption whose porting is left to libcrypto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsupported;

/// `CMS_decrypt(cms, pkey, cert, NULL, out, 0)` of the structure `d2i`
/// reads from `der`: whether it succeeded (the errors raised when not),
/// and what it wrote to `out`, which stays written either way.
///
/// # Errors
///
/// [`Unsupported`], raising nothing, for a key other than RSA, a
/// structure other than (authenticated-)enveloped data as read here, an
/// OAEP recipient, and a content cipher [`decryption_ported`] refuses.
pub fn decrypt(der: &[u8], key: &Pkey, cert: &Cert) -> Result<(bool, Vec<u8>), Unsupported> {
    let fail = |r| {
        err::raise(LIB_CMS, r);
        Ok((false, Vec::new()))
    };
    let Key::Rsa(rsa) = key.key() else {
        return Err(Unsupported);
    };
    if rsa.is_pss() {
        return Err(Unsupported);
    }
    let m = Received::decode(der).ok_or(Unsupported)?;
    if m.rinfos
        .iter()
        .any(|ri| crate::obj::obj2nid(&ri.alg) == NID_RSAES_OAEP)
        || !decryption_ported(&m.alg)
    {
        return Err(Unsupported);
    }
    // The recipient a certificate matches, before anything is raised.
    let mut matched = None;
    for ri in &m.rinfos {
        if ri.matches(cert)? {
            matched = Some(ri);
            break;
        }
    }
    // check_content.
    let Some(content) = &m.content else {
        return fail(reason::NO_CONTENT);
    };
    // CMS_decrypt_set1_pkey_and_peer: no recipient info at all, or none
    // for the certificate, which fails raising nothing.
    if m.rinfos.is_empty() {
        return fail(reason::NO_MATCHING_RECIPIENT);
    }
    let Some(ri) = matched else {
        return Ok((false, Vec::new()));
    };
    // cms_RecipientInfo_ktri_decrypt, implicit rejection off, then the
    // errors cleared not to help an MMA.
    let ek = rsa
        .private_decrypt_pkcs1_explicit(&ri.enc_key)
        .filter(|k| !k.is_empty());
    err::clear();
    Ok(decrypt_content(&m.alg, m.mac.as_deref(), ek, content))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_content_types_have_their_oids() {
        assert_eq!(
            crate::obj::dotted(oid(NID_AUTH_ENVELOPED)).as_deref(),
            Some("1.2.840.113549.1.9.16.1.23")
        );
        assert_eq!(
            crate::obj::dotted(oid(NID_PKCS7_ENVELOPED)).as_deref(),
            Some("1.2.840.113549.1.7.3")
        );
        assert_eq!(crate::obj::sn2nid("RSAES-OAEP"), NID_RSAES_OAEP);
    }

    #[test]
    fn the_ported_content_ciphers() {
        let ported = |n: &str| {
            cipher_ported(Cipher::by_name_quiet(n.as_bytes()).unwrap_or_else(|| panic!("{n}")))
        };
        for n in [
            "aes-128-cbc",
            "aes-256-gcm",
            "des-ede3-cbc",
            "aes-128-ecb",
            "aes-128-cfb8",
            "camellia-256-ctr",
            "rc2-cbc",
            "bf-cbc",
        ] {
            assert!(ported(n), "{n}");
        }
        for n in [
            "aes-128-ccm",
            "aes-128-ocb",
            "aes-256-wrap",
            "chacha20-poly1305",
            "aes-128-cbc-hmac-sha1",
            "rc4-hmac-md5",
            "aes-128-xts",
        ] {
            assert!(!ported(n), "{n}");
        }
    }

    #[test]
    fn gcm_parameters_read_as_c_reads_them() {
        let mut w = Writer::new();
        w.seq(|w| {
            w.octets(&[7; 12]).small_uint(16);
        });
        assert_eq!(gcm_iv(&w.finish()), Some(vec![7; 12]));
        let mut w = Writer::new();
        w.seq(|w| {
            w.octets(&[7; 16]).small_uint(16);
        });
        assert_eq!(gcm_iv(&w.finish()), None);
    }
}
