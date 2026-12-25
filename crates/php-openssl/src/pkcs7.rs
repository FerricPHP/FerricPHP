// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! S/MIME PKCS#7: `openssl_pkcs7_*`.

use crate::args::VerifyStore;
use crate::args::{CertArg, KeyArg};
use crate::config::cipher_from_algo;
use crate::constants::PKCS7_DETACHED;
use crate::error::PhpResult;
use crate::ffi::{Bio, Pkcs7, X509Stack};
use crate::pk::{err, pem};
use crate::value::BoolOrInt;
use crate::OpenSsl;

/// One `$headers` entry: `"name: value"` for string keys, `"value"` for
/// integer keys (values already converted to strings by the VM).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// The string key, if any.
    pub name: Option<Vec<u8>>,
    /// The value.
    pub value: Vec<u8>,
}

/// The `$certificate` argument of the encrypt functions.
#[derive(Debug, Clone)]
pub enum Recipients<'a> {
    /// An array of certificates.
    Many(Vec<CertArg<'a>>),
    /// A single certificate.
    One(CertArg<'a>),
}

/// Truncates at the first NUL, as C's `%s` does.
fn c_str(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

fn lossy(b: &[u8]) -> String {
    php_runtime::message::text(b).into_owned()
}

/// `PHP_OPENSSL_BIO_MODE_R(flags)`.
pub(crate) fn mode_r(flags: i64) -> &'static str {
    if flags & crate::constants::PKCS7_BINARY != 0 {
        "rb"
    } else {
        "r"
    }
}

/// `PHP_OPENSSL_BIO_MODE_W(flags)`.
pub(crate) fn mode_w(flags: i64) -> &'static str {
    if flags & crate::constants::PKCS7_BINARY != 0 {
        "wb"
    } else {
        "w"
    }
}

impl OpenSsl {
    /// Writes `$headers` lines (`BIO_printf("%s: %s\n")`).
    pub(crate) fn write_headers(&mut self, out: &Bio<'_>, headers: &[Header]) -> bool {
        for h in headers {
            let mut line = Vec::new();
            if let Some(n) = &h.name {
                line.extend_from_slice(c_str(n));
                line.extend_from_slice(b": ");
            }
            line.extend_from_slice(c_str(&h.value));
            line.push(b'\n');
            if out.write(&line) < 0 {
                self.store_errors();
                return false;
            }
        }
        true
    }

