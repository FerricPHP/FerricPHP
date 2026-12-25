// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Asymmetric keys: `openssl_pkey_*`, `openssl_dh_compute_key`,
//! `openssl_pkey_derive`, over the Rust keys of [`crate::pk`].

use std::rc::Rc;

use crate::args::{AsymmetricKey, KeyArg};
use crate::config::ConfigArgs;
use crate::constants::{
    OPENSSL_KEYTYPE_DH, OPENSSL_KEYTYPE_DSA, OPENSSL_KEYTYPE_EC, OPENSSL_KEYTYPE_ED25519,
    OPENSSL_KEYTYPE_ED448, OPENSSL_KEYTYPE_RSA, OPENSSL_KEYTYPE_X25519, OPENSSL_KEYTYPE_X448,
};
use crate::error::{PhpResult, Throw};
use crate::ffi;
use crate::pk::bn::{self as pbn, Bn};
use crate::pk::ec::{self as pec, EcKey, Group, Point};
use crate::pk::ecx::{EcxKey, EcxKind};
use crate::pk::err::{self as perr, lib};
use crate::pk::ffc::{self, FfcKey, FfcParams};
use crate::pk::rsa::RsaKey;
use crate::pk::{Key, Pkey};
use crate::value::{PhpArray, PhpValue};
use crate::OpenSsl;

/// `NID_sm2`.
const NID_SM2: i32 = 1172;
/// `EVP_R_NO_KEY_SET`.
const EVP_R_NO_KEY_SET: u32 = 154;

/// `OPENSSL_PKEY_SET_BN`: a BIGNUM from a string entry.
fn bn(data: &PhpArray, name: &str) -> Option<Bn> {
    data.get_str(name)
        .and_then(PhpValue::as_str)
        .map(pbn::from_be)
}

/// A non-empty string entry.
fn nonempty_str<'a>(data: &'a PhpArray, name: &str) -> Option<&'a [u8]> {
    data.get_str(name)
        .and_then(PhpValue::as_str)
        .filter(|s| !s.is_empty())
}

fn lossy(b: &[u8]) -> String {
    php_runtime::message::text(b).into_owned()
}

/// `EVP_PKEY_check`'s EC validation (`ec_validate`, keypair, full).
fn ec_check_full(k: &EcKey) -> bool {
    ec_check_public(k, true) && ec_check_private(k) && ec_check_pairwise(k)
}

/// `ossl_ec_key_public_check` (`full`) / `ossl_ec_key_public_check_quick`.
fn ec_check_public(k: &EcKey, full: bool) -> bool {
    let Some(q) = &k.pub_key else {
        perr::raise(lib::EC, perr::R_PASSED_NULL_PARAMETER);
        return false;
    };
    if !k.group.is_on_curve(q) {
        perr::raise(lib::EC, pec::reason::POINT_IS_NOT_ON_CURVE);
        return false;
    }
    if full && k.group.mul_point(&k.group.order, q).is_some() {
        perr::raise(lib::EC, 130); // EC_R_WRONG_ORDER
        return false;
    }
    true
}

/// `ossl_ec_key_private_check`.
fn ec_check_private(k: &EcKey) -> bool {
    let Some(d) = &k.priv_key else {
        perr::raise(lib::EC, perr::R_PASSED_NULL_PARAMETER);
        return false;
    };
    if pbn::is_zero(d) || pbn::cmp(d, &k.group.order) != std::cmp::Ordering::Less {
        perr::raise(lib::EC, pec::reason::INVALID_PRIVATE_KEY);
        return false;
    }
    true
}

/// `ossl_ec_key_pairwise_check`.
fn ec_check_pairwise(k: &EcKey) -> bool {
    let (Some(d), Some(q)) = (&k.priv_key, &k.pub_key) else {
        return false;
    };
    if k.group.mul_generator(d).as_ref() != Some(q) {
        perr::raise(lib::EC, pec::reason::INVALID_PRIVATE_KEY);
        return false;
    }
    true
}

/// `BN_bn2bin`.
fn bin(v: &Bn) -> Vec<u8> {
    pbn::to_be(v)
}

