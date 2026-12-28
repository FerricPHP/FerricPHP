// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! X.509 certificates: `openssl_x509_*`.

use crate::args::{CertArg, Certificate, KeyArg, VerifyStore};
use crate::error::PhpResult;
use crate::evp;
use crate::ffi::{self, Asn1Str, Bio, CheckCert, ExtText, NameRef, X509Cert, X509Stack};
use crate::util::{bin2hex, timegm};
use crate::value::{BoolOrInt, PhpArray, PhpValue};
use crate::{cert, OpenSsl};

/// What [`OpenSsl::fingerprint_der`] failed at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FingerprintError {
    /// "Unknown digest algorithm".
    UnknownDigest,
    /// "Could not generate signature".
    DigestFailed,
}

fn lossy(b: &[u8]) -> String {
    php_runtime::message::text(b).into_owned()
}

impl OpenSsl {
    /// `php_openssl_add_assoc_name_entry`: subject/issuer as an array,
    /// repeated attributes collected into nested arrays.
    pub(crate) fn name_entries(&mut self, name: NameRef<'_>, short_names: bool) -> PhpArray {
        let mut out = PhpArray::new();
        for e in name.entries() {
            let key = if short_names {
                ffi::nid2sn(e.nid)
            } else {
                ffi::nid2ln(e.nid)
            }
            .unwrap_or_default();
            let Some(value) = e.value else {
                self.store_errors();
                continue;
            };
            let k = crate::value::Key::Str(key.into_bytes());
            match out.get_mut(&k) {
                Some(PhpValue::Array(a)) => a.push(PhpValue::Str(value)),
                Some(slot @ PhpValue::Str(_)) => {
                    let old = std::mem::replace(slot, PhpValue::Null);
                    let mut a = PhpArray::new();
                    a.push(old);
                    a.push(PhpValue::Str(value));
                    *slot = PhpValue::Array(a);
                }
                Some(_) => {}
                None => out.set(k, PhpValue::Str(value)),
            }
        }
        out
    }

    /// `php_openssl_asn1_time_to_time_t`.
    pub(crate) fn asn1_time_to_time_t(&mut self, t: &Asn1Str) -> i64 {
        if t.kind != ffi::V_ASN1_UTCTIME && t.kind != ffi::V_ASN1_GENERALIZEDTIME {
            self.warn("Illegal ASN1 data type for timestamp");
            return -1;
        }
        let b = &t.data;
        if b.contains(&0) {
            self.warn("Illegal length in timestamp");
            return -1;
        }
        let len = b.len();
        if len < 13 || (t.kind == ffi::V_ASN1_GENERALIZEDTIME && len < 15) {
            self.warn(format!(
                "Unable to parse time string {} correctly",
                lossy(b)
            ));
            return -1;
        }
        // atoi() on each field, as php_openssl_asn1_time_to_time_t() reads them.
        let atoi = |s: &[u8]| i64::from(php_support::atoi(s));
        let sec = atoi(&b[len - 3..]);
        let min = atoi(&b[len - 5..len - 3]);
        let hour = atoi(&b[len - 7..len - 5]);
        let mday = atoi(&b[len - 9..len - 7]);
        let mon = atoi(&b[len - 11..len - 9]) - 1;
        let year = if t.kind == ffi::V_ASN1_UTCTIME {
            let y = atoi(&b[len - 13..len - 11]);
            1900 + if y < 68 { y + 100 } else { y }
        } else {
            atoi(&b[len - 15..len - 11])
        };
        timegm(year, mon, mday, hour, min, sec)
    }

    /// `openssl_x509_read()`.
    pub fn x509_read(&mut self, cert: CertArg<'_>) -> PhpResult<Option<Certificate>> {
        let Some(c) = self.cert_from_arg(cert, 1)? else {
            self.warn("X.509 Certificate cannot be retrieved");
            return Ok(None);
        };
        Ok(Some(c.into_owned()))
    }

    /// `openssl_x509_free()`: a no-op.
    pub fn x509_free(&mut self, _cert: &Certificate) {}

