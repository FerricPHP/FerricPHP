// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `struct php_x509_request`: the `$options` array of key/CSR functions
//! merged with the OpenSSL configuration file (`php_openssl_parse_config`),
//! and private-key generation (`php_openssl_generate_private_key`).

use crate::constants::{
    OPENSSL_KEYTYPE_DH, OPENSSL_KEYTYPE_DSA, OPENSSL_KEYTYPE_EC, OPENSSL_KEYTYPE_ED25519,
    OPENSSL_KEYTYPE_ED448, OPENSSL_KEYTYPE_RSA, OPENSSL_KEYTYPE_X25519, OPENSSL_KEYTYPE_X448,
};
use crate::error::PhpResult;
use crate::ffi::{self, Cipher, ExtTarget, Md};
use crate::nconf::Conf;
use crate::pk::Pkey;
use crate::value::{PhpArray, PhpValue};
use crate::OpenSsl;

/// `MIN_KEY_LENGTH`.
pub const MIN_KEY_LENGTH: i64 = 384;

/// The recognised entries of a `$options` array, typed exactly as PHP
/// checks them (`IS_STRING` / `IS_LONG` / presence).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigArgs {
    /// `config` (string).
    pub config: Option<Vec<u8>>,
    /// `config_section_name` (string).
    pub config_section_name: Option<Vec<u8>>,
    /// `digest_alg` (string).
    pub digest_alg: Option<Vec<u8>>,
    /// `x509_extensions` (string).
    pub x509_extensions: Option<Vec<u8>>,
    /// `req_extensions` (string).
    pub req_extensions: Option<Vec<u8>>,
    /// `private_key_bits` (int).
    pub private_key_bits: Option<i64>,
    /// `private_key_type` (int).
    pub private_key_type: Option<i64>,
    /// `encrypt_key`: `Some(value === true)` when present.
    pub encrypt_key: Option<bool>,
    /// `encrypt_key_cipher` (int).
    pub encrypt_key_cipher: Option<i64>,
    /// `curve_name` (string).
    pub curve_name: Option<Vec<u8>>,
}

impl ConfigArgs {
    /// Extracts the options from a PHP array.
    pub fn from_array(a: &PhpArray) -> Self {
        let s = |k: &str| a.get_str(k).and_then(PhpValue::as_str).map(<[u8]>::to_vec);
        let i = |k: &str| a.get_str(k).and_then(PhpValue::as_int);
        ConfigArgs {
            config: s("config"),
            config_section_name: s("config_section_name"),
            digest_alg: s("digest_alg"),
            x509_extensions: s("x509_extensions"),
            req_extensions: s("req_extensions"),
            private_key_bits: i("private_key_bits"),
            private_key_type: i("private_key_type"),
            encrypt_key: a
                .get_str("encrypt_key")
                .map(|v| matches!(v, PhpValue::Bool(true))),
            encrypt_key_cipher: i("encrypt_key_cipher"),
            curve_name: s("curve_name"),
        }
    }
}

/// A parsed request configuration.
#[derive(Debug)]
pub(crate) struct ReqConfig {
    /// Loaded only for its error-queue side effects, as in PHP.
    pub _global_config: Option<Conf>,
    pub req_config: Conf,
    /// libcrypto's copy of `req_config`, made when the extension code
    /// still on libcrypto first needs it.
    pub ffi_conf: std::cell::OnceCell<Option<ffi::Conf>>,
    pub section_name: Vec<u8>,
    digest_name: Vec<u8>,
    ffi_digest: std::cell::OnceCell<Option<Md>>,
    /// `digest` for the code signing in Rust (`None` for `EVP_md_null`
    /// or a digest not found here).
    pub md: Option<crate::evp::digest::Md>,
    pub extensions_section: Option<Vec<u8>>,
    pub request_extensions_section: Option<Vec<u8>>,
    pub priv_key_bits: i64,
    pub priv_key_type: i64,
    pub priv_key_encrypt: bool,
    pub priv_key_encrypt_cipher: Option<crate::evp::Cipher>,
    pub curve_name: i32,
}