impl OpenSsl {
    /// `openssl_pkey_new()`. `Ok(None)` = `false`.
    pub fn pkey_new(&mut self, options: Option<&PhpArray>) -> PhpResult<Option<AsymmetricKey>> {
        if let Some(opts) = options {
            let sub = |k: &str| opts.get_str(k).and_then(PhpValue::as_array);
            if let Some(d) = sub("rsa") {
                let key = Self::pkey_init_rsa(d);
                self.store_errors();
                return Ok(key.map(|pkey| AsymmetricKey {
                    pkey,
                    is_private: true,
                }));
            } else if let Some(d) = sub("dsa") {
                return Ok(self.pkey_init_ffc(d, false));
            } else if let Some(d) = sub("dh") {
                return Ok(self.pkey_init_ffc(d, true));
            } else if let Some(d) = sub("ec") {
                return Ok(self.pkey_init_ec(d));
            } else if let Some(d) = sub("x25519") {
                return Ok(self.pkey_init_curve_25519_448(EcxKind::X25519, d));
            } else if let Some(d) = sub("ed25519") {
                return Ok(self.pkey_init_curve_25519_448(EcxKind::Ed25519, d));
            } else if let Some(d) = sub("x448") {
                return Ok(self.pkey_init_curve_25519_448(EcxKind::X448, d));
            } else if let Some(d) = sub("ed448") {
                return Ok(self.pkey_init_curve_25519_448(EcxKind::Ed448, d));
            }
        }
        let args = options.map(ConfigArgs::from_array);
        let Some(req) = self.parse_config(args.as_ref())? else {
            return Ok(None);
        };
        Ok(self.generate_private_key(&req).map(|pkey| AsymmetricKey {
            pkey,
            is_private: true,
        }))
    }

    /// `php_openssl_pkey_init_rsa`: `EVP_PKEY_fromdata` of `n`, `e`, `d`
    /// and whatever factors and CRT values are given (`ossl_rsa_fromdata`).
    fn pkey_init_rsa(data: &PhpArray) -> Option<Pkey> {
        let (Some(n), Some(d)) = (bn(data, "n"), bn(data, "d")) else {
            return None;
        };
        // RSA_set0_key refuses a key without e.
        let e = bn(data, "e")?;
        let factors: Vec<Bn> = [bn(data, "p"), bn(data, "q")]
            .into_iter()
            .flatten()
            .collect();
        let exps: Vec<Bn> = [bn(data, "dmp1"), bn(data, "dmq1")]
            .into_iter()
            .flatten()
            .collect();
        let coeffs: Vec<Bn> = bn(data, "iqmp").into_iter().collect();
        let mut key = RsaKey {
            n,
            e,
            d: Some(d),
            p: None,
            q: None,
            dmp1: None,
            dmq1: None,
            iqmp: None,
            kind: crate::pk::rsa::RsaKind::Rsa,
        };
        match factors.len() {
            0 => {}
            1 => return None,
            _ => {
                key.p = Some(factors[0].clone());
                key.q = Some(factors[1].clone());
                if exps.len() == 2 && coeffs.len() == 1 {
                    key.dmp1 = Some(exps[0].clone());
                    key.dmq1 = Some(exps[1].clone());
                    key.iqmp = Some(coeffs[0].clone());
                }
            }
        }
        Some(Pkey::new(Key::Rsa(key)))
    }