    /// `openssl_x509_parse()`. `Ok(None)` = `false`.
    pub fn x509_parse(
        &mut self,
        cert: CertArg<'_>,
        short_names: bool,
    ) -> PhpResult<Option<PhpArray>> {
        let Some(c) = self.cert_from_arg(cert, 1)? else {
            return Ok(None);
        };
        if let Some(rc) = c.rust() {
            return Ok(self.x509_parse_rust(rc, c.cert(), short_names));
        }
        let Some(x) = c.get() else {
            self.store_errors();
            return Ok(None);
        };
        Ok(self.x509_parse_cert(x, short_names))
    }

    /// `php_openssl_add_assoc_name_entry` over a decoded name.
    pub(crate) fn name_entries_rust(&mut self, name: &cert::Name, short_names: bool) -> PhpArray {
        let mut out = PhpArray::new();
        for e in &name.entries {
            let nid = cert::obj2nid(&e.oid);
            let key = if short_names {
                cert::nid2sn(nid)
            } else {
                cert::nid2ln(nid)
            }
            .unwrap_or_default();
            let value = if e.kind == cert::vt::UTF8STRING {
                Some(e.value.clone())
            } else {
                cert::to_utf8(e.kind, &e.value)
            };
            let Some(value) = value else {
                self.store_errors();
                continue;
            };
            let k = crate::value::Key::Str(key.into_bytes());
            match out.get_mut(&k) {
                Some(PhpValue::Array(a)) => a.push(PhpValue::Str(value)),
                Some(slot @ PhpValue::Str(_)) => {
                    let old = std::mem::replace(slot, PhpValue::Null);
                    let mut a = PhpArray::new();
                    a.push(old);
                    a.push(PhpValue::Str(value));
                    *slot = PhpValue::Array(a);
                }
                Some(_) => {}
                None => out.set(k, PhpValue::Str(value)),
            }
        }
        out
    }

    /// `openssl_x509_parse` over the Rust decoding; the extension printers
    /// not ported yet still run on libcrypto's copy `cx`.
    fn x509_parse_rust(
        &mut self,
        x: &cert::Cert,
        cx: &Certificate,
        short: bool,
    ) -> Option<PhpArray> {
        let cache = &cx.purposes;
        let mut out = PhpArray::new();
        let Some(name) = x.subject.oneline() else {
            self.store_errors();
            return None;
        };
        out.set("name", PhpValue::Str(name));
        let subject = self.name_entries_rust(&x.subject, short);
        out.set("subject", PhpValue::Array(subject));
        out.set("hash", PhpValue::str(format!("{:08x}", x.subject.hash())));
        let issuer = self.name_entries_rust(&x.issuer, short);
        out.set("issuer", PhpValue::Array(issuer));
        out.set("version", PhpValue::Int(x.version));
        out.set("serialNumber", PhpValue::str(x.serial.i2s()));
        out.set("serialNumberHex", PhpValue::str(x.serial.bn2hex()));
        let nb = Asn1Str {
            kind: i32::from(x.not_before.kind),
            data: x.not_before.data.clone(),
        };
        let na = Asn1Str {
            kind: i32::from(x.not_after.kind),
            data: x.not_after.data.clone(),
        };
        out.set("validFrom", PhpValue::Str(nb.data.clone()));
        out.set("validTo", PhpValue::Str(na.data.clone()));
        let t1 = self.asn1_time_to_time_t(&nb);
        out.set("validFrom_time_t", PhpValue::Int(t1));
        let t2 = self.asn1_time_to_time_t(&na);
        out.set("validTo_time_t", PhpValue::Int(t2));
        let sig = x.signature_nid();
        out.set(
            "signatureTypeSN",
            PhpValue::str(cert::nid2sn(sig).unwrap_or_default()),
        );
        out.set(
            "signatureTypeLN",
            PhpValue::str(cert::nid2ln(sig).unwrap_or_default()),
        );
        out.set("signatureTypeNID", PhpValue::Int(i64::from(sig)));

        let mut purposes = PhpArray::new();
        for (id, name, sname) in cert::purpose::PURPOSES {
            let mut sub = PhpArray::new();
            sub.set(0i64, PhpValue::Bool(cache.check_purpose(x, id, false) != 0));
            sub.set(1i64, PhpValue::Bool(cache.check_purpose(x, id, true) != 0));
            sub.set(2i64, PhpValue::str(if short { sname } else { name }));
            purposes.set(i64::from(id), PhpValue::Array(sub));
        }
        out.set("purposes", PhpValue::Array(purposes));

        let mut exts = PhpArray::new();
        let mut crit = PhpArray::new();
        for (i, e) in x.extensions.iter().enumerate() {
            let nid = e.nid();
            let name = if nid == 0 {
                cert::obj2txt(&e.oid, true, 255)
            } else {
                cert::nid2sn(nid).unwrap_or_default()
            };
            if e.critical {
                crit.push(PhpValue::str(&name));
            }
            let text = if nid == cert::ext::NID_SUBJECT_ALT_NAME {
                if let Some(t) = cert::ext::php_subject_alt_name(&e.value) {
                    t
                } else {
                    // libcrypto's decode, which queues C's errors.
                    let Some(ExtText::Text(t)) = cx.ffi().map(|f| f.extension_text(i)) else {
                        self.store_errors();
                        return None;
                    };
                    t
                }
            } else {
                match cert::ext::print(nid, &e.value) {
                    cert::ext::Printed::Text(t) => t,
                    // Nothing raised: the value as it is.
                    cert::ext::Printed::Failed(_) => e.value.clone(),
                    // A value that does not decode, or a printer that fails:
                    // libcrypto's own print, which queues C's errors.
                    _ => match cx.ffi().map_or(ExtText::Failed, |f| f.extension_text(i)) {
                        ExtText::Text(t) => t,
                        ExtText::Unprintable => e.value.clone(),
                        ExtText::Failed => {
                            self.store_errors();
                            return None;
                        }
                    },
                }
            };
            exts.set(name.as_str(), PhpValue::Str(text));
        }
        out.set("extensions", PhpValue::Array(exts));
        if !crit.is_empty() {
            out.set("criticalExtensions", PhpValue::Array(crit));
        }
        Some(out)
    }