    /// Builds the recipient stack of `openssl_{pkcs7,cms}_encrypt`.
    pub(crate) fn recipient_stack(
        &mut self,
        recipients: &Recipients<'_>,
    ) -> PhpResult<Option<X509Stack>> {
        let Some(sk) = X509Stack::new() else {
            return Ok(None);
        };
        let (list, is_array): (&[CertArg<'_>], bool) = match recipients {
            Recipients::Many(v) => (v, true),
            Recipients::One(c) => (std::slice::from_ref(c), false),
        };
        for c in list {
            let Some(cert) = self.cert_from_arg_ex(*c, 3, is_array, None)? else {
                return Ok(None);
            };
            let Some(owned) = cert.into_ffi() else {
                self.store_errors();
                return Ok(None);
            };
            if !sk.push(owned) {
                self.store_errors();
                return Ok(None);
            }
        }
        Ok(Some(sk))
    }

    /// Writes signer certificates (PEM) to `path`; `Some(false)` when a
    /// write failed, `None` when the file could not be opened.
    pub(crate) fn write_signers(
        &mut self,
        path: &[u8],
        signers: Option<Vec<Option<Vec<u8>>>>,
    ) -> PhpResult<Option<bool>> {
        let Some(out) = self.bio_new_file(path, 3, "w")? else {
            self.warn(format!(
                "Signature OK, but cannot open {} for writing",
                lossy(path)
            ));
            return Ok(None);
        };
        let Some(signers) = signers else {
            self.store_errors();
            return Ok(Some(false));
        };
        let mut ok = true;
        for (i, pem) in signers.into_iter().enumerate() {
            if let Some(pem) = pem {
                out.write(&pem);
            } else {
                self.store_errors();
                self.warn(format!("Failed to write signer {i}"));
                ok = false;
            }
        }
        Ok(Some(ok))
    }

    /// `openssl_pkcs7_verify()`: `true`, `false` or `-1`.
    #[allow(clippy::too_many_arguments)]
    pub fn pkcs7_verify(
        &mut self,
        input_filename: &[u8],
        flags: i64,
        signers_certificates_filename: Option<&[u8]>,
        ca_info: &[Vec<u8>],
        untrusted_certificates_filename: Option<&[u8]>,
        content: Option<&[u8]>,
        output_filename: Option<&[u8]>,
    ) -> PhpResult<BoolOrInt> {
        let fail = BoolOrInt::Int(-1);
        let others = match untrusted_certificates_filename {
            Some(f) => match self.load_all_certs_from_file(f, 5)? {
                Some(s) => Some(s),
                None => return Ok(fail),
            },
            None => None,
        };
        let flags = flags & !PKCS7_DETACHED;
        let Some(mut store) = self.setup_verify_store(ca_info, 4)? else {
            return Ok(fail);
        };
        #[allow(clippy::cast_possible_truncation)]
        let iflags = flags as i32;
        let files = VerifyFiles {
            input: input_filename,
            signers: signers_certificates_filename,
            content,
            output: output_filename,
        };
        if let Some(r) = self.pkcs7_verify_rust(&files, &mut store, others.as_ref(), iflags)? {
            #[cfg(test)]
            tests::RUST_VERIFIED.with(|n| n.set(n.get() + 1));
            return Ok(r);
        }
        let store = match store {
            VerifyStore::Ffi(s) => s,
            VerifyStore::Rust { locs, .. } => {
                let Some(s) = self.replay_locations(&locs) else {
                    return Ok(fail);
                };
                s
            }
        };
        let Some(input) = self.bio_new_file(input_filename, 1, mode_r(flags))? else {
            return Ok(fail);
        };
        let Some(p7) = Pkcs7::smime_read(&input) else {
            self.store_errors();
            return Ok(fail);
        };
        let dataout = match content {
            Some(f) => match self.bio_new_file(f, 6, "w")? {
                Some(b) => Some(b),
                None => return Ok(fail),
            },
            None => None,
        };
        let p7bout = match output_filename {
            Some(f) => match self.bio_new_file(f, 7, "w")? {
                Some(b) => Some(b),
                None => return Ok(fail),
            },
            None => None,
        };
        if !p7.obj.verify(
            others.as_ref(),
            &store,
            p7.content.as_ref(),
            dataout.as_ref(),
            iflags,
        ) {
            self.store_errors();
            return Ok(BoolOrInt::Bool(false));
        }
        let mut ret = BoolOrInt::Bool(true);
        if let Some(sf) = signers_certificates_filename {
            let signers = p7.obj.signer_pems(others.as_ref(), iflags);
            if self.write_signers(sf, signers)? != Some(true) {
                ret = fail;
            }
            if let Some(out) = &p7bout {
                if !p7.obj.write_pem(out) {
                    self.warn("Failed to write PKCS7 to file");
                    self.store_errors();
                    ret = BoolOrInt::Bool(false);
                }
            }
        }
        Ok(ret)
    }

    /// `openssl_pkcs7_verify()` here: `None` (nothing done that shows)
    /// when libcrypto must verify, from the input file on.
    fn pkcs7_verify_rust(
        &mut self,
        files: &VerifyFiles<'_>,
        store: &mut VerifyStore,
        others: Option<&X509Stack>,
        flags: i32,
    ) -> PhpResult<Option<BoolOrInt>> {
        use crate::cert::{p7verify, smime, vfy};
        use std::io::Write;
        #[cfg(test)]
        if tests::FFI_ONLY.with(std::cell::Cell::get) {
            return Ok(None);
        }
        #[allow(clippy::cast_sign_loss)]
        let flags = flags as u32;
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
        let fail = BoolOrInt::Int(-1);
        let Some(mut input) = self.file_new(files.input, 1, false)? else {
            return Ok(Some(fail));
        };
        let Some(data) = err::read_all(&mut input) else {
            return Ok(None);
        };
        drop(input);
        let mark = err::set_mark();
        let read = match smime::read_pkcs7(&data) {
            Ok(Some(r)) => r,
            Ok(None) => {
                self.store_errors();
                return Ok(Some(fail));
            }
            Err(smime::Unsupported) => {
                err::pop_to_mark(mark);
                return Ok(None);
            }
        };
        let now = crate::cert::newcert::now();
        let outcome = p7verify::Received::decode(&read.der).and_then(|p7| {
            p7verify::verify(
                &p7,
                others.as_deref(),
                store,
                read.content.as_deref(),
                flags,
                now,
            )
            .ok()
            .map(|o| (p7, o))
        });
        let Some((p7, outcome)) = outcome else {
            err::pop_to_mark(mark);
            return Ok(None);
        };
        // The output files are opened before PKCS7_verify runs.
        let raised = err::take_since(mark);
        let mut dataout = match files.content {
            Some(f) => match self.file_new(f, 6, true)? {
                Some(o) => Some(o),
                None => return Ok(Some(fail)),
            },
            None => None,
        };
        let mut p7bout = match files.output {
            Some(f) => match self.file_new(f, 7, true)? {
                Some(o) => Some(o),
                None => return Ok(Some(fail)),
            },
            None => None,
        };
        err::raise_all(&raised);
        // Written as C's BIOs are freed: the signers, the structure, then
        // the content (BIO_write results are not checked).
        let mut ret = BoolOrInt::Bool(outcome.ok);
        if !outcome.ok {
            self.store_errors();
        } else if let Some(sf) = files.signers {
            if let Some(mut certout) = self.file_new(sf, 3, true)? {
                for der in &outcome.signers {
                    let _ = certout.write_all(&pem::write_block("CERTIFICATE", b"", der));
                }
            } else {
                self.warn(format!(
                    "Signature OK, but cannot open {} for writing",
                    lossy(sf)
                ));
                ret = BoolOrInt::Int(-1);
            }
            if let Some(out) = p7bout.as_mut() {
                let _ = out.write_all(&pem::write_block("PKCS7", b"", &p7.der));
            }
        }
        drop(p7bout);
        if let Some(out) = dataout.as_mut() {
            let _ = out.write_all(&outcome.out);
        }
        Ok(Some(ret))
    }

    /// `openssl_pkcs7_encrypt()`.
    pub fn pkcs7_encrypt(
        &mut self,
        input_filename: &[u8],
        output_filename: &[u8],
        certificate: &Recipients<'_>,
        headers: Option<&[Header]>,
        flags: i64,
        cipher_algo: i64,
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
        let Some(cipher) = crate::config::evp_cipher_from_algo(cipher_algo) else {
            self.warn("Failed to get cipher");
            return Ok(false);
        };
        #[allow(clippy::cast_possible_truncation)]
        let iflags = flags as i32;
        if let Some(recips) = encrypt_plan(&certs) {
            return Ok(self.pkcs7_encrypt_rust(
                &mut infile,
                &mut outfile,
                recips,
                cipher,
                headers,
                iflags,
            ));
        }
        // libcrypto, over the files opened again as file BIOs (which
        // `SMIME_crlf_copy` and `PKCS7_dataFinal` tell from memory ones).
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
        let Some(cipher) = cipher_from_algo(cipher_algo) else {
            self.warn("Failed to get cipher");
            return Ok(false);
        };
        let Some(p7) = Pkcs7::encrypt(&sk, &infile, &cipher, iflags) else {
            self.store_errors();
            return Ok(false);
        };
        if let Some(h) = headers {
            if !self.write_headers(&outfile, h) {
                return Ok(false);
            }
        }
        infile.reset();
        if !p7.smime_write(&outfile, &infile, iflags) {
            self.store_errors();
            return Ok(false);
        }
        Ok(true)
    }

    /// The recipients of `openssl_{pkcs7,cms}_encrypt`, as
    /// [`Self::recipient_stack`] reads them.
    fn recipient_certs<'c>(
        &mut self,
        recipients: &Recipients<'c>,
    ) -> PhpResult<Option<Vec<crate::args::CertRef<'c>>>> {
        let (list, is_array): (&[CertArg<'c>], bool) = match recipients {
            Recipients::Many(v) => (v, true),
            Recipients::One(c) => (std::slice::from_ref(c), false),
        };
        let mut out = Vec::with_capacity(list.len());
        for c in list {
            let Some(cert) = self.cert_from_arg_ex(*c, 3, is_array, None)? else {
                return Ok(None);
            };
            out.push(cert);
        }
        Ok(Some(out))
    }

