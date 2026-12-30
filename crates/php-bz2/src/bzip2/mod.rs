// Derived from bzip2 1.0.8 bzlib.c, bzlib.h and bzlib_private.h.
//   Copyright (C) 1996-2019 Julian Seward <jseward@acm.org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: bzip2-1.0.6
//! libbzip2 1.0.8, the parts ext/bz2 and phar use, in Rust: the
//! `bz_stream` interface (`BZ2_bzCompressInit`, `BZ2_bzCompress`,
//! `BZ2_bzCompressEnd`, `BZ2_bzDecompressInit`, `BZ2_bzDecompress`,
//! `BZ2_bzDecompressEnd`) over the block sort, Huffman coder and decoder.
//! The output, return codes and counters are libbz2's, byte for byte (the
//! oracle tests compare every call with the C library).
//!
//! * [`compress`] — the run-length front end and compress.c.
//! * [`blocksort`] — blocksort.c. Its `main_gt_u` reads the block without
//!   bounds checks, the port's only `unsafe` code.
//! * [`huffman`] — huffman.c.
//! * [`decompress`] — decompress.c and the output stage.
//! * [`tables`] — crctable.c and randtable.c.
//!
//! The file layer (`BZ2_bzopen`, `BZ2_bzread`, ...) is [`crate::file`].

mod blocksort;
mod compress;
mod decompress;
mod huffman;
#[cfg(test)]
mod oracle_tests;
mod tables;

use crate::{
    BZ_DATA_ERROR, BZ_DATA_ERROR_MAGIC, BZ_FINISH, BZ_FINISH_OK, BZ_FLUSH, BZ_FLUSH_OK, BZ_OK,
    BZ_PARAM_ERROR, BZ_RUN, BZ_RUN_OK, BZ_SEQUENCE_ERROR, BZ_STREAM_END,
};

use compress::EState;
use decompress::DState;

/// `BZ_MAX_ALPHA_SIZE`.
const MAX_ALPHA_SIZE: usize = 258;
/// `BZ_MAX_CODE_LEN`.
const MAX_CODE_LEN: usize = 23;
/// `BZ_RUNA`.
const RUNA: u8 = 0;
/// `BZ_RUNB`.
const RUNB: u8 = 1;
/// `BZ_N_GROUPS`.
const N_GROUPS: usize = 6;
/// `BZ_G_SIZE`.
const G_SIZE: usize = 50;
/// `BZ_N_ITERS`.
const N_ITERS: usize = 4;
/// `BZ_MAX_SELECTORS`.
const MAX_SELECTORS: usize = 2 + (900_000 / G_SIZE);

/// The `next_in`/`avail_in`/`next_out`/`avail_out` fields of a
/// `bz_stream`, over the buffers of one call.
struct Io<'a> {
    input: &'a [u8],
    next_in: usize,
    output: &'a mut [u8],
    next_out: usize,
}

impl Io<'_> {
    /// `avail_in` (the input is at most `u32::MAX` bytes).
    #[allow(clippy::cast_possible_truncation)]
    fn avail_in(&self) -> u32 {
        (self.input.len() - self.next_in) as u32
    }

    /// `avail_out` (the output is at most `u32::MAX` bytes).
    #[allow(clippy::cast_possible_truncation)]
    fn avail_out(&self) -> u32 {
        (self.output.len() - self.next_out) as u32
    }
}

/// `AssertH`: libbz2 checks its own invariants and, when one fails,
/// prints `BZ2_bz__AssertH__fail()`'s report and exits with status 3.
#[inline]
fn assert_h(cond: bool, errcode: i32) {
    if !cond {
        assert_h_fail(errcode);
    }
}