    fn x509_parse_cert(&mut self, x: &X509Cert, short: bool) -> Option<PhpArray> {
        let mut out = PhpArray::new();
        let Some(name) = x.subject().oneline() else {
            self.store_errors();
            return None;
        };
        out.set("name", PhpValue::Str(name));
        let subject = self.name_entries(x.subject(), short);
        out.set("subject", PhpValue::Array(subject));
        out.set(
            "hash",
            PhpValue::str(format!("{:08x}", x.subject_name_hash())),
        );
        let issuer = self.name_entries(x.issuer(), short);
        out.set("issuer", PhpValue::Array(issuer));
        out.set("version", PhpValue::Int(x.version()));
        let Some((hex, dec)) = x.serial() else {
            self.store_errors();
            return None;
        };
        out.set("serialNumber", PhpValue::Str(dec));
        out.set("serialNumberHex", PhpValue::Str(hex));
        let nb = x.not_before();
        let na = x.not_after();
        out.set("validFrom", PhpValue::Str(nb.data.clone()));
        out.set("validTo", PhpValue::Str(na.data.clone()));
        let t1 = self.asn1_time_to_time_t(&nb);
        out.set("validFrom_time_t", PhpValue::Int(t1));
        let t2 = self.asn1_time_to_time_t(&na);
        out.set("validTo_time_t", PhpValue::Int(t2));
        if let Some(alias) = x.alias() {
            out.set("alias", PhpValue::Str(alias));
        }
        let sig = x.signature_nid();
        out.set(
            "signatureTypeSN",
            PhpValue::str(ffi::nid2sn(sig).unwrap_or_default()),
        );
        out.set(
            "signatureTypeLN",
            PhpValue::str(ffi::nid2ln(sig).unwrap_or_default()),
        );
        out.set("signatureTypeNID", PhpValue::Int(i64::from(sig)));

        let mut purposes = PhpArray::new();
        for p in ffi::purposes() {
            let mut sub = PhpArray::new();
            sub.set(0i64, PhpValue::Bool(x.check_purpose(p.id, 0) != 0));
            sub.set(1i64, PhpValue::Bool(x.check_purpose(p.id, 1) != 0));
            sub.set(2i64, PhpValue::str(if short { p.sname } else { p.name }));
            purposes.set(i64::from(p.id), PhpValue::Array(sub));
        }
        out.set("purposes", PhpValue::Array(purposes));

        let mut exts = PhpArray::new();
        let mut crit = PhpArray::new();
        for (i, e) in x.extensions().into_iter().enumerate() {
            if e.critical {
                crit.push(PhpValue::str(&e.name));
            }
            let text = match x.extension_text(i) {
                ExtText::Text(t) => t,
                ExtText::Unprintable => e.data,
                ExtText::Failed => {
                    self.store_errors();
                    return None;
                }
            };
            exts.set(e.name.as_str(), PhpValue::Str(text));
        }
        out.set("extensions", PhpValue::Array(exts));
        if !crit.is_empty() {
            out.set("criticalExtensions", PhpValue::Array(crit));
        }
        Some(out)
    }