/// `php_openssl_cipher_names` (indexed by `OPENSSL_CIPHER_*`).
const CIPHER_NAMES: [&str; 8] = [
    "RC2-40-CBC",
    "RC2-CBC",
    "RC2-64-CBC",
    "DES-CBC",
    "DES-EDE3-CBC",
    "AES-128-CBC",
    "AES-192-CBC",
    "AES-256-CBC",
];

/// `php_openssl_get_evp_cipher_from_algo`.
pub(crate) fn cipher_from_algo(algo: i64) -> Option<Cipher> {
    let name = CIPHER_NAMES.get(usize::try_from(algo).ok()?)?;
    ffi::cipher_by_name(name.as_bytes())
}

/// `php_openssl_get_evp_cipher_from_algo` over the Rust ciphers.
pub(crate) fn evp_cipher_from_algo(algo: i64) -> Option<crate::evp::Cipher> {
    let name = CIPHER_NAMES.get(usize::try_from(algo).ok()?)?;
    crate::evp::Cipher::by_name(name.as_bytes())
}

/// The name of an `OPENSSL_ALGO_*` digest.
fn algo_md_name(algo: i64) -> Option<&'static str> {
    Some(match algo {
        1 => "SHA1",
        2 => "MD5",
        3 => "MD4",
        6 => "SHA224",
        7 => "SHA256",
        8 => "SHA384",
        9 => "SHA512",
        10 => "RIPEMD160",
        _ => return None,
    })
}

/// `php_openssl_get_evp_md_from_algo` over the Rust digests.
pub(crate) fn md_alg_from_algo(algo: i64) -> Option<crate::evp::digest::Md> {
    crate::evp::digest::Md::by_name(algo_md_name(algo)?.as_bytes())
}

/// `php_openssl_get_evp_md_from_algo`.
pub(crate) fn md_from_algo(algo: i64) -> Option<Md> {
    let name: &str = match algo {
        1 => "SHA1",
        2 => "MD5",
        3 => "MD4",
        6 => "SHA224",
        7 => "SHA256",
        8 => "SHA384",
        9 => "SHA512",
        10 => "RIPEMD160",
        _ => return None,
    };
    ffi::md_by_name(name.as_bytes())
}

/// `php_openssl_conf_get_string`: lookup without leaving errors behind.
pub(crate) fn conf_get_string(conf: &Conf, group: Option<&[u8]>, name: &str) -> Option<Vec<u8>> {
    conf.get_string_quiet(group, name.as_bytes())
}

/// `php_openssl_conf_get_number`.
fn conf_get_number(conf: &Conf, group: Option<&[u8]>, name: &str) -> i64 {
    conf.get_number_quiet(group, name.as_bytes())
}

impl ReqConfig {
    /// libcrypto's copy of the configuration.
    pub(crate) fn ffi_conf(&self) -> Option<&ffi::Conf> {
        ffi_conf_of(&self.req_config, &self.ffi_conf)
    }

    /// libcrypto's `EVP_MD` for the fallback signing path, fetched lazily.
    pub(crate) fn ffi_digest(&self) -> Option<&Md> {
        self.ffi_digest
            .get_or_init(|| {
                let n = self.digest_name.as_slice();
                if n.split(|&b| b == 0).next() == Some(&b"null"[..]) {
                    ffi::md_null()
                } else {
                    ffi::md_by_name(n).or_else(|| ffi::md_by_name(b"sha1"))
                }
            })
            .as_ref()
    }
}

fn ffi_conf_of<'a>(
    conf: &Conf,
    cell: &'a std::cell::OnceCell<Option<ffi::Conf>>,
) -> Option<&'a ffi::Conf> {
    cell.get_or_init(|| conf.to_ffi()).as_ref()
}

fn lossy(b: &[u8]) -> String {
    php_runtime::message::text(b).into_owned()
}

