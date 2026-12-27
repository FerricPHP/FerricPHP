// Derived from libxml-rs 0.1.0-alpha.60 src/xml/parser/scan/mod.rs.
//   Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT OR Apache-2.0
//! §16.7 SIMD structural scanning — vectorized detection of the bytes that
//! terminate a plain character-data run.
//!
//! The parser's text scanner must find the first byte that needs
//! per-character handling (`<`, `&`, `]`, CR/LF, any other control byte, or
//! any non-ASCII byte). Upstream libxml2 finds such delimiters with tight C
//! byte scans; the candidate's §16.5.6 fast path used a per-byte
//! `take_while` that the compiler can only auto-vectorize to the SSE2
//! baseline (the crate is built for generic x86-64). This module provides
//! runtime-dispatched AVX2 and AVX-512BW implementations of the same
//! classification plus the scalar reference, behind one narrow seam so the
//! tokenizer stays backend agnostic.
//!
//! # Compatibility contract
//!
//! Every backend computes the EXACT same result: the byte offset of the
//! first byte NOT in the printable-ASCII content set (`0x20..=0x7E` minus
//! `<`, `&`, `]`) — the run length the text scanner may consume with
//! `skip_linebreak_free` (those bytes are never CR/LF, so no line/col
//! bookkeeping applies; every byte is a valid XML Char that decodes to
//! itself). Backends differ only in speed; observable parser behavior is
//! identical for every backend. §16.7.7 pins this with boundary and
//! differential tests.
//!
//! # Selection (§16.7.6)
//!
//! The backend is chosen once per process (cached in a `OnceLock` — never
//! CPUID inside a scanner loop), by runtime feature detection with a
//! conservative evidence-driven policy.

pub(crate) mod parallel;
pub(crate) mod pool;
pub(crate) mod scalar;
#[cfg(target_arch = "x86_64")]
pub(crate) mod x86;

use scalar::scalar_text_run_len;

/// Scanning backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScanBackend {
    /// Byte-at-a-time reference implementation (always available; the
    /// correctness reference for the vector paths).
    Scalar,
    /// 32-byte AVX2 lanes.
    Avx2,
    /// 64-byte AVX-512BW lanes.
    Avx512,
}

impl ScanBackend {
}

/// Length of the printable-ASCII text run starting at `bytes[0]`.
pub(crate) fn text_run_len(bytes: &[u8], backend: ScanBackend) -> usize {
    match backend {
        ScanBackend::Scalar => scalar_text_run_len(bytes),
        ScanBackend::Avx2 => {
            #[cfg(target_arch = "x86_64")]
            {
                // SAFETY: Avx2 is only ever selected after
                // is_x86_feature_detected!("avx2") (see select_backend and
                // the gated tests).
                unsafe { x86::avx2_text_run_len(bytes) }
            }
            #[cfg(not(target_arch = "x86_64"))]
            {
                let _ = bytes;
                scalar_text_run_len(bytes)
            }
        }
        ScanBackend::Avx512 => {
            #[cfg(target_arch = "x86_64")]
            {
                // SAFETY: Avx512 is only selected when avx512f+avx512bw are
                // detected.
                unsafe { x86::avx512_text_run_len(bytes) }
            }
            #[cfg(not(target_arch = "x86_64"))]
            {
                let _ = bytes;
                scalar_text_run_len(bytes)
            }
        }
    }
}

/// Backend currently active (diagnostics / differential tests).
pub(crate) fn active_backend() -> ScanBackend {
    *SELECTED.get_or_init(select_backend)
}



static SELECTED: std::sync::OnceLock<ScanBackend> = std::sync::OnceLock::new();

/// Resolve the backend: the conservative auto policy.
fn select_backend() -> ScanBackend {
    policy()
}

/// §16.7.6 conservative auto policy. AVX2 is the default on capable CPUs
/// (32-byte classification consistently beats SSE2-bounded scalar on real
/// text runs — §16.7.5 receipts). AVX-512 is NOT assumed to win: it is only
/// enabled on CPUs reporting avx512f+avx512bw and §16.7.5/§16.16 measure
/// whether 512-bit actually wins per size/composition before it is ever
/// chosen in `auto`; until that evidence lands, `auto` stays on AVX2.
fn policy() -> ScanBackend {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            return ScanBackend::Avx2;
        }
    }
    ScanBackend::Scalar
}


