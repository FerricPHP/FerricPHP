// Derived from libsodium 1.0.18 src/libsodium/crypto_pwhash/scryptsalsa208sha256/sse/
//   pwhash_scryptsalsa208sha256_sse.c
//   Copyright 2009 Colin Percival
//   Copyright 2012,2013 Alexander Peslyak
//   All rights reserved.
//
//   Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions
//   are met:
//   1. Redistributions of source code must retain the above copyright
//      notice, this list of conditions and the following disclaimer.
//   2. Redistributions in binary form must reproduce the above copyright
//      notice, this list of conditions and the following disclaimer in the
//      documentation and/or other materials provided with the distribution.
//
//   THIS SOFTWARE IS PROVIDED BY THE AUTHOR AND CONTRIBUTORS ``AS IS'' AND
//   ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
//   IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
//   ARE DISCLAIMED.  IN NO EVENT SHALL THE AUTHOR OR CONTRIBUTORS BE LIABLE
//   FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
//   DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS
//   OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION)
//   HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT
//   LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY
//   OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF
//   SUCH DAMAGE.
//
//   This file was originally written by Colin Percival as part of the Tarsnap
//   online backup system.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-2-Clause
//! `escrypt_kdf_sse()`: scrypt's `SMix` with the Salsa20/8 core on SSE2,
//! which every x86-64 CPU has, as libsodium runs it there.
//!
//! Each 64-byte Salsa20 block is kept as four 128-bit rows of its state
//! permuted along the diagonals (word `i` of a row holds word `5i mod 16`
//! of the block), the layout in which the column and row rounds are lane
//! operations; `SMix` converts `B` into that layout on the way in and back
//! on the way out, as libsodium does.
//!
//! The same code is compiled twice: plain, with the SSE2 encoding
//! libsodium's file is built with, and with AVX, whose three-operand
//! (VEX) forms of the same instructions need no register copies around
//! each shift and XOR.  The AVX copy runs when the CPU has AVX; both give
//! the same bytes.

use core::arch::x86_64::__m128i;
use std::alloc::{alloc_zeroed, Layout};

use super::{pbkdf2_sha256, Error};

/// A 64-byte Salsa20 block in the diagonal layout.
type Block = [__m128i; 4];

/// `ARX(out, in1, in2, s)`: `out ^= (in1 + in2) <<< s`, the rotation as two
/// shifts.
macro_rules! arx {
    ($out:ident, $in1:ident, $in2:ident, $s:literal, $rs:literal) => {
        let t = _mm_add_epi32($in1, $in2);
        $out = _mm_xor_si128($out, _mm_slli_epi32::<$s>(t));
        $out = _mm_xor_si128($out, _mm_srli_epi32::<$rs>(t));
    };
}

/// `SALSA20_2ROUNDS`: a column round and a row round.
macro_rules! salsa20_2rounds {
    ($x0:ident, $x1:ident, $x2:ident, $x3:ident) => {
        // Operate on "columns".
        arx!($x1, $x0, $x3, 7, 25);
        arx!($x2, $x1, $x0, 9, 23);
        arx!($x3, $x2, $x1, 13, 19);
        arx!($x0, $x3, $x2, 18, 14);
        // Rearrange data.
        $x1 = _mm_shuffle_epi32::<0x93>($x1);
        $x2 = _mm_shuffle_epi32::<0x4e>($x2);
        $x3 = _mm_shuffle_epi32::<0x39>($x3);
        // Operate on "rows".
        arx!($x3, $x0, $x1, 7, 25);
        arx!($x2, $x3, $x0, 9, 23);
        arx!($x1, $x2, $x3, 13, 19);
        arx!($x0, $x1, $x2, 18, 14);
        // Rearrange data.
        $x1 = _mm_shuffle_epi32::<0x39>($x1);
        $x2 = _mm_shuffle_epi32::<0x4e>($x2);
        $x3 = _mm_shuffle_epi32::<0x93>($x3);
    };
}

