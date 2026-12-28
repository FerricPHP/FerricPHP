// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The extension's object types and the "object or string" parameter
//! conversions (`php_openssl_x509_from_param`, `php_openssl_pkey_from_zval`,
//! …), plus file-path checks and certificate store helpers.

use crate::cert::vfy;
use crate::error::{PhpResult, Throw};
use crate::ffi::{self, Bio, Pkey, X509Cert, X509Req, X509Stack, X509Store};
use crate::util::expand_filepath;
use crate::OpenSsl;

/// `OpenSSLCertificate`.
#[derive(Debug)]
pub struct Certificate {
    /// The DER encoding, as `i2d_X509` writes it.
    der: Vec<u8>,
    /// Its Rust decoding, when libcrypto reads `der` as Rust does
    /// ([`crate::cert::decode_canonical`]).
    rust: Option<crate::cert::Cert>,
    /// libcrypto's object, for the code still on libcrypto: the one it
    /// read or made, else made from `der` when first asked for.
    x509: std::cell::OnceCell<X509Cert>,
    /// `ossl_x509v3_cache_extensions`' flags, computed once per object.
    pub(crate) purposes: crate::cert::purpose::Cache,
}

impl Certificate {
    /// A certificate libcrypto read or made. `None` if it cannot be
    /// encoded (`i2d_X509` fails).
    pub(crate) fn new(x509: X509Cert) -> Option<Self> {
        let der = x509.to_der()?;
        Some(Certificate {
            rust: crate::cert::decode_canonical(&der),
            der,
            x509: std::cell::OnceCell::from(x509),
            purposes: crate::cert::purpose::Cache::default(),
        })
    }

    /// A certificate Rust read.
    pub(crate) fn from_rust(c: crate::cert::Cert) -> Self {
        Certificate {
            der: c.der.clone(),
            rust: Some(c),
            x509: std::cell::OnceCell::new(),
            purposes: crate::cert::purpose::Cache::default(),
        }
    }

    /// The DER encoding (`i2d_X509`).
    pub(crate) fn der(&self) -> &[u8] {
        &self.der
    }

    /// The Rust decoding, if Rust reads the certificate.
    pub(crate) fn rust(&self) -> Option<&crate::cert::Cert> {
        self.rust.as_ref()
    }

    /// libcrypto's object, made from the DER the first time (`d2i_X509`
    /// of an encoding it wrote or reads as Rust does, which fails only
    /// when it runs out of memory).
    pub(crate) fn ffi(&self) -> Option<&X509Cert> {
        if let Some(x) = self.x509.get() {
            return Some(x);
        }
        let x = X509Cert::from_der(&self.der)?;
        Some(self.x509.get_or_init(|| x))
    }

    /// `X509_dup`: a new object with the same encoding.
    pub(crate) fn dup(&self) -> Self {
        Certificate {
            der: self.der.clone(),
            rust: self.rust.clone(),
            x509: std::cell::OnceCell::new(),
            purposes: crate::cert::purpose::Cache::default(),
        }
    }
}

/// `OpenSSLCertificateSigningRequest`.
#[derive(Debug)]
pub struct CertificateSigningRequest {
    /// The DER encoding, as `i2d_X509_REQ` writes it.
    der: Vec<u8>,
    /// Its Rust decoding, when decoded in pure Rust.
    rust: Option<crate::cert::req::Req>,
    /// libcrypto's object, built lazily only when a libcrypto fallback needs it.
    req: std::cell::OnceCell<X509Req>,
    /// The attribute types in the order `openssl_csr_new` added them,
    /// which `X509_REQ_print` follows and the DER sorts, for a request
    /// built in Rust (`None`: built by libcrypto, which keeps the order).
    pub(crate) attr_order: Option<Vec<Vec<u8>>>,
}

impl CertificateSigningRequest {
    /// A request libcrypto read or made. `None` if it cannot be encoded.
    pub(crate) fn new(req: X509Req) -> Option<Self> {
        let der = req.to_der()?;
        let rust = crate::cert::req::Req::decode(&der);
        Some(CertificateSigningRequest {
            der,
            rust,
            req: std::cell::OnceCell::from(req),
            attr_order: None,
        })
    }

    /// A request built or parsed in pure Rust.
    pub(crate) fn from_rust(
        der: Vec<u8>,
        decoded: crate::cert::req::Req,
        attr_order: Option<Vec<Vec<u8>>>,
    ) -> Self {
        CertificateSigningRequest {
            der,
            rust: Some(decoded),
            req: std::cell::OnceCell::new(),
            attr_order,
        }
    }

