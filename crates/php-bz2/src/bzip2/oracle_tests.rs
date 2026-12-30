// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Oracle tests: each call runs through the Rust port and through the C
//! libbz2 (`bzip2-sys`, a dev-dependency only), and the return codes,
//! byte counts, output and totals must be equal.

#![allow(
    unsafe_code,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use super::{BzStream, Step};
use crate::{BZ_FINISH, BZ_FLUSH, BZ_OK, BZ_RUN, BZ_STREAM_END};
use bzip2_sys as bz;
use std::ffi::{c_char, c_int, c_uint};

/// A libbz2 stream.
struct C {
    strm: Box<bz::bz_stream>,
    compress: bool,
}

// Boxed: libbz2 keeps a back pointer to the stream, so its address must
// not change.
#[allow(clippy::unnecessary_box_returns)]
fn fresh() -> Box<bz::bz_stream> {
    // SAFETY: bz_stream is plain old data; all-zero is its documented
    // initial state (NULL allocators select malloc/free).
    Box::new(unsafe { std::mem::zeroed() })
}

impl C {
    fn compress_init(block: i32, wf: i32) -> Result<C, i32> {
        let mut strm = fresh();
        // SAFETY: a zeroed, boxed stream.
        let r = unsafe { bz::BZ2_bzCompressInit(&raw mut *strm, block, 0, wf) };
        if r == bz::BZ_OK {
            Ok(C {
                strm,
                compress: true,
            })
        } else {
            Err(r)
        }
    }

    fn decompress_init(small: bool) -> C {
        let mut strm = fresh();
        // SAFETY: a zeroed, boxed stream.
        let r = unsafe { bz::BZ2_bzDecompressInit(&raw mut *strm, 0, c_int::from(small)) };
        assert_eq!(r, bz::BZ_OK);
        C {
            strm,
            compress: false,
        }
    }

    fn run(&mut self, input: &[u8], output: &mut [u8], action: i32) -> Step {
        let (ai, ao) = (input.len() as c_uint, output.len() as c_uint);
        self.strm.next_in = input.as_ptr().cast::<c_char>().cast_mut();
        self.strm.avail_in = ai;
        self.strm.next_out = output.as_mut_ptr().cast::<c_char>();
        self.strm.avail_out = ao;
        // SAFETY: the buffers are live for the call; libbz2 does not write
        // through next_in.
        let status = unsafe {
            if self.compress {
                bz::BZ2_bzCompress(&raw mut *self.strm, action)
            } else {
                bz::BZ2_bzDecompress(&raw mut *self.strm)
            }
        };
        let st = Step {
            status,
            consumed: (ai - self.strm.avail_in) as usize,
            produced: (ao - self.strm.avail_out) as usize,
        };
        self.strm.next_in = std::ptr::null_mut();
        self.strm.next_out = std::ptr::null_mut();
        st
    }

    fn totals(&self) -> (u64, u64) {
        (
            (u64::from(self.strm.total_in_hi32) << 32) | u64::from(self.strm.total_in_lo32),
            (u64::from(self.strm.total_out_hi32) << 32) | u64::from(self.strm.total_out_lo32),
        )
    }
}

impl Drop for C {
    fn drop(&mut self) {
        // SAFETY: the stream was initialised in this mode.
        unsafe {
            if self.compress {
                bz::BZ2_bzCompressEnd(&raw mut *self.strm);
            } else {
                bz::BZ2_bzDecompressEnd(&raw mut *self.strm);
            }
        }
    }
}

/// xorshift64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn words(r: &mut Rng, len: usize) -> Vec<u8> {
    const W: [&[u8]; 12] = [
        b"lorem ", b"ipsum ", b"dolor ", b"sit ", b"amet, ", b"bzip2 ", b"block ", b"sort ", b"\n",
        b"1234 ", b"quick ", b"brown ",
    ];
    let mut v = Vec::with_capacity(len + 8);
    while v.len() < len {
        v.extend_from_slice(W[r.below(W.len())]);
    }
    v.truncate(len);
    v
}