/// The kernel for one target feature set: libsodium's SSE2 encoding, or
/// AVX's.  Every function carries the features, so each copy inlines
/// into its own `smix()`.
macro_rules! kernel {
    ($name:ident, $feature:literal) => {
        mod $name {
            use core::arch::x86_64::{
                __m128i, _mm_add_epi32, _mm_cvtsi128_si32, _mm_set_epi32, _mm_shuffle_epi32,
                _mm_slli_epi32, _mm_srli_epi32, _mm_xor_si128,
            };

            use super::Block;

            /// `SALSA20_8_XOR(in, out)`: `x` = Salsa20/8(`x` ⊕ `input`).
            #[inline]
            #[target_feature(enable = $feature)]
            fn salsa20_8_xor(x: &mut Block, input: &Block) {
                let y0 = _mm_xor_si128(x[0], input[0]);
                let y1 = _mm_xor_si128(x[1], input[1]);
                let y2 = _mm_xor_si128(x[2], input[2]);
                let y3 = _mm_xor_si128(x[3], input[3]);
                let (mut x0, mut x1, mut x2, mut x3) = (y0, y1, y2, y3);
                salsa20_2rounds!(x0, x1, x2, x3);
                salsa20_2rounds!(x0, x1, x2, x3);
                salsa20_2rounds!(x0, x1, x2, x3);
                salsa20_2rounds!(x0, x1, x2, x3);
                *x = [
                    _mm_add_epi32(x0, y0),
                    _mm_add_epi32(x1, y1),
                    _mm_add_epi32(x2, y2),
                    _mm_add_epi32(x3, y3),
                ];
            }

            /// `XOR4()`: `x` ⊕= `b`.
            #[inline]
            #[target_feature(enable = $feature)]
            fn xor4(x: &mut Block, b: &Block) {
                for (xi, bi) in x.iter_mut().zip(b) {
                    *xi = _mm_xor_si128(*xi, *bi);
                }
            }

            /// `blockmix_salsa8()`: `bout` = `BlockMix`(`bin`), both `2r`
            /// blocks; the even-numbered outputs go to the first half of
            /// `bout`, the odd ones to the second.
            #[inline]
            #[target_feature(enable = $feature)]
            fn blockmix_salsa8(bin: &[Block], bout: &mut [Block]) {
                let mut x = bin[bin.len() - 1];
                let (pairs, _) = bin.as_chunks::<2>();
                let (even, odd) = bout.split_at_mut(pairs.len());
                for ((pair, e), o) in pairs.iter().zip(even).zip(odd) {
                    salsa20_8_xor(&mut x, &pair[0]);
                    *e = x;
                    salsa20_8_xor(&mut x, &pair[1]);
                    *o = x;
                }
            }

            /// `blockmix_salsa8_xor()`: `bout` = `BlockMix`(`bin1` ⊕
            /// `bin2`), and the low word of the last output block
            /// (`Integerify()`).
            #[inline]
            #[target_feature(enable = $feature)]
            fn blockmix_salsa8_xor(bin1: &[Block], bin2: &[Block], bout: &mut [Block]) -> u32 {
                let mut x = bin1[bin1.len() - 1];
                xor4(&mut x, &bin2[bin2.len() - 1]);
                let (pairs1, _) = bin1.as_chunks::<2>();
                let (pairs2, _) = bin2.as_chunks::<2>();
                let (even, odd) = bout.split_at_mut(pairs1.len());
                for (((p1, p2), e), o) in pairs1.iter().zip(pairs2).zip(even).zip(odd) {
                    xor4(&mut x, &p1[0]);
                    salsa20_8_xor(&mut x, &p2[0]);
                    *e = x;
                    xor4(&mut x, &p1[1]);
                    salsa20_8_xor(&mut x, &p2[1]);
                    *o = x;
                }
                _mm_cvtsi128_si32(x[0]) as u32
            }

            /// The four words of a row.
            #[inline]
            #[target_feature(enable = $feature)]
            fn lanes(v: __m128i) -> [u32; 4] {
                [
                    _mm_cvtsi128_si32(v) as u32,
                    _mm_cvtsi128_si32(_mm_shuffle_epi32::<0x55>(v)) as u32,
                    _mm_cvtsi128_si32(_mm_shuffle_epi32::<0xaa>(v)) as u32,
                    _mm_cvtsi128_si32(_mm_shuffle_epi32::<0xff>(v)) as u32,
                ]
            }

            /// `smix()`: `b` (128·r bytes) = `SMix`(`b`, `n`), `v` of
            /// `2r·n` blocks and `x`, `y` of `2r` each.
            #[target_feature(enable = $feature)]
            pub(super) fn smix(
                b: &mut [u8],
                n: usize,
                v: &mut [Block],
                x: &mut [Block],
                y: &mut [Block],
            ) {
                let s = x.len();
                let (words, _) = b.as_chunks_mut::<4>();
                // 1: X <-- B, permuted; 3: V_0 <-- X.
                for (blk, w) in v[..s].iter_mut().zip(words.as_chunks::<16>().0) {
                    let word = |i: usize| i32::from_le_bytes(w[i * 5 % 16]);
                    for (q, row) in blk.iter_mut().enumerate() {
                        *row = _mm_set_epi32(
                            word(4 * q + 3),
                            word(4 * q + 2),
                            word(4 * q + 1),
                            word(4 * q),
                        );
                    }
                }
                // 2: for i = 0 to N - 1 do: 4: X <-- H(X), 3: V_i <-- X.
                for i in 1..n {
                    let (done, rest) = v.split_at_mut(i * s);
                    blockmix_salsa8(&done[(i - 1) * s..], &mut rest[..s]);
                }
                blockmix_salsa8(&v[(n - 1) * s..n * s], x);
                // 7: j <-- Integerify(X) mod N.
                let mask = n - 1;
                let mut j = _mm_cvtsi128_si32(x[s - 1][0]) as u32 as usize & mask;
                // 6: for i = 0 to N - 1 do: 8: X <-- H(X xor V_j), 7: j <-- ...
                for _ in (0..n).step_by(2) {
                    j = blockmix_salsa8_xor(x, &v[j * s..(j + 1) * s], y) as usize & mask;
                    j = blockmix_salsa8_xor(y, &v[j * s..(j + 1) * s], x) as usize & mask;
                }
                // 10: B' <-- X, back out of the diagonal layout.
                for (blk, w) in x.iter().zip(words.as_chunks_mut::<16>().0) {
                    for (q, row) in blk.iter().enumerate() {
                        for (l, word) in lanes(*row).into_iter().enumerate() {
                            w[(4 * q + l) * 5 % 16] = word.to_le_bytes();
                        }
                    }
                }
            }
        }
    };
}