    /// `php_openssl_pkey_init_dsa` / `php_openssl_pkey_init_dh`.
    fn pkey_init_ffc(&mut self, data: &PhpArray, is_dh: bool) -> Option<AsymmetricKey> {
        let key = (|| {
            let (Some(p), Some(g)) = (bn(data, "p"), bn(data, "g")) else {
                return None;
            };
            let q = bn(data, "q");
            if !is_dh && q.is_none() {
                return None;
            }
            let priv_key = bn(data, "priv_key");
            let mut pub_key = bn(data, "pub_key");
            let params = FfcParams { p, q, g, length: 0 };
            let has_priv = priv_key.is_some();
            if is_dh {
                if let Some(x) = &priv_key {
                    if pub_key.is_none() {
                        pub_key = Some(ffc::pub_from_priv(x, &params.g, &params.p)?);
                    }
                }
                if pub_key.is_some() || has_priv {
                    return Some(AsymmetricKey {
                        pkey: Pkey::new(Key::Dh {
                            key: FfcKey {
                                params,
                                pub_key,
                                priv_key,
                            },
                            dhx: false,
                        }),
                        is_private: has_priv,
                    });
                }
                let k = ffc::dh_keygen(&params, None)?;
                return Some(AsymmetricKey {
                    pkey: Pkey::new(Key::Dh { key: k, dhx: false }),
                    is_private: true,
                });
            }
            // PHP silently ignores priv_key without pub_key for DSA.
            if pub_key.is_some() {
                return Some(AsymmetricKey {
                    pkey: Pkey::new(Key::Dsa(FfcKey {
                        params,
                        pub_key,
                        priv_key,
                    })),
                    is_private: has_priv,
                });
            }
            let k = ffc::dsa_keygen(&params)?;
            Some(AsymmetricKey {
                pkey: Pkey::new(Key::Dsa(k)),
                is_private: true,
            })
        })();
        self.store_errors();
        key
    }

    /// `php_openssl_pkey_init_ec`.
    fn pkey_init_ec(&mut self, data: &PhpArray) -> Option<AsymmetricKey> {
        let r = self.pkey_init_ec_inner(data);
        self.store_errors();
        r
    }

    fn pkey_init_ec_inner(&mut self, data: &PhpArray) -> Option<AsymmetricKey> {
        let nid;
        let group: Rc<Group>;
        let explicit;
        if let Some(curve) = nonempty_str(data, "curve_name") {
            nid = ffi::sn2nid(curve);
            if nid == 0 {
                self.warn(format!(
                    "Unknown elliptic curve (short) name {}",
                    lossy(curve)
                ));
                return None;
            }
            group = Group::by_nid(nid)?;
            explicit = false;
        } else {
            let p = bn(data, "p");
            let a = bn(data, "a");
            let b = bn(data, "b");
            let order = bn(data, "order");
            let (Some(p), Some(a), Some(b), Some(order)) = (p, a, b, order) else {
                let none = ["p", "a", "b", "order"]
                    .iter()
                    .all(|k| bn(data, k).is_none());
                self.warn(if none {
                    "Missing params: curve_name"
                } else {
                    "Missing params: curve_name or p, a, b, order"
                });
                return None;
            };
            let zero = pbn::from_u64(0);
            let mut g = Group::custom(p, a, b, (zero.clone(), zero), order, None, None)?;
            let gen = if let Some(gen) = nonempty_str(data, "generator") {
                g.decode_point(gen)?
            } else {
                let (Some(gx), Some(gy)) = (bn(data, "g_x"), bn(data, "g_y")) else {
                    self.warn("Missing params: generator or g_x and g_y");
                    return None;
                };
                let pt = Point { x: gx, y: gy };
                if !g.is_on_curve(&pt) {
                    perr::raise(lib::EC, pec::reason::POINT_IS_NOT_ON_CURVE);
                    return None;
                }
                pt
            };
            g.gx = gen.x;
            g.gy = gen.y;
            if let Some(seed) = nonempty_str(data, "seed") {
                g.seed = Some(seed.to_vec());
            }
            // Without one, the cofactor stays the one Group::custom guessed,
            // as EC_GROUP_set_generator guesses it.
            if let Some(c) = bn(data, "cofactor") {
                g.cofactor = Some(c);
            }
            if pbn::bits(&g.order) < 2 {
                perr::raise(lib::EC, 122); // EC_R_INVALID_GROUP_ORDER
                return None;
            }
            nid = g.check_named_curve();
            // EC_GROUP_new_from_params names a built-in curve but keeps
            // the explicit encoding.
            g.nid = nid;
            group = Rc::new(g);
            explicit = true;
        }

        let mut key = None;
        let mut d_present = false;
        if nid != NID_SM2 {
            if let Some(d) = bn(data, "d") {
                d_present = true;
                let q = group.mul_generator(&d)?;
                key = Some(EcKey {
                    group: group.clone(),
                    pub_key: Some(q),
                    priv_key: Some(d),
                    conv_form: 4,
                });
            } else if let (Some(x), Some(y)) = (bn(data, "x"), bn(data, "y")) {
                let pt = Point { x, y };
                if !group.is_on_curve(&pt) {
                    perr::raise(lib::EC, pec::reason::POINT_IS_NOT_ON_CURVE);
                    return None;
                }
                key = Some(EcKey {
                    group: group.clone(),
                    pub_key: Some(pt),
                    priv_key: None,
                    conv_form: 4,
                });
            }
        }
        // EVP_PKEY_check(ctx) || EVP_PKEY_public_check_quick(ctx).
        if let Some(k) = key {
            if ec_check_full(&k) || ec_check_public(&k, false) {
                return Some(AsymmetricKey {
                    pkey: Pkey::new(Key::Ec { key: k, explicit }),
                    is_private: d_present,
                });
            }
        } else {
            perr::raise(lib::EVP, EVP_R_NO_KEY_SET);
            perr::raise(lib::EVP, EVP_R_NO_KEY_SET);
        }
        let k = EcKey::generate(group)?;
        Some(AsymmetricKey {
            pkey: Pkey::new(Key::Ec { key: k, explicit }),
            is_private: true,
        })
    }

