// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Netscape SPKI (`<keygen>`): `openssl_spki_*`.

use crate::args::{AsymmetricKey, KeyArg};
use crate::cert::spki::Spki as RustSpki;
use crate::cert::verify::key_type;
use crate::config::{md_alg_from_algo, md_from_algo};
use crate::error::PhpResult;
use crate::ffi::Spki;
use crate::OpenSsl;

/// `NID_sm2`: SM2 signatures are not ported and still go to libcrypto.
const NID_SM2: i32 = 1172;

/// `php_openssl_spki_cleanup`: drops CR/LF (the C loop stops at NUL).
/// Returns the cleaned bytes and the length PHP computes
/// (`input length - removed`).
fn spki_cleanup(s: &[u8]) -> (Vec<u8>, usize) {
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    let cleaned: Vec<u8> = s[..end]
        .iter()
        .copied()
        .filter(|&b| b != b'\n' && b != b'\r')
        .collect();
    let removed = end - cleaned.len();
    (cleaned, s.len() - removed)
}

impl OpenSsl {
    /// Decodes an SPKAC for verify/export: the SPKAC and the cleaned
    /// base64, or `None` after warning.
    fn spki_decode(&mut self, spkac: &[u8], decode_msg: &str) -> Option<(RustSpki, Vec<u8>)> {
        let (cleaned, len) = spki_cleanup(spkac);
        if len == 0 {
            self.warn("Invalid SPKAC");
            return None;
        }
        let Some(spki) = RustSpki::b64_decode(&cleaned, len) else {
            self.store_errors();
            self.warn(decode_msg);
            return None;
        };
        Some((spki, cleaned))
    }

    /// `openssl_spki_new()`: `"SPKAC=..."` or `None` (false).
    pub fn spki_new(
        &mut self,
        private_key: &AsymmetricKey,
        challenge: &[u8],
        digest_algo: i64,
    ) -> PhpResult<Option<Vec<u8>>> {
        // PHP passes the challenge as the (unused) passphrase.
        let Some(pkey) =
            self.pkey_from_arg(&KeyArg::Key(private_key), false, Some(challenge), 1)?
        else {
            self.warn("Unable to use supplied private key");
            return Ok(None);
        };
        if key_type(&pkey) == NID_SM2 {
            return self.spki_new_ffi(private_key, challenge, digest_algo);
        }
        let Some(md) = md_alg_from_algo(digest_algo) else {
            self.warn("Unknown digest algorithm");
            return Ok(None);
        };
        let Some(pubkey) = pkey.spki_der() else {
            self.store_errors();
            self.warn("Unable to embed public key");
            return Ok(None);
        };
        let Some(b64) = crate::cert::spki::sign_new(&pubkey, challenge, &pkey, md) else {
            self.store_errors();
            self.warn("Unable to sign with specified digest algorithm");
            return Ok(None);
        };
        let mut out = b"SPKAC=".to_vec();
        out.extend_from_slice(b64.as_bytes());
        Ok(Some(out))
    }

    /// `openssl_spki_new()` over libcrypto, for SM2 keys.
    fn spki_new_ffi(
        &mut self,
        private_key: &AsymmetricKey,
        challenge: &[u8],
        digest_algo: i64,
    ) -> PhpResult<Option<Vec<u8>>> {
        let Some(pkey) =
            self.pkey_from_arg_ffi(&KeyArg::Key(private_key), false, Some(challenge), 1)?
        else {
            self.warn("Unable to use supplied private key");
            return Ok(None);
        };
        let Some(md) = md_from_algo(digest_algo) else {
            self.warn("Unknown digest algorithm");
            return Ok(None);
        };
        let Some(spki) = Spki::new() else {
            self.store_errors();
            self.warn("Unable to create new SPKAC");
            return Ok(None);
        };
        let steps: [(&dyn Fn() -> bool, &str); 3] = [
            (
                &|| spki.set_challenge(challenge),
                "Unable to set challenge data",
            ),
            (&|| spki.set_pubkey(&pkey), "Unable to embed public key"),
            (
                &|| spki.sign(&pkey, &md),
                "Unable to sign with specified digest algorithm",
            ),
        ];
        for (step, msg) in steps {
            if !step() {
                self.store_errors();
                self.warn(msg);
                return Ok(None);
            }
        }
        let Some(b64) = spki.encode() else {
            self.store_errors();
            self.warn("Unable to encode SPKAC");
            return Ok(None);
        };
        let mut out = b"SPKAC=".to_vec();
        out.extend_from_slice(&b64);
        Ok(Some(out))
    }

    /// `openssl_spki_verify()`.
    pub fn spki_verify(&mut self, spkac: &[u8]) -> bool {
        let mut i = 0;
        if let Some((spki, cleaned)) = self.spki_decode(spkac, "Unable to decode supplied SPKAC") {
            if let Some(k) = spki.public_key() {
                i = spki.verify(&k).unwrap_or_else(|| {
                    // An SM2 signature: libcrypto checks it.
                    Spki::decode(&cleaned)
                        .and_then(|s| s.public_key().map(|k| s.verify(&k)))
                        .unwrap_or(0)
                });
            } else {
                self.store_errors();
                self.warn("Unable to acquire signed public key");
            }
        }
        if i > 0 {
            true
        } else {
            self.store_errors();
            false
        }
    }

    /// `openssl_spki_export()`: the public key PEM or `None` (false).
    pub fn spki_export(&mut self, spkac: &[u8]) -> Option<Vec<u8>> {
        let (spki, _) = self.spki_decode(spkac, "Unable to decode supplied SPKAC")?;
        let Some(k) = spki.public_key() else {
            self.store_errors();
            self.warn("Unable to acquire signed public key");
            return None;
        };
        let pem = k.public_pem();
        if pem.is_none() {
            self.store_errors();
        }
        pem
    }

    /// `openssl_spki_export_challenge()`.
    pub fn spki_export_challenge(&mut self, spkac: &[u8]) -> Option<Vec<u8>> {
        let (spki, _) = self.spki_decode(spkac, "Unable to decode SPKAC")?;
        Some(spki.challenge().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup() {
        assert_eq!(spki_cleanup(b"ab\r\ncd"), (b"abcd".to_vec(), 4));
        assert_eq!(spki_cleanup(b"\n"), (Vec::new(), 0));
        assert_eq!(spki_cleanup(b"a\0\nb"), (b"a".to_vec(), 4));
    }
}