kernel!(plain, "sse2");
kernel!(avx, "avx");

/// `n` zeroed blocks, or `None` when the allocator has no room: one
/// `calloc()`-style allocation, whose pages the kernel hands out zeroed
/// as libsodium's `mmap()` region comes, so no store clears them.
// `alloc_zeroed()` returns memory aligned as the layout asks, `Block`'s.
#[allow(clippy::cast_ptr_alignment)]
fn zeroed_blocks(n: usize) -> Option<Box<[Block]>> {
    let layout = Layout::array::<Block>(n).ok()?;
    if layout.size() == 0 {
        return Some(Box::new([]));
    }
    // SAFETY: the layout has a non-zero size, checked just above.
    let p = unsafe { alloc_zeroed(layout) };
    if p.is_null() {
        return None;
    }
    // SAFETY: `p` is a live allocation from the global allocator with the
    // layout of `[Block; n]`, which is what `Box<[Block]>` frees it with,
    // and all-zero bytes are a valid `__m128i`.
    Some(unsafe { Box::from_raw(core::ptr::slice_from_raw_parts_mut(p.cast::<Block>(), n)) })
}

/// `smix()` in the AVX encoding when `avx` (the CPU has AVX), else in
/// SSE2's.
fn smix(avx: bool, b: &mut [u8], n: usize, v: &mut [Block], x: &mut [Block], y: &mut [Block]) {
    if avx {
        // SAFETY: `avx` is the run-time detection of AVX.
        unsafe { avx::smix(b, n, v, x, y) };
    } else {
        // SAFETY: SSE2 is part of x86-64 itself: every x86-64 CPU has it.
        unsafe { plain::smix(b, n, v, x, y) };
    }
}