    /// `php_openssl_pkey_object_curve_25519_448`.
    fn pkey_init_curve_25519_448(
        &mut self,
        kind: EcxKind,
        data: &PhpArray,
    ) -> Option<AsymmetricKey> {
        let priv_key = nonempty_str(data, "priv_key");
        let pub_key = nonempty_str(data, "pub_key");
        let has_priv = data.get_str("priv_key").is_some();
        let has_pub = data.get_str("pub_key").is_some();
        let r = if has_priv || has_pub {
            if priv_key.is_none() && pub_key.is_none() {
                None
            } else {
                EcxKey::from_raw(kind, priv_key, pub_key).map(|k| AsymmetricKey {
                    pkey: Pkey::new(Key::Ecx(k)),
                    is_private: has_priv,
                })
            }
        } else {
            EcxKey::generate(kind).map(|k| AsymmetricKey {
                pkey: Pkey::new(Key::Ecx(k)),
                is_private: true,
            })
        };
        self.store_errors();
        r
    }

    /// Shared body of `openssl_pkey_export` / `_to_file`: the PEM text.
    fn pkey_export_pem(
        &mut self,
        key: &KeyArg<'_>,
        passphrase: Option<&[u8]>,
        options: Option<&PhpArray>,
        out_path: Option<&[u8]>,
    ) -> PhpResult<Option<Vec<u8>>> {
        let Some(pkey) = self.pkey_from_arg(key, false, passphrase, 1)? else {
            self.warn("Cannot get key from parameter 1");
            return Ok(None);
        };
        let file_path = match out_path {
            Some(p) => match self.check_plain_path(p, 2)? {
                Some(fp) => Some(fp),
                None => return Ok(None),
            },
            None => None,
        };
        let args = options.map(ConfigArgs::from_array);
        let Some(req) = self.parse_config(args.as_ref())? else {
            return Ok(None);
        };
        // BIO_new_file(filename, "w") comes first.
        let mut file = None;
        if let Some(fp) = &file_path {
            let Some(f) = perr::create_file(fp) else {
                self.store_errors();
                return Ok(None);
            };
            file = Some(f);
        }
        let cipher = match passphrase {
            Some(pass) if req.priv_key_encrypt => {
                let c = req
                    .priv_key_encrypt_cipher
                    .or_else(|| crate::evp::Cipher::by_name(b"DES-EDE3-CBC"));
                let Some(c) = c else {
                    self.store_errors();
                    return Ok(None);
                };
                Some((c, pass))
            }
            _ => None,
        };
        if let Some((c, _)) = cipher {
            if !c.is_provided() {
                // Every encoder fails to fetch the cipher.
                for _ in 0..10 {
                    perr::raise(lib::EVP, perr::R_UNSUPPORTED);
                }
                self.store_errors();
                return Ok(None);
            }
        }
        let Some(pem) = pkey.private_pem(cipher) else {
            self.store_errors();
            return Ok(None);
        };
        if let Some(mut f) = file {
            use std::io::Write;
            if f.write_all(&pem).is_err() {
                return Ok(None);
            }
        }
        Ok(Some(pem))
    }