/// `BZ2_bz__AssertH__fail()`.
#[cold]
#[inline(never)]
fn assert_h_fail(errcode: i32) -> ! {
    eprint!(
        "\n\nbzip2/libbzip2: internal error number {errcode}.\n\
         This is a bug in bzip2/libbzip2, {}.\n\
         Please report it to: bzip2-devel@sourceware.org.  If this happened\n\
         when you were using some program which uses libbzip2 as a\n\
         component, you should also report this bug to the author(s)\n\
         of that program.  Please make an effort to report this bug;\n\
         timely and accurate bug reports eventually lead to higher\n\
         quality software.  Thanks.\n\n",
        crate::BZLIB_VERSION
    );
    if errcode == 1007 {
        eprint!(
            "\n*** A special note about internal error number 1007 ***\n\
             \n\
             Experience suggests that a common cause of i.e. 1007\n\
             is unreliable memory or other hardware.  The 1007 assertion\n\
             just happens to cross-check the results of huge numbers of\n\
             memory reads/writes, and so acts (unintendedly) as a stress\n\
             test of your memory system.\n\
             \n\
             I suggest the following: try compressing the file again,\n\
             possibly monitoring progress in detail with the -vv flag.\n\
             \n\
             * If the error cannot be reproduced, and/or happens at different\n  \
             points in compression, you may have a flaky memory system.\n  \
             Try a memory-test program.  I have used Memtest86\n  \
             (www.memtest86.com).  At the time of writing it is free (GPLd).\n  \
             Memtest86 tests memory much more thorougly than your BIOSs\n  \
             power-on test, and may find failures that the BIOS doesn't.\n\
             \n\
             * If the error can be repeatably reproduced, this is a bug in\n  \
             bzip2, and I would very much like to hear about it.  Please\n  \
             let me know, and, ideally, save a copy of the file causing the\n  \
             problem -- without which I will be unable to investigate it.\n\
             \n"
        );
    }
    std::process::exit(3);
}

/// What one `BZ2_bzCompress()`/`BZ2_bzDecompress()` call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// The libbz2 return code.
    pub status: i32,
    /// Input bytes consumed.
    pub consumed: usize,
    /// Output bytes produced.
    pub produced: usize,
}

enum Inner {
    Compress(Box<EState>),
    Decompress(Box<DState>),
}

/// A compression or decompression stream (`bz_stream` with its state).
pub struct BzStream {
    /// `None` after [`BzStream::end`].
    inner: Option<Inner>,
    /// Whether the stream's memory counts toward `memory_get_usage()` and
    /// `memory_limit`: PHP's filters allocate it with `pemalloc()`;
    /// `bzcompress()`, `bzdecompress()` and `bzopen()` leave libbz2 its
    /// `malloc()`.
    counted: bool,
}

impl std::fmt::Debug for BzStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kind = match self.inner {
            Some(Inner::Compress(_)) => "compress",
            Some(Inner::Decompress(_)) => "decompress",
            None => "ended",
        };
        f.debug_struct("BzStream")
            .field("kind", &kind)
            .field("counted", &self.counted)
            .finish()
    }
}

/// Runs `f`, leaving the memory it allocates or frees out of PHP's
/// accounting unless `counted`.
pub(crate) fn account<R>(counted: bool, f: impl FnOnce() -> R) -> R {
    if counted {
        f()
    } else {
        php_memlimit::persistent(f)
    }
}

/// Clamps a buffer to the 32-bit `avail_in`/`avail_out` of `bz_stream`.
fn clamp32<T>(b: &[T]) -> usize {
    b.len().min(u32::MAX as usize)
}

impl BzStream {
    /// `BZ2_bzCompressInit(block_size_100k, 0, work_factor)`.
    pub fn compress_init(
        block_size_100k: i32,
        work_factor: i32,
        counted: bool,
    ) -> Result<Self, i32> {
        if !(1..=9).contains(&block_size_100k) || !(0..=250).contains(&work_factor) {
            return Err(BZ_PARAM_ERROR);
        }
        let s = account(counted, || EState::new(block_size_100k, work_factor));
        Ok(BzStream {
            inner: Some(Inner::Compress(s)),
            counted,
        })
    }

    /// `BZ2_bzDecompressInit(0, small)`.
    pub fn decompress_init(small: bool, counted: bool) -> Result<Self, i32> {
        let s = account(counted, || DState::new(small));
        Ok(BzStream {
            inner: Some(Inner::Decompress(s)),
            counted,
        })
    }