    /// `openssl_pkcs7_encrypt()` once [`encrypt_plan`] has found it
    /// ported: `PKCS7_encrypt`, the headers and `SMIME_write_PKCS7`.
    fn pkcs7_encrypt_rust(
        &mut self,
        infile: &mut std::fs::File,
        outfile: &mut std::fs::File,
        recips: Vec<crate::cert::p7enc::Recipient>,
        cipher: crate::evp::Cipher,
        headers: Option<&[Header]>,
        iflags: i32,
    ) -> bool {
        use crate::cert::smime::{self, flags as f, Source};
        use std::io::{Seek, SeekFrom, Write};
        #[cfg(test)]
        tests::RUST_ENCRYPTED.with(|n| n.set(n.get() + 1));
        #[allow(clippy::cast_sign_loss)]
        let flags = iflags as u32;
        // PKCS7_final reads the content unless PKCS7_STREAM leaves that
        // to the output.
        let content = (flags & f::STREAM == 0)
            .then(|| smime::crlf_copy(Source::File, &err::read_rest(infile), flags));
        let Some(p7) = crate::cert::p7enc::encrypt(recips, cipher, content.as_deref()) else {
            self.store_errors();
            return false;
        };
        let mut out = match headers {
            Some(h) => header_bytes(h),
            None => Vec::new(),
        };
        // BIO_reset: a file that does not seek reads on from where it is.
        let _ = infile.seek(SeekFrom::Start(0));
        let ok = p7.smime_write(&mut out, flags, || err::read_rest(infile));
        // The BIO_printf results are not checked.
        let _ = outfile.write_all(&out);
        if !ok {
            self.store_errors();
        }
        ok
    }

    /// `openssl_pkcs7_read()`: PEM certificates then CRLs, or `None`.
    pub fn pkcs7_read(&mut self, data: &[u8]) -> Option<Vec<Vec<u8>>> {
        // A signed-data the Rust reader follows; anything else goes to
        // libcrypto, which raises C's errors.
        if let Some(p7) = crate::cert::pkcs7::read(data) {
            let pem = crate::pk::pem::write_block;
            let certs = p7.certs.iter().map(|d| pem("CERTIFICATE", b"", d));
            return Some(
                certs
                    .chain(p7.crls.iter().map(|d| pem("X509 CRL", b"", d)))
                    .collect(),
            );
        }
        let (bio, n) = Bio::mem_written(data)?;
        if n <= 0 {
            self.store_errors();
            return None;
        }
        let Some(p7) = Pkcs7::read_pem(&bio) else {
            self.store_errors();
            return None;
        };
        let (mut certs, crls) = p7.certs_and_crls();
        certs.extend(crls);
        Some(certs)
    }