    /// `openssl_pkey_export()`: the PEM to assign to `$output`, or `None`
    /// for `false`.
    pub fn pkey_export(
        &mut self,
        key: &KeyArg<'_>,
        passphrase: Option<&[u8]>,
        options: Option<&PhpArray>,
    ) -> PhpResult<Option<Vec<u8>>> {
        self.pkey_export_pem(key, passphrase, options, None)
    }

    /// `openssl_pkey_export_to_file()`.
    pub fn pkey_export_to_file(
        &mut self,
        key: &KeyArg<'_>,
        output_filename: &[u8],
        passphrase: Option<&[u8]>,
        options: Option<&PhpArray>,
    ) -> PhpResult<bool> {
        Ok(self
            .pkey_export_pem(key, passphrase, options, Some(output_filename))?
            .is_some())
    }

    /// `openssl_pkey_get_public()` / `openssl_get_publickey()`.
    pub fn pkey_get_public(&mut self, key: &KeyArg<'_>) -> PhpResult<Option<AsymmetricKey>> {
        Ok(self
            .pkey_from_arg(key, true, None, 1)?
            .map(|pkey| AsymmetricKey {
                pkey,
                is_private: false,
            }))
    }

    /// `openssl_pkey_get_private()` / `openssl_get_privatekey()`.
    /// `passphrase` defaults to `Some(b"")` in PHP; `None` is `null`.
    pub fn pkey_get_private(
        &mut self,
        key: &KeyArg<'_>,
        passphrase: Option<&[u8]>,
    ) -> PhpResult<Option<AsymmetricKey>> {
        Ok(self
            .pkey_from_arg(key, false, passphrase, 1)?
            .map(|pkey| AsymmetricKey {
                pkey,
                is_private: true,
            }))
    }

    /// `openssl_pkey_free()` / `openssl_free_key()`: no-ops (deprecated;
    /// the VM raises the `#[\Deprecated]` notice).
    pub fn pkey_free(&mut self, _key: &AsymmetricKey) {}

