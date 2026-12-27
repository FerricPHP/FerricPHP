// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Oracle tests: the Rust port against the system zlib (through
//! `libz-sys`, a dev-dependency only), call by call. Every `deflate()` and
//! `inflate()` call must return the same code, consume and produce the
//! same number of bytes, write the same bytes and set the same message.

#![allow(
    unsafe_code,
    clippy::unnecessary_box_returns,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap
)]

use std::ffi::{c_int, c_uint, CStr};
use std::ptr;

use libz_sys as z;

use super::{Step, ZStream};

extern "C" fn zalloc(_o: z::voidpf, items: z::uInt, size: z::uInt) -> z::voidpf {
    // SAFETY: calloc has no preconditions.
    unsafe { libc::calloc(items as usize, size as usize) }
}

extern "C" fn zfree(_o: z::voidpf, p: z::voidpf) {
    // SAFETY: p came from zalloc.
    unsafe { libc::free(p) }
}

struct C {
    s: Box<z::z_stream>,
    inflate: bool,
}

fn fresh() -> Box<z::z_stream> {
    Box::new(z::z_stream {
        next_in: ptr::null_mut(),
        avail_in: 0,
        total_in: 0,
        next_out: ptr::null_mut(),
        avail_out: 0,
        total_out: 0,
        msg: ptr::null_mut(),
        state: ptr::null_mut(),
        zalloc,
        zfree,
        opaque: ptr::null_mut(),
        data_type: 0,
        adler: 0,
        reserved: 0,
    })
}

fn size() -> c_int {
    c_int::try_from(std::mem::size_of::<z::z_stream>()).unwrap()
}

impl C {
    fn deflate_init(level: i32, wbits: i32, mem: i32, strategy: i32) -> Result<C, i32> {
        let mut s = fresh();
        // SAFETY: s is a boxed, initialised z_stream.
        let r = unsafe {
            z::deflateInit2_(
                &raw mut *s,
                level,
                8,
                wbits,
                mem,
                strategy,
                z::zlibVersion(),
                size(),
            )
        };
        if r == 0 {
            Ok(C { s, inflate: false })
        } else {
            Err(r)
        }
    }

    fn inflate_init(wbits: i32) -> Result<C, i32> {
        let mut s = fresh();
        // SAFETY: as above.
        let r = unsafe { z::inflateInit2_(&raw mut *s, wbits, z::zlibVersion(), size()) };
        if r == 0 {
            Ok(C { s, inflate: true })
        } else {
            Err(r)
        }
    }

    fn run(&mut self, input: &[u8], output: &mut [u8], flush: i32) -> Step {
        let ai = c_uint::try_from(input.len()).unwrap();
        let ao = c_uint::try_from(output.len()).unwrap();
        self.s.next_in = input.as_ptr().cast_mut();
        self.s.avail_in = ai;
        self.s.next_out = output.as_mut_ptr();
        self.s.avail_out = ao;
        // SAFETY: buffers are valid for the call.
        let status = unsafe {
            if self.inflate {
                z::inflate(&raw mut *self.s, flush)
            } else {
                z::deflate(&raw mut *self.s, flush)
            }
        };
        let st = Step {
            status,
            consumed: (ai - self.s.avail_in) as usize,
            produced: (ao - self.s.avail_out) as usize,
        };
        self.s.next_in = ptr::null_mut();
        self.s.next_out = ptr::null_mut();
        self.s.avail_in = 0;
        self.s.avail_out = 0;
        st
    }

    fn params(&mut self, level: i32, strategy: i32) -> i32 {
        let mut scratch = [0u8; 0];
        self.s.next_out = scratch.as_mut_ptr();
        self.s.avail_out = 0;
        // SAFETY: initialised stream; next_out valid for 0 bytes.
        let r = unsafe { z::deflateParams(&raw mut *self.s, level, strategy) };
        self.s.next_out = ptr::null_mut();
        r
    }

    fn set_dictionary(&mut self, d: &[u8]) -> i32 {
        let n = c_uint::try_from(d.len()).unwrap();
        // SAFETY: initialised stream; d valid for n bytes.
        unsafe {
            if self.inflate {
                z::inflateSetDictionary(&raw mut *self.s, d.as_ptr(), n)
            } else {
                z::deflateSetDictionary(&raw mut *self.s, d.as_ptr(), n)
            }
        }
    }

    fn reset(&mut self) -> i32 {
        // SAFETY: initialised stream.
        unsafe {
            if self.inflate {
                z::inflateReset(&raw mut *self.s)
            } else {
                z::deflateReset(&raw mut *self.s)
            }
        }
    }