/// `escrypt_kdf_sse()` after its parameter checks: `n` is a power of two
/// of at least 2, and `128·r·p` and `128·r·n` fit in `usize`.
pub(super) fn escrypt_kdf(
    passwd: &[u8],
    salt: &[u8],
    n: usize,
    r: usize,
    p: usize,
    buf: &mut [u8],
) -> Result<(), Error> {
    let avx = std::arch::is_x86_feature_detected!("avx");
    kdf(avx, passwd, salt, n, r, p, buf)
}

/// [`escrypt_kdf`] on the AVX kernel when `avx`, else the SSE2 one.
fn kdf(
    avx: bool,
    passwd: &[u8],
    salt: &[u8],
    n: usize,
    r: usize,
    p: usize,
    buf: &mut [u8],
) -> Result<(), Error> {
    let s = 2 * r;
    let v_blocks = s.checked_mul(n).ok_or(Error)?;
    // C takes the region from mmap(), outside the Zend heap; a failed
    // allocation is the ENOMEM failure, not an abort.
    let mut v = zeroed_blocks(v_blocks).ok_or(Error)?;
    let (mut x, mut y) = (
        zeroed_blocks(s).ok_or(Error)?,
        zeroed_blocks(s).ok_or(Error)?,
    );
    let mut b = vec![0u8; 128 * r * p];
    // 1: (B_0 ... B_{p-1}) <-- PBKDF2(P, S, 1, p * MFLen)
    pbkdf2_sha256(passwd, salt, &mut b);
    // 2: for i = 0 to p - 1 do: 3: B_i <-- MF(B_i, N)
    for bi in b.chunks_exact_mut(128 * r) {
        smix(avx, bi, n, &mut v, &mut x, &mut y);
    }
    // 5: DK <-- PBKDF2(P, B, 1, dkLen)
    pbkdf2_sha256(passwd, &b, buf);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both encodings against the portable `smix()` on pseudo-random
    /// inputs, for several `r` and `N`.
    #[test]
    fn matches_portable_smix() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        for &(r, n) in &[(1usize, 2usize), (1, 16), (2, 8), (3, 4), (8, 64), (5, 32)] {
            let mut b: Vec<u8> = (0..128 * r)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    seed as u8
                })
                .collect();
            let mut want = b.clone();
            let mut vw = vec![0u32; 32 * r * n];
            super::super::smix(&mut want, r, n as u64, &mut vw);
            let mut v = zeroed_blocks(2 * r * n).unwrap();
            let (mut x, mut y) = (zeroed_blocks(2 * r).unwrap(), zeroed_blocks(2 * r).unwrap());
            let mut got = b.clone();
            smix(false, &mut got, n, &mut v, &mut x, &mut y);
            assert_eq!(got, want, "sse2 r={r} n={n}");
            if std::arch::is_x86_feature_detected!("avx") {
                smix(true, &mut b, n, &mut v, &mut x, &mut y);
                assert_eq!(b, want, "avx r={r} n={n}");
            }
        }
    }

    /// The SSE2 kernel on the workload of `scrypt::tests::workload_interactive`
    /// (run with `--ignored --exact
    /// sodium::scrypt::sse2::tests::workload_interactive_sse2`), for CPUs
    /// without AVX.
    #[test]
    #[ignore = "performance workload"]
    fn workload_interactive_sse2() {
        let mut out = [0u8; 32];
        kdf(false, b"pw", &[b's'; 32], 1 << 14, 8, 1, &mut out).unwrap();
        assert_eq!(
            crate::sodium::utils::bin2hex(&out),
            b"df238f906cc44964ddba44d6a97db36ab56fe5222f70bb1e88e70563f745c4d2"
        );
    }

    /// The whole KDF, p > 1, against the portable one.
    #[test]
    fn kdf_matches_portable() {
        for &(n, r, p) in &[(16usize, 1usize, 1usize), (32, 2, 3), (64, 8, 2)] {
            let mut want = [0u8; 40];
            super::super::escrypt_kdf_nosse(b"pass", b"salt", n, r, p, &mut want).unwrap();
            for avx in [false, std::arch::is_x86_feature_detected!("avx")] {
                let mut got = [0u8; 40];
                kdf(avx, b"pass", b"salt", n, r, p, &mut got).unwrap();
                assert_eq!(got, want, "avx={avx} n={n} r={r} p={p}");
            }
        }
    }
}