/// OpenSSL 3.0.13's object table is process-global and `OBJ_create`
/// takes no lock: one lock for every create (`oid_file` and
/// `oid_section`) keeps PHP's check-then-create atomic for multi-threaded
/// embedders.
fn oid_lock() -> std::sync::MutexGuard<'static, ()> {
    static OID_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    OID_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl OpenSsl {
    /// `php_openssl_parse_config`; `Ok(None)` = `FAILURE`.
    pub(crate) fn parse_config(
        &mut self,
        args: Option<&ConfigArgs>,
    ) -> PhpResult<Option<ReqConfig>> {
        let default = ConfigArgs::default();
        let a = args.unwrap_or(&default);
        let config_filename = a
            .config
            .clone()
            .unwrap_or_else(|| self.default_config_file().to_vec());
        let section_name = a
            .config_section_name
            .clone()
            .unwrap_or_else(|| b"req".to_vec());

        let global_config = Conf::load(self.default_config_file());
        if global_config.is_none() {
            self.store_errors();
        }
        let Some(req_config) = Conf::load(&config_filename) else {
            return Ok(None);
        };
        let ffi_conf = std::cell::OnceCell::new();

        if let Some(oid_file) = conf_get_string(&req_config, None, "oid_file") {
            if let Some(path) = self.check_path(&oid_file, 0, false, false, Some("oid_file"))? {
                if let Ok(bytes) = std::fs::read(os_path(&path)) {
                    let guard = oid_lock();
                    crate::obj::create_objects(&bytes);
                    drop(guard);
                    self.store_errors();
                }
            }
        }
        if !self.add_oid_section(&req_config) {
            return Ok(None);
        }

        let sec = Some(&section_name[..]);
        let mut digest_name = a
            .digest_alg
            .clone()
            .or_else(|| conf_get_string(&req_config, sec, "default_md"));
        if digest_name.is_none() {
            self.store_errors();
        }
        let extensions_section = a
            .x509_extensions
            .clone()
            .or_else(|| conf_get_string(&req_config, sec, "x509_extensions"));
        if extensions_section.is_none() {
            self.store_errors();
        }
        let request_extensions_section = a
            .req_extensions
            .clone()
            .or_else(|| conf_get_string(&req_config, sec, "req_extensions"));
        if request_extensions_section.is_none() {
            self.store_errors();
        }
        // SET_OPTIONAL_LONG_ARG stores into an `int`.
        #[allow(clippy::cast_possible_truncation)]
        let priv_key_bits = a.private_key_bits.map_or_else(
            || conf_get_number(&req_config, sec, "default_bits") as i32,
            |b| b as i32,
        );
        #[allow(clippy::cast_possible_truncation)]
        let priv_key_type = a
            .private_key_type
            .map_or(OPENSSL_KEYTYPE_RSA, |t| i64::from(t as i32));

        let priv_key_encrypt = if let Some(e) = a.encrypt_key {
            e
        } else {
            let s = conf_get_string(&req_config, sec, "encrypt_rsa_key")
                .or_else(|| conf_get_string(&req_config, sec, "encrypt_key"));
            s.as_deref() != Some(b"no")
        };

        let mut priv_key_encrypt_cipher = None;
        if priv_key_encrypt {
            if let Some(algo) = a.encrypt_key_cipher {
                let Some(c) = evp_cipher_from_algo(algo) else {
                    self.warn("Unknown cipher algorithm for private key");
                    return Ok(None);
                };
                priv_key_encrypt_cipher = Some(c);
            }
        }

        if digest_name.is_none() {
            digest_name = conf_get_string(&req_config, sec, "default_md");
        }
        // strcmp(digest_name, "null"): the C string ends at a NUL.
        let is_null = |n: &[u8]| n.split(|&b| b == 0).next() == Some(&b"null"[..]);
        let (md, resolved_digest_name) = match &digest_name {
            Some(n) if is_null(n) => (None, n.clone()),
            Some(n) => {
                if let Some(m) = crate::evp::digest::Md::by_name(n) {
                    (Some(m), n.clone())
                } else {
                    self.store_errors();
                    let mark = crate::pk::err::set_mark();
                    let sha1 = crate::evp::digest::Md::by_name(b"sha1");
                    crate::pk::err::pop_to_mark(mark);
                    (sha1, b"sha1".to_vec())
                }
            }
            None => {
                let mark = crate::pk::err::set_mark();
                let sha1 = crate::evp::digest::Md::by_name(b"sha1");
                crate::pk::err::pop_to_mark(mark);
                (sha1, b"sha1".to_vec())
            }
        };

        if let Some(s) = &extensions_section {
            if !self.config_check_syntax(
                "extensions_section",
                &config_filename,
                s,
                &req_config,
                &ffi_conf,
            ) {
                return Ok(None);
            }
        }

        let mut curve_name = 0;
        if let Some(c) = &a.curve_name {
            curve_name = crate::obj::sn2nid_bytes(c);
            if curve_name == 0 {
                self.warn(format!("Unknown elliptic curve (short) name {}", lossy(c)));
                return Ok(None);
            }
        }

        if let Some(mask) = conf_get_string(&req_config, sec, "string_mask") {
            let ok = crate::cert::mbstr::set_default_mask_asc(&mask);
            // Keep libcrypto in sync only if it is already loaded.
            if ffi::libcrypto_present() {
                ffi::set_default_string_mask(&mask);
            }
            if !ok {
                self.warn(format!(
                    "Invalid global string mask setting {}",
                    lossy(&mask)
                ));
                return Ok(None);
            }
        }

        if let Some(s) = &request_extensions_section {
            if !self.config_check_syntax(
                "request_extensions_section",
                &config_filename,
                s,
                &req_config,
                &ffi_conf,
            ) {
                return Ok(None);
            }
        }

        Ok(Some(ReqConfig {
            _global_config: global_config,
            req_config,
            ffi_conf,
            section_name,
            digest_name: resolved_digest_name,
            ffi_digest: std::cell::OnceCell::new(),
            md,
            extensions_section,
            request_extensions_section,
            priv_key_bits: i64::from(priv_key_bits),
            priv_key_type,
            priv_key_encrypt,
            priv_key_encrypt_cipher,
            curve_name,
        }))
    }

    /// `php_openssl_config_check_syntax`.
    fn config_check_syntax(
        &mut self,
        label: &str,
        file: &[u8],
        section: &[u8],
        conf: &Conf,
        ffi_conf: &std::cell::OnceCell<Option<ffi::Conf>>,
    ) -> bool {
        // The syntax is checked here, or by libcrypto where an extension is
        // not ported.
        let saved = crate::evp::err_snapshot();
        let mut ctx = crate::cert::v3conf::Ctx::test();
        let ok = match crate::cert::v3conf::add_nconf_sk(conf, &mut ctx, section, None) {
            Ok(()) => true,
            Err(crate::cert::v3conf::Fail::Error) => false,
            Err(crate::cert::v3conf::Fail::Unsupported) => {
                crate::evp::err_restore(saved);
                ffi_conf_of(conf, ffi_conf)
                    .is_some_and(|f| f.add_extensions(section, &ExtTarget::Test))
            }
        };
        if ok {
            return true;
        }
        self.store_errors();
        self.warn(format!(
            "Error loading {label} section {} of {}",
            lossy(section),
            lossy(file)
        ));
        false
    }

    /// `php_openssl_add_oid_section`.
    fn add_oid_section(&mut self, conf: &Conf) -> bool {
        let Some(sect) = conf_get_string(conf, None, "oid_section") else {
            return true;
        };
        let Some(values) = conf.section(&sect) else {
            self.store_errors();
            self.warn(format!("Problem loading oid section {}", lossy(&sect)));
            return false;
        };
        let _guard = oid_lock();
        for v in values {
            if crate::obj::sn2nid_bytes(&v.name) == 0
                && crate::obj::ln2nid_bytes(&v.name) == 0
                && crate::obj::create(&v.value, Some(&v.name), Some(&v.name)) == 0
            {
                self.store_errors();
                self.warn(format!(
                    "Problem creating object {}={}",
                    lossy(&v.name),
                    lossy(&v.value)
                ));
                return false;
            }
        }
        true
    }

    /// `php_openssl_generate_private_key`.
    pub(crate) fn generate_private_key(&mut self, req: &ReqConfig) -> Option<Pkey> {
        let t = req.priv_key_type;
        if (t == OPENSSL_KEYTYPE_RSA || t == OPENSSL_KEYTYPE_DH || t == OPENSSL_KEYTYPE_DSA)
            && req.priv_key_bits < MIN_KEY_LENGTH
        {
            self.warn(format!(
                "Private key length must be at least {MIN_KEY_LENGTH} bits, configured to {}",
                req.priv_key_bits
            ));
            return None;
        }
        if ![
            OPENSSL_KEYTYPE_RSA,
            OPENSSL_KEYTYPE_DSA,
            OPENSSL_KEYTYPE_DH,
            OPENSSL_KEYTYPE_EC,
            OPENSSL_KEYTYPE_X25519,
            OPENSSL_KEYTYPE_ED25519,
            OPENSSL_KEYTYPE_X448,
            OPENSSL_KEYTYPE_ED448,
        ]
        .contains(&t)
        {
            self.warn("Unsupported private key type");
            return None;
        }
        let randfile = conf_get_string(&req.req_config, Some(&req.section_name), "RANDFILE");
        let seeded = Self::load_rand_file(randfile.as_deref());
        let key = self.generate_key_inner(req, t);
        if seeded {
            self.write_rand_file(randfile.as_deref());
        }
        key
    }

    /// The parameter and key generation of `php_openssl_generate_private_key`.
    fn generate_key_inner(&mut self, req: &ReqConfig, t: i64) -> Option<Pkey> {
        use crate::pk::ecx::{EcxKey, EcxKind};
        use crate::pk::{ec, ffc, rsa, Key};
        let bits = u32::try_from(req.priv_key_bits.clamp(0, i64::from(u32::MAX))).unwrap_or(0);
        if t == OPENSSL_KEYTYPE_EC && req.curve_name == 0 {
            self.warn("Missing configuration value: \"curve_name\" not set");
            return None;
        }
        let key = match t {
            OPENSSL_KEYTYPE_RSA => rsa::generate(bits).map(Key::Rsa),
            OPENSSL_KEYTYPE_DSA => ffc::dsa_paramgen(bits)
                .and_then(|p| ffc::dsa_keygen(&p))
                .map(Key::Dsa),
            OPENSSL_KEYTYPE_DH => ffc::dh_paramgen(bits)
                .and_then(|p| ffc::dh_keygen(&p, None))
                .map(|k| Key::Dh { key: k, dhx: false }),
            // EVP_PKEY_CTX_set_ec_paramgen_curve_nid names the group by its
            // NID's short name, which the provider's ossl_ec_curve_name2nid
            // refuses unless it is a curve's (one oid_section added, say).
            OPENSSL_KEYTYPE_EC if ec::curve_sn(req.curve_name).is_none() => {
                crate::pk::err::raise(crate::pk::err::lib::EC, ec::reason::INVALID_CURVE);
                None
            }
            OPENSSL_KEYTYPE_EC => ec::Group::by_nid(req.curve_name)
                .and_then(ec::EcKey::generate)
                .map(|k| Key::Ec {
                    key: k,
                    explicit: false,
                }),
            _ => {
                let kind = match t {
                    OPENSSL_KEYTYPE_X25519 => EcxKind::X25519,
                    OPENSSL_KEYTYPE_ED25519 => EcxKind::Ed25519,
                    OPENSSL_KEYTYPE_X448 => EcxKind::X448,
                    _ => EcxKind::Ed448,
                };
                EcxKey::generate(kind).map(Key::Ecx)
            }
        };
        if key.is_none() {
            self.store_errors();
        }
        key.map(Pkey::new)
    }

    /// `php_openssl_load_rand_file`; returns `seeded`. The DRBG is always
    /// seeded (`RAND_status()` is 1), so a file that cannot be read only
    /// leaves its error queued.
    fn load_rand_file(file: Option<&[u8]>) -> bool {
        let Some(file) = file.map(<[u8]>::to_vec).or_else(rand_file_name) else {
            return false;
        };
        rand_load_file(&file) >= 0
    }

    /// `php_openssl_write_rand_file` (only called when seeded).
    fn write_rand_file(&mut self, file: Option<&[u8]>) {
        let file = file.map(<[u8]>::to_vec).or_else(rand_file_name);
        if file.as_deref().is_none_or(|f| rand_write_file(f) < 0) {
            self.store_errors();
            self.warn("Unable to write random state");
        }
    }
}