    /// `php_openssl_check_cert`: 0/1 or another verification result. The
    /// errors of `X509_STORE_CTX_set_purpose` are stored at once, those of
    /// verification only when it fails internally (-1); the others stay
    /// queued, as in C.
    pub(crate) fn check_cert(
        &mut self,
        store: &mut VerifyStore,
        cert: &Certificate,
        untrusted: Option<&X509Stack>,
        purpose: i32,
    ) -> i32 {
        let (params, ffi_purpose) = if purpose < 0 {
            ((0, 0), -1)
        } else if let Some(p) = cert::vfy::set_purpose(purpose) {
            (p, purpose)
        } else {
            self.store_errors();
            ((0, 0), -1)
        };
        if let VerifyStore::Rust { store: rs, .. } = store {
            if let Some(r) = check_cert_rust(rs, cert, untrusted, params) {
                if r < 0 {
                    self.store_errors();
                }
                return r;
            }
        }
        let built;
        let st = match store {
            VerifyStore::Ffi(s) => &*s,
            VerifyStore::Rust { locs, .. } => {
                let Some(s) = self.replay_locations(locs) else {
                    return 0;
                };
                built = s;
                &built
            }
        };
        let Some(x) = cert.ffi() else {
            self.store_errors();
            return 0;
        };
        match ffi::check_cert(st, x, untrusted, ffi_purpose) {
            CheckCert::NoMemory => {
                self.store_errors();
                self.warn("Memory allocation failure");
                0
            }
            CheckCert::InitFailed => {
                self.store_errors();
                self.warn("Certificate store initialization failed");
                0
            }
            CheckCert::Verified { result, .. } => {
                if result < 0 {
                    self.store_errors();
                }
                result
            }
        }
    }

    /// `openssl_x509_checkpurpose()`. `cainfo` items are pre-converted to
    /// strings by the VM.
    pub fn x509_checkpurpose(
        &mut self,
        cert: CertArg<'_>,
        purpose: i64,
        cainfo: &[Vec<u8>],
        untrusted_file: Option<&[u8]>,
    ) -> PhpResult<BoolOrInt> {
        let mut untrusted = None;
        if let Some(f) = untrusted_file {
            match self.load_all_certs_from_file(f, 4)? {
                Some(s) => untrusted = Some(s),
                None => return Ok(BoolOrInt::Int(-1)),
            }
        }
        let Some(mut store) = self.setup_verify_store(cainfo, 3)? else {
            return Ok(BoolOrInt::Int(-1));
        };
        let Some(c) = self.cert_from_arg(cert, 1)? else {
            return Ok(BoolOrInt::Int(-1));
        };
        #[allow(clippy::cast_possible_truncation)]
        let ret = self.check_cert(&mut store, c.cert(), untrusted.as_ref(), purpose as i32);
        Ok(if ret == 0 || ret == 1 {
            BoolOrInt::Bool(ret == 1)
        } else {
            BoolOrInt::Int(i64::from(ret))
        })
    }