    /// The DER encoding (`i2d_X509_REQ`).
    pub(crate) fn der(&self) -> &[u8] {
        &self.der
    }

    /// The Rust decoding, if Rust decodes the request.
    pub(crate) fn rust(&self) -> Option<&crate::cert::req::Req> {
        self.rust.as_ref()
    }

    /// libcrypto's object, materialized from DER on first fallback use.
    pub(crate) fn ffi(&self) -> Option<&X509Req> {
        if let Some(x) = self.req.get() {
            return Some(x);
        }
        let x = X509Req::from_der(&self.der)?;
        Some(self.req.get_or_init(|| x))
    }
}

/// `OpenSSLAsymmetricKey`.
#[derive(Debug, Clone)]
pub struct AsymmetricKey {
    pub(crate) pkey: crate::pk::Pkey,
    pub(crate) is_private: bool,
}

impl AsymmetricKey {
    /// Whether the object was created as a private key.
    pub fn is_private(&self) -> bool {
        self.is_private
    }
}

/// An `OpenSSLCertificate|string` parameter.
///
/// For parameters declared as plain `zval` (recipient certificates, …)
/// the VM converts non-objects with `zval_try_get_string` first.
#[derive(Debug, Clone, Copy)]
pub enum CertArg<'a> {
    /// A certificate object.
    Object(&'a Certificate),
    /// PEM/DER data, or `file://path`.
    Str(&'a [u8]),
}

/// An `OpenSSLCertificateSigningRequest|string` parameter.
#[derive(Debug, Clone, Copy)]
pub enum CsrArg<'a> {
    /// A CSR object.
    Object(&'a CertificateSigningRequest),
    /// PEM data or `file://path`.
    Str(&'a [u8]),
}

/// A key parameter (`OpenSSLAsymmetricKey|OpenSSLCertificate|array|string`).
#[derive(Debug, Clone)]
pub enum KeyArg<'a> {
    /// A key object.
    Key(&'a AsymmetricKey),
    /// A certificate object.
    Cert(&'a Certificate),
    /// A string (or an object converted with `__toString`): PEM data or
    /// `file://path`.
    Str(&'a [u8]),
    /// `[key, passphrase]`: `key` is element 0 (`None` if missing),
    /// `passphrase` element 1 converted to string (`None` if missing).
    Array {
        /// Element 0 (nested arrays must be passed as [`KeyArg::Other`]).
        key: Option<Box<KeyArg<'a>>>,
        /// Element 1, converted to string.
        passphrase: Option<Vec<u8>>,
    },
    /// Anything else (int, null, nested array, …): silently not a key.
    Other,
}

impl OpenSsl {
    /// `php_openssl_check_path_ex`. `Ok(None)` = rejected with a warning
    /// (or silently for a bare `file://`), `Err` = `ValueError`.
    pub(crate) fn check_path(
        &mut self,
        path: &[u8],
        arg_num: u32,
        contains_file_protocol: bool,
        is_from_array: bool,
        option_name: Option<&str>,
    ) -> PhpResult<Option<Vec<u8>>> {
        if path.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let fs_path = if contains_file_protocol {
            if path.len() <= 7 {
                return Ok(None);
            }
            &path[7..]
        } else {
            path
        };
        let (msg, is_error) = if fs_path.contains(&0) {
            ("must not contain any null bytes", true)
        } else if let Some(real) = expand_filepath(fs_path) {
            return Ok(self.check_open_basedir(&real).then_some(real));
        } else {
            ("must be a valid file path", false)
        };
        if arg_num == 0 {
            let title = option_name.unwrap_or("unknown");
            let label = if is_from_array {
                "array item"
            } else {
                "option"
            };
            self.warn(format!("Path for {title} {label} {msg}"));
            return Ok(None);
        }
        let text = match (is_from_array, option_name) {
            (true, Some(o)) => format!("option {o} array item {msg}"),
            (true, None) => format!("array item {msg}"),
            (false, Some(o)) => format!("option {o} {msg}"),
            (false, None) => msg.to_string(),
        };
        if is_error {
            Err(Throw::ArgumentValueError {
                arg: arg_num,
                message: text,
            })
        } else {
            self.warn(text);
            Ok(None)
        }
    }

    /// `php_check_open_basedir`: `false` (with PHP's warning) when `path`
    /// lies outside every `open_basedir` entry.
    pub(crate) fn check_open_basedir(&mut self, path: &[u8]) -> bool {
        let Some(dirs) = self.open_basedir.clone().filter(|d| !d.is_empty()) else {
            return true;
        };
        let resolve = |p: &[u8]| -> Vec<u8> {
            let s = php_runtime::message::text(p).into_owned();
            std::fs::canonicalize(&s).map_or_else(
                |_| expand_filepath(p).unwrap_or_else(|| p.to_vec()),
                |c| c.to_string_lossy().into_owned().into_bytes(),
            )
        };
        let target = resolve(path);
        for dir in dirs.split(|&c| c == b':').filter(|d| !d.is_empty()) {
            let mut base = resolve(dir);
            if dir.ends_with(b"/") && !base.ends_with(b"/") {
                base.push(b'/');
            }
            let mut t = target.clone();
            if base.ends_with(b"/") && !t.ends_with(b"/") && t.len() + 1 == base.len() {
                t.push(b'/');
            }
            if t.starts_with(&base) {
                return true;
            }
        }
        self.warn(format!(
            "open_basedir restriction in effect. File({}) is not within the allowed path(s): ({})",
            php_runtime::message::text(path),
            php_runtime::message::text(&dirs)
        ));
        false
    }

    /// `php_openssl_check_path` (no `file://` prefix).
    pub(crate) fn check_plain_path(
        &mut self,
        path: &[u8],
        arg_num: u32,
    ) -> PhpResult<Option<Vec<u8>>> {
        self.check_path(path, arg_num, false, false, None)
    }

    /// `php_openssl_bio_new_file`.
    pub(crate) fn bio_new_file(
        &mut self,
        path: &[u8],
        arg_num: u32,
        mode: &str,
    ) -> PhpResult<Option<Bio<'static>>> {
        let Some(real) = self.check_plain_path(path, arg_num)? else {
            return Ok(None);
        };
        let b = Bio::file(&real, mode);
        if b.is_none() {
            self.store_errors();
        }
        Ok(b)
    }

    /// `php_openssl_bio_new_file` here: the file opened as `BIO_new_file`
    /// opens it (`write` for a `"w"` mode), its errors stored when it
    /// cannot be.
    pub(crate) fn file_new(
        &mut self,
        path: &[u8],
        arg_num: u32,
        write: bool,
    ) -> PhpResult<Option<std::fs::File>> {
        let Some(real) = self.check_plain_path(path, arg_num)? else {
            return Ok(None);
        };
        let f = crate::pk::err::fopen(&real, write);
        if f.is_none() {
            self.store_errors();
        }
        Ok(f)
    }

    /// `php_openssl_x509_from_str`.
    pub(crate) fn x509_from_str(
        &mut self,
        s: &[u8],
        arg_num: u32,
        is_from_array: bool,
        option_name: Option<&str>,
    ) -> PhpResult<Option<Certificate>> {
        // Rust reads what it reads as libcrypto does; anything else (and a
        // file std cannot read) goes to libcrypto, which raises C's errors.
        let cert = if s.len() > 7 && s.starts_with(b"file://") {
            let Some(path) = self.check_path(s, arg_num, true, is_from_array, option_name)? else {
                return Ok(None);
            };
            let os = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&path);
            if let Some(c) = std::fs::read(os)
                .ok()
                .and_then(|d| crate::cert::pkcs7::read_x509(&d))
            {
                return Ok(Some(Certificate::from_rust(c)));
            }
            let Some(bio) = Bio::file(&path, "r") else {
                self.store_errors();
                return Ok(None);
            };
            X509Cert::read_pem(&bio)
        } else {
            if let Some(c) = crate::cert::pkcs7::read_x509(s) {
                return Ok(Some(Certificate::from_rust(c)));
            }
            let Some(bio) = Bio::mem_buf(s) else {
                self.store_errors();
                return Ok(None);
            };
            X509Cert::read_pem(&bio)
        };
        let cert = cert.and_then(Certificate::new);
        if cert.is_none() {
            self.store_errors();
        }
        Ok(cert)
    }

    /// `php_openssl_x509_from_param` / `_from_zval`: returns an owned copy
    /// for strings and a duplicate-free borrow for objects.
    pub(crate) fn cert_from_arg<'c>(
        &mut self,
        arg: CertArg<'c>,
        arg_num: u32,
    ) -> PhpResult<Option<CertRef<'c>>> {
        self.cert_from_arg_ex(arg, arg_num, false, None)
    }

    /// [`Self::cert_from_arg`] with the array/option context used in path
    /// error messages.
    pub(crate) fn cert_from_arg_ex<'c>(
        &mut self,
        arg: CertArg<'c>,
        arg_num: u32,
        is_from_array: bool,
        option_name: Option<&str>,
    ) -> PhpResult<Option<CertRef<'c>>> {
        Ok(match arg {
            CertArg::Object(c) => Some(CertRef::Borrowed(c)),
            CertArg::Str(s) => self
                .x509_from_str(s, arg_num, is_from_array, option_name)?
                .map(|c| CertRef::Owned(Box::new(c))),
        })
    }

    /// `php_openssl_csr_from_param`.
    pub(crate) fn csr_from_arg<'c>(
        &mut self,
        arg: CsrArg<'c>,
        arg_num: u32,
    ) -> PhpResult<Option<CsrRef<'c>>> {
        let s = match arg {
            CsrArg::Object(o) => return Ok(Some(CsrRef::Borrowed(o))),
            CsrArg::Str(s) => s,
        };
        let bio = if s.len() > 7 && s.starts_with(b"file://") {
            let Some(path) = self.check_path(s, arg_num, true, false, None)? else {
                return Ok(None);
            };
            let os = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&path);
            if let Some(c) = std::fs::read(os).ok().and_then(|d| read_csr_rust(&d)) {
                return Ok(Some(CsrRef::Owned(Box::new(c))));
            }
            Bio::file(&path, "r")
        } else {
            if let Some(c) = read_csr_rust(s) {
                return Ok(Some(CsrRef::Owned(Box::new(c))));
            }
            Bio::mem_buf(s)
        };
        let Some(bio) = bio else {
            self.store_errors();
            return Ok(None);
        };
        let csr = X509Req::read_pem(&bio).and_then(CertificateSigningRequest::new);
        if csr.is_none() {
            self.store_errors();
        }
        Ok(csr.map(|c| CsrRef::Owned(Box::new(c))))
    }

    /// `php_openssl_pkey_from_zval`.
    pub(crate) fn pkey_from_arg(
        &mut self,
        arg: &KeyArg<'_>,
        public_key: bool,
        passphrase: Option<&[u8]>,
        arg_num: u32,
    ) -> PhpResult<Option<crate::pk::Pkey>> {
        let mut passphrase = passphrase.map(<[u8]>::to_vec);
        let mut val = arg;
        if let KeyArg::Array {
            key,
            passphrase: phrase,
        } = arg
        {
            let Some(phrase) = phrase else {
                return Err(Throw::ValueError(
                    "Key array must be of the form array(0 => key, 1 => phrase)".into(),
                ));
            };
            passphrase = Some(phrase.clone());
            let Some(k) = key else {
                return Err(Throw::ValueError(
                    "Key array must be of the form array(0 => key, 1 => phrase)".into(),
                ));
            };
            val = k;
        }

        let mut key: Option<crate::pk::Pkey> = None;
        let mut cert: Option<CertRef<'_>> = None;
        match val {
            KeyArg::Key(obj) => {
                if !public_key && !obj.is_private {
                    self.warn("Supplied key param is a public key");
                    return Ok(None);
                }
                if public_key && obj.is_private {
                    self.warn("Don't know how to get public key from this private key");
                    return Ok(None);
                }
                return Ok(Some(obj.pkey.clone()));
            }
            KeyArg::Cert(c) => cert = Some(CertRef::Borrowed(c)),
            KeyArg::Array { .. } | KeyArg::Other => return Ok(None),
            KeyArg::Str(s) => {
                let mut file_path = None;
                if s.len() > 7 && s.starts_with(b"file://") {
                    let Some(p) = self.check_path(s, arg_num, true, false, None)? else {
                        return Ok(None);
                    };
                    file_path = Some(p);
                }
                if public_key {
                    self.errors_set_mark();
                    let c = self.x509_from_str(s, arg_num, false, None)?;
                    if let Some(c) = c {
                        cert = Some(CertRef::Owned(Box::new(c)));
                    } else {
                        self.errors_restore_mark();
                        let data = match &file_path {
                            Some(p) => crate::pk::err::read_file(p),
                            None => Some(s.to_vec()),
                        };
                        let Some(data) = data else {
                            self.store_errors();
                            return Ok(None);
                        };
                        key = crate::pk::Pkey::read_public(&data);
                    }
                } else {
                    let data = match &file_path {
                        Some(p) => crate::pk::err::read_file(p),
                        None => Some(s.to_vec()),
                    };
                    let Some(data) = data else { return Ok(None) };
                    key = crate::pk::Pkey::read_private(&data, passphrase.as_deref());
                }
            }
        }

        if key.is_none() {
            self.store_errors();
            if public_key {
                if let Some(c) = &cert {
                    // X509_get_pubkey: the key Rust decodes, else
                    // libcrypto's, which raises C's errors.
                    key = c
                        .rust()
                        .and_then(|r| {
                            let mark = crate::pk::err::set_mark();
                            let k = crate::pk::Pkey::from_spki(&r.spki);
                            crate::pk::err::pop_to_mark(mark);
                            k
                        })
                        .or_else(|| {
                            c.get()
                                .and_then(X509Cert::public_key)
                                .and_then(|k| crate::pk::Pkey::from_ffi(&k))
                        });
                    if key.is_none() {
                        self.store_errors();
                    }
                }
            }
        }
        Ok(key)
    }

    /// [`Self::pkey_from_arg`] for the code still on libcrypto: the same
    /// key as an `EVP_PKEY`.
    pub(crate) fn pkey_from_arg_ffi(
        &mut self,
        arg: &KeyArg<'_>,
        public_key: bool,
        passphrase: Option<&[u8]>,
        arg_num: u32,
    ) -> PhpResult<Option<Pkey>> {
        Ok(self
            .pkey_from_arg(arg, public_key, passphrase, arg_num)?
            .and_then(|k| k.to_ffi()))
    }

    /// `php_openssl_load_all_certs_from_file`.
    pub(crate) fn load_all_certs_from_file(
        &mut self,
        file: &[u8],
        arg_num: u32,
    ) -> PhpResult<Option<X509Stack>> {
        let Some(path) = self.check_plain_path(file, arg_num)? else {
            return Ok(None);
        };
        let shown = php_runtime::message::text(&path).into_owned();
        let Some(bio) = Bio::file(&path, "r") else {
            self.store_errors();
            self.warn(format!("Error opening the file, {shown}"));
            return Ok(None);
        };
        let Some(stack) = ffi::read_x509_infos(&bio) else {
            self.store_errors();
            self.warn(format!("Error reading the file, {shown}"));
            return Ok(None);
        };
        if stack.is_empty() {
            self.warn(format!("No certificates in file, {shown}"));
            return Ok(None);
        }
        Ok(Some(stack))
    }

    /// `php_openssl_setup_verify`: builds a store from CA files and
    /// directories (each item already converted to a string by the VM).
    pub(crate) fn setup_verify(
        &mut self,
        calist: &[Vec<u8>],
        arg_num: u32,
    ) -> PhpResult<Option<X509Store>> {
        let Some(store) = X509Store::new() else {
            self.store_errors();
            return Ok(None);
        };
        let (mut nfiles, mut ndirs) = (0, 0);
        for item in calist {
            let Some(path) = self.check_path(item, arg_num, false, true, None)? else {
                continue;
            };
            let shown = php_runtime::message::text(&path).into_owned();
            let Ok(meta) = std::fs::metadata(
                <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&path),
            ) else {
                self.warn(format!("Unable to stat {shown}"));
                continue;
            };
            if meta.is_file() {
                if store.load_file(Some(&path)) {
                    nfiles += 1;
                } else {
                    self.store_errors();
                    self.warn(format!("Error loading file {shown}"));
                }
            } else if store.add_dir(Some(&path)) {
                ndirs += 1;
            } else {
                self.store_errors();
                self.warn(format!("Error loading directory {shown}"));
            }
        }
        if nfiles == 0 && !store.load_file(None) {
            self.store_errors();
        }
        if ndirs == 0 && !store.add_dir(None) {
            self.store_errors();
        }
        Ok(Some(store))
    }

    /// `php_openssl_setup_verify` for a verification this crate may do:
    /// the locations are read here while each one reads here, and
    /// libcrypto's store takes over at the first that does not, with the
    /// ones before it loaded into it again (which read there as here).
    pub(crate) fn setup_verify_store(
        &mut self,
        calist: &[Vec<u8>],
        arg_num: u32,
    ) -> PhpResult<Option<VerifyStore>> {
        let mut rust = Some(vfy::Store::new());
        let mut locs: Vec<Location> = Vec::new();
        let mut store: Option<X509Store> = None;
        let (mut nfiles, mut ndirs) = (0, 0);
        for item in calist {
            let Some(path) = self.check_path(item, arg_num, false, true, None)? else {
                continue;
            };
            let shown = php_runtime::message::text(&path).into_owned();
            let Ok(meta) = std::fs::metadata(
                <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&path),
            ) else {
                self.warn(format!("Unable to stat {shown}"));
                continue;
            };
            let loc = if meta.is_file() {
                Location::File(Some(path))
            } else {
                Location::Dir(Some(path))
            };
            if let Some(r) = rust.as_mut() {
                if r.add(&loc).is_ok() {
                    if matches!(loc, Location::File(_)) {
                        nfiles += 1;
                    } else {
                        ndirs += 1;
                    }
                    locs.push(loc);
                    continue;
                }
                rust = None;
                let Some(s) = self.replay_locations(&locs) else {
                    return Ok(None);
                };
                store = Some(s);
            }
            let Some(s) = store.as_ref() else {
                return Ok(None);
            };
            match &loc {
                Location::File(p) => {
                    if s.load_file(p.as_deref()) {
                        nfiles += 1;
                    } else {
                        self.store_errors();
                        self.warn(format!("Error loading file {shown}"));
                    }
                }
                Location::Dir(p) => {
                    if s.add_dir(p.as_deref()) {
                        ndirs += 1;
                    } else {
                        self.store_errors();
                        self.warn(format!("Error loading directory {shown}"));
                    }
                }
            }
        }
        let mut defaults = Vec::new();
        if nfiles == 0 {
            defaults.push(Location::File(None));
        }
        if ndirs == 0 {
            defaults.push(Location::Dir(None));
        }
        for loc in defaults {
            if let Some(r) = rust.as_mut() {
                if r.add(&loc).is_ok() {
                    locs.push(loc);
                    continue;
                }
                rust = None;
                let Some(s) = self.replay_locations(&locs) else {
                    return Ok(None);
                };
                store = Some(s);
            }
            let Some(s) = store.as_ref() else {
                return Ok(None);
            };
            let ok = match &loc {
                Location::File(_) => s.load_file(None),
                Location::Dir(_) => s.add_dir(None),
            };
            if !ok {
                self.store_errors();
            }
        }
        Ok(Some(match (rust, store) {
            (Some(store), _) => VerifyStore::Rust { store, locs },
            (None, Some(s)) => VerifyStore::Ffi(s),
            (None, None) => return Ok(None),
        }))
    }

    /// libcrypto's store of locations that read here (so read there too).
    pub(crate) fn replay_locations(&mut self, locs: &[Location]) -> Option<X509Store> {
        let Some(store) = X509Store::new() else {
            self.store_errors();
            return None;
        };
        for l in locs {
            match l {
                Location::File(p) => store.load_file(p.as_deref()),
                Location::Dir(p) => store.add_dir(p.as_deref()),
            };
        }
        Some(store)
    }

    /// `php_openssl_array_to_X509_sk`: a stack from a list of certificate
    /// arguments (`is_array` false for a single scalar argument).
    pub(crate) fn certs_to_stack(
        &mut self,
        certs: &[CertArg<'_>],
        is_array: bool,
        arg_num: u32,
        option_name: Option<&str>,
    ) -> PhpResult<Option<X509Stack>> {
        let Some(sk) = X509Stack::new() else {
            return Ok(None);
        };
        for c in certs {
            let Some(cert) = self.cert_from_arg_ex(*c, arg_num, is_array, option_name)? else {
                // PHP returns the partially filled stack here.
                return Ok(Some(sk));
            };
            let Some(owned) = cert.into_ffi() else {
                self.store_errors();
                return Ok(Some(sk));
            };
            if !sk.push(owned) {
                self.store_errors();
                return Ok(None);
            }
        }
        Ok(Some(sk))
    }
}