    /// `BZ2_bzCompress(action)` with `BZ_RUN`, `BZ_FLUSH` or `BZ_FINISH`.
    pub fn compress(&mut self, input: &[u8], output: &mut [u8], action: i32) -> Step {
        let counted = self.counted;
        let Some(Inner::Compress(s)) = &mut self.inner else {
            return Step {
                status: if self.inner.is_none() {
                    BZ_SEQUENCE_ERROR
                } else {
                    BZ_PARAM_ERROR
                },
                consumed: 0,
                produced: 0,
            };
        };
        let out_len = clamp32(output);
        let mut io = Io {
            input: &input[..clamp32(input)],
            next_in: 0,
            output: &mut output[..out_len],
            next_out: 0,
        };
        let status = account(counted, || s.compress(&mut io, action));
        Step {
            status,
            consumed: io.next_in,
            produced: io.next_out,
        }
    }

    /// `BZ2_bzDecompress()`.
    pub fn decompress(&mut self, input: &[u8], output: &mut [u8]) -> Step {
        let counted = self.counted;
        let Some(Inner::Decompress(s)) = &mut self.inner else {
            return Step {
                status: if self.inner.is_none() {
                    BZ_SEQUENCE_ERROR
                } else {
                    BZ_PARAM_ERROR
                },
                consumed: 0,
                produced: 0,
            };
        };
        let out_len = clamp32(output);
        let mut io = Io {
            input: &input[..clamp32(input)],
            next_in: 0,
            output: &mut output[..out_len],
            next_out: 0,
        };
        let status = account(counted, || s.decompress(&mut io));
        Step {
            status,
            consumed: io.next_in,
            produced: io.next_out,
        }
    }

    /// `total_in` (64-bit).
    #[cfg(test)]
    pub fn total_in(&self) -> u64 {
        match &self.inner {
            Some(Inner::Compress(s)) => s.total_in,
            Some(Inner::Decompress(s)) => s.total_in,
            None => 0,
        }
    }

    /// `total_out` (64-bit).
    #[cfg(test)]
    pub fn total_out(&self) -> u64 {
        match &self.inner {
            Some(Inner::Compress(s)) => s.total_out,
            Some(Inner::Decompress(s)) => s.total_out,
            None => 0,
        }
    }

    /// `BZ2_bzCompressEnd()` / `BZ2_bzDecompressEnd()`; idempotent.
    pub fn end(&mut self) {
        let inner = self.inner.take();
        account(self.counted, || drop(inner));
    }
}