fn corpora() -> Vec<Vec<u8>> {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let mut runs = Vec::new();
    for i in 0..400 {
        let n = [1, 2, 3, 4, 5, 250, 251, 255, 256, 259, 1000][i % 11];
        runs.extend(std::iter::repeat_n((i % 5) as u8, n));
    }
    let random: Vec<u8> = (0..120_000).map(|_| r.next() as u8).collect();
    let all: Vec<u8> = (0..=255u8).cycle().take(20_000).collect();
    vec![
        Vec::new(),
        b"a".to_vec(),
        b"hello hello hello world".to_vec(),
        words(&mut r, 9_999),
        words(&mut r, 10_000),
        words(&mut r, 150_000),
        random,
        runs,
        all,
        // Periodic: the main sort runs out of budget and the fallback
        // sort takes over.
        b"abcabcabd".repeat(20_000),
        vec![b'z'; 120_000],
    ]
}

fn compress_both(data: &[u8], block: i32, wf: i32) -> Vec<u8> {
    let mut o = BzStream::compress_init(block, wf, true).unwrap();
    let mut c = C::compress_init(block, wf).unwrap();
    let cap = data.len() + data.len() / 50 + 1000;
    let (mut ob, mut cb) = (vec![0u8; cap], vec![0u8; cap]);
    let so = o.compress(data, &mut ob, BZ_FINISH);
    let sc = c.run(data, &mut cb, BZ_FINISH);
    assert_eq!(so, sc, "block {block} wf {wf} len {}", data.len());
    assert!(
        ob[..so.produced] == cb[..sc.produced],
        "output differs: block {block} wf {wf} len {}",
        data.len()
    );
    assert_eq!((o.total_in(), o.total_out()), c.totals());
    ob.truncate(so.produced);
    ob
}

#[test]
fn compress_matches_libbz2_one_shot() {
    for (i, data) in corpora().iter().enumerate() {
        for block in [1, 2, 5, 9] {
            for wf in [0, 1, 30, 100, 250] {
                if (i + block as usize + wf as usize) % 3 == 0 || wf == 0 {
                    compress_both(data, block, wf);
                }
            }
        }
    }
}

/// Every block size, on a full block and the start of another, and on about
/// the shortest block that goes to the main sort (10,000 bytes).
#[test]
fn compress_matches_libbz2_at_every_block_size() {
    let mut r = Rng(0x2545_f491_4f6c_dd1d);
    let text = words(&mut r, 950_000);
    let random: Vec<u8> = (0..950_000).map(|_| r.next() as u8).collect();
    // Long repeats, unlike each other: deep comparisons within the budget.
    let mut repeats = Vec::new();
    while repeats.len() < 950_000 {
        let at = r.below(text.len() - 2000);
        let len = 20 + r.below(1500);
        repeats.extend_from_slice(&text[at..at + len]);
    }
    for block in 1..=9 {
        for data in [&text, &random, &repeats] {
            compress_both(&data[..100_000 * block as usize + 5_000], block, 0);
            compress_both(&data[..10_000 + block as usize], block, 0);
        }
    }
}

#[test]
fn compress_matches_libbz2_streaming() {
    let mut r = Rng(7);
    for (i, data) in corpora().iter().enumerate() {
        let block = [1, 9, 3][i % 3];
        let mut o = BzStream::compress_init(block, 0, true).unwrap();
        let mut c = C::compress_init(block, 0).unwrap();
        let mut pos = 0;
        let mut calls = 0;
        // Feed random pieces with random actions; finish at the end.
        let mut action = BZ_RUN;
        let mut pending = 0usize;
        loop {
            if action == BZ_RUN {
                pending = r.below(40_000).min(data.len() - pos);
                action = match r.below(10) {
                    0 => BZ_FLUSH,
                    _ if pos + pending == data.len() => BZ_FINISH,
                    _ => BZ_RUN,
                };
            }
            let olen = r.below(3_000) + 1;
            let (mut ob, mut cb) = (vec![0u8; olen], vec![0u8; olen]);
            let inp = &data[pos..pos + pending];
            let so = o.compress(inp, &mut ob, action);
            let sc = c.run(inp, &mut cb, action);
            assert_eq!(so, sc, "corpus {i} call {calls}");
            assert!(
                ob[..so.produced] == cb[..sc.produced],
                "corpus {i} call {calls}"
            );
            assert_eq!((o.total_in(), o.total_out()), c.totals());
            pos += so.consumed;
            pending -= so.consumed;
            calls += 1;
            match so.status {
                bz::BZ_STREAM_END => break,
                // A flush is done; a finish or run goes on.
                bz::BZ_RUN_OK => action = BZ_RUN,
                bz::BZ_FLUSH_OK | bz::BZ_FINISH_OK => {}
                s => panic!("status {s}"),
            }
            assert!(calls < 1_000_000);
        }
        // Calls after the end are sequence errors in both.
        let mut ob = [0u8; 10];
        let mut cb = [0u8; 10];
        assert_eq!(
            o.compress(b"x", &mut ob, BZ_RUN),
            c.run(b"x", &mut cb, BZ_RUN)
        );
    }
}