/// A CA location of `php_openssl_setup_verify`; `None` is libcrypto's
/// default (`X509_FILETYPE_DEFAULT`).
#[derive(Debug, Clone)]
pub(crate) enum Location {
    File(Option<Vec<u8>>),
    Dir(Option<Vec<u8>>),
}

impl vfy::Store {
    /// The location loaded as `X509_LOOKUP_ctrl` loads it, here.
    pub(crate) fn add(&mut self, loc: &Location) -> Result<(), vfy::Unsupported> {
        // X509_get_default_cert_file / _dir, unless the environment says
        // otherwise (by_file_ctrl_ex, dir_ctrl).
        let default = |env: &str, key: &str| {
            ffi::safe_getenv(env).unwrap_or_else(|| {
                crate::util::default_cert_locations()
                    .into_iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| v.into_bytes())
                    .unwrap_or_default()
            })
        };
        match loc {
            Location::File(Some(p)) => self.load_file(p),
            Location::File(None) => self.load_file(&default("SSL_CERT_FILE", "default_cert_file")),
            Location::Dir(Some(p)) => self.add_dir(p),
            Location::Dir(None) => self.add_dir(&default("SSL_CERT_DIR", "default_cert_dir")),
        }
    }
}

/// The store of `php_openssl_setup_verify`: held here, or libcrypto's.
#[derive(Debug)]
pub(crate) enum VerifyStore {
    /// Every location read here; `locs` rebuilds it in libcrypto.
    Rust {
        store: vfy::Store,
        locs: Vec<Location>,
    },
    Ffi(X509Store),
}