    /// `openssl_pkcs7_sign()`.
    #[allow(clippy::too_many_arguments)]
    pub fn pkcs7_sign(
        &mut self,
        input_filename: &[u8],
        output_filename: &[u8],
        certificate: CertArg<'_>,
        private_key: &KeyArg<'_>,
        headers: Option<&[Header]>,
        flags: i64,
        untrusted_certificates_filename: Option<&[u8]>,
    ) -> PhpResult<bool> {
        let others = match untrusted_certificates_filename {
            Some(f) => match self.load_all_certs_from_file(f, 7)? {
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
        #[allow(clippy::cast_possible_truncation)]
        let iflags = flags as i32;
        if let Some(plan) = sign_plan(&cert, &rkey, others.as_ref(), iflags) {
            return self.pkcs7_sign_rust(input_filename, output_filename, &plan, headers);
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
        let Some(outfile) = self.bio_new_file(output_filename, 2, "w")? else {
            self.warn(format!(
                "Error opening output file {}!",
                lossy(output_filename)
            ));
            return Ok(false);
        };
        let Some(p7) = cert
            .get()
            .and_then(|x| Pkcs7::sign(x, &key, others.as_ref(), &infile, iflags))
        else {
            self.store_errors();
            self.warn("Error creating PKCS7 structure!");
            return Ok(false);
        };
        infile.reset();
        if let Some(h) = headers {
            if !self.write_headers(&outfile, h) {
                return Ok(false);
            }
        }
        if !p7.smime_write(&outfile, &infile, iflags) {
            self.store_errors();
            return Ok(false);
        }
        Ok(true)
    }

    /// `openssl_pkcs7_sign()` once [`sign_plan`] has found the signing
    /// ported: the files opened, `PKCS7_sign` and `SMIME_write_PKCS7`.
    fn pkcs7_sign_rust(
        &mut self,
        input_filename: &[u8],
        output_filename: &[u8],
        plan: &SignPlan<'_>,
        headers: Option<&[Header]>,
    ) -> PhpResult<bool> {
        use crate::cert::smime::{self, flags as f, Source};
        use std::io::{Seek, SeekFrom, Write};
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
        let flags = plan.flags;
        let now = crate::cert::newcert::now();
        let content = smime::crlf_copy(Source::File, &err::read_rest(&mut infile), flags);
        let Some(mut p7) =
            crate::cert::p7::sign(plan.cert, plan.key, &plan.others, &content, flags, now)
        else {
            self.store_errors();
            self.warn("Error creating PKCS7 structure!");
            return Ok(false);
        };
        // BIO_reset: a file that does not seek reads on from where it is.
        let _ = infile.seek(SeekFrom::Start(0));
        let mut out = match headers {
            Some(h) => header_bytes(h),
            None => Vec::new(),
        };
        // SMIME_write_PKCS7: the old MIME types unless asked otherwise.
        let wflags = flags ^ f::OLDMIME;
        let ok = if wflags & f::DETACHED != 0 {
            // asn1_output_data: the content written through
            // PKCS7_dataInit's digest, then PKCS7_dataFinal again.
            out.extend(smime::multipart_head(wflags, &p7.md_nids(), &plan.random));
            let content = smime::crlf_copy(Source::File, &err::read_rest(&mut infile), wflags);
            out.extend_from_slice(&content);
            let ok = p7.final_(&content, now);
            if ok {
                out.extend(smime::multipart_tail(wflags, &p7.to_der(), &plan.random));
            }
            ok
        } else {
            out.extend(smime::opaque(
                wflags,
                Some("signed-data"),
                "smime.p7m",
                &p7.to_der(),
            ));
            true
        };
        // The BIO_printf results are not checked.
        let _ = outfile.write_all(&out);
        if !ok {
            self.store_errors();
            return Ok(false);
        }
        Ok(true)
    }

    /// `openssl_pkcs7_decrypt()`. When `private_key` is `None` the
    /// certificate argument is also used as the key (`recipient_as_key`).
    pub fn pkcs7_decrypt(
        &mut self,
        input_filename: &[u8],
        output_filename: &[u8],
        certificate: CertArg<'_>,
        private_key: Option<&KeyArg<'_>>,
    ) -> PhpResult<bool> {
        let Some(cert) = self.cert_from_arg(certificate, 3)? else {
            self.warn("X.509 Certificate cannot be retrieved");
            return Ok(false);
        };
        let as_key = cert_as_key(certificate);
        let Some(rkey) = self.pkey_from_arg(private_key.unwrap_or(&as_key), false, Some(b""), 4)?
        else {
            self.warn("Unable to get private key");
            return Ok(false);
        };
        let Some(mut input) = self.file_new(input_filename, 1, false)? else {
            return Ok(false);
        };
        let Some(mut output) = self.file_new(output_filename, 2, true)? else {
            return Ok(false);
        };
        if let Some(ok) = self.pkcs7_decrypt_rust(&mut input, &mut output, &cert, &rkey) {
            return Ok(ok);
        }
        // libcrypto, over the files opened again as file BIOs (whose
        // BIO_gets SMIME_read_PKCS7 reads with).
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
        let Some(p7) = Pkcs7::smime_read(&input) else {
            self.store_errors();
            return Ok(false);
        };
        #[allow(clippy::cast_possible_truncation)]
        if cert
            .get()
            .is_some_and(|x| p7.obj.decrypt(&key, x, &out, PKCS7_DETACHED as i32))
        {
            Ok(true)
        } else {
            self.store_errors();
            Ok(false)
        }
    }

    /// `SMIME_read_PKCS7` and `PKCS7_decrypt` in Rust, writing what they
    /// decrypt to `output`; `None` (nothing raised) where libcrypto must
    /// read or decrypt.
    fn pkcs7_decrypt_rust(
        &mut self,
        input: &mut std::fs::File,
        output: &mut std::fs::File,
        cert: &crate::args::CertRef<'_>,
        key: &crate::pk::Pkey,
    ) -> Option<bool> {
        use std::io::Write;
        #[cfg(test)]
        if tests::FFI_ONLY.with(std::cell::Cell::get) {
            return None;
        }
        let rc = cert.rust()?;
        let data = err::read_all(input)?;
        let read = match crate::cert::smime::read_pkcs7(&data) {
            Err(_) => return None,
            Ok(None) => {
                self.store_errors();
                return Some(false);
            }
            Ok(Some(r)) => r,
        };
        let (ok, out) = crate::cert::p7enc::decrypt(&read.der, key, rc).ok()?;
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

/// The file arguments of `openssl_pkcs7_verify`.
struct VerifyFiles<'a> {
    input: &'a [u8],
    signers: Option<&'a [u8]>,
    content: Option<&'a [u8]>,
    output: Option<&'a [u8]>,
}

/// The `$headers` lines `write_headers` writes.
fn header_bytes(headers: &[Header]) -> Vec<u8> {
    let mut out = Vec::new();
    for h in headers {
        if let Some(n) = &h.name {
            out.extend_from_slice(c_str(n));
            out.extend_from_slice(b": ");
        }
        out.extend_from_slice(c_str(&h.value));
        out.push(b'\n');
    }
    out
}

/// What `openssl_pkcs7_sign` signs with here.
struct SignPlan<'a> {
    cert: &'a crate::cert::Cert,
    key: &'a crate::pk::Pkey,
    others: Vec<Vec<u8>>,
    flags: u32,
    random: [u8; 32],
}

/// The signing ported for these arguments, or `None` for libcrypto: a
/// key [`crate::cert::p7::signer_supported`] takes, a certificate and
/// untrusted certificates this crate decodes, and no streaming, partial
/// or digest-reusing flags.
fn sign_plan<'a>(
    cert: &'a crate::args::CertRef<'_>,
    key: &'a crate::pk::Pkey,
    others: Option<&X509Stack>,
    flags: i32,
) -> Option<SignPlan<'a>> {
    use crate::cert::smime::flags as f;
    #[cfg(test)]
    if tests::FFI_ONLY.with(std::cell::Cell::get) {
        return None;
    }
    #[allow(clippy::cast_sign_loss)]
    let flags = flags as u32;
    if flags & (f::STREAM | f::PARTIAL | f::REUSE_DIGEST) != 0
        || !crate::cert::p7::signer_supported(key)
    {
        return None;
    }
    let rc = cert.rust()?;
    let mark = err::set_mark();
    let decodes = crate::pk::Pkey::from_spki(&rc.spki).is_some();
    err::pop_to_mark(mark);
    if !decodes {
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
        random: crate::cert::smime::boundary_random()?,
    })
}