/// `RAND_R_*` (randerr.h).
const RAND_R_CANNOT_OPEN_FILE: u32 = 121;
const RAND_R_INTERNAL_ERROR: u32 = 113;
const RAND_R_NOT_A_REGULAR_FILE: u32 = 122;
/// `RAND_BUF_SIZE` of randfile.c.
const RAND_BUF_SIZE: usize = 1024;

fn os_path(file: &[u8]) -> std::path::PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::path::PathBuf::from(std::ffi::OsStr::from_bytes(file))
}

/// `RAND_file_name`: `$RANDFILE`, else `$HOME/.rnd`.
fn rand_file_name() -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStringExt;
    let env = |k: &str| {
        std::env::var_os(k)
            .map(OsStringExt::into_vec)
            .filter(|v| !v.is_empty())
    };
    let (mut s, randfile) = match env("RANDFILE") {
        Some(s) => (s, true),
        None => (env("HOME")?, false),
    };
    // A 4 KiB buffer (`buffer[MAXPATHLEN]` in PHP).
    let limit = 4096;
    if randfile {
        (s.len() + 1 < limit).then_some(s)
    } else {
        if s.len() + 1 + 4 + 1 >= limit {
            return None;
        }
        s.extend_from_slice(b"/.rnd");
        Some(s)
    }
}