/// A certificate that is either borrowed from an object or freshly parsed.
#[derive(Debug)]
pub(crate) enum CertRef<'a> {
    Borrowed(&'a Certificate),
    Owned(Box<Certificate>),
}

impl CertRef<'_> {
    /// The certificate.
    pub(crate) fn cert(&self) -> &Certificate {
        match self {
            CertRef::Borrowed(c) => c,
            CertRef::Owned(c) => c,
        }
    }

    /// libcrypto's object, for the code still on libcrypto
    /// ([`Certificate::ffi`]).
    pub(crate) fn get(&self) -> Option<&X509Cert> {
        self.cert().ffi()
    }

    /// The Rust decoding, if Rust reads the certificate.
    pub(crate) fn rust(&self) -> Option<&crate::cert::Cert> {
        self.cert().rust()
    }

    /// An owned certificate (duplicating borrowed ones like `X509_dup`).
    pub(crate) fn into_owned(self) -> Certificate {
        match self {
            CertRef::Borrowed(c) => c.dup(),
            CertRef::Owned(c) => *c,
        }
    }

    /// An owned libcrypto object, for a stack (`X509_dup` of a borrowed
    /// one).
    pub(crate) fn into_ffi(self) -> Option<X509Cert> {
        match self {
            CertRef::Borrowed(c) => c.ffi()?.dup(),
            CertRef::Owned(c) => {
                c.ffi()?;
                c.x509.into_inner()
            }
        }
    }
}

