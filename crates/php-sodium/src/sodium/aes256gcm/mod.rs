// Derived from libsodium 1.0.18 src/libsodium/crypto_aead/aes256gcm/aesni/aead_aes256gcm_aesni.c
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
//   (after Romain Dolbeau's adaptation of Intel's "Carry-Less Multiplication
//   Instruction and its Usage for Computing the GCM Mode" reference code)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC
//! AES-256-GCM over AES-NI and PCLMULQDQ, chosen at run time.
//!
//! libsodium has only this implementation (`crypto_aead_aes256gcm_*()`
//! fail on a CPU without both instructions): AES in counter mode eight
//! blocks at a time, and GHASH by Intel's aggregated reduction, four
//! blocks per reduction, with the powers `H`..`H^4` computed per call.
//! The portable code in [`super::aead`] stays as the fallback for other
//! CPUs and as the reference the kernel is tested against.

#[cfg(target_arch = "x86_64")]
mod aesni;

/// `crypto_aead_aes256gcm_encrypt()` on the AES-NI kernel: ciphertext ‖
/// tag, or `None` when this CPU has no kernel.
#[inline]
pub(super) fn encrypt(m: &[u8], ad: &[u8], npub: &[u8; 12], k: &[u8; 32]) -> Option<Vec<u8>> {
    #[cfg(target_arch = "x86_64")]
    return aesni::encrypt(m, ad, npub, k);
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (m, ad, npub, k);
        None
    }
}

/// `crypto_aead_aes256gcm_decrypt()` on the AES-NI kernel: `Some(None)`
/// when the tag does not verify, `None` when this CPU has no kernel.
#[allow(clippy::option_option)]
#[inline]
pub(super) fn decrypt(
    c: &[u8],
    ad: &[u8],
    npub: &[u8; 12],
    k: &[u8; 32],
) -> Option<Option<Vec<u8>>> {
    #[cfg(target_arch = "x86_64")]
    return aesni::decrypt(c, ad, npub, k);
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (c, ad, npub, k);
        None
    }
}

#[cfg(test)]
mod tests {
    use crate::sodium::aead::{aes256gcm_decrypt, aes256gcm_encrypt};
    use crate::sodium::hmac::sha256;
    use crate::sodium::utils::bin2hex;

    /// The fixed workloads for instruction counts (`perf stat -e
    /// instructions:u` on the release test binary, run with `--ignored
    /// --exact sodium::aes256gcm::tests::<name>`).  Expected values from
    /// PHP 8.5's `sodium_crypto_aead_aes256gcm_encrypt()`.
    fn one_mib() -> Vec<u8> {
        vec![b'm'; 1 << 20]
    }

    /// 32 encryptions of 1 MiB.
    #[test]
    #[ignore = "performance workload"]
    fn workload_encrypt_32x1mib() {
        let (m, k, n) = (one_mib(), [b'k'; 32], [b'n'; 12]);
        let mut c = Vec::new();
        for _ in 0..32 {
            c = aes256gcm_encrypt(&m, &[], &n, &k);
        }
        assert_eq!(
            bin2hex(&c[c.len() - 48..]),
            b"bcb1e2744f4afec9172215b9cba52d6a09cafa3a37014fc471521e7d86e4f4b1\
              59b35688798765d5bba3b5f5c0fb59c4"
        );
    }

    /// The same 32 encryptions on the portable code, the kernel's baseline.
    #[test]
    #[ignore = "performance workload"]
    fn workload_encrypt_32x1mib_portable() {
        let (m, k, n) = (one_mib(), [b'k'; 32], [b'n'; 12]);
        let mut c = Vec::new();
        for _ in 0..32 {
            c = crate::sodium::aead::aes256gcm_encrypt_portable(&m, &[], &n, &k);
        }
        assert_eq!(
            bin2hex(&c[c.len() - 48..]),
            b"bcb1e2744f4afec9172215b9cba52d6a09cafa3a37014fc471521e7d86e4f4b1\
              59b35688798765d5bba3b5f5c0fb59c4"
        );
    }

    /// The whole 1 MiB ciphertext of the workloads against PHP 8.5's.
    #[test]
    fn one_mib_matches_php() {
        let c = aes256gcm_encrypt(&one_mib(), &[], &[b'n'; 12], &[b'k'; 32]);
        assert_eq!(
            bin2hex(&sha256(&c)),
            b"b30867d619d6dc54906c7664802268e8678c8e0fef9c9b289123a44c35cc6370"
        );
    }

    /// 32 decryptions of 1 MiB.
    #[test]
    #[ignore = "performance workload"]
    fn workload_decrypt_32x1mib() {
        let (m, k, n) = (one_mib(), [b'k'; 32], [b'n'; 12]);
        let c = aes256gcm_encrypt(&m, &[], &n, &k);
        let mut p = None;
        for _ in 0..32 {
            p = aes256gcm_decrypt(&c, &[], &n, &k);
        }
        assert_eq!(p.as_deref(), Some(&m[..]));
    }

    /// 2000 encryptions of a short message with a short AD.
    #[test]
    #[ignore = "performance workload"]
    fn workload_encrypt_2000_small() {
        let (k, n) = ([b'k'; 32], [b'n'; 12]);
        let mut c = Vec::new();
        for i in 0..2000 {
            c = aes256gcm_encrypt(format!("message {i}").as_bytes(), b"ad", &n, &k);
        }
        assert_eq!(
            bin2hex(&c),
            b"f55e94c370d3e0f97d1d327d6253fba262ea704ded0c7d270ec85db9"
        );
    }
}