/// Runs a stream through both decompressors in random pieces.
fn compare_decompress(stream: &[u8], small: bool, r: &mut Rng, what: &str) {
    let mut o = BzStream::decompress_init(small, true).unwrap();
    let mut c = C::decompress_init(small);
    let mut pos = 0;
    let mut calls = 0;
    loop {
        let n = r.below(5_000).min(stream.len() - pos);
        let olen = r.below(20_000);
        let (mut ob, mut cb) = (vec![0u8; olen], vec![0u8; olen]);
        let inp = &stream[pos..pos + n];
        let so = o.decompress(inp, &mut ob);
        let sc = c.run(inp, &mut cb, 0);
        assert_eq!(so, sc, "{what} small {small} call {calls}");
        assert!(
            ob[..so.produced] == cb[..sc.produced],
            "{what} call {calls}"
        );
        assert_eq!(
            (o.total_in(), o.total_out()),
            c.totals(),
            "{what} call {calls}"
        );
        pos += so.consumed;
        calls += 1;
        if so.status != BZ_OK {
            // One more call after the end or an error.
            let so = o.decompress(&stream[pos..], &mut ob);
            let sc = c.run(&stream[pos..], &mut cb, 0);
            assert_eq!(so, sc, "{what}: the call after status {}", sc.status);
            break;
        }
        if pos == stream.len() && so.produced == 0 && olen > 0 {
            break;
        }
        assert!(calls < 1_000_000);
    }
}

#[test]
fn decompress_matches_libbz2() {
    let mut r = Rng(11);
    for (i, data) in corpora().iter().enumerate() {
        let block = [9, 1, 4][i % 3];
        let stream = compress_both(data, block, 0);
        for small in [false, true] {
            compare_decompress(&stream, small, &mut r, &format!("corpus {i}"));
        }
        // Two streams back to back: the second is left unread.
        let mut two = stream.clone();
        two.extend_from_slice(&stream);
        compare_decompress(&two, false, &mut r, &format!("corpus {i} twice"));
    }
}

#[test]
fn decompress_corrupt_input_matches_libbz2() {
    let mut r = Rng(23);
    let corp = corpora();
    for (i, data) in corp
        .iter()
        .enumerate()
        .filter(|(i, _)| [2, 3, 5, 6, 7, 9].contains(i))
    {
        let stream = compress_both(data, [1, 9][i % 2], 0);
        for k in 0..40 {
            let mut bad = stream.clone();
            match k % 4 {
                // One flipped bit.
                0 | 1 => {
                    let at = 4 + r.below(bad.len() - 4);
                    bad[at] ^= 1 << r.below(8);
                }
                // A random byte.
                2 => {
                    let at = r.below(bad.len());
                    bad[at] = r.next() as u8;
                }
                // Truncated.
                _ => bad.truncate(r.below(bad.len())),
            }
            let small = k % 3 == 0;
            compare_decompress(&bad, small, &mut r, &format!("corpus {i} corruption {k}"));
        }
        // The randomised bit (just after the block CRC) set: the block is
        // de-randomised, which breaks its CRC.
        let mut rand = stream.clone();
        rand[14] |= 0x80;
        for small in [false, true] {
            compare_decompress(&rand, small, &mut r, &format!("corpus {i} randomised"));
        }
    }
    // Garbage and bad headers.
    for g in [
        &b"BZh0"[..],
        b"BZhA",
        b"BZx9",
        b"BZh91AY&SX",
        b"BZh9\x17\x72\x45\x38\x50\x90\x00\x00\x00\x01",
        b"BZh9\x17\x72\x45\x38\x50\x90\x00\x00\x00\x00",
        b"BZh9\x17\x72\x45\x38\x50\x91",
    ] {
        for small in [false, true] {
            compare_decompress(g, small, &mut r, &format!("{g:?}"));
        }
    }
    let _ = BZ_STREAM_END;
}
