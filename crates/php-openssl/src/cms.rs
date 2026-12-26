// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! CMS (RFC 5652) S/MIME: `openssl_cms_*`.

use crate::args::{CertArg, KeyArg, VerifyStore};
use crate::config::cipher_from_algo;
use crate::constants::{
    CMS_PARTIAL, CMS_STREAM, OPENSSL_CMS_BINARY, OPENSSL_CMS_DETACHED, OPENSSL_ENCODING_DER,
    OPENSSL_ENCODING_PEM, OPENSSL_ENCODING_SMIME,
};
use crate::error::{PhpResult, Throw};
use crate::ffi::{self, Bio, Cms, X509Stack};
use crate::pkcs7::{cert_as_key, header_bytes, mode_r, mode_w, Header, Recipients};
use crate::OpenSsl;

/// A `string|int $cipher_algo` argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CipherAlgo<'a> {
    /// A cipher name.
    Name(&'a [u8]),
    /// An `OPENSSL_CIPHER_*` constant.
    Id(i64),
}

impl Default for CipherAlgo<'_> {
    fn default() -> Self {
        CipherAlgo::Id(crate::constants::OPENSSL_CIPHER_AES_128_CBC)
    }
}

fn lossy(b: &[u8]) -> String {
    php_runtime::message::text(b).into_owned()
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn uflags(f: i64) -> u32 {
    f as u32
}

#[allow(clippy::cast_possible_truncation)]
fn iflags(f: i64) -> i32 {
    f as i32
}

impl OpenSsl {
    /// Writes a CMS structure in the requested encoding (shared by
    /// encrypt and sign).
    fn cms_write(
        &mut self,
        cms: &Cms,
        out: &Bio<'_>,
        infile: &Bio<'_>,
        flags: i64,
        encoding: i64,
    ) -> bool {
        let need_final = flags & CMS_PARTIAL != 0 && flags & CMS_STREAM == 0;
        let ok = match encoding {
            OPENSSL_ENCODING_SMIME => cms.smime_write(out, infile, iflags(flags)),
            OPENSSL_ENCODING_DER => {
                if need_final && !cms.finalize(infile, uflags(flags)) {
                    self.store_errors();
                    return false;
                }
                cms.write_der(out)
            }
            OPENSSL_ENCODING_PEM => {
                if need_final && !cms.finalize(infile, uflags(flags)) {
                    self.store_errors();
                    return false;
                }
                if flags & CMS_STREAM != 0 {
                    cms.write_pem_stream(out, infile, iflags(flags))
                } else {
                    cms.write_pem(out)
                }
            }
            _ => {
                self.warn("Unknown OPENSSL encoding");
                return false;
            }
        };
        if !ok {
            self.store_errors();
        }
        ok
    }

    /// `openssl_cms_verify()`.
    #[allow(clippy::too_many_arguments)]
    pub fn cms_verify(
        &mut self,
        input_filename: &[u8],
        flags: i64,
        certificates: Option<&[u8]>,
        ca_info: &[Vec<u8>],
        untrusted_certificates_filename: Option<&[u8]>,
        content: Option<&[u8]>,
        pk7: Option<&[u8]>,
        sigfile: Option<&[u8]>,
        encoding: i64,
    ) -> PhpResult<bool> {
        let files = VerifyFiles {
            input: input_filename,
            signers: certificates,
            content,
            pk7,
            sigfile,
        };
        let read = match self.cms_verify_read(&files, flags, encoding)? {
            VerifyRead::Done(r) => return Ok(r),
            VerifyRead::Ffi => {
                return self.cms_verify_ffi(
                    &files,
                    flags,
                    encoding,
                    Preloaded::Load(ca_info, untrusted_certificates_filename),
                )
            }
            VerifyRead::Rust(r) => r,
        };
        // C's order: the structure, the untrusted certificates, the store.
        let others = match untrusted_certificates_filename {
            Some(f) => match self.load_all_certs_from_file(f, 5)? {
                Some(s) => Some(s),
                None => return Ok(false),
            },
            None => None,
        };
        let Some(mut store) = self.setup_verify_store(ca_info, 4)? else {
            return Ok(false);
        };
        if let Some(r) = self.cms_verify_rust(&files, &read, others.as_ref(), &mut store, flags)? {
            #[cfg(test)]
            tests::RUST_VERIFIED.with(|n| n.set(n.get() + 1));
            return Ok(r);
        }
        let store = match store {
            VerifyStore::Ffi(s) => s,
            VerifyStore::Rust { locs, .. } => {
                let Some(s) = self.replay_locations(&locs) else {
                    return Ok(false);
                };
                s
            }
        };
        self.cms_verify_ffi(&files, flags, encoding, Preloaded::Given(others, store))
    }

    /// `openssl_cms_verify()` up to its untrusted certificates: the
    /// structure read here, `Done` once C would have returned, or `Ffi`
    /// (nothing done that shows) when libcrypto must read it.
    fn cms_verify_read(
        &mut self,
        files: &VerifyFiles<'_>,
        flags: i64,
        encoding: i64,
    ) -> PhpResult<VerifyRead> {
        use crate::cert::smime::{self, Source};
        use crate::pk::asn1::Reader;
        #[cfg(test)]
        if tests::FFI_ONLY.with(std::cell::Cell::get) {
            return Ok(VerifyRead::Ffi);
        }
        let detached = flags & OPENSSL_CMS_DETACHED != 0;
        let Some(mut input) = self.file_new(files.input, 1, false)? else {
            return Ok(VerifyRead::Done(false));
        };
        let mut sig = match files.sigfile {
            Some(sf) if detached => {
                if encoding == OPENSSL_ENCODING_SMIME {
                    self.warn("Detached signatures not possible with S/MIME encoding");
                    return Ok(VerifyRead::Done(false));
                }
                match self.file_new(sf, 1, false)? {
                    Some(f) => Some(f),
                    None => return Ok(VerifyRead::Done(false)),
                }
            }
            _ => None,
        };
        if !matches!(
            encoding,
            OPENSSL_ENCODING_PEM | OPENSSL_ENCODING_DER | OPENSSL_ENCODING_SMIME
        ) {
            self.warn("Unknown encoding");
            return Ok(VerifyRead::Done(false));
        }
        // A detached signature read from the input file: the content is
        // what follows it there, as libcrypto's read leaves it.
        if detached && sig.is_none() && encoding != OPENSSL_ENCODING_SMIME {
            return Ok(VerifyRead::Ffi);
        }
        let Some(data) = crate::pk::err::read_all(sig.as_mut().unwrap_or(&mut input)) else {
            return Ok(VerifyRead::Ffi);
        };
        // d2i_CMS_bio and PEM_read_bio_CMS read the first object.
        let first = |d: &[u8]| Reader::new(d).any().ok().map(|t| t.raw.to_vec());
        let (der, datain) = if encoding == OPENSSL_ENCODING_SMIME {
            match smime::read_pkcs7(&data) {
                Err(_) => return Ok(VerifyRead::Ffi),
                Ok(None) => {
                    self.store_errors();
                    return Ok(VerifyRead::Done(false));
                }
                Ok(Some(r)) => (Some(r.der), r.content.map(|c| (c, Source::Mem))),
            }
        } else {
            let der = if encoding == OPENSSL_ENCODING_DER {
                first(&data)
            } else {
                crate::cert::pkcs7::cms_pem_block(&data).and_then(|b| first(&b))
            };
            let datain = if detached {
                let Some(c) = crate::pk::err::read_all(&mut input) else {
                    return Ok(VerifyRead::Ffi);
                };
                Some((c, Source::File))
            } else {
                None
            };
            (der, datain)
        };
        let Some(cms) = der.and_then(|d| crate::cert::cmsvfy::Received::decode(&d)) else {
            return Ok(VerifyRead::Ffi);
        };
        Ok(VerifyRead::Rust(ReadCms { cms, datain }))
    }

    /// `openssl_cms_verify()` here from its store on: `None` (nothing done
    /// that shows) when libcrypto must verify.
    fn cms_verify_rust(
        &mut self,
        files: &VerifyFiles<'_>,
        read: &ReadCms,
        others: Option<&X509Stack>,
        store: &mut VerifyStore,
        flags: i64,
    ) -> PhpResult<Option<bool>> {
        use crate::cert::{cmsvfy, smime, vfy};
        use crate::pk::{err, pem};
        use std::io::Write;
        let flags = uflags(flags);
        let store = match store {
            VerifyStore::Rust { store, .. } => Some(store),
            VerifyStore::Ffi(_) if flags & smime::flags::NOVERIFY != 0 => None,
            VerifyStore::Ffi(_) => return Ok(None),
        };
        let others = match others {
            Some(sk) => {
                let Some(ders) = sk.ders() else {
                    return Ok(None);
                };
                let Ok(v) = ders
                    .iter()
                    .map(|d| vfy::Entry::from_der(d))
                    .collect::<Result<Vec<_>, _>>()
                else {
                    return Ok(None);
                };
                Some(v)
            }
            None => None,
        };
        let mark = err::set_mark();
        let now = crate::cert::newcert::now();
        let datain = read.datain.as_ref().map(|(d, s)| (d.as_slice(), *s));
        let Ok(outcome) = cmsvfy::verify(
            &read.cms,
            others.as_deref(),
            store,
            datain,
            files.content.is_some(),
            flags,
            now,
        ) else {
            err::pop_to_mark(mark);
            return Ok(None);
        };
        // The output files are opened before CMS_verify runs.
        let raised = err::take_since(mark);
        let mut dataout = match files.content {
            Some(f) => match self.file_new(f, 6, true)? {
                Some(o) => Some(o),
                None => return Ok(Some(false)),
            },
            None => None,
        };
        let mut p7bout = match files.pk7 {
            Some(f) => match self.file_new(f, 7, true)? {
                Some(o) => Some(o),
                None => return Ok(Some(false)),
            },
            None => None,
        };
        err::raise_all(&raised);
        // Written as C's BIOs are freed: the structure, the content, then
        // the signers (BIO_write results are not checked).
        let mut ret = outcome.ok;
        let mut certout = None;
        if !outcome.ok {
            self.store_errors();
        } else if let Some(sf) = files.signers {
            certout = self.file_new(sf, 3, true)?;
            if certout.is_none() {
                self.warn(format!(
                    "Signature OK, but cannot open {} for writing",
                    lossy(sf)
                ));
                ret = false;
            }
            if let Some(out) = p7bout.as_mut() {
                let _ = out.write_all(&pem::write_block("CMS", b"", &read.cms.der));
            }
        }
        drop(p7bout);
        if let Some(out) = dataout.as_mut() {
            let _ = out.write_all(&outcome.out);
        }
        drop(dataout);
        if let Some(out) = certout.as_mut() {
            for der in &outcome.signers {
                let _ = out.write_all(&pem::write_block("CERTIFICATE", b"", der));
            }
        }
        Ok(Some(ret))
    }

    /// `openssl_cms_verify()` on libcrypto, the untrusted certificates and
    /// the store loaded here unless `pre` gives them.
    fn cms_verify_ffi(
        &mut self,
        files: &VerifyFiles<'_>,
        flags: i64,
        encoding: i64,
        pre: Preloaded<'_>,
    ) -> PhpResult<bool> {
        let Some(input) = self.bio_new_file(files.input, 1, mode_r(flags))? else {
            return Ok(false);
        };
        let detached = flags & OPENSSL_CMS_DETACHED != 0;
        let sigbio_owned = match files.sigfile {
            Some(sf) if detached => {
                if encoding == OPENSSL_ENCODING_SMIME {
                    self.warn("Detached signatures not possible with S/MIME encoding");
                    return Ok(false);
                }
                match self.bio_new_file(sf, 1, mode_r(flags))? {
                    Some(b) => Some(b),
                    None => return Ok(false),
                }
            }
            _ => None,
        };
        let sigbio = sigbio_owned.as_ref().unwrap_or(&input);
        let (cms, smime_content) = match encoding {
            OPENSSL_ENCODING_PEM => (Cms::read_pem(sigbio), None),
            OPENSSL_ENCODING_DER => (Cms::read_der(sigbio), None),
            OPENSSL_ENCODING_SMIME => match Cms::smime_read(sigbio) {
                Some(r) => (Some(r.obj), r.content),
                None => (None, None),
            },
            _ => {
                self.warn("Unknown encoding");
                return Ok(false);
            }
        };
        let Some(cms) = cms else {
            self.store_errors();
            return Ok(false);
        };
        let datain: Option<&Bio<'_>> = if encoding == OPENSSL_ENCODING_SMIME {
            smime_content.as_ref()
        } else if detached {
            Some(&input)
        } else {
            None
        };
        let (others, store) = match pre {
            Preloaded::Given(others, store) => (others, store),
            Preloaded::Load(ca_info, untrusted) => {
                let others = match untrusted {
                    Some(f) => match self.load_all_certs_from_file(f, 5)? {
                        Some(s) => Some(s),
                        None => return Ok(false),
                    },
                    None => None,
                };
                let Some(store) = self.setup_verify(ca_info, 4)? else {
                    return Ok(false);
                };
                (others, store)
            }
        };
        let dataout = match files.content {
            Some(f) => match self.bio_new_file(f, 6, "wb")? {
                Some(b) => Some(b),
                None => return Ok(false),
            },
            None => None,
        };
        let p7bout = match files.pk7 {
            Some(f) => match self.bio_new_file(f, 7, "wb")? {
                Some(b) => Some(b),
                None => return Ok(false),
            },
            None => None,
        };
        if !cms.verify(
            others.as_ref(),
            &store,
            datain,
            dataout.as_ref(),
            uflags(flags),
        ) {
            self.store_errors();
            return Ok(false);
        }
        let mut ret = true;
        if let Some(sf) = files.signers {
            let signers = cms.signer_pems();
            if self.write_signers(sf, signers)? != Some(true) {
                ret = false;
            }
            if let Some(out) = &p7bout {
                if !cms.write_pem(out) {
                    self.warn("Failed to write CMS to file");
                    self.store_errors();
                    ret = false;
                }
            }
        }
        Ok(ret)
    }

    /// `openssl_cms_encrypt()`.
    #[allow(clippy::too_many_arguments)]
    pub fn cms_encrypt(
        &mut self,
        input_filename: &[u8],
        output_filename: &[u8],
        certificate: &Recipients<'_>,
        headers: Option<&[Header]>,
        flags: i64,
        encoding: i64,
        cipher_algo: CipherAlgo<'_>,
    ) -> PhpResult<bool> {
        let Some(mut infile) = self.file_new(input_filename, 1, false)? else {
            return Ok(false);
        };
        let Some(mut outfile) = self.file_new(output_filename, 2, true)? else {
            return Ok(false);
        };
        let Some(certs) = self.recipient_certs(certificate)? else {
            return Ok(false);
        };
        let cipher = match cipher_algo {
            CipherAlgo::Name(n) => crate::evp::Cipher::by_name(n),
            CipherAlgo::Id(i) => crate::config::evp_cipher_from_algo(i),
        };
        let Some(cipher) = cipher else {
            self.warn("Failed to get cipher");
            return Ok(false);
        };
        if let Some((rust, keys)) = encrypt_plan(&certs, cipher, uflags(flags)) {
            let files = (&mut infile, &mut outfile);
            return Ok(self.cms_encrypt_rust(files, &rust, keys, cipher, headers, flags, encoding));
        }
        // libcrypto, over the files opened again as file BIOs.
        drop((infile, outfile));
        let Some(infile) = self.bio_new_file(input_filename, 1, mode_r(flags))? else {
            return Ok(false);
        };
        let Some(outfile) = self.bio_new_file(output_filename, 2, mode_w(flags))? else {
            return Ok(false);
        };
        let Some(sk) = X509Stack::new() else {
            return Ok(false);
        };
        for c in certs {
            let Some(owned) = c.into_ffi() else {
                self.store_errors();
                return Ok(false);
            };
            if !sk.push(owned) {
                self.store_errors();
                return Ok(false);
            }
        }
        let cipher = match cipher_algo {
            CipherAlgo::Name(n) => ffi::cipher_by_name(n),
            CipherAlgo::Id(i) => cipher_from_algo(i),
        };
        let Some(cipher) = cipher else {
            self.warn("Failed to get cipher");
            return Ok(false);
        };
        let Some(cms) = Cms::encrypt(&sk, &infile, &cipher, uflags(flags)) else {
            self.store_errors();
            return Ok(false);
        };
        if encoding == OPENSSL_ENCODING_SMIME {
            if let Some(h) = headers {
                if !self.write_headers(&outfile, h) {
                    return Ok(false);
                }
            }
        }
        infile.reset();
        Ok(self.cms_write(&cms, &outfile, &infile, flags, encoding))
    }

    /// `openssl_cms_encrypt()` once [`encrypt_plan`] has found it ported:
    /// `CMS_encrypt`, the headers and the write in `encoding`.
    #[allow(clippy::too_many_arguments)]
    fn cms_encrypt_rust(
        &mut self,
        (infile, outfile): (&mut std::fs::File, &mut std::fs::File),
        certs: &[&crate::cert::Cert],
        keys: Vec<crate::pk::Pkey>,
        cipher: crate::evp::Cipher,
        headers: Option<&[Header]>,
        flags: i64,
        encoding: i64,
    ) -> bool {
        use crate::cert::cmsenv;
        use crate::pk::err::read_rest;
        use std::io::{Seek, SeekFrom, Write};
        #[cfg(test)]
        tests::RUST_ENCRYPTED.with(|n| n.set(n.get() + 1));
        let f = uflags(flags);
        // CMS_final reads the content unless CMS_STREAM or CMS_PARTIAL
        // leave that to the output.
        let data = (flags & (CMS_STREAM | CMS_PARTIAL) == 0).then(|| read_rest(infile));
        let Some(mut env) = cmsenv::encrypt(certs, keys, cipher, f, data.as_deref()) else {
            self.store_errors();
            return false;
        };
        let need_final = flags & CMS_PARTIAL != 0 && flags & CMS_STREAM == 0;
        let mut out = match headers {
            Some(h) if encoding == OPENSSL_ENCODING_SMIME => header_bytes(h),
            _ => Vec::new(),
        };
        // BIO_reset: a file that does not seek reads on from where it is.
        let _ = infile.seek(SeekFrom::Start(0));
        let ok = match encoding {
            OPENSSL_ENCODING_SMIME => env.smime_write(&mut out, f, || read_rest(infile)),
            OPENSSL_ENCODING_DER | OPENSSL_ENCODING_PEM => {
                if need_final && !env.final_(&read_rest(infile), f) {
                    false
                } else if encoding == OPENSSL_ENCODING_PEM && flags & CMS_STREAM != 0 {
                    env.pem_stream(&mut out, f, &read_rest(infile))
                } else if let Some(der) = env.to_der() {
                    if encoding == OPENSSL_ENCODING_DER {
                        out.extend(der);
                    } else {
                        out.extend(crate::pk::pem::write_block("CMS", b"", &der));
                    }
                    true
                } else {
                    false
                }
            }
            _ => {
                self.warn("Unknown OPENSSL encoding");
                return false;
            }
        };
        // The BIO_printf results are not checked.
        let _ = outfile.write_all(&out);
        if !ok {
            self.store_errors();
        }
        ok
    }

    /// `openssl_cms_read()`: PEM certificates then CRLs, or `None`.
    pub fn cms_read(&mut self, data: &[u8]) -> Option<Vec<Vec<u8>>> {
        // A signed-data the Rust reader follows; anything else goes to
        // libcrypto, which raises C's errors.
        if let Some(cms) = crate::cert::pkcs7::read_cms(data) {
            let pem = crate::pk::pem::write_block;
            let certs = cms.certs.iter().map(|d| pem("CERTIFICATE", b"", d));
            return Some(
                certs
                    .chain(cms.crls.iter().map(|d| pem("X509 CRL", b"", d)))
                    .collect(),
            );
        }
        let (bio, n) = Bio::mem_written(data)?;
        if n <= 0 {
            self.store_errors();
            return None;
        }
        let Some(cms) = Cms::read_pem(&bio) else {
            self.store_errors();
            return None;
        };
        let (mut certs, crls) = cms.certs_and_crls();
        certs.extend(crls);
        Some(certs)
    }

    /// `openssl_cms_sign()`.
    #[allow(clippy::too_many_arguments)]
    pub fn cms_sign(
        &mut self,
        input_filename: &[u8],
        output_filename: &[u8],
        certificate: CertArg<'_>,
        private_key: &KeyArg<'_>,
        headers: Option<&[Header]>,
        flags: i64,
        encoding: i64,
        untrusted_certificates_filename: Option<&[u8]>,
    ) -> PhpResult<bool> {
        let others = match untrusted_certificates_filename {
            Some(f) => match self.load_all_certs_from_file(f, 8)? {
                Some(s) => Some(s),
                None => return Ok(false),
            },
            None => None,
        };
        let Some(rkey) = self.pkey_from_arg(private_key, false, Some(b""), 4)? else {
            self.warn("Error getting private key");
            return Ok(false);
        };
        let Some(cert) = self.cert_from_arg(certificate, 3)? else {
            self.warn("X.509 Certificate cannot be retrieved");
            return Ok(false);
        };
        if encoding & OPENSSL_ENCODING_SMIME != 0 && flags & OPENSSL_CMS_DETACHED != 0 {
            self.warn("Detached signatures not possible with S/MIME encoding");
            return Ok(false);
        }
        if let Some(plan) = sign_plan(&cert, &rkey, others.as_ref(), uflags(flags)) {
            let files = (input_filename, output_filename);
            return self.cms_sign_rust(files, &plan, headers, encoding);
        }
        let Some(key) = rkey.to_ffi() else {
            self.warn("Error getting private key");
            return Ok(false);
        };
        let Some(infile) = self.bio_new_file(input_filename, 1, mode_r(flags))? else {
            self.warn(format!(
                "Error opening input file {}!",
                lossy(input_filename)
            ));
            return Ok(false);
        };
        let Some(outfile) = self.bio_new_file(output_filename, 2, mode_w(OPENSSL_CMS_BINARY))?
        else {
            self.warn(format!(
                "Error opening output file {}!",
                lossy(output_filename)
            ));
            return Ok(false);
        };
        let Some(cms) = cert
            .get()
            .and_then(|x| Cms::sign(x, &key, others.as_ref(), &infile, uflags(flags)))
        else {
            self.store_errors();
            self.warn("Error creating CMS structure!");
            return Ok(false);
        };
        if infile.reset() != 0 {
            self.store_errors();
            return Ok(false);
        }
        if encoding == OPENSSL_ENCODING_SMIME {
            if let Some(h) = headers {
                if !self.write_headers(&outfile, h) {
                    return Ok(false);
                }
            }
        }
        Ok(self.cms_write(&cms, &outfile, &infile, flags, encoding))
    }

    /// `openssl_cms_sign()` once [`sign_plan`] has found the signing
    /// ported: the files opened, `CMS_sign`, the headers and the write in
    /// `encoding`.
    fn cms_sign_rust(
        &mut self,
        (input_filename, output_filename): (&[u8], &[u8]),
        plan: &SignPlan<'_>,
        headers: Option<&[Header]>,
        encoding: i64,
    ) -> PhpResult<bool> {
        use crate::cert::smime::{self, Source};
        use std::io::Write;
        #[cfg(test)]
        tests::RUST_SIGNED.with(|n| n.set(n.get() + 1));
        let Some(mut infile) = self.file_new(input_filename, 1, false)? else {
            self.warn(format!(
                "Error opening input file {}!",
                lossy(input_filename)
            ));
            return Ok(false);
        };
        let Some(mut outfile) = self.file_new(output_filename, 2, true)? else {
            self.warn(format!(
                "Error opening output file {}!",
                lossy(output_filename)
            ));
            return Ok(false);
        };
        let f = plan.flags;
        let content = smime::crlf_copy(Source::File, &crate::pk::err::read_rest(&mut infile), f);
        let now = crate::cert::newcert::now();
        let Some(cms) =
            crate::cert::cmssd::sign(plan.cert, plan.key, &plan.others, &content, f, now)
        else {
            self.store_errors();
            self.warn("Error creating CMS structure!");
            return Ok(false);
        };
        let der = cms.to_der();
        let out = match encoding {
            OPENSSL_ENCODING_SMIME => {
                let mut out = headers.map(header_bytes).unwrap_or_default();
                out.extend(smime::opaque(f, Some("signed-data"), "smime.p7m", &der));
                out
            }
            OPENSSL_ENCODING_DER => der,
            OPENSSL_ENCODING_PEM => crate::pk::pem::write_block("CMS", b"", &der),
            _ => {
                self.warn("Unknown OPENSSL encoding");
                return Ok(false);
            }
        };
        // The BIO_printf and i2d results are not checked.
        let _ = outfile.write_all(&out);
        Ok(true)
    }

    /// `openssl_cms_decrypt()`. When `private_key` is `None` the
    /// certificate argument doubles as the key.
    pub fn cms_decrypt(
        &mut self,
        input_filename: &[u8],
        output_filename: &[u8],
        certificate: CertArg<'_>,
        private_key: Option<&KeyArg<'_>>,
        encoding: i64,
    ) -> PhpResult<bool> {
        let Some(cert) = self.cert_from_arg(certificate, 3)? else {
            self.warn("X.509 Certificate cannot be retrieved");
            return Ok(false);
        };
        let as_key = cert_as_key(certificate);
        let key_arg = private_key.unwrap_or(&as_key);
        let arg = if private_key.is_some() { 4 } else { 3 };
        let Some(rkey) = self.pkey_from_arg(key_arg, false, Some(b""), arg)? else {
            self.warn("Unable to get private key");
            return Ok(false);
        };
        let Some(mut input) = self.file_new(input_filename, 1, false)? else {
            return Ok(false);
        };
        let Some(mut output) = self.file_new(output_filename, 2, true)? else {
            return Ok(false);
        };
        if !matches!(
            encoding,
            OPENSSL_ENCODING_DER | OPENSSL_ENCODING_PEM | OPENSSL_ENCODING_SMIME
        ) {
            return Err(Throw::ArgumentValueError {
                arg: 5,
                message: "must be an OPENSSL_ENCODING_* constant".into(),
            });
        }
        if let Some(ok) = self.cms_decrypt_rust((&mut input, &mut output), &cert, &rkey, encoding) {
            return Ok(ok);
        }
        // libcrypto, over the files opened again as file BIOs.
        drop((input, output));
        let Some(key) = rkey.to_ffi() else {
            self.warn("Unable to get private key");
            return Ok(false);
        };
        let Some(input) = self.bio_new_file(input_filename, 1, "rb")? else {
            return Ok(false);
        };
        let Some(out) = self.bio_new_file(output_filename, 2, "wb")? else {
            return Ok(false);
        };
        let cms = match encoding {
            OPENSSL_ENCODING_DER => Cms::read_der(&input),
            OPENSSL_ENCODING_PEM => Cms::read_pem(&input),
            _ => Cms::smime_read(&input).map(|r| r.obj),
        };
        let Some(cms) = cms else {
            self.store_errors();
            return Ok(false);
        };
        if cert.get().is_some_and(|x| cms.decrypt(&key, x, &out)) {
            Ok(true)
        } else {
            self.store_errors();
            Ok(false)
        }
    }

    /// The reading and `CMS_decrypt` in Rust, writing what they decrypt to
    /// `output`; `None` (nothing raised) where libcrypto must read or
    /// decrypt.
    fn cms_decrypt_rust(
        &mut self,
        (input, output): (&mut std::fs::File, &mut std::fs::File),
        cert: &crate::args::CertRef<'_>,
        key: &crate::pk::Pkey,
        encoding: i64,
    ) -> Option<bool> {
        use crate::pk::asn1::Reader;
        use std::io::Write;
        #[cfg(test)]
        if tests::FFI_ONLY.with(std::cell::Cell::get) {
            return None;
        }
        let rc = cert.rust()?;
        let data = crate::pk::err::read_all(input)?;
        // d2i_CMS_bio and PEM_read_bio_CMS read the first object.
        let first = |d: &[u8]| Reader::new(d).any().ok().map(|t| t.raw.to_vec());
        let der = match encoding {
            OPENSSL_ENCODING_DER => first(&data)?,
            OPENSSL_ENCODING_PEM => first(&crate::cert::pkcs7::cms_pem_block(&data)?)?,
            _ => match crate::cert::smime::read_pkcs7(&data) {
                Err(_) => return None,
                Ok(None) => {
                    self.store_errors();
                    return Some(false);
                }
                Ok(Some(r)) => r.der,
            },
        };
        let (ok, out) = crate::cert::cmsenv::decrypt(&der, key, rc).ok()?;
        #[cfg(test)]
        tests::RUST_DECRYPTED.with(|n| n.set(n.get() + 1));
        // The BIO_write results end the copy without an error.
        let _ = output.write_all(&out);
        if !ok {
            self.store_errors();
        }
        Some(ok)
    }
}

