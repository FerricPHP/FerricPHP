// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Certificate signing requests: `openssl_csr_*`.

use crate::args::{
    AsymmetricKey, CertArg, Certificate, CertificateSigningRequest, CsrArg, CsrRef, KeyArg,
};
use crate::cert::mbstr::Inform;
use crate::cert::newcert;
use crate::cert::v3conf::{self, Fail};
use crate::cert::x509att::{self, Attrs};
use crate::cert::x509name::NameBuilder;
use crate::config::{conf_get_string, ConfigArgs, ReqConfig};
use crate::error::PhpResult;
use crate::ffi::{self, Bio, ExtTarget, Pkey, X509Cert, X509Name, X509Req};
use crate::value::{Key, PhpArray, PhpValue};
use crate::OpenSsl;

fn lossy(b: &[u8]) -> String {
    php_runtime::message::text(b).into_owned()
}

/// `LONG_MAX / 86400`.
const MAX_DAYS: i64 = i64::MAX / 86400;

/// `NID_sm2`: SM2 signatures are not ported and still go to libcrypto.
const NID_SM2: i32 = 1172;

/// A C string's bytes: up to the first NUL.
fn cstr(b: &[u8]) -> &[u8] {
    b.iter().position(|&c| c == 0).map_or(b, |i| &b[..i])
}

/// What a Rust attempt leaves that libcrypto's run after it must not
/// see: the diagnostics, PHP's error ring and OpenSSL's queue before it.
struct Attempt {
    diagnostics: usize,
    errors: Option<crate::error::ErrorQueue>,
    queue: crate::evp::Errors,
}

impl OpenSsl {
    fn attempt(&self) -> Attempt {
        Attempt {
            diagnostics: self.diagnostics.len(),
            errors: self.errors,
            queue: crate::evp::err_snapshot(),
        }
    }

    fn undo(&mut self, a: &Attempt) {
        self.diagnostics.truncate(a.diagnostics);
        self.errors = a.errors;
        crate::evp::err_restore(a.queue);
    }
}

/// Where a Rust `openssl_csr_sign` ends: a certificate, or `false`.
enum Signing {
    Cert(Box<Certificate>),
    False,
}

/// The parameters of `openssl_csr_sign` past the request and key.
struct SignArgs<'a> {
    ca: Option<&'a Certificate>,
    days: i64,
    serial: i64,
    serial_hex: Option<&'a [u8]>,
}

/// Return value of `openssl_csr_new`.
#[derive(Debug)]
pub enum CsrNewReturn {
    /// `false`.
    False,
    /// `true` (the request was built but signing it failed).
    True,
    /// The new request object.
    Csr(CertificateSigningRequest),
}

/// Result of [`OpenSsl::csr_new`].
#[derive(Debug)]
pub struct CsrNew {
    /// The PHP return value.
    pub ret: CsrNewReturn,
    /// A freshly generated key to assign to `$private_key` (by reference);
    /// `None` leaves the variable untouched.
    pub generated_key: Option<AsymmetricKey>,
}

impl OpenSsl {
    /// Converts a DN/attribute value like `zval_try_get_string`.
    fn value_string(&mut self, v: &PhpValue) -> Vec<u8> {
        v.to_php_string().unwrap_or_else(|| {
            if matches!(v, PhpValue::Array(_)) {
                self.diagnostics.push(crate::error::Diagnostic {
                    level: crate::error::Level::EngineWarning,
                    message: "Array to string conversion".into(),
                });
                b"Array".to_vec()
            } else {
                Vec::new()
            }
        })
    }