/// `RAND_load_file(file, -1)`: the bytes read (mixed into nothing: the
/// DRBG is seeded from the OS), or -1 with `RAND_R_CANNOT_OPEN_FILE`.
fn rand_load_file(file: &[u8]) -> i64 {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(os_path(file)) else {
        crate::pk::err::raise(crate::pk::err::lib::RAND, RAND_R_CANNOT_OPEN_FILE);
        return -1;
    };
    let Ok(meta) = f.metadata() else {
        crate::pk::err::raise(crate::pk::err::lib::RAND, RAND_R_INTERNAL_ERROR);
        return -1;
    };
    // A regular file is read whole; anything else for RAND_DRBG_STRENGTH
    // (256) bytes.
    let want = if meta.is_file() { meta.len() } else { 256 };
    let mut buf = Vec::new();
    let n = f.by_ref().take(want).read_to_end(&mut buf).unwrap_or(0);
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// `RAND_write_file`: 1024 random bytes over the start of `file`, created
/// with mode 0600; the count written, or -1.
fn rand_write_file(file: &[u8]) -> i64 {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let path = os_path(file);
    if std::fs::metadata(&path).is_ok_and(|m| !m.is_file()) {
        crate::pk::err::raise(crate::pk::err::lib::RAND, RAND_R_NOT_A_REGULAR_FILE);
        return -1;
    }
    let mut buf = [0u8; RAND_BUF_SIZE];
    if getrandom::fill(&mut buf).is_err() {
        return -1;
    }
    let out = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .or_else(|_| std::fs::File::create(&path));
    let Ok(mut out) = out else {
        crate::pk::err::raise(crate::pk::err::lib::RAND, RAND_R_CANNOT_OPEN_FILE);
        return -1;
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    match out.write_all(&buf) {
        Ok(()) => 1024,
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_typing() {
        let mut a = PhpArray::new();
        a.set("config", PhpValue::Int(1));
        a.set("digest_alg", PhpValue::str("sha256"));
        a.set("private_key_bits", PhpValue::str("2048"));
        a.set("encrypt_key", PhpValue::Int(1));
        let c = ConfigArgs::from_array(&a);
        assert_eq!(c.config, None);
        assert_eq!(c.digest_alg.as_deref(), Some(&b"sha256"[..]));
        assert_eq!(c.private_key_bits, None);
        assert_eq!(c.encrypt_key, Some(false));
    }

    #[test]
    fn algo_tables() {
        assert!(md_from_algo(7).is_some());
        assert!(md_from_algo(5).is_none());
        assert!(md_from_algo(-1).is_none());
        assert!(cipher_from_algo(5).is_some());
        assert!(cipher_from_algo(8).is_none());
    }

    #[test]
    fn parse_default_config() {
        let mut o = OpenSsl::new();
        let r = o.parse_config(None).unwrap().unwrap();
        assert_eq!(r.section_name, b"req");
        assert!(r.md.is_some());
        assert_eq!(r.priv_key_type, OPENSSL_KEYTYPE_RSA);
    }

    #[test]
    fn missing_config_file_fails() {
        let mut o = OpenSsl::new();
        let args = ConfigArgs {
            config: Some(b"/nonexist".to_vec()),
            ..ConfigArgs::default()
        };
        assert!(o.parse_config(Some(&args)).unwrap().is_none());
        assert_eq!(
            o.error_string().as_deref(),
            Some("error:FFFFFFFF80000002:system library::No such file or directory")
        );
    }
}