/// The files `openssl_cms_verify` names.
struct VerifyFiles<'a> {
    input: &'a [u8],
    signers: Option<&'a [u8]>,
    content: Option<&'a [u8]>,
    pk7: Option<&'a [u8]>,
    sigfile: Option<&'a [u8]>,
}

/// The signed data `openssl_cms_verify` read here, and the detached
/// content with the BIO it comes from.
struct ReadCms {
    cms: crate::cert::cmsvfy::Received,
    datain: Option<(Vec<u8>, crate::cert::smime::Source)>,
}

/// How [`OpenSsl::cms_verify_read`] ended.
enum VerifyRead {
    /// As C returns.
    Done(bool),
    /// Read by libcrypto from the start.
    Ffi,
    Rust(ReadCms),
}

/// The untrusted certificates and store of the libcrypto verification:
/// loaded already, or the arguments to load them from.
enum Preloaded<'a> {
    Given(Option<X509Stack>, ffi::X509Store),
    Load(&'a [Vec<u8>], Option<&'a [u8]>),
}

/// What `openssl_cms_sign` signs with here.
struct SignPlan<'a> {
    cert: &'a crate::cert::Cert,
    key: &'a crate::pk::Pkey,
    others: Vec<Vec<u8>>,
    flags: u32,
}