    /// `openssl_x509_fingerprint()`.
    pub fn x509_fingerprint(
        &mut self,
        cert: CertArg<'_>,
        digest_algo: &[u8],
        binary: bool,
    ) -> PhpResult<Option<Vec<u8>>> {
        let Some(c) = self.cert_from_arg(cert, 1)? else {
            self.warn("X.509 Certificate cannot be retrieved");
            return Ok(None);
        };
        Ok(self.x509_fingerprint_raw(c.cert().der(), digest_algo, binary))
    }

    /// `php_openssl_x509_fingerprint`.
    pub(crate) fn x509_fingerprint_raw(
        &mut self,
        der: &[u8],
        method: &[u8],
        raw: bool,
    ) -> Option<Vec<u8>> {
        match self.fingerprint_der(|| Some(der.to_vec()), method, raw) {
            Ok(d) => Some(d),
            Err(FingerprintError::UnknownDigest) => {
                self.warn("Unknown digest algorithm");
                None
            }
            Err(FingerprintError::DigestFailed) => {
                self.warn("Could not generate signature");
                None
            }
        }
    }

    /// `php_openssl_x509_fingerprint` without its warning, for a
    /// certificate whose DER encoding `der` produces: the digest lookup,
    /// then `X509_digest`, its errors stored when it fails. TLS peer
    /// verification raises the warnings as stream errors.
    pub fn fingerprint_der(
        &mut self,
        der: impl FnOnce() -> Option<Vec<u8>>,
        method: &[u8],
        raw: bool,
    ) -> Result<Vec<u8>, FingerprintError> {
        let Some(md) = evp::digest::Md::by_name(method) else {
            return Err(FingerprintError::UnknownDigest);
        };
        let d = der().and_then(|der| md.item_digest(&der));
        let Some(d) = d else {
            self.store_errors();
            return Err(FingerprintError::DigestFailed);
        };
        Ok(if raw { d } else { bin2hex(&d) })
    }

    /// `openssl_x509_check_private_key()`. Like C it stores no errors: they
    /// stay queued for the next call that does.
    pub fn x509_check_private_key(
        &mut self,
        cert: CertArg<'_>,
        private_key: &KeyArg<'_>,
    ) -> PhpResult<bool> {
        let Some(c) = self.cert_from_arg(cert, 1)? else {
            return Ok(false);
        };
        let Some(key) = self.pkey_from_arg(private_key, false, Some(b""), 2)? else {
            return Ok(false);
        };
        Ok(Self::check_private_key(c.cert(), &key))
    }

    /// `X509_check_private_key(x, key)`: the port where the certificate
    /// and its key decode here, else libcrypto's, which raises C's errors
    /// for a key it cannot decode either.
    pub(crate) fn check_private_key(x: &Certificate, key: &crate::pk::Pkey) -> bool {
        let rc = x.rust().filter(|rc| {
            let mark = crate::pk::err::set_mark();
            let ok = crate::pk::Pkey::from_spki(&rc.spki).is_some();
            crate::pk::err::pop_to_mark(mark);
            ok
        });
        match rc {
            Some(rc) => cert::verify::check_private_key(rc, key),
            None => key
                .to_ffi()
                .is_some_and(|k| x.ffi().is_some_and(|f| f.check_private_key(&k))),
        }
    }

    /// `X509_print`: the text printed here, or by libcrypto where it is
    /// not ported yet.
    fn x509_print_bytes(x: &Certificate) -> Option<Vec<u8>> {
        if let Some(t) = x.rust().and_then(cert::text::x509_print) {
            return Some(t);
        }
        let f = x.ffi()?;
        let bio = Bio::mem()?;
        f.print(&bio).then(|| bio.contents())
    }

    /// `PEM_write_bio_X509`.
    fn x509_pem_bytes(x: &Certificate) -> Vec<u8> {
        crate::pk::pem::write_block("CERTIFICATE", b"", x.der())
    }

    /// `openssl_x509_verify()`: 1, 0, or -1.
    pub fn x509_verify(&mut self, cert: CertArg<'_>, public_key: &KeyArg<'_>) -> PhpResult<i64> {
        let Some(c) = self.cert_from_arg(cert, 1)? else {
            return Ok(-1);
        };
        let Some(key) = self.pkey_from_arg(public_key, true, None, 2)? else {
            return Ok(-1);
        };
        let r = c
            .rust()
            .and_then(|rc| cert::verify::x509_verify(rc, &key))
            .unwrap_or_else(|| {
                key.to_ffi()
                    .and_then(|k| c.get().map(|f| f.verify(&k)))
                    .unwrap_or(-1)
            });
        if r < 0 {
            self.store_errors();
        }
        Ok(i64::from(r))
    }