    /// `php_openssl_csr_add_subj_entry`.
    fn csr_add_subj_entry(&mut self, item: &PhpValue, subj: &X509Name, nid: i32) -> bool {
        let s = self.value_string(item);
        if subj.add_by_nid(nid, &s) {
            return true;
        }
        self.store_errors();
        let shown = lossy(&s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]);
        self.warn(format!(
            "dn: add_entry_by_NID {nid} -> {shown} (failed; check error queue and value of string_mask OpenSSL option if illegal characters are reported)"
        ));
        false
    }

    /// `php_openssl_csr_add_subj_entry` over the name built here.
    fn csr_add_subj_entry_rust(
        &mut self,
        item: &PhpValue,
        subj: &mut NameBuilder,
        nid: i32,
    ) -> bool {
        let s = self.value_string(item);
        // X509_NAME_add_entry_by_NID(…, -1, -1, 0): the C string.
        if subj.add_entry_by_nid(nid, Inform::Utf8, cstr(&s), -1, 0) {
            return true;
        }
        self.store_errors();
        let shown = lossy(cstr(&s));
        self.warn(format!(
            "dn: add_entry_by_NID {nid} -> {shown} (failed; check error queue and value of string_mask OpenSSL option if illegal characters are reported)"
        ));
        false
    }

    /// `php_openssl_csr_make` over a request built here: its subject and
    /// attributes, or `None` after the failure's diagnostics.
    fn csr_make_rust(
        &mut self,
        req: &ReqConfig,
        dn: &PhpArray,
        attribs: Option<&PhpArray>,
    ) -> Option<(NameBuilder, Attrs)> {
        let conf = &req.req_config;
        let sec = Some(&req.section_name[..]);
        let Some(dn_sect) = conf.get_string(sec, b"distinguished_name") else {
            self.store_errors();
            return None;
        };
        let Some(dn_sk) = conf.section(&dn_sect) else {
            self.store_errors();
            return None;
        };
        let attr_sk: Option<&[crate::nconf::ConfValue]> =
            match conf_get_string(conf, sec, "attributes") {
                None => None,
                Some(s) => {
                    let Some(sk) = conf.section(&s) else {
                        self.store_errors();
                        return None;
                    };
                    Some(sk)
                }
            };
        let mut subj = NameBuilder::new();
        for (k, item) in dn.iter() {
            let Key::Str(name) = k else { continue };
            let nid = crate::obj::txt2nid_raising(name);
            if nid == 0 {
                self.warn(format!("dn: {} is not a recognized name", lossy(name)));
                continue;
            }
            if let PhpValue::Array(items) = item {
                for sub in items.values() {
                    if !self.csr_add_subj_entry_rust(sub, &mut subj, nid) {
                        return None;
                    }
                }
            } else if !self.csr_add_subj_entry_rust(item, &mut subj, nid) {
                return None;
            }
        }
        for v in dn_sk {
            let name = cstr(&v.name);
            if name.len() < 9 || !name.ends_with(b"_default") {
                continue;
            }
            let mut ty = &name[..(name.len() - 8).min(200)];
            if let Some(p) = ty.iter().position(|&c| c == b':' || c == b',' || c == b'.') {
                if p + 1 < ty.len() {
                    ty = &ty[p + 1..];
                }
            }
            let nid = crate::obj::txt2nid_raising(ty);
            if subj.index_by_nid(nid, -1) >= 0 {
                continue;
            }
            if !subj.add_entry_by_txt(ty, Inform::Utf8, cstr(&v.value), -1, 0) {
                self.store_errors();
                self.warn(format!(
                    "add_entry_by_txt {} -> {} (failed)",
                    lossy(ty),
                    lossy(cstr(&v.value))
                ));
                return None;
            }
            if subj.entry_count() == 0 {
                self.warn("No objects specified in config file");
                return None;
            }
        }
        let mut attrs = Attrs::default();
        if let Some(attribs) = attribs {
            for (k, item) in attribs.iter() {
                let Key::Str(name) = k else {
                    self.warn("attributes: numeric fild names are not supported");
                    continue;
                };
                let nid = crate::obj::txt2nid_raising(name);
                if nid == 0 {
                    self.warn(format!(
                        "attributes: {} is not a recognized attribute name",
                        lossy(name)
                    ));
                    continue;
                }
                let s = self.value_string(item);
                if !attrs.add1_by_nid(nid, Inform::Utf8, &s) {
                    self.store_errors();
                    self.warn(format!(
                        "attributes: add_attr_by_NID {nid} -> {} (failed)",
                        lossy(&s)
                    ));
                    return None;
                }
            }
            for v in attr_sk.into_iter().flatten() {
                let nid = crate::obj::txt2nid_raising(&v.name);
                if attrs.index_by_nid(nid) >= 0 {
                    continue;
                }
                if !attrs.add1_by_txt(&v.name, Inform::Utf8, cstr(&v.value)) {
                    self.store_errors();
                    self.warn(format!(
                        "add1_attr_by_txt {} -> {} (failed; check error queue and value of string_mask OpenSSL option if illegal characters are reported)",
                        lossy(cstr(&v.name)),
                        lossy(cstr(&v.value))
                    ));
                    return None;
                }
            }
        }
        Some((subj, attrs))
    }

    /// `openssl_csr_new` from the key on, with the request built and
    /// signed here; `None` where libcrypto has to build it.
    fn csr_new_rust(
        &mut self,
        req: &ReqConfig,
        rkey: &crate::pk::Pkey,
        dn: &PhpArray,
        attribs: Option<&PhpArray>,
    ) -> Option<CsrNewReturn> {
        #[cfg(test)]
        if tests::FFI_ONLY.with(std::cell::Cell::get) {
            return None;
        }
        if crate::cert::verify::key_type(rkey) == NID_SM2 {
            return None;
        }
        let md = req.md?;
        // X509_REQ_set_pubkey's encoding.
        let spki = rkey.spki_der()?;
        let Some((mut subj, mut attrs)) = self.csr_make_rust(req, dn, attribs) else {
            return Some(CsrNewReturn::False);
        };
        // An object from a name with no OID does not encode, which
        // libcrypto finds only when it signs.
        if !subj.encodable() || !attrs.encodable() {
            return None;
        }
        if let Some(sect) = &req.request_extensions_section {
            // X509V3_EXT_REQ_add_nconf(conf, ctx, sect, csr).
            let mut exts = Vec::new();
            let r = {
                let mut ctx = v3conf::Ctx {
                    test: false,
                    subject: Some(v3conf::Subject {
                        name: &mut subj,
                        spki: &spki,
                    }),
                    issuer: v3conf::Issuer::None,
                };
                v3conf::add_nconf_sk(&req.req_config, &mut ctx, sect, Some(&mut exts))
            };
            let ok = match r {
                Ok(()) => exts.is_empty() || attrs.add_extensions(&v3conf::extensions_der(&exts)),
                Err(Fail::Error) => false,
                Err(Fail::Unsupported) => return None,
            };
            if !ok {
                self.store_errors();
                self.warn(format!("Error loading extension section {}", lossy(sect)));
                return Some(CsrNewReturn::False);
            }
        }
        let subject = subj.to_der();
        let Some(signed) = crate::cert::spki::sign_item(rkey, md, |_| {
            x509att::req_info_der(&subject, &spki, &attrs)
        }) else {
            self.store_errors();
            self.warn("Error signing request");
            return Some(CsrNewReturn::True);
        };
        let der = signed.to_der();
        let order: Vec<Vec<u8>> = attrs.list.iter().map(|a| a.oid.clone()).collect();
        // X509_REQ_print follows the order the attributes were added in;
        // where the DER's differs, the text must come from here.
        let decoded = crate::cert::req::Req::decode(&der)?;
        if !Self::printable_in_order(&decoded, &order) {
            return None;
        }
        Some(CsrNewReturn::Csr(CertificateSigningRequest::from_rust(
            der,
            decoded,
            Some(order),
        )))
    }

    /// Whether `r`, built with its attributes added in `order`, prints the
    /// same from its DER: the attributes other than the requested
    /// extensions (printed apart) keep that order there, or the printer
    /// here takes it.
    fn printable_in_order(r: &crate::cert::req::Req, order: &[Vec<u8>]) -> bool {
        let shown =
            |oid: &&Vec<u8>| !crate::cert::req::EXT_NIDS.contains(&crate::cert::obj2nid(oid));
        let built: Vec<&Vec<u8>> = order.iter().filter(shown).collect();
        let stored: Vec<&Vec<u8>> = r.attributes.iter().map(|a| &a.oid).filter(shown).collect();
        built == stored
            || crate::cert::text::req_print(&Self::reordered(r.clone(), order)).is_some()
    }

    /// `r` with its attributes in `order`.
    fn reordered(mut r: crate::cert::req::Req, order: &[Vec<u8>]) -> crate::cert::req::Req {
        r.attributes
            .sort_by_key(|a| order.iter().position(|o| *o == a.oid));
        r
    }

    /// `php_openssl_csr_make`.
    fn csr_make(
        &mut self,
        req: &ReqConfig,
        key: &Pkey,
        csr: &X509Req,
        dn: &PhpArray,
        attribs: Option<&PhpArray>,
    ) -> bool {
        let conf = &req.req_config;
        let sec = Some(&req.section_name[..]);
        let Some(dn_sect) = conf.get_string(sec, b"distinguished_name") else {
            self.store_errors();
            return false;
        };
        let Some(dn_sk) = conf.section(&dn_sect) else {
            self.store_errors();
            return false;
        };
        let attr_sk: Option<&[crate::nconf::ConfValue]> =
            match conf_get_string(conf, sec, "attributes") {
                None => None,
                Some(s) => {
                    let Some(sk) = conf.section(&s) else {
                        self.store_errors();
                        return false;
                    };
                    Some(sk)
                }
            };
        if !csr.set_version(0) {
            self.store_errors();
            return false;
        }
        let Some(subj) = X509Name::new() else {
            self.store_errors();
            return false;
        };
        for (k, item) in dn.iter() {
            let Key::Str(name) = k else { continue };
            let nid = ffi::txt2nid(name);
            if nid == 0 {
                self.warn(format!("dn: {} is not a recognized name", lossy(name)));
                continue;
            }
            if let PhpValue::Array(items) = item {
                for sub in items.values() {
                    if !self.csr_add_subj_entry(sub, &subj, nid) {
                        return false;
                    }
                }
            } else if !self.csr_add_subj_entry(item, &subj, nid) {
                return false;
            }
        }
        for v in dn_sk {
            let name = &v.name;
            if name.len() < 9 || !name.ends_with(b"_default") {
                continue;
            }
            let mut ty = &name[..(name.len() - 8).min(200)];
            if let Some(p) = ty.iter().position(|&c| c == b':' || c == b',' || c == b'.') {
                if p + 1 < ty.len() {
                    ty = &ty[p + 1..];
                }
            }
            let nid = ffi::txt2nid(ty);
            if subj.index_by_nid(nid) >= 0 {
                continue;
            }
            if !subj.add_by_txt(ty, &v.value) {
                self.store_errors();
                self.warn(format!(
                    "add_entry_by_txt {} -> {} (failed)",
                    lossy(ty),
                    lossy(&v.value)
                ));
                return false;
            }
            if subj.entry_count() == 0 {
                self.warn("No objects specified in config file");
                return false;
            }
        }
        if !csr.set_subject(&subj) {
            self.store_errors();
            return false;
        }
        if let Some(attribs) = attribs {
            for (k, item) in attribs.iter() {
                let Key::Str(name) = k else {
                    self.warn("attributes: numeric fild names are not supported");
                    continue;
                };
                let nid = ffi::txt2nid(name);
                if nid == 0 {
                    self.warn(format!(
                        "attributes: {} is not a recognized attribute name",
                        lossy(name)
                    ));
                    continue;
                }
                let s = self.value_string(item);
                if !csr.add_attr_by_nid(nid, &s) {
                    self.store_errors();
                    self.warn(format!(
                        "attributes: add_attr_by_NID {nid} -> {} (failed)",
                        lossy(&s)
                    ));
                    return false;
                }
            }
            for v in attr_sk.into_iter().flatten() {
                let nid = ffi::txt2nid(&v.name);
                if csr.attr_index(nid) >= 0 {
                    continue;
                }
                if !csr.add_attr_by_txt(&v.name, &v.value) {
                    self.store_errors();
                    self.warn(format!(
                        "add1_attr_by_txt {} -> {} (failed; check error queue and value of string_mask OpenSSL option if illegal characters are reported)",
                        lossy(&v.name),
                        lossy(&v.value)
                    ));
                    return false;
                }
            }
        }
        if !csr.set_pubkey(key) {
            self.store_errors();
        }
        true
    }

    /// `openssl_csr_new()`. `private_key` is the current value of the
    /// by-reference `$private_key` (`None` when it is `null`).
    pub fn csr_new(
        &mut self,
        dn: &PhpArray,
        private_key: Option<&KeyArg<'_>>,
        options: Option<&PhpArray>,
        extra_attributes: Option<&PhpArray>,
    ) -> PhpResult<CsrNew> {
        let mut pending = None;
        let r = self.csr_new_inner(dn, private_key, options, extra_attributes, &mut pending);
        match pending {
            Some(e) => Err(e),
            None => r,
        }
    }

    fn csr_new_inner(
        &mut self,
        dn: &PhpArray,
        private_key: Option<&KeyArg<'_>>,
        options: Option<&PhpArray>,
        extra_attributes: Option<&PhpArray>,
        pending: &mut Option<crate::Throw>,
    ) -> PhpResult<CsrNew> {
        let mut result = CsrNew {
            ret: CsrNewReturn::False,
            generated_key: None,
        };
        let args = options.map(ConfigArgs::from_array);
        let Some(req) = self.parse_config(args.as_ref())? else {
            return Ok(result);
        };
        // PHP keeps going after a ValueError from the key conversion and
        // only surfaces the exception when the function returns.
        let mut key = match private_key {
            Some(k) => self.pkey_from_arg(k, false, None, 2).unwrap_or_else(|e| {
                *pending = Some(e);
                None
            }),
            None => None,
        };
        let mut we_made_the_key = false;
        if key.is_none() {
            key = self.generate_private_key(&req);
            we_made_the_key = true;
        }
        let Some(rkey) = key else {
            self.warn("Unable to generate a private key");
            return Ok(result);
        };
        // Built here, or by libcrypto with the attempt's diagnostics and
        // errors taken back.
        let attempt = self.attempt();
        if let Some(ret) = self.csr_new_rust(&req, &rkey, dn, extra_attributes) {
            if we_made_the_key && !matches!(ret, CsrNewReturn::False) {
                result.generated_key = Some(AsymmetricKey {
                    pkey: rkey,
                    is_private: true,
                });
            }
            result.ret = ret;
            return Ok(result);
        }
        self.undo(&attempt);
        let Some(key) = rkey.to_ffi() else {
            self.store_errors();
            return Ok(result);
        };
        let Some(csr) = X509Req::new() else {
            self.store_errors();
            return Ok(result);
        };
        if !self.csr_make(&req, &key, &csr, dn, extra_attributes) {
            return Ok(result);
        }
        if let Some(sect) = &req.request_extensions_section {
            if !req
                .ffi_conf()
                .is_some_and(|f| f.add_extensions(sect, &ExtTarget::Req(&csr)))
            {
                self.store_errors();
                self.warn(format!("Error loading extension section {}", lossy(sect)));
                return Ok(result);
            }
        }
        result.ret = CsrNewReturn::True;
        if csr.sign(&key, req.ffi_digest()) {
            if let Some(wrapped) = CertificateSigningRequest::new(csr) {
                result.ret = CsrNewReturn::Csr(wrapped);
            } else {
                self.store_errors();
                self.warn("Error signing request");
            }
        } else {
            self.store_errors();
            self.warn("Error signing request");
        }
        if we_made_the_key {
            result.generated_key = Some(AsymmetricKey {
                pkey: rkey,
                is_private: true,
            });
        }
        Ok(result)
    }

    /// `openssl_csr_sign` from the request's key on, with the certificate
    /// built and signed here; `None` where libcrypto has to.
    fn csr_sign_rust(
        &mut self,
        csr: &CertificateSigningRequest,
        rkey: &crate::pk::Pkey,
        req: &ReqConfig,
        a: &SignArgs<'_>,
    ) -> Option<Signing> {
        #[cfg(test)]
        if tests::FFI_ONLY.with(std::cell::Cell::get) {
            return None;
        }
        if crate::cert::verify::key_type(rkey) == NID_SM2 {
            return None;
        }
        let md = req.md?;
        let ca = match a.ca {
            Some(c) => Some(c.rust()?),
            None => None,
        };
        let r = csr.rust()?;
        // X509_REQ_get_pubkey: a key libcrypto cannot decode is left to it.
        let key = {
            let mark = crate::pk::err::set_mark();
            let k = crate::pk::Pkey::from_spki(&r.spki);
            crate::pk::err::pop_to_mark(mark);
            k?
        };
        match crate::cert::verify::item_verify(
            &r.sig_alg,
            r.sig_unused,
            &r.signature,
            &r.tbs,
            &key,
        )? {
            i if i < 0 => {
                self.store_errors();
                self.warn("Signature verification problems");
                return Some(Signing::False);
            }
            0 => {
                self.warn("Signature did not match the certificate request");
                return Some(Signing::False);
            }
            _ => {}
        }
        let serial = match a.serial_hex {
            Some(hex) if hex.len() > 200 => {
                self.warn("Error parsing serial number because it is too long");
                return Some(Signing::False);
            }
            Some(hex) => {
                let Some(mag) = newcert::a2i_integer(hex) else {
                    self.store_errors();
                    self.warn("Error parsing serial number");
                    return Some(Signing::False);
                };
                newcert::positive_contents(&mag)
            }
            None => newcert::int64_contents(a.serial),
        };
        // X509_set_subject_name and X509_set_issuer_name copy the names,
        // keeping their encodings.
        let subject = r.subject.der.clone();
        let issuer = ca.map_or_else(|| subject.clone(), |c| c.subject.der.clone());
        let (Some(not_before), Some(not_after)) = (
            newcert::gmtime_adj(newcert::now(), 0),
            newcert::gmtime_adj(newcert::now(), 86_400 * a.days),
        ) else {
            self.store_errors();
            return Some(Signing::False);
        };
        // X509_set_pubkey encodes the key again.
        let spki = key.spki_der()?;
        let mut name = NameBuilder::from_name(&r.subject);
        let read = name.clone();
        let mut extensions = Vec::new();
        if let Some(sect) = &req.extensions_section {
            let issuer_ctx = match ca {
                Some(c) => v3conf::Issuer::Cert(c),
                None => v3conf::Issuer::Itself {
                    issuer_name: &issuer,
                    serial: &serial,
                },
            };
            let mut ctx = v3conf::Ctx {
                test: false,
                subject: Some(v3conf::Subject {
                    name: &mut name,
                    spki: &spki,
                }),
                issuer: issuer_ctx,
            };
            match v3conf::add_nconf_sk(&req.req_config, &mut ctx, sect, Some(&mut extensions)) {
                Ok(()) => {}
                Err(Fail::Error) => {
                    self.store_errors();
                    return Some(Signing::False);
                }
                Err(Fail::Unsupported) => return None,
            }
        }
        // email:move takes entries out of the subject, which then encodes
        // anew.
        let subject = if name == read { subject } else { name.to_der() };
        let cert = newcert::NewCert {
            serial,
            issuer,
            not_before,
            not_after,
            subject,
            spki,
            extensions,
        };
        let Some(signed) = crate::cert::spki::sign_item(rkey, md, |aid| cert.tbs_der(aid)) else {
            self.store_errors();
            self.warn("Failed to sign it");
            return Some(Signing::False);
        };
        let c = crate::cert::decode_canonical(&signed.to_der())?;
        Some(Signing::Cert(Box::new(Certificate::from_rust(c))))
    }

    /// `openssl_csr_sign()`.
    #[allow(clippy::too_many_arguments)]
    pub fn csr_sign(
        &mut self,
        csr: CsrArg<'_>,
        ca_certificate: Option<CertArg<'_>>,
        private_key: &KeyArg<'_>,
        days: i64,
        options: Option<&PhpArray>,
        serial: i64,
        serial_hex: Option<&[u8]>,
    ) -> PhpResult<Option<Certificate>> {
        let Some(csr_ref) = self.csr_from_arg(csr, 1)? else {
            self.warn("X.509 Certificate Signing Request cannot be retrieved");
            return Ok(None);
        };
        let ca = match ca_certificate {
            Some(c) => {
                let Some(c) = self.cert_from_arg(c, 2)? else {
                    self.warn("X.509 Certificate cannot be retrieved");
                    return Ok(None);
                };
                Some(c)
            }
            None => None,
        };
        let Some(rkey) = self.pkey_from_arg(private_key, false, Some(b""), 3)? else {
            self.warn("Cannot get private key from parameter 3");
            return Ok(None);
        };
        if let Some(c) = &ca {
            if !Self::check_private_key(c.cert(), &rkey) {
                self.store_errors();
                self.warn("Private key does not correspond to signing cert");
                return Ok(None);
            }
        }
        if !(0..=MAX_DAYS).contains(&days) {
            self.warn(format!("Days must be between 0 and {MAX_DAYS}"));
            return Ok(None);
        }
        let args = options.map(ConfigArgs::from_array);
        let Some(req) = self.parse_config(args.as_ref())? else {
            return Ok(None);
        };
        let attempt = self.attempt();
        let sign = SignArgs {
            ca: ca.as_ref().map(crate::args::CertRef::cert),
            days,
            serial,
            serial_hex,
        };
        match self.csr_sign_rust(csr_ref.csr(), &rkey, &req, &sign) {
            Some(Signing::Cert(c)) => return Ok(Some(*c)),
            Some(Signing::False) => return Ok(None),
            None => {}
        }
        self.undo(&attempt);
        let Some(csr) = csr_ref.get() else {
            self.store_errors();
            self.warn("X.509 Certificate Signing Request cannot be retrieved");
            return Ok(None);
        };
        let Some(priv_key) = rkey.to_ffi() else {
            self.warn("Cannot get private key from parameter 3");
            return Ok(None);
        };
        let Some(key) = csr.public_key() else {
            self.store_errors();
            self.warn("Error unpacking public key");
            return Ok(None);
        };
        match csr.verify(&key) {
            i if i < 0 => {
                self.store_errors();
                self.warn("Signature verification problems");
                return Ok(None);
            }
            0 => {
                self.warn("Signature did not match the certificate request");
                return Ok(None);
            }
            _ => {}
        }
        let Some(new_cert) = X509Cert::new() else {
            self.store_errors();
            self.warn("No memory");
            return Ok(None);
        };
        if !new_cert.set_version(2) {
            return Ok(None);
        }
        if let Some(hex) = serial_hex {
            if hex.len() > 200 {
                self.warn("Error parsing serial number because it is too long");
                return Ok(None);
            }
            if !new_cert.set_serial_hex(hex) {
                self.store_errors();
                self.warn("Error parsing serial number");
                return Ok(None);
            }
        } else if !new_cert.set_serial(serial) {
            self.store_errors();
            self.warn("Error setting serial number");
            return Ok(None);
        }
        if !new_cert.set_subject(csr.subject()) {
            self.store_errors();
            return Ok(None);
        }
        let issuer_cert = match &ca {
            Some(c) => {
                let Some(x) = c.get() else {
                    self.store_errors();
                    return Ok(None);
                };
                Some(x)
            }
            None => None,
        };
        let issuer_name = issuer_cert.unwrap_or(&new_cert).subject();
        if !new_cert.set_issuer(issuer_name) {
            self.store_errors();
            return Ok(None);
        }
        if !new_cert.set_validity(60 * 60 * 24 * days) {
            self.store_errors();
            return Ok(None);
        }
        if !new_cert.set_pubkey(&key) {
            self.store_errors();
            return Ok(None);
        }
        if let Some(sect) = &req.extensions_section {
            let target = ExtTarget::Cert {
                issuer: issuer_cert,
                subject: &new_cert,
                req: csr,
            };
            if !req
                .ffi_conf()
                .is_some_and(|f| f.add_extensions(sect, &target))
            {
                self.store_errors();
                return Ok(None);
            }
        }
        if !new_cert.sign(&priv_key, req.ffi_digest()) {
            self.store_errors();
            self.warn("Failed to sign it");
            return Ok(None);
        }
        let c = Certificate::new(new_cert);
        if c.is_none() {
            self.store_errors();
        }
        Ok(c)
    }

    /// `openssl_csr_get_subject()`.
    pub fn csr_get_subject(
        &mut self,
        csr: CsrArg<'_>,
        short_names: bool,
    ) -> PhpResult<Option<PhpArray>> {
        let Some(c) = self.csr_from_arg(csr, 1)? else {
            return Ok(None);
        };
        if let Some(r) = c.csr().rust() {
            return Ok(Some(self.name_entries_rust(&r.subject, short_names)));
        }
        let Some(x) = c.get() else {
            self.store_errors();
            return Ok(None);
        };
        Ok(Some(self.name_entries(x.subject(), short_names)))
    }

    /// `X509_REQ_print`: the text printed here, or by libcrypto where it
    /// is not ported yet. A request `openssl_csr_new` built keeps its
    /// attributes in the order they were added, which its DER sorts: one
    /// built here is put back in that order, and one libcrypto built with
    /// several goes to libcrypto.
    fn req_print_bytes(c: &CsrRef<'_>) -> Option<Vec<u8>> {
        let rust = c.csr().rust().cloned().and_then(|r| match c {
            CsrRef::Owned(_) => Some(r),
            CsrRef::Borrowed(o) => {
                if let Some(order) = &o.attr_order {
                    return Some(Self::reordered(r, order));
                }
                let ext = |a: &crate::cert::req::Attribute| {
                    crate::cert::req::EXT_NIDS.contains(&crate::cert::obj2nid(&a.oid))
                };
                (r.attributes.iter().filter(|a| !ext(a)).count() < 2).then_some(r)
            }
        });
        if let Some(t) = rust.and_then(|r| crate::cert::text::req_print(&r)) {
            return Some(t);
        }
        let x = c.get()?;
        let bio = Bio::mem()?;
        x.print(&bio).then(|| bio.contents())
    }

    /// `openssl_csr_get_public_key()`.
    pub fn csr_get_public_key(
        &mut self,
        csr: CsrArg<'_>,
        _short_names: bool,
    ) -> PhpResult<Option<AsymmetricKey>> {
        let Some(c) = self.csr_from_arg(csr, 1)? else {
            return Ok(None);
        };
        // X509_REQ_get_pubkey: the key decoded here, else libcrypto's.
        let rust = c.csr().rust().and_then(|r| {
            let mark = crate::pk::err::set_mark();
            let k = crate::pk::Pkey::from_spki(&r.spki);
            crate::pk::err::pop_to_mark(mark);
            k
        });
        let pubkey = rust.or_else(|| {
            c.get()?.public_key().and_then(|k| {
                let pem = k.public_pem()?;
                crate::pk::Pkey::read_public(&pem)
            })
        });
        let Some(pkey) = pubkey else {
            self.store_errors();
            return Ok(None);
        };
        Ok(Some(AsymmetricKey {
            pkey,
            is_private: false,
        }))
    }

    /// `openssl_csr_export()`: the text for `$output` or `None` (false).
    pub fn csr_export(&mut self, csr: CsrArg<'_>, no_text: bool) -> PhpResult<Option<Vec<u8>>> {
        let Some(c) = self.csr_from_arg(csr, 1)? else {
            self.warn("X.509 Certificate Signing Request cannot be retrieved");
            return Ok(None);
        };
        let mut out = Vec::new();
        if !no_text {
            let Some(text) = Self::req_print_bytes(&c) else {
                self.store_errors();
                return Ok(None);
            };
            out.extend_from_slice(&text);
        }
        out.extend_from_slice(&crate::pk::pem::write_block(
            "CERTIFICATE REQUEST",
            b"",
            c.csr().der(),
        ));
        Ok(Some(out))
    }

    /// `openssl_csr_export_to_file()`.
    pub fn csr_export_to_file(
        &mut self,
        csr: CsrArg<'_>,
        output_filename: &[u8],
        no_text: bool,
    ) -> PhpResult<bool> {
        use std::io::Write as _;
        let Some(c) = self.csr_from_arg(csr, 1)? else {
            self.warn("X.509 Certificate Signing Request cannot be retrieved");
            return Ok(false);
        };
        let Some(path) = self.check_plain_path(output_filename, 2)? else {
            return Ok(false);
        };
        let Some(mut file) = crate::pk::err::fopen(&path, true) else {
            self.store_errors();
            self.warn(format!("Error opening file {}", lossy(&path)));
            return Ok(false);
        };
        if !no_text {
            let Some(text) = Self::req_print_bytes(&c) else {
                self.store_errors();
                return Ok(false);
            };
            if file.write_all(&text).is_err() {
                self.store_errors();
                return Ok(false);
            }
        }
        let pem = crate::pk::pem::write_block("CERTIFICATE REQUEST", b"", c.csr().der());
        if file.write_all(&pem).is_err() {
            self.warn(format!("Error writing PEM to file {}", lossy(&path)));
            self.store_errors();
            Ok(false)
        } else {
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Diagnostic;

    thread_local! {
        /// Sends `openssl_csr_new` to libcrypto, for the comparison.
        pub(super) static FFI_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    const RSA: &[u8] = include_bytes!("../tests/fixtures/private_rsa_2048.key");
    const EC: &[u8] = include_bytes!("../tests/fixtures/private_ec.key");

    struct Case {
        cnf: &'static str,
        dn: &'static [(&'static str, &'static [u8])],
        opts: &'static [(&'static str, &'static str)],
        attrs: Option<&'static [(&'static str, &'static [u8])]>,
        key: &'static [u8],
    }

    const DN: &str = "[ req ]\ndistinguished_name = dn\n[ dn ]\n";
    const ATTRS: &str = "[ req ]\ndistinguished_name = dn\nattributes = attrs\n[ dn ]\n[ attrs ]\nchallengePassword = fromcnf\nunstructuredAddress = addr\n1.2.3.4 = numeric\n";
    const DEFAULTS: &str = "[ req ]\ndistinguished_name = dn\n[ dn ]\ncountryName_default = AU\n0.organizationName_default = Org0\n1.organizationName_default = Org1\ncommonName_default = def\n";
    const EXTS: &str = "[ req ]\ndistinguished_name = dn\nreq_extensions = v3\n[ dn ]\n[ v3 ]\nbasicConstraints = CA:FALSE\nkeyUsage = digitalSignature, keyEncipherment\nsubjectAltName = email:move, DNS:example.com, IP:10.0.0.1\nsubjectKeyIdentifier = hash\n[ bad ]\nkeyUsage = bogus\n[ empty ]\n";

    const CASES: &[Case] = &[
        Case {
            cnf: DN,
            dn: &[
                ("CN", b"example.com"),
                ("O", b"Org"),
                ("C", b"AU"),
                ("emailAddress", b"a@b.c"),
            ],
            opts: &[("digest_alg", "sha256")],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[
                ("foo", b"x"),
                ("CN", b"x"),
                ("1.2.3.4", b"num"),
                ("2.5.4.3", b"cn2"),
                ("ST", b"ab\0cd"),
            ],
            opts: &[],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[("CN", b"a\xffb")],
            opts: &[],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[("C", b"AUS")],
            opts: &[],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[],
            opts: &[],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: DEFAULTS,
            dn: &[("CN", b"given")],
            opts: &[],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: "[ req ]\ndistinguished_name = dn\n[ dn ]\nbogus_default = x\n",
            dn: &[("CN", b"x")],
            opts: &[],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: "[ req ]\nfoo = bar\n",
            dn: &[("CN", b"x")],
            opts: &[],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: ATTRS,
            dn: &[("CN", b"x")],
            opts: &[],
            attrs: Some(&[
                ("challengePassword", b"secret"),
                ("unstructuredName", b"un"),
            ]),
            key: RSA,
        },
        Case {
            cnf: ATTRS,
            dn: &[("CN", b"x")],
            opts: &[],
            attrs: Some(&[
                ("unstructuredName", b"un"),
                ("challengePassword", b"secret"),
            ]),
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[("CN", b"x")],
            opts: &[],
            attrs: Some(&[
                ("bogus", b"y"),
                ("challengePassword", b"p"),
                ("1.2.840.113549.1.9.7", b"q"),
            ]),
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[("CN", b"x")],
            opts: &[],
            attrs: Some(&[("challengePassword", b"")]),
            key: RSA,
        },
        Case {
            cnf: EXTS,
            dn: &[("CN", b"x"), ("emailAddress", b"m@n.o")],
            opts: &[],
            attrs: Some(&[("challengePassword", b"p")]),
            key: RSA,
        },
        Case {
            cnf: EXTS,
            dn: &[("CN", b"x")],
            opts: &[],
            attrs: Some(&[("extensionRequest", b"x")]),
            key: RSA,
        },
        Case {
            cnf: EXTS,
            dn: &[("CN", b"x")],
            opts: &[("req_extensions", "bad")],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: EXTS,
            dn: &[("CN", b"x")],
            opts: &[("req_extensions", "empty")],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[("CN", b"x")],
            opts: &[("digest_alg", "md5")],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[("CN", b"x")],
            opts: &[("digest_alg", "nonexistent")],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[("CN", b"x")],
            opts: &[("digest_alg", "shake128")],
            attrs: None,
            key: RSA,
        },
        Case {
            cnf: DN,
            dn: &[("CN", b"ec")],
            opts: &[("digest_alg", "sha384")],
            attrs: Some(&[("challengePassword", b"p")]),
            key: EC,
        },
        Case {
            cnf: DN,
            dn: &[("CN", b"ec")],
            opts: &[("digest_alg", "md5")],
            attrs: None,
            key: EC,
        },
    ];

    fn run(case: &Case, cnf: &str, ffi_only: bool) -> (String, Vec<Diagnostic>, Vec<String>) {
        FFI_ONLY.with(|f| f.set(ffi_only));
        let mut o = OpenSsl::new();
        let mut dn = PhpArray::new();
        for (k, v) in case.dn {
            dn.set(*k, PhpValue::str(v));
        }
        let mut opts = PhpArray::new();
        opts.set("config", PhpValue::str(cnf));
        for (k, v) in case.opts {
            opts.set(*k, PhpValue::str(v));
        }
        let attrs = case.attrs.map(|a| {
            let mut arr = PhpArray::new();
            for (k, v) in a {
                arr.set(*k, PhpValue::str(v));
            }
            arr
        });
        let key = KeyArg::Str(case.key);
        let r = o
            .csr_new(&dn, Some(&key), Some(&opts), attrs.as_ref())
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let text = match r.ret {
            CsrNewReturn::False => "false".to_owned(),
            CsrNewReturn::True => "true".to_owned(),
            CsrNewReturn::Csr(c) => {
                let out = o
                    .csr_export(CsrArg::Object(&c), false)
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                let out = String::from_utf8_lossy(&out).into_owned();
                // ECDSA signatures differ from one signing to the next.
                match out.find("    Signature Value:") {
                    Some(i) if case.key == EC => out[..i].to_owned(),
                    _ => out,
                }
            }
        };
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        (text, o.take_diagnostics(), errors)
    }

    /// Requests built here print, encode, warn and fail as libcrypto's.
    #[test]
    fn requests_as_libcrypto() {
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("csrnew-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        for (i, case) in CASES.iter().enumerate() {
            let path = dir.join(format!("{i}.cnf"));
            std::fs::write(&path, case.cnf).unwrap_or_else(|e| panic!("{e}"));
            let cnf = path.to_string_lossy().into_owned();
            let ours = run(case, &cnf, false);
            let theirs = run(case, &cnf, true);
            assert_eq!(ours, theirs, "case {i}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// By the CA?, days, extension section, serial and serial in hex.
    type SignCase<'a> = (bool, i64, Option<&'a str>, (i64, Option<&'a [u8]>));

    const SIGN_CNF: &str = "[ req ]\ndistinguished_name = dn\n[ dn ]\n[ ca ]\nbasicConstraints = critical, CA:TRUE\nsubjectKeyIdentifier = hash\nauthorityKeyIdentifier = keyid:always, issuer:always\n[ leaf ]\nsubjectKeyIdentifier = hash\nauthorityKeyIdentifier = keyid, issuer\nsubjectAltName = email:copy, DNS:leaf.example\nissuerAltName = issuer:copy\n[ move ]\nsubjectAltName = email:move\n[ bad ]\nkeyUsage = bogus\n[ empty ]\n";

    /// `openssl_csr_sign(csr, ca, key, days, [config, x509_extensions], serial, serial_hex)`:
    /// the certificate's encoding (`None`: false), diagnostics and errors.
    #[allow(clippy::too_many_arguments)]
    fn sign(
        csr: &CertificateSigningRequest,
        ca: Option<&Certificate>,
        key: &[u8],
        days: i64,
        cnf: &str,
        sect: Option<&str>,
        serial: (i64, Option<&[u8]>),
        ffi_only: bool,
    ) -> (Option<Vec<u8>>, Vec<Diagnostic>, Vec<String>) {
        FFI_ONLY.with(|f| f.set(ffi_only));
        let mut o = OpenSsl::new();
        let mut opts = PhpArray::new();
        opts.set("config", PhpValue::str(cnf));
        if let Some(s) = sect {
            opts.set("x509_extensions", PhpValue::str(s));
        }
        let c = o
            .csr_sign(
                CsrArg::Object(csr),
                ca.map(CertArg::Object),
                &KeyArg::Str(key),
                days,
                Some(&opts),
                serial.0,
                serial.1,
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        (c.map(|c| c.der().to_vec()), o.take_diagnostics(), errors)
    }

    /// Certificates signed here encode, warn and fail as libcrypto's: the
    /// same bytes (RSA signatures are deterministic) when both sign within
    /// the same second.
    #[test]
    fn certificates_as_libcrypto() {
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("csrsign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let path = dir.join("sign.cnf");
        std::fs::write(&path, SIGN_CNF).unwrap_or_else(|e| panic!("{e}"));
        let cnf = path.to_string_lossy().into_owned();
        let mut o = OpenSsl::new();
        let mut dn = PhpArray::new();
        dn.set("CN", PhpValue::str("leaf"));
        dn.set("emailAddress", PhpValue::str("leaf@example.com"));
        let mut opts = PhpArray::new();
        opts.set("config", PhpValue::str(&cnf));
        let new = |o: &mut OpenSsl, dn: &PhpArray| match o
            .csr_new(dn, Some(&KeyArg::Str(RSA)), Some(&opts), None)
            .map(|r| r.ret)
        {
            Ok(CsrNewReturn::Csr(c)) => c,
            _ => panic!("csr"),
        };
        let csr = new(&mut o, &dn);
        let mut cadn = PhpArray::new();
        cadn.set("CN", PhpValue::str("Test CA"));
        let cacsr = new(&mut o, &cadn);
        let ca_der = sign(&cacsr, None, RSA, 3650, &cnf, Some("ca"), (1, None), false)
            .0
            .unwrap_or_else(|| panic!("ca"));
        let ca = Certificate::from_rust(
            crate::cert::decode_canonical(&ca_der).unwrap_or_else(|| panic!("ca")),
        );
        let cases: &[SignCase<'_>] = &[
            (false, 365, None, (7, None)),
            (false, 0, None, (-1, None)),
            (false, 1, None, (i64::MIN, None)),
            (false, 1, None, (0, Some(b"00ff"))),
            (false, 1, None, (0, Some(b"zz"))),
            (false, 1, None, (0, Some(b"0102\\\n0304"))),
            (false, 10_000, None, (1, None)),
            (false, 3_000_000, None, (1, None)),
            (false, 30, Some("ca"), (2, None)),
            (false, 30, Some("leaf"), (2, None)),
            (false, 30, Some("move"), (2, None)),
            (false, 30, Some("bad"), (2, None)),
            (false, 30, Some("empty"), (2, None)),
            (true, 30, Some("leaf"), (3, None)),
            (true, 30, Some("move"), (3, None)),
            (true, 30, None, (3, None)),
        ];
        for (i, &(by_ca, days, sect, serial)) in cases.iter().enumerate() {
            let ca = by_ca.then_some(&ca);
            let mut tries = 0;
            loop {
                let ours = sign(&csr, ca, RSA, days, &cnf, sect, serial, false);
                let theirs = sign(&csr, ca, RSA, days, &cnf, sect, serial, true);
                if ours == theirs {
                    break;
                }
                tries += 1;
                assert!(tries < 3, "case {i}: {ours:?} != {theirs:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