/// The signing ported for these arguments, or `None` for libcrypto: what
/// [`crate::cert::cmssd::plan`] takes, with further certificates whose
/// encodings libcrypto gives.
fn sign_plan<'a>(
    cert: &'a crate::args::CertRef<'_>,
    key: &'a crate::pk::Pkey,
    others: Option<&X509Stack>,
    flags: u32,
) -> Option<SignPlan<'a>> {
    #[cfg(test)]
    if tests::FFI_ONLY.with(std::cell::Cell::get) {
        return None;
    }
    let rc = cert.rust()?;
    if !crate::cert::cmssd::plan(rc, key, flags) {
        return None;
    }
    let others = match others {
        Some(sk) => sk.ders()?,
        None => Vec::new(),
    };
    Some(SignPlan {
        cert: rc,
        key,
        others,
        flags,
    })
}

/// The recipients and keys the encryption ported takes, or `None` for
/// libcrypto: certificates this crate decodes, which [`crate::cert::cmsenv::plan`]
/// takes with the cipher and flags.
fn encrypt_plan<'c>(
    certs: &'c [crate::args::CertRef<'_>],
    cipher: crate::evp::Cipher,
    flags: u32,
) -> Option<(Vec<&'c crate::cert::Cert>, Vec<crate::pk::Pkey>)> {
    #[cfg(test)]
    if tests::FFI_ONLY.with(std::cell::Cell::get) {
        return None;
    }
    let rust: Vec<&crate::cert::Cert> = certs
        .iter()
        .map(crate::args::CertRef::rust)
        .collect::<Option<_>>()?;
    let keys = crate::cert::cmsenv::plan(&rust, cipher, flags)?;
    Some((rust, keys))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::{OPENSSL_CMS_TEXT, PKCS7_CRLFEOL, PKCS7_NOOLDMIMETYPE};
    use crate::error::Diagnostic;
    use crate::pk::pem;
    use crate::pkcs7::tests::masked;

    thread_local! {
        /// Sends `openssl_cms_*` to libcrypto, for the comparison.
        pub(super) static FFI_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// The signatures `cms_sign_rust` made.
        pub(super) static RUST_SIGNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Verifications done in Rust.
        pub(super) static RUST_VERIFIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The encryptions `cms_encrypt_rust` did.
        pub(super) static RUST_ENCRYPTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The decryptions `cms_decrypt_rust` did.
        pub(super) static RUST_DECRYPTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    const CERT: &[u8] = include_bytes!("../tests/fixtures/cert.crt");
    const KEY: &[u8] = include_bytes!("../tests/fixtures/private_rsa_1024.key");
    const KEY_2048: &[u8] = include_bytes!("../tests/fixtures/private_rsa_2048.key");
    const TESTDATA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/cert/testdata/");
    const STREAM: i64 = CMS_STREAM;
    const PARTIAL: i64 = CMS_PARTIAL;
    const KEYID: i64 = 0x10000;
    const DER: i64 = OPENSSL_ENCODING_DER;
    const SMIME: i64 = OPENSSL_ENCODING_SMIME;
    const PEM: i64 = OPENSSL_ENCODING_PEM;

    type Outcome = (bool, Vec<u8>, Vec<Diagnostic>, Vec<String>);

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{TESTDATA}{name}")).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn find(h: &[u8], n: &[u8]) -> Option<usize> {
        h.windows(n.len()).position(|w| w == n)
    }

    fn hex(d: &[u8]) -> Vec<u8> {
        d.iter()
            .flat_map(|b| format!("{b:02x}").into_bytes())
            .collect()
    }

    /// Zeroes the contents of each primitive OCTET STRING, BIT STRING,
    /// `[0]` and time (keys, IVs, tags, encrypted content, the ephemeral
    /// keys of key agreement, signatures and signing times) of the BER from
    /// `i` to `end`, or to its end-of-contents; stops where the encoding
    /// does.
    fn mask(d: &mut [u8], mut i: usize, end: usize) -> Option<usize> {
        while i < end.min(d.len()) {
            if end == usize::MAX && d.get(i..i + 2)? == [0, 0] {
                return Some(i + 2);
            }
            let t = d[i];
            let (len, hl) = match *d.get(i + 1)? {
                0x80 => (None, 2),
                l if l < 0x80 => (Some(usize::from(l)), 2),
                l => {
                    let n = usize::from(l & 0x7f);
                    let v = d
                        .get(i + 2..i + 2 + n)?
                        .iter()
                        .fold(0usize, |a, &b| (a << 8) | usize::from(b));
                    (Some(v), 2 + n)
                }
            };
            let start = i + hl;
            i = if t & 0x20 != 0 {
                match len {
                    Some(l) => {
                        mask(d, start, start + l)?;
                        start + l
                    }
                    None => mask(d, start, usize::MAX)?,
                }
            } else {
                let l = len?;
                let s = d.get_mut(start..start + l)?;
                if matches!(t, 0x03 | 0x04 | 0x80 | 0x17 | 0x18) {
                    s.fill(0);
                }
                start + l
            };
        }
        Some(i)
    }

    /// Base64 text as its shape (line lengths and padding), then what it
    /// encodes, masked.
    fn masked_b64(text: &[u8]) -> Vec<u8> {
        let b64: Vec<u8> = text
            .iter()
            .copied()
            .filter(|c| c.is_ascii_alphanumeric() || b"+/=".contains(c))
            .collect();
        let mut v: Vec<u8> = text
            .iter()
            .map(|&c| {
                if c.is_ascii_alphanumeric() || c == b'+' || c == b'/' {
                    b'A'
                } else {
                    c
                }
            })
            .collect();
        if let Some(mut der) = pem::decode_base64(&b64) {
            let n = der.len();
            let _ = mask(&mut der, 0, n);
            v.extend(b"\n=== ");
            v.extend(hex(&der));
        }
        v
    }

    /// The output with its random parts masked: the boundary, the content
    /// of a detached message (as its length), and in the structure the
    /// OCTET STRINGs' contents.
    fn masked_cms(out: Vec<u8>, encoding: i64) -> Vec<u8> {
        match encoding {
            DER => {
                let mut d = out;
                let n = d.len();
                let _ = mask(&mut d, 0, n);
                hex(&d)
            }
            PEM => {
                let begin = b"-----BEGIN CMS-----";
                let Some(i) = find(&out, begin) else {
                    return out;
                };
                let start = i + begin.len();
                let end = find(&out[start..], b"-----END").map_or(out.len(), |e| start + e);
                let mut v = out[..start].to_vec();
                v.extend(masked_b64(&out[start..end]));
                v.extend(&out[end..]);
                v
            }
            _ => {
                let out = masked(out);
                let bound: Vec<u8> = [b'-'; 6].into_iter().chain([b'X'; 32]).collect();
                let mut parts = Vec::new();
                let mut j = 0;
                while let Some(k) = find(&out[j..], &bound) {
                    parts.push(&out[j..j + k]);
                    j += k + bound.len();
                }
                parts.push(&out[j..]);
                let mut v = Vec::new();
                for (n, p) in parts.into_iter().enumerate() {
                    if n > 0 {
                        v.extend(&bound);
                    }
                    let b64 = [&b"base64\r\n\r\n"[..], b"base64\n\n"]
                        .into_iter()
                        .find_map(|k| find(p, k).map(|i| i + k.len()));
                    if let Some(s) = b64 {
                        v.extend(&p[..s]);
                        v.extend(masked_b64(&p[s..]));
                    } else if n > 0 && !p.starts_with(b"--") {
                        let s = p
                            .iter()
                            .position(|&c| c == b'\n')
                            .map_or(p.len(), |e| e + 1);
                        v.extend(&p[..s]);
                        v.extend(format!("<{} bytes>", p.len() - s).bytes());
                    } else {
                        v.extend(p);
                    }
                }
                v
            }
        }
    }

    /// `openssl_cms_encrypt` of `input`: the outcome, the output masked,
    /// and the output as written.
    fn encrypt(
        dir: &std::path::Path,
        input: &[u8],
        recips: &Recipients<'_>,
        (flags, encoding): (i64, i64),
        cipher: CipherAlgo<'_>,
        ffi_only: bool,
    ) -> (Outcome, Vec<u8>) {
        let inp = dir.join("in.txt");
        let out = dir.join("out.txt");
        std::fs::write(&inp, input).unwrap_or_else(|e| panic!("{e}"));
        let _ = std::fs::remove_file(&out);
        let headers = [
            Header {
                name: Some(b"To".to_vec()),
                value: b"a@b".to_vec(),
            },
            Header {
                name: None,
                value: b"plain".to_vec(),
            },
        ];
        FFI_ONLY.with(|f| f.set(ffi_only));
        let mut o = OpenSsl::new();
        let r = o
            .cms_encrypt(
                inp.to_string_lossy().as_bytes(),
                out.to_string_lossy().as_bytes(),
                recips,
                Some(&headers),
                flags,
                encoding,
                cipher,
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        let written = std::fs::read(&out).unwrap_or_default();
        (
            (
                r,
                masked_cms(written.clone(), encoding),
                o.take_diagnostics(),
                errors,
            ),
            written,
        )
    }

    /// `openssl_cms_decrypt` of `message`: the outcome with the output as
    /// written.
    fn decrypt(
        dir: &std::path::Path,
        message: &[u8],
        (cert, key): (&[u8], Option<&[u8]>),
        encoding: i64,
        ffi_only: bool,
    ) -> Outcome {
        let inp = dir.join("msg.eml");
        let out = dir.join("plain.out");
        std::fs::write(&inp, message).unwrap_or_else(|e| panic!("{e}"));
        let _ = std::fs::remove_file(&out);
        FFI_ONLY.with(|f| f.set(ffi_only));
        let mut o = OpenSsl::new();
        let key = key.map(KeyArg::Str);
        let r = o
            .cms_decrypt(
                inp.to_string_lossy().as_bytes(),
                out.to_string_lossy().as_bytes(),
                CertArg::Str(cert),
                key.as_ref(),
                encoding,
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        let written = std::fs::read(&out).unwrap_or_default();
        (r, written, o.take_diagnostics(), errors)
    }

    /// Whether the outcome is random under C too: a detached S/MIME message
    /// whose content (the input "decrypted" with a random key) fills whole
    /// blocks of a padded cipher checks the padding of random bytes.
    fn random_padding(input: &[u8], flags: i64, encoding: i64) -> bool {
        let canonical = if flags & OPENSSL_CMS_BINARY != 0 {
            input.len()
        } else {
            input.len() + input.iter().fold(0, |n, &c| n + usize::from(c == b'\n'))
        };
        let text = if flags & OPENSSL_CMS_TEXT != 0 { 28 } else { 0 };
        encoding == SMIME
            && flags & OPENSSL_CMS_DETACHED != 0
            && flags & STREAM == 0
            && (canonical + text) % 8 == 0
    }

    /// Input, recipients, flags and encoding, and cipher.
    type EncryptCase<'a> = (&'a [u8], &'a Recipients<'a>, (i64, i64), CipherAlgo<'a>);

    /// Encryption here fails, warns and writes as libcrypto's (keys, IVs
    /// and encrypted content aside, which are random), for each cipher, the
    /// recipients' key types, the flags and the encodings; and what either
    /// encrypted decrypts under libcrypto and here to the same content.
    #[test]
    fn encrypts_as_libcrypto() {
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("cmsenc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let (r2, ec, pss, dsa) = (
            fixture("p7enc/r2.pem"),
            fixture("p7enc/ec.pem"),
            fixture("p7enc/pss.pem"),
            fixture("p7enc/dsa.pem"),
        );
        let (nokid, ed, x25519) = (
            fixture("cmsenv/nokid.pem"),
            fixture("cmsenv/ed.pem"),
            fixture("cmsenv/x25519.pem"),
        );
        let mut long = Vec::new();
        for i in 0..120 {
            long.extend(format!("line {i} {}\n", "x".repeat(i % 97)).bytes());
        }
        long.extend_from_slice(&[b'y'; 5000]);
        long.extend_from_slice(b"\r\ntail");
        let inputs: [&[u8]; 5] = [
            b"hello\nworld\r\n\nlast",
            b"",
            &long,
            b"bin\0ary\r\n\x80\xff",
            &[b'z'; 40],
        ];
        let all_flags = [
            0,
            OPENSSL_CMS_TEXT,
            OPENSSL_CMS_BINARY,
            STREAM,
            STREAM | OPENSSL_CMS_BINARY,
            STREAM | OPENSSL_CMS_TEXT,
            OPENSSL_CMS_DETACHED,
            OPENSSL_CMS_DETACHED | OPENSSL_CMS_BINARY,
            OPENSSL_CMS_DETACHED | STREAM,
            PARTIAL,
            PARTIAL | STREAM,
            PKCS7_NOOLDMIMETYPE,
            PKCS7_CRLFEOL,
            KEYID,
        ];
        let names: [&[u8]; 30] = [
            b"aes-128-cbc",
            b"AES-256-GCM",
            b"aes-128-gcm",
            b"id-aes192-GCM",
            b"aes-128-ecb",
            b"aes-192-ofb",
            b"aes-256-cfb",
            b"aes-128-cfb8",
            b"aes-128-cfb1",
            b"des-ede3-cfb",
            b"des-ede3-cbc",
            b"aes-128-ctr",
            b"aes-128-ccm",
            b"aes-128-xts",
            b"aes-128-ocb",
            b"chacha20-poly1305",
            b"chacha20",
            b"id-aes128-wrap",
            b"id-aes256-wrap-pad",
            b"des-ede3-wrap",
            b"camellia-128-cbc",
            b"camellia-256-ofb",
            b"aria-128-gcm",
            b"sm4-cbc",
            b"rc2-cbc",
            b"bf-cbc",
            b"rc5-cbc",
            b"null",
            b"aes-128-cbc-hmac-sha1",
            b"nonexistent",
        ];
        let one = Recipients::One(CertArg::Str(CERT));
        let mut cases: Vec<EncryptCase<'_>> = Vec::new();
        for enc in [DER, SMIME, PEM] {
            for c in [
                CipherAlgo::Id(5),
                CipherAlgo::Id(0),
                CipherAlgo::Name(names[1]),
                CipherAlgo::Name(names[4]),
                CipherAlgo::Name(names[5]),
            ] {
                for &f in &all_flags {
                    for input in &inputs[..2] {
                        cases.push((input, &one, (f, enc), c));
                    }
                }
            }
            let ids = (-1..=9).chain([99]).map(CipherAlgo::Id);
            for c in ids.chain(names.iter().map(|n| CipherAlgo::Name(n))) {
                for f in [
                    0,
                    STREAM,
                    OPENSSL_CMS_DETACHED,
                    OPENSSL_CMS_DETACHED | STREAM,
                ] {
                    cases.push((inputs[0], &one, (f, enc), c));
                    cases.push((inputs[4], &one, (f, enc), c));
                }
            }
            for input in inputs {
                for &f in &all_flags {
                    cases.push((input, &one, (f, enc), CipherAlgo::Id(7)));
                }
            }
        }
        let sets = [
            Recipients::Many(vec![CertArg::Str(CERT), CertArg::Str(&r2)]),
            Recipients::Many(vec![CertArg::Str(&r2), CertArg::Str(CERT)]),
            Recipients::Many(vec![]),
            Recipients::Many(vec![CertArg::Str(CERT), CertArg::Str(&ec)]),
            Recipients::One(CertArg::Str(&pss)),
            Recipients::One(CertArg::Str(&dsa)),
            Recipients::One(CertArg::Str(&ed)),
            Recipients::One(CertArg::Str(&x25519)),
            Recipients::One(CertArg::Str(&nokid)),
            Recipients::Many(vec![CertArg::Str(CERT), CertArg::Str(&nokid)]),
            Recipients::Many(vec![CertArg::Str(CERT), CertArg::Str(b"garbage")]),
        ];
        for set in &sets {
            for c in [CipherAlgo::Id(5), CipherAlgo::Name(names[1])] {
                for f in [0, STREAM, OPENSSL_CMS_DETACHED, KEYID, KEYID | STREAM] {
                    for enc in [DER, SMIME] {
                        cases.push((inputs[0], set, (f, enc), c));
                    }
                }
            }
        }
        let before = RUST_ENCRYPTED.with(std::cell::Cell::get);
        let (mut ok, mut decrypted) = (0, 0);
        for (i, &(input, set, fe, cipher)) in cases.iter().enumerate() {
            if random_padding(input, fe.0, fe.1) {
                continue;
            }
            let (want, c_out) = encrypt(&dir, input, set, fe, cipher, true);
            let (got, rs_out) = encrypt(&dir, input, set, fe, cipher, false);
            assert_eq!(
                got, want,
                "case {i}: flags {:#x}, encoding {}, {cipher:?}",
                fe.0, fe.1
            );
            let first = match set {
                Recipients::One(c) => Some(c),
                Recipients::Many(v) => v.first(),
            };
            let has_cert = matches!(first, Some(CertArg::Str(c)) if *c == CERT);
            if !got.0 || !has_cert || fe.0 & PARTIAL != 0 && fe.0 & STREAM == 0 {
                continue;
            }
            ok += 1;
            // Each output decrypts here as under libcrypto, and to what the
            // other's does; but CFB8 and CFB1 go out as CFB128, which
            // decrypts them to random bytes after the first.
            let plain = decrypt(&dir, &c_out, (CERT, Some(KEY)), fe.1, true);
            let cfb = matches!(cipher, CipherAlgo::Name(b"aes-128-cfb8" | b"aes-128-cfb1"));
            let theirs = decrypt(&dir, &rs_out, (CERT, Some(KEY)), fe.1, true);
            for (m, want) in [(&rs_out, &theirs), (&c_out, &plain)] {
                let d = decrypt(&dir, m, (CERT, Some(KEY)), fe.1, false);
                assert_eq!(
                    &d, want,
                    "case {i}: flags {:#x}, encoding {}, {cipher:?}",
                    fe.0, fe.1
                );
            }
            if cfb {
                assert_eq!(
                    (theirs.0, theirs.1.len()),
                    (plain.0, plain.1.len()),
                    "case {i}"
                );
            } else {
                assert_eq!(
                    theirs, plain,
                    "case {i}: flags {:#x}, encoding {}, {cipher:?}",
                    fe.0, fe.1
                );
            }
            decrypted += 1;
        }
        let here = RUST_ENCRYPTED.with(std::cell::Cell::get) - before;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            here >= cases.len() / 2,
            "{here} of {} encrypted here",
            cases.len()
        );
        assert!(ok >= 400 && decrypted == ok, "{ok} {decrypted}");
    }

    /// Whether two decryptions under a random content key agree: a wrong
    /// recipient key leaves `CMS_decrypt` the random key it uses against
    /// the million message attack, so the content is random, and a padded
    /// cipher's check of the last block passes about one time in 256.
    fn same_random(got: &Outcome, want: &Outcome) -> bool {
        let bad = ["error:1C800064:Provider routines::bad decrypt"];
        let passed = |o: &Outcome| o.0 && o.3.is_empty();
        let failed = |o: &Outcome| !o.0 && o.3 == bad;
        got.2 == want.2
            && ((got.0, got.1.len(), &got.3) == (want.0, want.1.len(), &want.3)
                || (passed(got) || failed(got)) && (passed(want) || failed(want)))
    }

    /// The DER changed by `f`.
    fn tampered(der: &[u8], f: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let mut d = der.to_vec();
        f(&mut d);
        d
    }

    /// Decryption here fails, warns and writes as libcrypto's.
    #[test]
    fn decrypts_as_libcrypto() {
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("cmsdec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let r2 = fixture("p7enc/r2.pem");
        let one = Recipients::One(CertArg::Str(CERT));
        let content: &[u8] = b"hello\nworld\r\n\nlast line\n";
        let ciphers = [
            CipherAlgo::Id(4),
            CipherAlgo::Id(5),
            CipherAlgo::Id(7),
            CipherAlgo::Name(b"aes-256-gcm"),
            CipherAlgo::Name(b"aes-128-ecb"),
            CipherAlgo::Name(b"aes-192-ofb"),
            CipherAlgo::Name(b"aes-128-cfb8"),
            CipherAlgo::Name(b"aes-128-cfb1"),
            CipherAlgo::Name(b"des-ede3-cfb"),
            CipherAlgo::Name(b"camellia-128-cbc"),
            CipherAlgo::Name(b"id-aes128-wrap"),
        ];
        let make = |set: &Recipients<'_>, fe: (i64, i64), c: CipherAlgo<'_>, input: &[u8]| {
            let (r, out) = encrypt(&dir, input, set, fe, c, true);
            assert!(r.0, "{fe:?} {c:?}: {r:?}");
            out
        };
        let mut messages: Vec<(Vec<u8>, i64)> = Vec::new();
        for c in ciphers {
            let wrap = matches!(c, CipherAlgo::Name(b"id-aes128-wrap"));
            let input = if wrap { &[b'z'; 40][..] } else { content };
            for enc in [DER, SMIME, PEM] {
                for f in [0, OPENSSL_CMS_TEXT, OPENSSL_CMS_BINARY, STREAM, KEYID] {
                    // DER does not stream, and the text header leaves the
                    // wrap cipher 68 octets, not whole blocks of 8.
                    if enc == DER && f == STREAM || wrap && f == OPENSSL_CMS_TEXT {
                        continue;
                    }
                    messages.push((make(&one, (f, enc), c, input), enc));
                }
            }
        }
        let der = |c: CipherAlgo<'_>| make(&one, (0, DER), c, content);
        let (des3, aes, gcm) = (
            der(CipherAlgo::Id(4)),
            der(CipherAlgo::Id(5)),
            der(CipherAlgo::Name(b"aes-256-gcm")),
        );
        let at = |d: &[u8], pat: &[u8]| find(d, pat).unwrap_or_else(|| panic!("pattern"));
        let tdes_oid = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x07];
        let aes_oid = [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x02];
        let gcm_oid = [0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2e];
        // rc2-cbc, rc4, rc5-cbc (none provided) and an unknown OID in
        // place of triple DES.
        for last in [0x02, 0x04, 0x09, 0x7f] {
            messages.push((
                tampered(&des3, |d| {
                    let i = at(d, &tdes_oid) + 7;
                    d[i] = last;
                }),
                DER,
            ));
        }
        // aes-128-cbc as aes-128-ecb, aes-128-ofb, aes-128-gcm and
        // aes-256-cbc (a key length of 32 for 16: a random key), and an
        // unknown OID.
        let aes256 = messages.len() + 3;
        for last in [0x01, 0x03, 0x06, 0x2a, 0x7f] {
            messages.push((
                tampered(&aes, |d| {
                    let i = at(d, &aes_oid) + 8;
                    d[i] = last;
                }),
                DER,
            ));
        }
        // The IV as a UTF8String, a NULL and a SEQUENCE.
        for tag in [0x0c, 0x05, 0x30] {
            messages.push((
                tampered(&aes, |d| {
                    let i = at(d, &aes_oid) + 9;
                    d[i] = tag;
                }),
                DER,
            ));
        }
        // The GCM parameters: the tag length 12 and 4, the IV as a
        // UTF8String, the SEQUENCE as a SET, and aes-256-gcm as
        // aes-256-cbc.
        for (off, v) in [(15, 12), (15, 4), (2, 0x0c), (0, 0x31), (-1, 0x2a)] {
            messages.push((
                tampered(&gcm, |d| {
                    let i = at(d, &gcm_oid) + 9;
                    if off < 0 {
                        d[i - 1] = v;
                    } else {
                        let j = i + usize::try_from(off).unwrap_or(0);
                        d[j] = v;
                    }
                }),
                DER,
            ));
        }
        // The last octet changed: the padding (CBC) and the tag (GCM)
        // fail.
        for m in [&aes, &gcm] {
            messages.push((
                tampered(m, |d| {
                    if let Some(b) = d.last_mut() {
                        *b ^= 1;
                    }
                }),
                DER,
            ));
        }
        // The type as data and as signed-data.
        for last in [0x01, 0x02] {
            messages.push((
                tampered(&aes, |d| {
                    let i = at(d, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x03]);
                    d[i + 8] = last;
                }),
                DER,
            ));
        }
        // To another certificate, to none, to both, and without content.
        for (set, f) in [
            (Recipients::One(CertArg::Str(&r2)), 0),
            (Recipients::Many(vec![]), 0),
            (
                Recipients::Many(vec![CertArg::Str(&r2), CertArg::Str(CERT)]),
                0,
            ),
            (
                Recipients::Many(vec![CertArg::Str(&r2), CertArg::Str(CERT)]),
                KEYID,
            ),
            (one.clone(), OPENSSL_CMS_DETACHED),
        ] {
            messages.push((make(&set, (f, DER), CipherAlgo::Id(5), content), DER));
        }
        // PEM labelled PKCS7 and CERTIFICATE, then not PEM.
        for label in ["PKCS7", "CERTIFICATE", "X509 CRL"] {
            messages.push((pem::write_block(label, b"", &aes), PEM));
        }
        // A signed message, then not CMS.
        let mut o = OpenSsl::new();
        let (inp, out) = (dir.join("s.in"), dir.join("s.out"));
        std::fs::write(&inp, content).unwrap_or_else(|e| panic!("{e}"));
        for enc in [DER, SMIME] {
            let signed = o
                .cms_sign(
                    inp.to_string_lossy().as_bytes(),
                    out.to_string_lossy().as_bytes(),
                    CertArg::Str(CERT),
                    &KeyArg::Str(KEY),
                    None,
                    0,
                    enc,
                    None,
                )
                .unwrap_or_else(|_| panic!("throw"));
            assert!(signed);
            messages.push((std::fs::read(&out).unwrap_or_default(), enc));
        }
        messages.push((b"hello\n".to_vec(), SMIME));
        messages.push((Vec::new(), DER));
        let before = RUST_DECRYPTED.with(std::cell::Cell::get);
        let mut cases = 0;
        for (i, (m, own)) in messages.iter().enumerate() {
            let pairs: &[(&[u8], Option<&[u8]>)] = &[
                (CERT, Some(KEY)),
                (CERT, Some(KEY_2048)),
                (CERT, None),
                (&r2, Some(KEY)),
            ];
            for &(cert, key) in pairs {
                for enc in [DER, SMIME, PEM] {
                    if enc != *own && (cert, key) != (CERT, Some(KEY)) {
                        continue;
                    }
                    let want = decrypt(&dir, m, (cert, key), enc, true);
                    let got = decrypt(&dir, m, (cert, key), enc, false);
                    // A wrong key for the recipient matched, or a key of
                    // the wrong length, decrypts under a random key.
                    if key == Some(KEY_2048) || cert == &r2[..] || i == aes256 {
                        assert!(same_random(&got, &want), "message {i}: {got:?} {want:?}");
                    } else {
                        assert_eq!(got, want, "message {i}, encoding {enc}, {cert:?}");
                    }
                    cases += 1;
                }
            }
        }
        let here = RUST_DECRYPTED.with(std::cell::Cell::get) - before;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(here >= cases / 3, "{here} of {cases}");
    }
    /// `openssl_cms_sign` of `input`: the outcome, the output masked, and
    /// the output as written.
    fn sign(
        dir: &std::path::Path,
        input: &[u8],
        (cert, key): (&[u8], &[u8]),
        (flags, encoding): (i64, i64),
        untrusted: Option<&str>,
        ffi_only: bool,
    ) -> (Outcome, Vec<u8>) {
        let inp = dir.join("in.txt");
        let out = dir.join("out.txt");
        std::fs::write(&inp, input).unwrap_or_else(|e| panic!("{e}"));
        let _ = std::fs::remove_file(&out);
        let headers = [Header {
            name: Some(b"To".to_vec()),
            value: b"a@b".to_vec(),
        }];
        FFI_ONLY.with(|f| f.set(ffi_only));
        let mut o = OpenSsl::new();
        let r = o
            .cms_sign(
                inp.to_string_lossy().as_bytes(),
                out.to_string_lossy().as_bytes(),
                CertArg::Str(cert),
                &KeyArg::Str(key),
                Some(&headers),
                flags,
                encoding,
                untrusted.map(str::as_bytes),
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        let written = std::fs::read(&out).unwrap_or_default();
        (
            (
                r,
                masked_cms(written.clone(), encoding),
                o.take_diagnostics(),
                errors,
            ),
            written,
        )
    }

    /// `openssl_cms_verify` (libcrypto's, the chain unchecked) of what
    /// [`sign`] wrote for `input`: the outcome with the content written.
    fn verify(dir: &std::path::Path, signed: &[u8], input: &[u8], fe: (i64, i64)) -> Outcome {
        let (sig, content, cont) = (dir.join("sig"), dir.join("cont"), dir.join("cont.out"));
        std::fs::write(&sig, signed).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&content, input).unwrap_or_else(|e| panic!("{e}"));
        let _ = std::fs::remove_file(&cont);
        let p = |f: &std::path::Path| f.to_string_lossy().into_owned();
        let detached = fe.0 & OPENSSL_CMS_DETACHED != 0;
        let mut o = OpenSsl::new();
        FFI_ONLY.with(|f| f.set(true));
        let flags = crate::constants::OPENSSL_CMS_NOVERIFY | (fe.0 & OPENSSL_CMS_DETACHED);
        let (input, sigfile) = if detached {
            (p(&content), Some(p(&sig)))
        } else {
            (p(&sig), None)
        };
        let r = o
            .cms_verify(
                input.as_bytes(),
                flags,
                None,
                &[],
                None,
                Some(p(&cont).as_bytes()),
                None,
                sigfile.as_deref().map(str::as_bytes),
                fe.1,
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        let written = std::fs::read(&cont).unwrap_or_default();
        (r, written, o.take_diagnostics(), errors)
    }

    /// Signing here fails, warns and writes as libcrypto's (signatures and
    /// signing times aside), for each signer key type, the flags, the
    /// encodings and further certificates; and what either signed verifies
    /// under libcrypto alike.
    #[test]
    fn signs_as_libcrypto() {
        type Case<'a> = (&'a [u8], (&'a [u8], &'a [u8]), (i64, i64), Option<&'a str>);
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("cmssign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let f = |n: &str| fixture(n);
        let (r2, r2k, pss, pssk, dsa, dsak) = (
            f("p7enc/r2.pem"),
            f("p7enc/r2.key"),
            f("p7enc/pss.pem"),
            f("p7enc/pss.key"),
            f("p7enc/dsa.pem"),
            f("p7enc/dsa.key"),
        );
        let (ec, eck, ed, edk, nokid, nokidk) = (
            f("cmsenv/ec.pem"),
            f("cmsenv/ec.key"),
            f("cmsenv/ed.pem"),
            f("cmsenv/ed.key"),
            f("cmsenv/nokid.pem"),
            f("cmsenv/nokid.key"),
        );
        let mut long = Vec::new();
        for i in 0..120 {
            long.extend(format!("line {i} {}\n", "x".repeat(i % 97)).bytes());
        }
        let inputs: [&[u8]; 3] = [b"hello\nworld\r\n\nlast", b"", &long];
        let all_flags = [
            0,
            OPENSSL_CMS_TEXT,
            OPENSSL_CMS_BINARY,
            crate::constants::OPENSSL_CMS_NOCERTS,
            crate::constants::OPENSSL_CMS_NOATTR,
            0x200,
            OPENSSL_CMS_DETACHED,
            OPENSSL_CMS_DETACHED | OPENSSL_CMS_BINARY,
            OPENSSL_CMS_DETACHED | crate::constants::OPENSSL_CMS_NOATTR,
            KEYID,
            KEYID | crate::constants::OPENSSL_CMS_NOATTR,
            PKCS7_CRLFEOL,
            PKCS7_NOOLDMIMETYPE,
            STREAM,
            PARTIAL,
        ];
        let rsa: (&[u8], &[u8]) = (CERT, KEY);
        let r2_untrusted = format!("{TESTDATA}p7enc/r2.pem");
        let cert_untrusted = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/cert.crt");
        let mut cases: Vec<Case<'_>> = Vec::new();
        for enc in [DER, SMIME, PEM] {
            for &fl in &all_flags {
                for input in inputs {
                    cases.push((input, rsa, (fl, enc), None));
                }
            }
            for signer in [
                (&r2[..], &r2k[..]),
                (&pss, &pssk),
                (&dsa, &dsak),
                (&ec, &eck),
                (&ed, &edk),
                (&nokid, &nokidk),
                (CERT, &r2k),
                (CERT, b"garbage"),
                (b"garbage", KEY),
            ] {
                for fl in [
                    0,
                    KEYID,
                    crate::constants::OPENSSL_CMS_NOATTR,
                    OPENSSL_CMS_DETACHED,
                ] {
                    cases.push((inputs[0], signer, (fl, enc), None));
                }
            }
            for u in [
                Some(&r2_untrusted[..]),
                Some(cert_untrusted),
                Some("/nonexistent"),
            ] {
                for fl in [0, crate::constants::OPENSSL_CMS_NOCERTS] {
                    cases.push((inputs[0], rsa, (fl, enc), u));
                    cases.push((inputs[0], (&r2[..], &r2k[..]), (fl, enc), u));
                }
            }
        }
        let before = RUST_SIGNED.with(std::cell::Cell::get);
        let mut verified = 0;
        for (i, &(input, signer, fe, u)) in cases.iter().enumerate() {
            let (want, c_out) = sign(&dir, input, signer, fe, u, true);
            let (got, rs_out) = sign(&dir, input, signer, fe, u, false);
            let what = format!(
                "case {i}: flags {:#x}, encoding {}, untrusted {u:?}",
                fe.0, fe.1
            );
            // ECDSA and DSA signatures vary in length.
            if signer.1 == &dsak[..] || signer.1 == &eck[..] {
                assert_eq!(
                    (got.0, &got.2, &got.3),
                    (want.0, &want.2, &want.3),
                    "{what}"
                );
            } else {
                assert_eq!(got, want, "{what}");
            }
            if !got.0 {
                continue;
            }
            assert_eq!(
                verify(&dir, &rs_out, input, fe),
                verify(&dir, &c_out, input, fe),
                "{what}"
            );
            verified += 1;
        }
        let here = RUST_SIGNED.with(std::cell::Cell::get) - before;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            here >= cases.len() / 2,
            "{here} of {} signed here",
            cases.len()
        );
        assert!(verified >= 100, "{verified}");
    }

    /// What `openssl_cms_verify` returned and wrote: the result, the
    /// content, signers and structure files, the diagnostics and errors.
    type Verified = (
        bool,
        Vec<u8>,
        Vec<u8>,
        Vec<u8>,
        Vec<Diagnostic>,
        Vec<String>,
    );

    /// One verification's arguments beyond the message.
    struct VerifyCase<'a> {
        flags: i64,
        encoding: i64,
        ca: &'a [Vec<u8>],
        untrusted: Option<&'a str>,
        /// The message in the signature file, the content in the input.
        sigfile: bool,
        /// The content, signers and structure files asked for.
        outputs: bool,
    }

    fn verify_with(
        dir: &std::path::Path,
        signed: &[u8],
        content: &[u8],
        c: &VerifyCase<'_>,
        ffi_only: bool,
    ) -> Verified {
        let [sig, cont, cout, sout, pout] =
            ["vsig", "vcont", "vcont.out", "vsigners.out", "vp7.out"].map(|n| dir.join(n));
        std::fs::write(&sig, signed).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&cont, content).unwrap_or_else(|e| panic!("{e}"));
        for f in [&cout, &sout, &pout] {
            let _ = std::fs::remove_file(f);
        }
        let p = |f: &std::path::Path| f.to_string_lossy().into_owned();
        let (input, sigfile) = if c.sigfile {
            (p(&cont), Some(p(&sig)))
        } else {
            (p(&sig), None)
        };
        let outs = c.outputs.then(|| (p(&cout), p(&sout), p(&pout)));
        FFI_ONLY.with(|f| f.set(ffi_only));
        let mut o = OpenSsl::new();
        let r = o
            .cms_verify(
                input.as_bytes(),
                c.flags,
                outs.as_ref().map(|x| x.1.as_bytes()),
                c.ca,
                c.untrusted.map(str::as_bytes),
                outs.as_ref().map(|x| x.0.as_bytes()),
                outs.as_ref().map(|x| x.2.as_bytes()),
                sigfile.as_deref().map(str::as_bytes),
                c.encoding,
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        let read = |f: &std::path::Path| std::fs::read(f).unwrap_or_default();
        (
            r,
            read(&cout),
            read(&sout),
            read(&pout),
            o.take_diagnostics(),
            errors,
        )
    }

    /// Verification here fails, warns, and writes the content, signers and
    /// structure as libcrypto's, for messages libcrypto signed with each
    /// key type, flags and encoding, altered ones and garbage, under the
    /// verification flags, stores, untrusted certificates and detached
    /// contents.
    #[test]
    fn verifies_as_libcrypto() {
        type Message<'a> = (Vec<u8>, &'a [u8], i64, i64, &'a str);
        use crate::constants::{
            OPENSSL_CMS_NOATTR, OPENSSL_CMS_NOCERTS, OPENSSL_CMS_NOINTERN, OPENSSL_CMS_NOSIGS,
            OPENSSL_CMS_NOVERIFY,
        };
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("cmsverify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let path = |n: &str| format!("{TESTDATA}{n}");
        let r2_path = path("p7enc/r2.pem");
        let rsa_path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/cert.crt").to_string();
        let signers: Vec<(String, Vec<u8>)> = vec![
            (rsa_path, KEY.to_vec()),
            (path("p7enc/r2.pem"), fixture("p7enc/r2.key")),
            (path("p7enc/dsa.pem"), fixture("p7enc/dsa.key")),
            (path("cmsenv/ec.pem"), fixture("cmsenv/ec.key")),
            (path("cmsenv/nokid.pem"), fixture("cmsenv/nokid.key")),
        ];
        let mut long = Vec::new();
        for i in 0..120 {
            long.extend(format!("line {i} {}\n", "x".repeat(i % 97)).bytes());
        }
        let inputs: [&[u8]; 4] = [
            b"hello\nworld\r\n\nlast",
            b"",
            &long,
            b"Content-Type: text/plain\r\n\r\nhi\n",
        ];
        let sign_flags = [
            0,
            OPENSSL_CMS_NOATTR,
            OPENSSL_CMS_DETACHED,
            OPENSSL_CMS_DETACHED | OPENSSL_CMS_BINARY,
            OPENSSL_CMS_DETACHED | OPENSSL_CMS_NOATTR,
            OPENSSL_CMS_BINARY,
            OPENSSL_CMS_TEXT,
            OPENSSL_CMS_NOCERTS,
            KEYID,
        ];
        // (message, content, signing flags, encoding, signer certificate)
        let mut messages: Vec<Message<'_>> = Vec::new();
        for enc in [DER, PEM, SMIME] {
            for (si, (cert_path, key)) in signers.iter().enumerate() {
                let cert = std::fs::read(cert_path).unwrap_or_else(|e| panic!("{e}"));
                for &fl in &sign_flags {
                    for &input in if si == 0 { &inputs[..] } else { &inputs[..1] } {
                        let ((ok, ..), signed) =
                            sign(&dir, input, (&cert, key), (fl, enc), None, true);
                        if !ok {
                            continue;
                        }
                        if enc == DER {
                            // The signature's last byte, then the content's
                            // first, changed.
                            let mut bad = signed.clone();
                            if let Some(b) = bad.last_mut() {
                                *b ^= 1;
                            }
                            messages.push((bad, input, fl, enc, cert_path));
                            if let Some(i) = find(&signed, b"hello") {
                                let mut bad = signed.clone();
                                bad[i] ^= 1;
                                messages.push((bad, input, fl, enc, cert_path));
                            }
                        }
                        messages.push((signed, input, fl, enc, cert_path));
                    }
                }
            }
            messages.push((b"garbage".to_vec(), inputs[0], 0, enc, &signers[0].0));
        }
        // multipart/signed and opaque S/MIME from openssl_pkcs7_sign, which
        // SMIME_read_CMS reads alike (openssl_cms_sign writes no detached
        // S/MIME).
        for (si, (cert_path, key)) in signers.iter().enumerate() {
            let cert = std::fs::read(cert_path).unwrap_or_else(|e| panic!("{e}"));
            for fl in [
                OPENSSL_CMS_DETACHED,
                OPENSSL_CMS_DETACHED | OPENSSL_CMS_BINARY,
                OPENSSL_CMS_DETACHED | OPENSSL_CMS_TEXT,
                OPENSSL_CMS_DETACHED | OPENSSL_CMS_NOATTR,
                0,
            ] {
                for &input in if si == 0 { &inputs[..] } else { &inputs[..1] } {
                    let (inp, out) = (dir.join("p7in"), dir.join("p7out"));
                    std::fs::write(&inp, input).unwrap_or_else(|e| panic!("{e}"));
                    let mut o = OpenSsl::new();
                    let ok = o
                        .pkcs7_sign(
                            inp.to_string_lossy().as_bytes(),
                            out.to_string_lossy().as_bytes(),
                            CertArg::Str(&cert),
                            &KeyArg::Str(key),
                            None,
                            fl,
                            None,
                        )
                        .unwrap_or_else(|_| panic!("throw"));
                    assert!(ok, "{cert_path} {fl:#x}");
                    let signed = std::fs::read(&out).unwrap_or_else(|e| panic!("{e}"));
                    messages.push((signed, input, fl, SMIME, cert_path));
                }
            }
        }
        let before = RUST_VERIFIED.with(std::cell::Cell::get);
        let mut cases = 0;
        for (i, (signed, input, sflags, enc, cert_path)) in messages.iter().enumerate() {
            let detached = sflags & OPENSSL_CMS_DETACHED != 0;
            let sigfile = detached && *enc != SMIME;
            let base = OPENSSL_CMS_NOVERIFY | if detached { OPENSSL_CMS_DETACHED } else { 0 };
            let ca = [cert_path.as_bytes().to_vec()];
            let mut altered = input.to_vec();
            altered.push(b'x');
            let case = |flags, ca, untrusted, outputs| VerifyCase {
                flags,
                encoding: *enc,
                ca,
                untrusted,
                sigfile,
                outputs,
            };
            // A CA file keeps the default one (the system's) from loading
            // for each call; one case takes the default store.
            let mut variants: Vec<(VerifyCase<'_>, &[u8])> = vec![
                (case(base, &ca, None, true), input),
                (case(base | OPENSSL_CMS_TEXT, &ca, None, true), input),
                (case(base | OPENSSL_CMS_TEXT, &ca, None, false), input),
                (case(base | OPENSSL_CMS_BINARY, &ca, None, false), input),
                (
                    case(base | OPENSSL_CMS_NOINTERN, &ca, Some(cert_path), true),
                    input,
                ),
                (case(base | OPENSSL_CMS_NOINTERN, &ca, None, true), input),
                (case(base | OPENSSL_CMS_NOSIGS, &ca, None, true), input),
                (case(base | 0x8, &ca, None, true), input),
                (case(base | 0x4, &ca, None, true), input),
                (case(base & !OPENSSL_CMS_NOVERIFY, &[], None, true), input),
                (case(base & !OPENSSL_CMS_NOVERIFY, &ca, None, true), input),
                (
                    case(base & !OPENSSL_CMS_NOVERIFY, &ca, Some(&r2_path), true),
                    input,
                ),
            ];
            if detached {
                variants.push((case(base, &ca, None, true), &altered));
            }
            if detached && *enc == SMIME {
                let mut c = case(base, &ca, None, true);
                c.sigfile = true;
                variants.push((c, input));
            }
            if detached && *enc != SMIME {
                let mut c = case(base, &ca, None, true);
                c.sigfile = false;
                variants.push((c, input));
            }
            for (j, (c, content)) in variants.iter().enumerate() {
                let want = verify_with(&dir, signed, content, c, true);
                let got = verify_with(&dir, signed, content, c, false);
                assert_eq!(
                    got, want,
                    "message {i} (signed {sflags:#x}, encoding {enc}), variant {j}: flags {:#x}",
                    c.flags
                );
                cases += 1;
            }
        }
        let here = RUST_VERIFIED.with(std::cell::Cell::get) - before;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(here >= cases / 2, "{here} of {cases} verified here");
    }
}