    /// `openssl_x509_export()`: the text for `$output`, or `None` (false).
    pub fn x509_export(&mut self, cert: CertArg<'_>, no_text: bool) -> PhpResult<Option<Vec<u8>>> {
        let Some(c) = self.cert_from_arg(cert, 1)? else {
            self.warn("X.509 Certificate cannot be retrieved");
            return Ok(None);
        };
        let mut out = Vec::new();
        if !no_text {
            let Some(text) = Self::x509_print_bytes(c.cert()) else {
                self.store_errors();
                return Ok(None);
            };
            out.extend_from_slice(&text);
        }
        out.extend_from_slice(&Self::x509_pem_bytes(c.cert()));
        Ok(Some(out))
    }

    /// `openssl_x509_export_to_file()`.
    pub fn x509_export_to_file(
        &mut self,
        cert: CertArg<'_>,
        output_filename: &[u8],
        no_text: bool,
    ) -> PhpResult<bool> {
        use std::io::Write as _;
        let Some(c) = self.cert_from_arg(cert, 1)? else {
            self.warn("X.509 Certificate cannot be retrieved");
            return Ok(false);
        };
        let Some(path) = self.check_plain_path(output_filename, 2)? else {
            return Ok(false);
        };
        let Some(mut file) = crate::pk::err::fopen(&path, true) else {
            self.store_errors();
            self.warn(format!("Error opening file {}", lossy(&path)));
            self.store_errors();
            return Ok(false);
        };
        if !no_text {
            let Some(text) = Self::x509_print_bytes(c.cert()) else {
                self.store_errors();
                return Ok(false);
            };
            if file.write_all(&text).is_err() {
                self.store_errors();
                return Ok(false);
            }
        }
        if file.write_all(&Self::x509_pem_bytes(c.cert())).is_ok() {
            Ok(true)
        } else {
            self.store_errors();
            Ok(false)
        }
    }
}

/// `X509_verify_cert` here: `None` when libcrypto must verify, the error
/// queue and the certificate's extension cache then as they were.
fn check_cert_rust(
    store: &mut cert::vfy::Store,
    c: &Certificate,
    untrusted: Option<&X509Stack>,
    purpose: (i32, i32),
) -> Option<i32> {
    let leaf = c.rust()?;
    let saved = evp::err_snapshot();
    let cache = c.purposes.saved();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    let r = (|| {
        let entries = match untrusted {
            None => None,
            Some(sk) => Some(
                sk.ders()
                    .ok_or(cert::vfy::Unsupported)?
                    .iter()
                    .map(|d| cert::vfy::Entry::from_der(d))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
        };
        cert::vfy::verify_cert(store, leaf, &c.purposes, entries.as_deref(), purpose, now)
    })();
    if let Ok(v) = r {
        return Some(v.result);
    }
    evp::err_restore(saved);
    c.purposes.restore(cache);
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_conversion() {
        let mut o = OpenSsl::new();
        let t = Asn1Str {
            kind: ffi::V_ASN1_UTCTIME,
            data: b"080515203041Z".to_vec(),
        };
        assert_eq!(o.asn1_time_to_time_t(&t), 1_210_883_441);
        let t = Asn1Str {
            kind: ffi::V_ASN1_GENERALIZEDTIME,
            data: b"20500101000000Z".to_vec(),
        };
        assert_eq!(o.asn1_time_to_time_t(&t), 2_524_608_000);
        let t = Asn1Str {
            kind: ffi::V_ASN1_UTCTIME,
            data: b"0805".to_vec(),
        };
        assert_eq!(o.asn1_time_to_time_t(&t), -1);
        assert_eq!(
            o.take_diagnostics()[0].message,
            "Unable to parse time string 0805 correctly"
        );
    }
}