/// Parses a PEM-encoded X.509 CSR in pure Rust without touching libcrypto.
fn read_csr_rust(data: &[u8]) -> Option<CertificateSigningRequest> {
    let mark = crate::pk::err::set_mark();
    let r = (|| {
        let mut lines = crate::pk::pem::Lines::new(data);
        let block = loop {
            let b = crate::pk::pem::read_block(&mut lines)?;
            if matches!(
                b.name.as_str(),
                "CERTIFICATE REQUEST" | "NEW CERTIFICATE REQUEST"
            ) {
                break b;
            }
        };
        if !matches!(crate::pk::pem::cipher_info(&block.header), Ok(None)) {
            return None;
        }
        let decoded = crate::cert::req::Req::decode(&block.data)?;
        Some(CertificateSigningRequest::from_rust(
            block.data, decoded, None,
        ))
    })();
    if r.is_none() {
        crate::pk::err::pop_to_mark(mark);
    }
    r
}

/// A CSR that is either borrowed from an object or freshly parsed.
#[derive(Debug)]
pub(crate) enum CsrRef<'a> {
    /// An `OpenSSLCertificateSigningRequest`, made by `openssl_csr_new`.
    Borrowed(&'a CertificateSigningRequest),
    Owned(Box<CertificateSigningRequest>),
}

impl CsrRef<'_> {
    pub(crate) fn csr(&self) -> &CertificateSigningRequest {
        match self {
            CsrRef::Borrowed(c) => c,
            CsrRef::Owned(c) => c,
        }
    }

    pub(crate) fn get(&self) -> Option<&X509Req> {
        self.csr().ffi()
    }
}