impl Drop for BzStream {
    fn drop(&mut self) {
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::blocksort::N_OVERSHOOT;
    use super::*;

    fn compress_all(data: &[u8], block: i32, wf: i32) -> Vec<u8> {
        let mut c = BzStream::compress_init(block, wf, true).unwrap();
        let mut out = vec![0u8; data.len() + data.len() / 50 + 1000];
        let st = c.compress(data, &mut out, BZ_FINISH);
        assert_eq!(st.status, BZ_STREAM_END);
        assert_eq!(st.consumed, data.len());
        out.truncate(st.produced);
        out
    }

    fn decompress_all(data: &[u8], small: bool) -> (i32, Vec<u8>) {
        let mut d = BzStream::decompress_init(small, true).unwrap();
        let mut out = vec![0u8; 4 << 20];
        let st = d.decompress(data, &mut out);
        out.truncate(st.produced);
        (st.status, out)
    }

    #[test]
    fn roundtrip() {
        let data = b"hello hello hello".to_vec();
        let c = compress_all(&data, 4, 0);
        assert_eq!(&c[..4], b"BZh4");
        for small in [false, true] {
            assert_eq!(decompress_all(&c, small), (BZ_STREAM_END, data.clone()));
        }
    }

    #[test]
    fn known_output() {
        // The empty stream, and "a" as libbz2 1.0.8 compresses them.
        assert_eq!(
            compress_all(b"", 9, 0),
            b"BZh9\x17\x72\x45\x38\x50\x90\x00\x00\x00\x00"
        );
        let a = compress_all(b"a", 9, 0);
        assert_eq!(&a[..10], b"BZh91AY&SY");
        assert_eq!(decompress_all(&a, false), (BZ_STREAM_END, b"a".to_vec()));
    }

    #[test]
    fn bad_params_and_magic() {
        assert_eq!(
            BzStream::compress_init(10, 0, true).unwrap_err(),
            BZ_PARAM_ERROR
        );
        assert_eq!(
            BzStream::compress_init(1, 251, true).unwrap_err(),
            BZ_PARAM_ERROR
        );
        let mut d = BzStream::decompress_init(true, true).unwrap();
        let mut out = [0u8; 8];
        assert_eq!(d.decompress(b"xyz", &mut out).status, BZ_DATA_ERROR_MAGIC);
        d.end();
        assert_eq!(d.decompress(b"BZh", &mut out).status, BZ_SEQUENCE_ERROR);
    }

    #[test]
    fn repetitive_and_mixed_blocks_round_trip() {
        // Long runs (the run-length front end), a repetitive block (the
        // fallback sort after the main sort gives up) and several blocks.
        let mut data = vec![b'x'; 300_000];
        data.extend((0..250_000u32).map(|i| (i % 7) as u8));
        data.extend((0..200_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8));
        for block in [1, 9] {
            let c = compress_all(&data, block, 30);
            for small in [false, true] {
                let (st, out) = decompress_all(&c, small);
                assert_eq!(st, BZ_STREAM_END);
                assert!(out == data, "block {block} small {small}");
            }
        }
    }

    /// C's `sizeof(EState)` and `sizeof(DState)` on LP64 (bzip2 1.0.8's
    /// `bzlib_private.h` as gcc lays it out on x86-64).
    const C_ESTATE: usize = 55_768;
    const C_DSTATE: usize = 64_144;

    #[test]
    fn states_are_cs_size_class() {
        use php_memlimit::zend_size;
        assert_eq!(
            zend_size(std::mem::size_of::<EState>()),
            zend_size(C_ESTATE)
        );
        assert_eq!(
            zend_size(std::mem::size_of::<DState>()),
            zend_size(C_DSTATE)
        );
    }

    /// `BZ2_bzCompressInit()` allocates the state, `arr1`, `arr2` and
    /// `ftab`, each C's size, and nothing else is allocated until
    /// `BZ2_bzCompressEnd()` frees them: not for the fallback sort (a
    /// short or repetitive block), the main sort, nor output bigger than
    /// half a block.
    #[test]
    fn compress_allocates_as_c() {
        use crate::charge::{noise, of, on_own_heap, usage};
        on_own_heap(|| {
            // PHP 8.5's memory_get_usage() with a bzip2.compress filter,
            // less the filter's own data and buffers.
            for (block, c_usage) in [(1, 1_126_400), (5, 4_329_472)] {
                let base = usage();
                let s = BzStream::compress_init(block, 0, true).unwrap();
                assert_eq!(usage() - base, c_usage, "block size {block}");
                drop(s);
                assert_eq!(usage(), base);
            }
            for block in 1..=9 {
                let n = 100_000 * usize::try_from(block).expect("1 to 9");
                let want = of(C_ESTATE) + of(n * 4) + of((n + N_OVERSHOOT) * 4) + of(65537 * 4);
                let inputs: [(Vec<u8>, i32); 4] = [
                    (b"a short block".to_vec(), BZ_FLUSH),
                    (noise(n + n / 2), BZ_RUN),
                    (b"abcabcabd".repeat(n / 8), BZ_FLUSH),
                    (Vec::new(), BZ_FINISH),
                ];
                let mut out = vec![0u8; 3 * n];
                let base = usage();
                let mut s = BzStream::compress_init(block, 0, true).unwrap();
                assert_eq!(usage() - base, want, "block size {block}");
                if block <= 2 {
                    let mut at = 0;
                    for (data, action) in &inputs {
                        let st = s.compress(data, &mut out[at..], *action);
                        assert_eq!(st.consumed, data.len());
                        at += st.produced;
                        assert_eq!(usage() - base, want, "block size {block}");
                    }
                }
                s.end();
                assert_eq!(usage(), base, "block size {block}");
            }
            // A work factor of 1 makes the main sort give up on a
            // repetitive block, and the fallback sort run over its arrays.
            let data = b"abcabcabd".repeat(10_000);
            let mut out = vec![0u8; 10_000];
            let base = usage();
            let mut s = BzStream::compress_init(1, 1, true).unwrap();
            let want = usage() - base;
            assert_eq!(s.compress(&data, &mut out, BZ_FINISH).status, BZ_STREAM_END);
            assert_eq!(usage() - base, want);
            drop(s);
            // Not counted: bzcompress() and bzopen() leave libbz2 malloc().
            let base = usage();
            let s = BzStream::compress_init(9, 0, false).unwrap();
            assert_eq!(usage(), base);
            drop(s);
            assert_eq!(usage(), base);
        });
    }

    /// `BZ2_bzDecompressInit()` allocates the state; the stream header
    /// `tt`, or `ll16` and `ll4` in small mode; `BZ2_bzDecompressEnd()`
    /// frees them.
    #[test]
    fn decompress_allocates_as_c() {
        use crate::charge::{noise, of, on_own_heap, usage};
        on_own_heap(|| {
            // PHP 8.5's memory_get_usage() with a bzip2.decompress filter
            // after the first read, less the filter's data and buffers
            // and the stream's read buffer.
            for (block, small, c_usage) in [
                (1, false, 466_944),
                (1, true, 319_488),
                (5, false, 2_068_480),
                (5, true, 1_323_008),
            ] {
                let base = usage();
                let mut s = BzStream::decompress_init(small, true).unwrap();
                let header = [b'B', b'Z', b'h', b'0' + block];
                assert_eq!(s.decompress(&header, &mut []).status, BZ_OK);
                assert_eq!(usage() - base, c_usage, "block size {block}, small {small}");
                drop(s);
                assert_eq!(usage(), base);
            }
            for small in [false, true] {
                for block in 1..=9u8 {
                    let n = 100_000 * usize::from(block);
                    let data = noise(if block == 1 { n + n / 2 } else { 1000 });
                    let mut c = BzStream::compress_init(i32::from(block), 0, false).unwrap();
                    let mut z = vec![0u8; 2 * data.len() + 1000];
                    let st = c.compress(&data, &mut z, BZ_FINISH);
                    assert_eq!(st.status, BZ_STREAM_END);
                    z.truncate(st.produced);

                    let mut out = vec![0u8; data.len()];
                    let base = usage();
                    let mut s = BzStream::decompress_init(small, true).unwrap();
                    assert_eq!(usage() - base, of(C_DSTATE));
                    let st = s.decompress(&z[..4], &mut out);
                    assert_eq!(st.status, BZ_OK);
                    let want = of(C_DSTATE)
                        + if small {
                            of(n * 2) + of(n.div_ceil(2))
                        } else {
                            of(n * 4)
                        };
                    assert_eq!(usage() - base, want, "block size {block}, small {small}");
                    let st = s.decompress(&z[4..], &mut out);
                    assert_eq!((st.status, st.produced), (BZ_STREAM_END, data.len()));
                    assert!(out == data);
                    assert_eq!(usage() - base, want);
                    s.end();
                    assert_eq!(usage(), base);
                }
            }
        });
    }

    #[test]
    fn flush_then_finish() {
        let mut c = BzStream::compress_init(1, 0, true).unwrap();
        let mut out = vec![0u8; 10_000];
        let s1 = c.compress(b"first part ", &mut out, BZ_FLUSH);
        assert_eq!(s1.status, BZ_RUN_OK);
        let s2 = c.compress(b"second part", &mut out[s1.produced..], BZ_FINISH);
        assert_eq!(s2.status, BZ_STREAM_END);
        let n = s1.produced + s2.produced;
        assert_eq!(
            decompress_all(&out[..n], false),
            (BZ_STREAM_END, b"first part second part".to_vec())
        );
        // BZ_FLUSH_OK and BZ_FINISH_OK when the output is too small.
        let mut c = BzStream::compress_init(1, 0, true).unwrap();
        let mut tiny = [0u8; 4];
        assert_eq!(c.compress(b"abc", &mut tiny, BZ_FLUSH).status, BZ_FLUSH_OK);
        let mut c = BzStream::compress_init(1, 0, true).unwrap();
        assert_eq!(
            c.compress(b"abc", &mut tiny, BZ_FINISH).status,
            BZ_FINISH_OK
        );
        // A different action mid-finish is a sequence error.
        assert_eq!(
            c.compress(b"abc", &mut tiny, BZ_RUN).status,
            BZ_SEQUENCE_ERROR
        );
        assert_eq!(BZ_OK, 0);
        let _ = BZ_DATA_ERROR;
    }
}