    /// `openssl_pkey_get_details()`.
    pub fn pkey_get_details(&mut self, key: &AsymmetricKey) -> Option<PhpArray> {
        let pkey = &key.pkey;
        let Some(pem) = pkey.public_pem() else {
            self.store_errors();
            return None;
        };
        let mut out = PhpArray::new();
        out.set("bits", PhpValue::Int(i64::from(pkey.bits())));
        out.set("key", PhpValue::Str(pem));
        let set = |a: &mut PhpArray, name: &str, v: Option<&Bn>| {
            if let Some(v) = v {
                a.set(name, PhpValue::Str(bin(v)));
            }
        };
        let ktype = match pkey.key() {
            // php_openssl_pkey_get_details knows no RSASSA-PSS keys.
            Key::Rsa(k) if k.is_pss() => -1,
            Key::Rsa(k) => {
                let mut a = PhpArray::new();
                set(&mut a, "n", Some(&k.n));
                set(&mut a, "e", Some(&k.e));
                set(&mut a, "d", k.d.as_ref());
                set(&mut a, "p", k.p.as_ref());
                set(&mut a, "q", k.q.as_ref());
                set(&mut a, "dmp1", k.dmp1.as_ref());
                set(&mut a, "dmq1", k.dmq1.as_ref());
                set(&mut a, "iqmp", k.iqmp.as_ref());
                out.set("rsa", PhpValue::Array(a));
                OPENSSL_KEYTYPE_RSA
            }
            Key::Dsa(k) => {
                let mut a = PhpArray::new();
                set(&mut a, "p", Some(&k.params.p));
                set(&mut a, "q", k.params.q.as_ref());
                set(&mut a, "g", Some(&k.params.g));
                set(&mut a, "priv_key", k.priv_key.as_ref());
                set(&mut a, "pub_key", k.pub_key.as_ref());
                out.set("dsa", PhpValue::Array(a));
                OPENSSL_KEYTYPE_DSA
            }
            Key::Dh { key: k, dhx: false } => {
                let mut a = PhpArray::new();
                set(&mut a, "p", Some(&k.params.p));
                set(&mut a, "g", Some(&k.params.g));
                set(&mut a, "priv_key", k.priv_key.as_ref());
                set(&mut a, "pub_key", k.pub_key.as_ref());
                out.set("dh", PhpValue::Array(a));
                OPENSSL_KEYTYPE_DH
            }
            Key::Dh { dhx: true, .. } => -1,
            Key::Ec { key: k, .. } => {
                let mut a = PhpArray::new();
                let nid = k.group.nid;
                if let Some(name) = pec::curve_sn(nid).filter(|_| nid != 0) {
                    a.set("curve_name", PhpValue::str(name));
                    if let Some(oid) = pec::oid_bytes(nid)
                        .filter(|o| !o.is_empty())
                        .and_then(crate::pk::asn1::oid_to_dotted)
                    {
                        a.set("curve_oid", PhpValue::str(oid));
                    }
                }
                if let Some(q) = &k.pub_key {
                    set(&mut a, "x", Some(&q.x));
                    set(&mut a, "y", Some(&q.y));
                }
                set(&mut a, "d", k.priv_key.as_ref());
                out.set("ec", PhpValue::Array(a));
                OPENSSL_KEYTYPE_EC
            }
            Key::Ecx(k) => {
                let (name, t) = match k.kind {
                    EcxKind::X25519 => ("x25519", OPENSSL_KEYTYPE_X25519),
                    EcxKind::Ed25519 => ("ed25519", OPENSSL_KEYTYPE_ED25519),
                    EcxKind::X448 => ("x448", OPENSSL_KEYTYPE_X448),
                    EcxKind::Ed448 => ("ed448", OPENSSL_KEYTYPE_ED448),
                };
                let mut a = PhpArray::new();
                if let Some(p) = &k.priv_key {
                    a.set("priv_key", PhpValue::Str(p.clone()));
                }
                a.set("pub_key", PhpValue::Str(k.pub_key.clone()));
                out.set(name, PhpValue::Array(a));
                t
            }
        };
        out.set("type", PhpValue::Int(ktype));
        Some(out)
    }

    /// `php_openssl_pkey_derive`.
    fn derive_shared(&mut self, key: &Pkey, peer: &Pkey, requested: usize) -> Option<Vec<u8>> {
        let r = derive(key, peer, requested);
        if r.is_none() {
            self.store_errors();
        }
        r
    }

    /// `openssl_dh_compute_key()`.
    pub fn dh_compute_key(
        &mut self,
        public_key: &[u8],
        private_key: &AsymmetricKey,
    ) -> Option<Vec<u8>> {
        let Key::Dh { key, dhx: false } = private_key.pkey.key() else {
            return None;
        };
        // EVP_PKEY_copy_parameters + EVP_PKEY_set1_encoded_public_key.
        let peer = Pkey::new(Key::Dh {
            key: FfcKey {
                params: key.params.clone(),
                pub_key: Some(pbn::from_be(public_key)),
                priv_key: None,
            },
            dhx: false,
        });
        self.derive_shared(&private_key.pkey, &peer, 0)
    }