    fn msg(&self) -> Option<String> {
        if self.s.msg.is_null() {
            None
        } else {
            // SAFETY: zlib's messages are static NUL-terminated strings.
            Some(
                unsafe { CStr::from_ptr(self.s.msg) }
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }

    fn end(&mut self) -> i32 {
        // SAFETY: initialised stream, not used afterwards.
        unsafe {
            if self.inflate {
                z::inflateEnd(&raw mut *self.s)
            } else {
                z::deflateEnd(&raw mut *self.s)
            }
        }
    }
}

impl Drop for C {
    fn drop(&mut self) {
        self.end();
    }
}

/// xorshift, so the tests are reproducible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    #[allow(clippy::cast_possible_truncation)]
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[allow(clippy::cast_possible_truncation)]
fn corpora() -> Vec<Vec<u8>> {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let mut v = vec![Vec::new(), b"a".to_vec(), b"hello world".to_vec()];
    let mut text = Vec::new();
    let words = [
        "lorem ",
        "ipsum ",
        "dolor ",
        "sit ",
        "amet, ",
        "consectetur ",
        "adipiscing ",
        "elit. ",
        "PHP ",
        "zlib ",
        "deflate\n",
    ];
    while text.len() < 200_000 {
        text.extend_from_slice(words[r.below(words.len())].as_bytes());
    }
    v.push(text);
    v.push((0..100_000).map(|_| r.next() as u8).collect());
    v.push(vec![0u8; 150_000]);
    let mut runs = Vec::new();
    while runs.len() < 120_000 {
        let b = r.next() as u8 & 3;
        let n = r.below(300) + 1;
        runs.extend(std::iter::repeat_n(b, n));
    }
    v.push(runs);
    // Low-entropy binary with long-range repeats.
    let block: Vec<u8> = (0..5000).map(|_| (r.next() & 0x0f) as u8).collect();
    let mut rep = Vec::new();
    for i in 0..60 {
        rep.extend_from_slice(&block[i % 7..]);
    }
    v.push(rep);
    v
}

fn compare_deflate(
    data: &[u8],
    level: i32,
    wbits: i32,
    mem: i32,
    strategy: i32,
    r: &mut Rng,
    chunked: bool,
) {
    let ours = ZStream::deflate_init(level, wbits, mem, strategy);
    let theirs = C::deflate_init(level, wbits, mem, strategy);
    match (ours, theirs) {
        (Err(a), Err(b)) => {
            assert_eq!(a, b);
        }
        (Ok(mut o), Ok(mut c)) => {
            let mut pos = 0;
            let mut calls = 0;
            loop {
                let (n, olen, flush) = if chunked {
                    let n = r.below(9000).min(data.len() - pos);
                    let olen = r.below(3000);
                    let flush = if pos + n == data.len() && r.below(3) == 0 {
                        4
                    } else {
                        [0, 0, 0, 1, 2, 3, 5][r.below(7)]
                    };
                    (n, olen, flush)
                } else {
                    (data.len() - pos, data.len() + data.len() / 8 + 100, 4)
                };
                let inp = &data[pos..pos + n];
                let mut ob = vec![0u8; olen];
                let mut cb = vec![0u8; olen];
                let so = o.deflate(inp, &mut ob, flush);
                let sc = c.run(inp, &mut cb, flush);
                assert_eq!(
                    so, sc,
                    "call {calls} level {level} wbits {wbits} mem {mem} strategy {strategy} flush {flush} len {}",
                    data.len()
                );
                assert_eq!(
                    ob[..so.produced],
                    cb[..sc.produced],
                    "call {calls} level {level} wbits {wbits} mem {mem} strategy {strategy}"
                );
                assert_eq!(o.msg(), c.msg());
                pos += so.consumed;
                calls += 1;
                if chunked && r.below(40) == 0 {
                    let (nl, ns) = (r.below(11) as i32 - 1, r.below(5) as i32);
                    assert_eq!(o.deflate_params(nl, ns), c.params(nl, ns), "params");
                }
                if so.status == 1 {
                    break;
                }
                if chunked && pos == data.len() {
                    // Finish with output space to spare.
                    loop {
                        let mut ob = vec![0u8; 4096];
                        let mut cb = vec![0u8; 4096];
                        let so = o.deflate(&[], &mut ob, 4);
                        let sc = c.run(&[], &mut cb, 4);
                        assert_eq!(so, sc);
                        assert_eq!(ob[..so.produced], cb[..sc.produced]);
                        if so.status != 0 {
                            break;
                        }
                    }
                    break;
                }
                assert!(calls < 1_000_000);
            }
            assert_eq!(o.end(), c.end());
            std::mem::forget(c);
        }
        (a, b) => panic!(
            "init differs: ours {:?} theirs {:?}",
            a.map(|_| ()),
            b.map(|_| ())
        ),
    }
}

#[test]
fn deflate_matches_libz_one_shot() {
    let mut r = Rng(1);
    for data in corpora() {
        for level in -1..=9 {
            for strategy in 0..=4 {
                for &wbits in &[15, -15, 31, 9, -9, 25] {
                    compare_deflate(&data, level, wbits, 8, strategy, &mut r, false);
                }
            }
        }
    }
}

#[test]
fn deflate_matches_libz_parameters() {
    let mut r = Rng(2);
    let data = &corpora()[3][..60_000];
    for level in [0, 1, 4, 6, 9] {
        for mem in [1, 2, 5, 9] {
            for wbits in [8, 10, 12, 14, -8, 24, 16, -16, 0, 7, 32] {
                compare_deflate(data, level, wbits, mem, 0, &mut r, false);
            }
        }
    }
    compare_deflate(data, 10, 15, 8, 0, &mut r, false);
    compare_deflate(data, 6, 15, 0, 0, &mut r, false);
    compare_deflate(data, 6, 15, 8, 5, &mut r, false);
}

#[test]
fn deflate_matches_libz_streaming() {
    let mut r = Rng(3);
    for (i, data) in corpora().into_iter().enumerate() {
        for level in -1..=9 {
            for strategy in [0, 1, 2, 3, 4] {
                let wbits = [15, -15, 31, 10][(i + usize::try_from(level + 1).unwrap()) % 4];
                let mem = [8, 9, 3][i % 3];
                compare_deflate(&data, level, wbits, mem, strategy, &mut r, true);
            }
        }
    }
}

#[test]
fn deflate_dictionary_matches_libz() {
    let data = &corpora()[3];
    for wbits in [15, -15, 31, 9] {
        for dlen in [0, 1, 100, 511, 512, 5000, 40_000] {
            let dict = &data[100_000..100_000 + dlen];
            let mut o = ZStream::deflate_init(6, wbits, 8, 0).unwrap();
            let mut c = C::deflate_init(6, wbits, 8, 0).unwrap();
            assert_eq!(
                o.set_dictionary(dict),
                c.set_dictionary(dict),
                "wbits {wbits} dlen {dlen}"
            );
            assert_eq!(o.adler(), u32::try_from(c.s.adler).unwrap());
            let mut ob = vec![0u8; 100_000];
            let mut cb = vec![0u8; 100_000];
            let so = o.deflate(&data[..50_000], &mut ob, 4);
            let sc = c.run(&data[..50_000], &mut cb, 4);
            assert_eq!(so, sc);
            assert_eq!(ob[..so.produced], cb[..sc.produced]);
            assert_eq!(o.total_in(), c.s.total_in);
            // A dictionary after data is refused.
            assert_eq!(o.set_dictionary(dict), c.set_dictionary(dict));
            assert_eq!(o.reset(), c.reset());
        }
    }
}

fn compare_inflate(stream: &[u8], wbits: i32, r: &mut Rng, dict: Option<&[u8]>, flush: i32) {
    let mut o = ZStream::inflate_init(wbits).unwrap();
    let mut c = C::inflate_init(wbits).unwrap();
    let mut pos = 0;
    let mut calls = 0;
    loop {
        let n = r.below(3000).min(stream.len() - pos);
        let olen = r.below(5000);
        let mut ob = vec![0u8; olen];
        let mut cb = vec![0u8; olen];
        let inp = &stream[pos..pos + n];
        let so = o.inflate(inp, &mut ob, flush);
        let sc = c.run(inp, &mut cb, flush);
        assert_eq!(so, sc, "call {calls} wbits {wbits}");
        assert_eq!(ob[..so.produced], cb[..sc.produced], "call {calls}");
        assert_eq!(o.msg(), c.msg(), "call {calls}");
        assert_eq!(o.total_in(), c.s.total_in);
        assert_eq!(o.total_out(), c.s.total_out);
        assert_eq!(o.adler(), u32::try_from(c.s.adler).unwrap());
        pos += so.consumed;
        calls += 1;
        if so.status == 2 {
            if let Some(d) = dict {
                assert_eq!(o.set_dictionary(b"nope"), c.set_dictionary(b"nope"));
                assert_eq!(o.set_dictionary(d), c.set_dictionary(d));
                continue;
            }
            break;
        }
        if so.status == 1 || so.status < 0 && so.status != -5 {
            break;
        }
        if pos == stream.len() && so.produced == 0 && so.consumed == 0 && calls > 3 {
            break;
        }
        assert!(calls < 1_000_000);
    }
    std::mem::forget(c);
}

#[test]
fn inflate_matches_libz() {
    let mut r = Rng(4);
    for data in corpora() {
        for (level, strategy) in [(6, 0), (1, 0), (9, 1), (0, 0), (6, 2), (6, 3), (6, 4)] {
            for (wbits, iwbits) in [(15, 15), (31, 31), (31, 47), (15, 47), (-15, -15), (9, 0)] {
                let mut d = C::deflate_init(level, wbits, 8, strategy).unwrap();
                let mut out = vec![0u8; data.len() + data.len() / 8 + 100];
                let st = d.run(&data, &mut out, 4);
                out.truncate(st.produced);
                for flush in [0, 2, 4, 5] {
                    compare_inflate(&out, iwbits, &mut r, None, flush);
                }
                // Corrupted copies: flipped bits, truncation, garbage.
                for _ in 0..12 {
                    let mut bad = out.clone();
                    if bad.is_empty() {
                        break;
                    }
                    for _ in 0..=r.below(3) {
                        let i = r.below(bad.len());
                        bad[i] ^= 1 << r.below(8);
                    }
                    if r.below(3) == 0 {
                        let keep = r.below(bad.len());
                        bad.truncate(keep);
                    }
                    let fl = [0, 4][r.below(2)];
                    compare_inflate(&bad, iwbits, &mut r, None, fl);
                }
            }
        }
    }
    for garbage in [
        &b"abc"[..],
        b"\x1f\x8b\x08\xff",
        b"\x78\x9c",
        b"\x78\xdaxyz",
        b"\x08\x1d",
    ] {
        for wbits in [15, 31, 47, -15, 9] {
            compare_inflate(garbage, wbits, &mut r, None, 0);
        }
    }
}

#[test]
fn inflate_gzip_header_fields_match_libz() {
    let mut r = Rng(5);
    // FTEXT|FHCRC|FEXTRA|FNAME|FCOMMENT, then a deflated body and trailer.
    let body = b"gzip header fields";
    let mut d = C::deflate_init(6, -15, 8, 0).unwrap();
    let mut raw = vec![0u8; 100];
    let st = d.run(body, &mut raw, 4);
    raw.truncate(st.produced);
    let mut h = vec![
        0x1f, 0x8b, 8, 0x1f, 1, 2, 3, 4, 0, 3, 5, 0, b'x', b'y', b'z', b'w', b'v',
    ];
    h.extend_from_slice(b"name\0comment\0");
    let hcrc = super::crc32(0, &h) & 0xffff;
    h.extend_from_slice(&u16::try_from(hcrc).unwrap().to_le_bytes());
    h.extend_from_slice(&raw);
    h.extend_from_slice(&super::crc32(0, body).to_le_bytes());
    h.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
    for wbits in [31, 47, 15] {
        compare_inflate(&h, wbits, &mut r, None, 0);
        let mut bad = h.clone();
        bad[17] ^= 1; // header crc mismatch
        compare_inflate(&bad, wbits, &mut r, None, 0);
        let mut bad = h.clone();
        bad[3] |= 0x20; // reserved flag
        compare_inflate(&bad, wbits, &mut r, None, 0);
    }
}

#[test]
fn inflate_dictionary_matches_libz() {
    let mut r = Rng(6);
    let data = &corpora()[3];
    let dict = &data[150_000..160_000];
    let mut d = C::deflate_init(6, 15, 8, 0).unwrap();
    assert_eq!(d.set_dictionary(dict), 0);
    let mut out = vec![0u8; 60_000];
    let st = d.run(&data[..50_000], &mut out, 4);
    out.truncate(st.produced);
    compare_inflate(&out, 15, &mut r, Some(dict), 0);
    compare_inflate(&out, 15, &mut r, None, 0);
    // Raw inflate takes a dictionary up front.
    let mut d = C::deflate_init(6, -15, 8, 0).unwrap();
    assert_eq!(d.set_dictionary(dict), 0);
    let mut out = vec![0u8; 60_000];
    let st = d.run(&data[..50_000], &mut out, 4);
    out.truncate(st.produced);
    let mut o = ZStream::inflate_init(-15).unwrap();
    let mut c = C::inflate_init(-15).unwrap();
    assert_eq!(o.set_dictionary(dict), c.set_dictionary(dict));
    let mut ob = vec![0u8; 60_000];
    let mut cb = vec![0u8; 60_000];
    let so = o.inflate(&out, &mut ob, 0);
    let sc = c.run(&out, &mut cb, 0);
    assert_eq!(so, sc);
    assert_eq!(ob[..so.produced], cb[..sc.produced]);
}

#[test]
fn checksums_match_libz() {
    let data = &corpora()[4];
    for len in [0, 1, 7, 8, 9, 5551, 5552, 5553, 65_536, 100_000] {
        let d = &data[..len];
        let n = c_uint::try_from(len).unwrap();
        // SAFETY: d is valid for n bytes.
        let (cc, ca) = unsafe { (z::crc32(0, d.as_ptr(), n), z::adler32(1, d.as_ptr(), n)) };
        assert_eq!(u64::from(super::crc32(0, d)), cc);
        assert_eq!(u64::from(super::adler32(1, d)), ca);
    }
}