/// The recipients the encryption ported takes, or `None` for libcrypto:
/// certificates this crate decodes, with keys it decodes.
fn encrypt_plan(certs: &[crate::args::CertRef<'_>]) -> Option<Vec<crate::cert::p7enc::Recipient>> {
    #[cfg(test)]
    if tests::FFI_ONLY.with(std::cell::Cell::get) {
        return None;
    }
    let rust: Option<Vec<&crate::cert::Cert>> =
        certs.iter().map(crate::args::CertRef::rust).collect();
    crate::cert::p7enc::recipients(&rust?)
}

/// The certificate zval reinterpreted as a key argument.
pub(crate) fn cert_as_key(c: CertArg<'_>) -> KeyArg<'_> {
    match c {
        CertArg::Object(o) => KeyArg::Cert(o),
        CertArg::Str(s) => KeyArg::Str(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Diagnostic;

    thread_local! {
        /// Sends `openssl_pkcs7_*` to libcrypto, for the comparison.
        pub(super) static FFI_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        /// The signatures `pkcs7_sign_rust` made.
        pub(super) static RUST_SIGNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The verifications `pkcs7_verify_rust` did.
        pub(super) static RUST_VERIFIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The encryptions `pkcs7_encrypt_rust` did.
        pub(super) static RUST_ENCRYPTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// The decryptions `pkcs7_decrypt_rust` did.
        pub(super) static RUST_DECRYPTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    const CERT: &[u8] = include_bytes!("../tests/fixtures/cert.crt");
    const KEY: &[u8] = include_bytes!("../tests/fixtures/private_rsa_1024.key");
    const KEY_2048: &[u8] = include_bytes!("../tests/fixtures/private_rsa_2048.key");
    const EC_KEY: &[u8] = include_bytes!("../tests/fixtures/private_ec.key");
    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/");

    type Outcome = (bool, Vec<u8>, Vec<Diagnostic>, Vec<String>);
    /// Input, certificate, key, headers, flags and untrusted file.
    type SignCase<'a> = (
        &'a [u8],
        CertArg<'a>,
        &'a [u8],
        Option<&'a [Header]>,
        i64,
        Option<&'a str>,
    );

    /// The output with each boundary's random part masked.
    fn masked(mut out: Vec<u8>) -> Vec<u8> {
        let key = b"boundary=\"----";
        if let Some(i) = out.windows(key.len()).position(|w| w == key) {
            let start = i + key.len();
            let bound = out[start..start + 32].to_vec();
            let mut j = 0;
            while let Some(k) = out[j..].windows(32).position(|w| w == bound) {
                out[j + k..j + k + 32].fill(b'X');
                j += k + 32;
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn sign(
        dir: &std::path::Path,
        input: &[u8],
        cert: CertArg<'_>,
        key: &[u8],
        headers: Option<&[Header]>,
        flags: i64,
        others: Option<&str>,
        ffi_only: bool,
    ) -> Outcome {
        let inp = dir.join("in.txt");
        let out = dir.join("out.txt");
        std::fs::write(&inp, input).unwrap_or_else(|e| panic!("{e}"));
        let _ = std::fs::remove_file(&out);
        FFI_ONLY.with(|f| f.set(ffi_only));
        let mut o = OpenSsl::new();
        let others = others.map(|f| format!("{FIXTURES}{f}"));
        let r = o
            .pkcs7_sign(
                inp.to_string_lossy().as_bytes(),
                out.to_string_lossy().as_bytes(),
                cert,
                &KeyArg::Str(key),
                headers,
                flags,
                others.as_deref().map(str::as_bytes),
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        let written = std::fs::read(&out).unwrap_or_default();
        (r, masked(written), o.take_diagnostics(), errors)
    }

    /// Signatures made here encode, warn and fail as libcrypto's: the same
    /// bytes (RSA signatures are deterministic) when both sign within the
    /// same second, boundaries aside.
    #[test]
    fn signatures_as_libcrypto() {
        use crate::constants::*;
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("p7sign-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let mut long = vec![b'x'; 1500];
        long.extend_from_slice(b" \r\n\n  \ntrailing  \n\0after\n");
        let inputs: [&[u8]; 4] = [b"hello\nworld\r\n\nlast", b"", &long, b"a\rb\r\r\nc\n\n"];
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
        let all_flags = [
            0,
            PKCS7_DETACHED,
            PKCS7_TEXT,
            PKCS7_TEXT | PKCS7_DETACHED,
            PKCS7_BINARY,
            PKCS7_BINARY | PKCS7_DETACHED,
            PKCS7_NOCERTS,
            PKCS7_NOATTR,
            PKCS7_NOATTR | PKCS7_DETACHED,
            PKCS7_NOSMIMECAP,
            PKCS7_NOOLDMIMETYPE | PKCS7_DETACHED,
            PKCS7_CRLFEOL | PKCS7_DETACHED,
            0x80000 | PKCS7_DETACHED,
            0x80000,
            PKCS7_NOVERIFY | PKCS7_NOCHAIN,
        ];
        let mut cases: Vec<SignCase<'_>> = Vec::new();
        for &f in &all_flags {
            for input in inputs {
                cases.push((input, CertArg::Str(CERT), KEY, Some(&headers), f, None));
            }
        }
        cases.push((
            inputs[0],
            CertArg::Str(CERT),
            KEY,
            None,
            0,
            Some("bug37820cert.pem"),
        ));
        cases.push((
            inputs[0],
            CertArg::Str(CERT),
            KEY,
            None,
            PKCS7_DETACHED,
            Some("cve-2013-6420.crt"),
        ));
        cases.push((
            inputs[0],
            CertArg::Str(CERT),
            KEY,
            None,
            PKCS7_NOCERTS,
            Some("bug37820cert.pem"),
        ));
        // A key that is not the certificate's, a missing untrusted file.
        cases.push((inputs[0], CertArg::Str(CERT), KEY_2048, None, 0, None));
        cases.push((
            inputs[0],
            CertArg::Str(CERT),
            KEY,
            None,
            0,
            Some("missing.pem"),
        ));
        for (i, &(input, cert, key, headers, flags, others)) in cases.iter().enumerate() {
            let mut tries = 0;
            loop {
                let before = RUST_SIGNED.with(std::cell::Cell::get);
                let ours = sign(&dir, input, cert, key, headers, flags, others, false);
                // Every case but the missing file is signed here.
                let here = RUST_SIGNED.with(std::cell::Cell::get) > before;
                assert_eq!(here, others != Some("missing.pem"), "case {i}");
                let theirs = sign(&dir, input, cert, key, headers, flags, others, true);
                if ours == theirs {
                    break;
                }
                tries += 1;
                assert!(
                    tries < 3,
                    "case {i}: {:?} != {:?}",
                    String::from_utf8_lossy(&ours.1),
                    String::from_utf8_lossy(&theirs.1)
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    type VerifyOutcome = (BoolOrInt, [Vec<u8>; 3], Vec<Diagnostic>, Vec<String>);

    /// `openssl_pkcs7_verify` of `input` with the content, signers and
    /// structure written to files: what it returns, writes, warns and
    /// queues.
    fn verify(
        dir: &std::path::Path,
        input: &[u8],
        flags: i64,
        ca: &[Vec<u8>],
        others: Option<&str>,
        ffi_only: bool,
    ) -> VerifyOutcome {
        let inp = dir.join("in.eml");
        let outs = [dir.join("content"), dir.join("signers"), dir.join("p7b")];
        std::fs::write(&inp, input).unwrap_or_else(|e| panic!("{e}"));
        for f in &outs {
            let _ = std::fs::remove_file(f);
        }
        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let [c, sg, p7b] = outs.each_ref().map(|p| path(p));
        FFI_ONLY.with(|f| f.set(ffi_only));
        let mut o = OpenSsl::new();
        let r = o
            .pkcs7_verify(
                path(&inp).as_bytes(),
                flags,
                Some(sg.as_bytes()),
                ca,
                others.map(str::as_bytes),
                Some(c.as_bytes()),
                Some(p7b.as_bytes()),
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        let written = outs
            .each_ref()
            .map(|f| std::fs::read(f).unwrap_or_default());
        (r, written, o.take_diagnostics(), errors)
    }

    /// Verification here returns, writes, warns and queues as libcrypto's:
    /// signed messages of every form, damaged ones, and the flags.
    #[test]
    fn verifies_as_libcrypto() {
        use crate::constants::*;
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("p7verify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        // A self-signed certificate valid now, as its own CA.
        let mut o = OpenSsl::new();
        let mut dn = crate::value::PhpArray::new();
        dn.set("CN", crate::value::PhpValue::str("signer"));
        dn.set("emailAddress", crate::value::PhpValue::str("s@example.org"));
        let Ok(crate::csr::CsrNewReturn::Csr(csr)) = o
            .csr_new(&dn, Some(&KeyArg::Str(KEY)), None, None)
            .map(|r| r.ret)
        else {
            panic!("csr")
        };
        let fresh = o
            .csr_sign(
                crate::args::CsrArg::Object(&csr),
                None,
                &KeyArg::Str(KEY),
                30,
                None,
                7,
                None,
            )
            .unwrap_or_else(|_| panic!("throw"))
            .unwrap_or_else(|| panic!("cert"));
        let fresh_pem = pem::write_block(
            "CERTIFICATE",
            b"",
            &fresh.rust().unwrap_or_else(|| panic!("rust")).der,
        );
        let ca_file = dir.join("ca.pem");
        std::fs::write(&ca_file, &fresh_pem).unwrap_or_else(|e| panic!("{e}"));
        let mut messages: Vec<Vec<u8>> =
            vec![std::fs::read(format!("{FIXTURES}signed.eml")).unwrap_or_else(|e| panic!("{e}"))];
        let content: &[u8] = b"hello\nworld\n";
        let text: &[u8] = b"Content-Type: text/plain\r\n\r\nplain words\r\n";
        for (input, cert, flags, others) in [
            (content, CertArg::Object(&fresh), 0, None),
            (content, CertArg::Object(&fresh), PKCS7_DETACHED, None),
            (content, CertArg::Object(&fresh), PKCS7_NOCERTS, None),
            (
                content,
                CertArg::Object(&fresh),
                PKCS7_NOATTR | PKCS7_DETACHED,
                None,
            ),
            (
                content,
                CertArg::Object(&fresh),
                PKCS7_TEXT | PKCS7_DETACHED,
                None,
            ),
            (text, CertArg::Object(&fresh), PKCS7_BINARY, None),
            (content, CertArg::Str(CERT), PKCS7_DETACHED, None),
            (
                content,
                CertArg::Object(&fresh),
                0,
                Some("bug37820cert.pem"),
            ),
        ] {
            let (ok, out, _, _) = sign(&dir, input, cert, KEY, None, flags, others, false);
            assert!(ok);
            messages.push(out);
        }
        // Damaged: the content, the signature part's type, the boundary
        // parameter, the final boundary, the outer type, no headers at
        // all, nothing, base64 that is not plain lines.
        let detached = messages[2].clone();
        let replace = |m: &[u8], from: &[u8], to: &[u8]| {
            let i = m
                .windows(from.len())
                .position(|w| w == from)
                .unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(from)));
            let mut v = m[..i].to_vec();
            v.extend_from_slice(to);
            v.extend_from_slice(&m[i + from.len()..]);
            v
        };
        messages.push(replace(&detached, b"hello", b"jello"));
        messages.push(replace(&messages[4], b"hello", b"jello"));
        messages.push(replace(&detached, b"x-pkcs7-signature;", b"x-other;"));
        messages.push(replace(&detached, b"boundary=", b"bound="));
        let cut = detached.len() - 10;
        messages.push(detached[..cut].to_vec());
        messages.push(replace(&messages[1], b"x-pkcs7-mime", b"octet-stream"));
        messages.push(b"hello\n".to_vec());
        messages.push(Vec::new());
        let skipped = messages.len();
        messages.push(replace(&messages[1], b"base64\n\n", b"base64\n\n!!\n"));
        messages.push(replace(&messages[1], b"Content-Type:", b"Content-Type :"));
        let ca_list = [Vec::new(), ca_file.to_string_lossy().as_bytes().to_vec()];
        let flag_sets = [
            0,
            PKCS7_NOVERIFY,
            PKCS7_NOCHAIN,
            PKCS7_NOINTERN,
            PKCS7_NOSIGS,
            PKCS7_TEXT,
            PKCS7_NOVERIFY | PKCS7_TEXT,
            0x10000,
            PKCS7_NOVERIFY | PKCS7_NOINTERN,
            PKCS7_BINARY | PKCS7_DETACHED,
        ];
        let others_files = [None, Some(format!("{FIXTURES}cert.crt"))];
        let (mut here, mut ok) = (0, 0);
        for (m, msg) in messages.iter().enumerate() {
            for &flags in &flag_sets {
                for (c, ca) in ca_list.iter().enumerate() {
                    let ca: Vec<Vec<u8>> = if ca.is_empty() {
                        Vec::new()
                    } else {
                        vec![ca.clone()]
                    };
                    for others in &others_files {
                        let before = RUST_VERIFIED.with(std::cell::Cell::get);
                        let ours = verify(&dir, msg, flags, &ca, others.as_deref(), false);
                        let h = RUST_VERIFIED.with(std::cell::Cell::get) - before;
                        here += h;
                        // Base64 behind a line the BIO skips is libcrypto's.
                        assert_eq!(h, usize::from(m != skipped), "message {m}");
                        let theirs = verify(&dir, msg, flags, &ca, others.as_deref(), true);
                        assert_eq!(
                            ours, theirs,
                            "message {m}, flags {flags:#x}, ca {c}, {others:?}"
                        );
                        if ours.0 == BoolOrInt::Bool(true) {
                            ok += 1;
                        }
                    }
                }
            }
        }
        let total = messages.len() * flag_sets.len() * 4;
        assert_eq!(here, total - flag_sets.len() * 4);
        assert!(ok >= 100, "{ok} verified");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An ECDSA signature made here verifies under libcrypto.
    #[test]
    fn ec_signatures_verify() {
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("p7ec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let mut o = OpenSsl::new();
        let mut dn = crate::value::PhpArray::new();
        dn.set("CN", crate::value::PhpValue::str("ec"));
        let Ok(crate::csr::CsrNewReturn::Csr(csr)) = o
            .csr_new(&dn, Some(&KeyArg::Str(EC_KEY)), None, None)
            .map(|r| r.ret)
        else {
            panic!("csr")
        };
        let cert = o
            .csr_sign(
                crate::args::CsrArg::Object(&csr),
                None,
                &KeyArg::Str(EC_KEY),
                30,
                None,
                1,
                None,
            )
            .unwrap_or_else(|_| panic!("throw"))
            .unwrap_or_else(|| panic!("cert"));
        for flags in [0, crate::constants::PKCS7_DETACHED] {
            let (ok, out, diags, _) = sign(
                &dir,
                b"ec\ncontent\n",
                CertArg::Object(&cert),
                EC_KEY,
                None,
                flags,
                None,
                false,
            );
            assert!(ok && diags.is_empty(), "{diags:?}");
            let bio = Bio::mem_buf(&out).unwrap_or_else(|| panic!("bio"));
            let p7 = Pkcs7::smime_read(&bio).unwrap_or_else(|| panic!("read"));
            let store = crate::ffi::X509Store::new().unwrap_or_else(|| panic!("store"));
            #[allow(clippy::cast_possible_truncation)]
            let nv = crate::constants::PKCS7_NOVERIFY as i32;
            assert!(p7.obj.verify(None, &store, p7.content.as_ref(), None, nv));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    const P7ENC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/cert/testdata/p7enc/");

    fn p7enc_fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{P7ENC}{name}")).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    /// Zeroes the contents of each primitive OCTET STRING (keys, IVs and
    /// encrypted content) of the BER encoding from `i` to `end` (or to
    /// its end-of-contents); returns where it stopped.
    fn mask_octets(d: &mut [u8], mut i: usize, end: usize) -> usize {
        while i < end && i + 1 < d.len() {
            if end == usize::MAX && d[i] == 0 && d[i + 1] == 0 {
                return i + 2;
            }
            let t = d[i];
            let (len, hl) = match d[i + 1] {
                0x80 => (None, 2),
                l if l < 0x80 => (Some(usize::from(l)), 2),
                l => {
                    let n = usize::from(l & 0x7f);
                    let v = d[i + 2..i + 2 + n]
                        .iter()
                        .fold(0usize, |a, &b| (a << 8) | usize::from(b));
                    (Some(v), 2 + n)
                }
            };
            let start = i + hl;
            i = if t & 0x20 != 0 {
                match len {
                    Some(l) => {
                        mask_octets(d, start, start + l);
                        start + l
                    }
                    None => mask_octets(d, start, usize::MAX),
                }
            } else {
                let l = len.unwrap_or(0);
                if t == 0x04 || t == 0x80 {
                    d[start..start + l].fill(0);
                }
                start + l
            };
        }
        i
    }

    /// The base64 body of an S/MIME message, from its start.
    fn smime_body(out: &[u8]) -> Option<(usize, Vec<u8>)> {
        for key in [&b"base64\r\n\r\n"[..], b"base64\n\n"] {
            if let Some(i) = out.windows(key.len()).position(|w| w == key) {
                let start = i + key.len();
                let b64: Vec<u8> = out[start..]
                    .iter()
                    .copied()
                    .filter(|c| c.is_ascii_alphanumeric() || b"+/=".contains(c))
                    .collect();
                return Some((start, pem::decode_base64(&b64)?));
            }
        }
        None
    }

    /// The output with its random parts masked: the boundary, what follows
    /// the last multipart boundary line (encrypted content), and in the
    /// base64 structure the OCTET STRINGs' contents; the base64 text is
    /// kept as its shape (line lengths and padding).
    fn masked_enveloped(out: Vec<u8>) -> Vec<u8> {
        let out = masked(out);
        let bound = [b'-'; 6]
            .iter()
            .chain([b'X'; 32].iter())
            .copied()
            .collect::<Vec<u8>>();
        if let Some(i) = out.windows(bound.len()).rposition(|w| w == bound) {
            let start = out[i..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(out.len(), |p| i + p + 1);
            let mut v = out[..start].to_vec();
            v.extend(format!("<{} bytes>", out.len() - start).bytes());
            return v;
        }
        let Some((start, mut der)) = smime_body(&out) else {
            return out;
        };
        let n = der.len();
        mask_octets(&mut der, 0, n);
        let mut v = out[..start].to_vec();
        v.extend(out[start..].iter().map(|&c| {
            if c.is_ascii_alphanumeric() || c == b'+' || c == b'/' {
                b'A'
            } else {
                c
            }
        }));
        v.extend(b"\n=== ");
        for b in der {
            v.extend(format!("{b:02x}").bytes());
        }
        v
    }

    /// `openssl_pkcs7_encrypt` of `input`: the outcome, the output masked,
    /// and the output as written.
    fn encrypt(
        dir: &std::path::Path,
        input: &[u8],
        recips: &Recipients<'_>,
        flags: i64,
        cipher: i64,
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
            .pkcs7_encrypt(
                inp.to_string_lossy().as_bytes(),
                out.to_string_lossy().as_bytes(),
                recips,
                Some(&headers),
                flags,
                cipher,
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        let written = std::fs::read(&out).unwrap_or_default();
        (
            (
                r,
                masked_enveloped(written.clone()),
                o.take_diagnostics(),
                errors,
            ),
            written,
        )
    }

    /// `openssl_pkcs7_decrypt` of `message`: the outcome with the output
    /// as written.
    fn decrypt(
        dir: &std::path::Path,
        message: &[u8],
        cert: &[u8],
        key: Option<&[u8]>,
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
            .pkcs7_decrypt(
                inp.to_string_lossy().as_bytes(),
                out.to_string_lossy().as_bytes(),
                CertArg::Str(cert),
                key.as_ref(),
            )
            .unwrap_or_else(|_| panic!("throw"));
        FFI_ONLY.with(|f| f.set(false));
        let errors = std::iter::from_fn(|| o.error_string()).collect();
        let written = std::fs::read(&out).unwrap_or_default();
        (r, written, o.take_diagnostics(), errors)
    }

    /// Encryption here fails, warns and writes as libcrypto's (keys, IVs
    /// and encrypted content aside, which are random), for each PHP
    /// cipher, the recipients' key types and the flags; and what either
    /// encrypted decrypts under libcrypto and here to the same content.
    #[test]
    fn encrypts_as_libcrypto() {
        use crate::constants::*;
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("p7enc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let (r2, ec, pss, dsa) = (
            p7enc_fixture("r2.pem"),
            p7enc_fixture("ec.pem"),
            p7enc_fixture("pss.pem"),
            p7enc_fixture("dsa.pem"),
        );
        let mut long = Vec::new();
        for i in 0..120 {
            long.extend(format!("line {i} {}\n", "x".repeat(i % 97)).bytes());
        }
        long.extend_from_slice(&[b'y'; 3000]);
        long.extend_from_slice(b"\r\ntail");
        let inputs: [&[u8]; 4] = [
            b"hello\nworld\r\n\nlast",
            b"",
            &long,
            b"bin\0ary\r\n\x80\xff",
        ];
        let stream = 0x1000;
        let all_flags = [
            0,
            PKCS7_TEXT,
            PKCS7_BINARY,
            stream,
            stream | PKCS7_BINARY,
            PKCS7_DETACHED,
            PKCS7_DETACHED | stream,
            0x4000,
            PKCS7_NOOLDMIMETYPE,
            PKCS7_CRLFEOL,
        ];
        let one = Recipients::One(CertArg::Str(CERT));
        let sets = [
            Recipients::One(CertArg::Str(CERT)),
            Recipients::Many(vec![CertArg::Str(CERT), CertArg::Str(&r2)]),
            Recipients::Many(vec![CertArg::Str(&r2), CertArg::Str(CERT)]),
            Recipients::Many(vec![]),
            Recipients::Many(vec![CertArg::Str(CERT), CertArg::Str(&ec)]),
            Recipients::One(CertArg::Str(&pss)),
            Recipients::One(CertArg::Str(&dsa)),
            Recipients::Many(vec![CertArg::Str(CERT), CertArg::Str(b"garbage")]),
        ];
        let mut cases: Vec<(&[u8], &Recipients<'_>, i64, i64)> = Vec::new();
        for cipher in -1..=8 {
            for &f in &all_flags {
                for input in &inputs[..2] {
                    cases.push((input, &one, f, cipher));
                }
            }
        }
        for set in &sets {
            for cipher in [0, 5] {
                for f in [0, stream, PKCS7_DETACHED] {
                    cases.push((inputs[0], set, f, cipher));
                }
            }
        }
        for input in inputs {
            for &f in &all_flags {
                cases.push((input, &one, f, 7));
            }
        }
        let before = RUST_ENCRYPTED.with(std::cell::Cell::get);
        let (mut ok, mut decrypted) = (0, 0);
        for (i, &(input, set, f, cipher)) in cases.iter().enumerate() {
            let (want, c_out) = encrypt(&dir, input, set, f, cipher, true);
            let (got, rs_out) = encrypt(&dir, input, set, f, cipher, false);
            assert_eq!(got, want, "case {i}: flags {f:#x}, cipher {cipher}");
            if !got.0 || !std::ptr::eq(set, std::ptr::from_ref(&one)) {
                continue;
            }
            ok += 1;
            // Each output decrypts, under libcrypto and here, to what the
            // other's does.
            let plain = decrypt(&dir, &c_out, CERT, Some(KEY), true);
            assert!(plain.0, "case {i}: {plain:?}");
            for (m, ffi) in [(&rs_out, true), (&rs_out, false), (&c_out, false)] {
                assert_eq!(decrypt(&dir, m, CERT, Some(KEY), ffi), plain, "case {i}");
            }
            decrypted += 1;
        }
        let here = RUST_ENCRYPTED.with(std::cell::Cell::get) - before;
        let _ = std::fs::remove_dir_all(&dir);
        // An unknown cipher and the garbage certificate fail before the
        // encryption.
        let expect = cases
            .iter()
            .filter(|c| (0..=7).contains(&c.3) && !std::ptr::eq(c.1, std::ptr::from_ref(&sets[7])))
            .count();
        assert_eq!(here, expect, "encrypted here");
        assert!(ok >= 90 && decrypted == ok, "{ok} {decrypted}");
    }

    /// The message with its structure changed by `f`.
    fn rewrapped(message: &[u8], f: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
        let (start, mut der) = smime_body(message).unwrap_or_else(|| panic!("body"));
        f(&mut der);
        let mut v = message[..start].to_vec();
        v.extend(pem::encode_base64_lines(&der));
        v.push(b'\n');
        v
    }

    /// Decryption here fails, warns and writes as libcrypto's.
    #[test]
    fn decrypts_as_libcrypto() {
        use crate::constants::*;
        crate::ffi::init();
        let dir = std::env::temp_dir().join(format!("p7dec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        let r2 = p7enc_fixture("r2.pem");
        let one = Recipients::One(CertArg::Str(CERT));
        let mut messages: Vec<Vec<u8>> = Vec::new();
        let content: &[u8] = b"hello\nworld\r\n\nlast line\n";
        for cipher in 4..=7 {
            for f in [0, PKCS7_TEXT, PKCS7_BINARY] {
                messages.push(encrypt(&dir, content, &one, f, cipher, true).1);
            }
        }
        let des3 = messages[0].clone();
        let aes = messages[3].clone();
        let tdes_oid = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x07];
        let at = |der: &[u8], pat: &[u8]| {
            der.windows(pat.len())
                .position(|w| w == pat)
                .unwrap_or_else(|| panic!("pattern"))
        };
        // rc2-cbc, rc4 and rc5-cbc (none provided) in place of triple DES.
        for last in [0x02, 0x04, 0x09] {
            messages.push(rewrapped(&des3, |d| {
                let i = at(d, &tdes_oid) + 7;
                d[i] = last;
            }));
        }
        // The IV as a UTF8String.
        messages.push(rewrapped(&des3, |d| {
            let i = at(d, &tdes_oid) + 8;
            d[i] = 0x0c;
        }));
        // The last encrypted octet changed: the padding fails.
        messages.push(rewrapped(&aes, |d| {
            if let Some(b) = d.last_mut() {
                *b ^= 1;
            }
        }));
        // Encrypted to another certificate only.
        messages.push(
            encrypt(
                &dir,
                content,
                &Recipients::One(CertArg::Str(&r2)),
                0,
                5,
                true,
            )
            .1,
        );
        // Streamed, then signed, opaque and detached, then not S/MIME.
        messages.push(encrypt(&dir, content, &one, 0x1000, 5, true).1);
        for f in [0, PKCS7_DETACHED] {
            let (ok, ..) = sign(&dir, content, CertArg::Str(CERT), KEY, None, f, None, true);
            assert!(ok);
            messages.push(std::fs::read(dir.join("out.txt")).unwrap_or_default());
        }
        messages.push(b"hello\n".to_vec());
        messages.push(Vec::new());
        let before = RUST_DECRYPTED.with(std::cell::Cell::get);
        let mut cases = 0;
        for (i, m) in messages.iter().enumerate() {
            for (cert, key) in [
                (CERT, Some(KEY)),
                (CERT, Some(KEY_2048)),
                (CERT, None),
                (&r2[..], Some(KEY)),
            ] {
                let want = decrypt(&dir, m, cert, key, true);
                let got = decrypt(&dir, m, cert, key, false);
                assert_eq!(got, want, "message {i}");
                cases += 1;
            }
        }
        let here = RUST_DECRYPTED.with(std::cell::Cell::get) - before;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(here >= cases / 2, "{here} of {cases}");
    }
}