    /// `openssl_pkey_derive()`; `key_length` is `Some` when the deprecated
    /// third argument was passed.
    pub fn pkey_derive(
        &mut self,
        public_key: &KeyArg<'_>,
        private_key: &KeyArg<'_>,
        key_length: Option<i64>,
    ) -> PhpResult<Option<Vec<u8>>> {
        if key_length.is_some() {
            self.deprecated("the $key_length parameter is deprecated as it is either ignored or truncates the key");
        }
        let key_len = key_length.unwrap_or(0);
        if key_len < 0 {
            return Err(Throw::ArgumentValueError {
                arg: 3,
                message: "must be greater than or equal to 0".into(),
            });
        }
        let Some(pkey) = self.pkey_from_arg(private_key, false, Some(b""), 2)? else {
            return Ok(None);
        };
        let Some(peer) = self.pkey_from_arg(public_key, true, None, 1)? else {
            return Ok(None);
        };
        Ok(self.derive_shared(&pkey, &peer, usize::try_from(key_len).unwrap_or(0)))
    }
}

/// `PROV_R_OUTPUT_BUFFER_TOO_SMALL`.
const PROV_R_OUTPUT_BUFFER_TOO_SMALL: u32 = 106;

/// `EVP_PKEY_derive_init` + `EVP_PKEY_derive_set_peer` + `EVP_PKEY_derive`
/// with a buffer of `requested` bytes (the key's size when 0).
fn derive(key: &Pkey, peer: &Pkey, requested: usize) -> Option<Vec<u8>> {
    match (key.key(), peer.key()) {
        (Key::Dh { key: k, .. }, Key::Dh { key: pk, .. }) => {
            if !same_ffc(&k.params, &pk.params) {
                perr::raise(lib::EVP, 153); // EVP_R_DIFFERENT_PARAMETERS
                return None;
            }
            let y = pk.pub_key.as_ref()?;
            if !ffc::dh_check_pub(&k.params, y) {
                perr::raise(lib::DH, 102); // DH_R_INVALID_PUBKEY
                return None;
            }
            let size = pbn::bytes(&k.params.p);
            let want = if requested == 0 { size } else { requested };
            if want < size {
                perr::raise(lib::PROV, PROV_R_OUTPUT_BUFFER_TOO_SMALL);
                return None;
            }
            ffc::dh_compute(k, y)
        }
        (Key::Ec { key: k, .. }, Key::Ec { key: pk, .. }) => {
            if !same_group(&k.group, &pk.group) {
                perr::raise(lib::PROV, 203); // PROV_R_MISMATCHING_DOMAIN_PARAMETERS
                return None;
            }
            let q = pk.pub_key.as_ref()?;
            let z = k.derive(q)?;
            let want = if requested == 0 { z.len() } else { requested };
            Some(z[..want.min(z.len())].to_vec())
        }
        (Key::Ecx(k), Key::Ecx(pk)) if k.kind == pk.kind => {
            if k.kind == EcxKind::Ed25519 || k.kind == EcxKind::Ed448 {
                perr::raise(lib::EVP, 150); // EVP_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE
                return None;
            }
            let size = k.kind.key_len();
            let want = if requested == 0 { size } else { requested };
            if want < size {
                perr::raise(lib::PROV, PROV_R_OUTPUT_BUFFER_TOO_SMALL);
                return None;
            }
            k.derive(pk)
        }
        // EVP_PKEY_derive_set_peer_ex: a peer that cannot be exported to
        // the key's own key manager falls to the legacy path, which a
        // provider key has none of.
        _ => {
            perr::raise(lib::EVP, 150); // EVP_R_OPERATION_NOT_SUPPORTED_FOR_THIS_KEYTYPE
            None
        }
    }
}

fn same_ffc(a: &FfcParams, b: &FfcParams) -> bool {
    pbn::cmp(&a.p, &b.p).is_eq() && pbn::cmp(&a.g, &b.g).is_eq()
}

fn same_group(a: &Group, b: &Group) -> bool {
    pbn::cmp(&a.p, &b.p).is_eq()
        && pbn::cmp(&a.a, &b.a).is_eq()
        && pbn::cmp(&a.b, &b.b).is_eq()
        && pbn::cmp(&a.gx, &b.gx).is_eq()
        && pbn::cmp(&a.gy, &b.gy).is_eq()
        && pbn::cmp(&a.order, &b.order).is_eq()
}
