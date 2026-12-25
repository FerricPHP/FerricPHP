// Derived from libsodium 1.0.18 src/libsodium/crypto_pwhash/argon2/argon2.c, argon2-core.c,
//   argon2-core.h, argon2-encoding.c, argon2-fill-block-ref.c, blamka-round-ref.h,
//   blake2b-long.c, pwhash_argon2i.c and pwhash_argon2id.c, and crypto_pwhash/crypto_pwhash.c
//   Argon2 source code package, Copyright 2015 Daniel Dinu, Dmitry Khovratovich,
//   Jean-Philippe Aumasson and Samuel Neves (CC0-1.0)
//   Copyright (c) 2013-2019 Frank Denis <j at pureftpd dot org>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: ISC AND CC0-1.0
//! Argon2i and Argon2id v1.3 (`crypto_pwhash`), the `$argon2i$`/
//! `$argon2id$` string encoding, verification and `needs_rehash`.
//!
//! The work memory is allocated outside PHP's `memory_limit`, as
//! libsodium's `mmap()` is.
//!
//! The block function is chosen at run time, as libsodium's
//! `argon2_pick_best_implementation()` chooses `fill_segment`: the AVX2
//! kernel, else the SSSE3 one (libsodium's AVX-512F kernel, ahead of
//! both, is left out), else the portable `fill_segment_ref()`.  All give
//! the same bytes.

use super::{blake2b, utils};

#[cfg(target_arch = "x86_64")]
mod avx2;
#[cfg(target_arch = "x86_64")]
mod ssse3;

const SYNC_POINTS: u32 = 4;
const QWORDS_IN_BLOCK: usize = 128;
const BLOCK_SIZE: usize = 1024;
const ADDRESSES_IN_BLOCK: u32 = 128;
const PREHASH_DIGEST_LENGTH: usize = 64;
const PREHASH_SEED_LENGTH: usize = 72;
const VERSION_NUMBER: u32 = 0x13;
const MAX_LANES: u32 = 0xFF_FFFF;

pub const ALG_ARGON2I13: i32 = 1;
pub const ALG_ARGON2ID13: i32 = 2;
pub const STRBYTES: usize = 128;
pub const SALTBYTES: usize = 16;
const STR_HASHBYTES: usize = 32;
const MEMLIMIT_MIN: u64 = 8192;
const MEMLIMIT_MAX: u64 = 4_398_046_510_080;
const OPSLIMIT_MAX: u64 = 0xFFFF_FFFF;
const PASSWD_MAX: u64 = 0xFFFF_FFFF;
const BYTES_MIN: u64 = 16;
const BYTES_MAX: u64 = 0xFFFF_FFFF;

/// `argon2_type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    I = 1,
    Id = 2,
}

impl Type {
    fn opslimit_min(self) -> u64 {
        match self {
            Type::I => 3,
            Type::Id => 1,
        }
    }

    fn prefix(self) -> &'static [u8] {
        match self {
            Type::I => b"$argon2i$",
            Type::Id => b"$argon2id$",
        }
    }
}

/// The `ARGON2_*` error codes the PHP-visible paths can tell apart.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Any failure (libsodium returns -1).
    Fail,
    /// `ARGON2_VERIFY_MISMATCH`.
    Mismatch,
}

/// `block`: 1 KiB as 128 words.
type Block = [u64; QWORDS_IN_BLOCK];

/// `init_block_value(b, 0)`.
const ZERO_BLOCK: Block = [0; QWORDS_IN_BLOCK];

/// `xor_block()`.
fn xor_block(dst: &mut Block, src: &Block) {
    for (a, b) in dst.iter_mut().zip(src) {
        *a ^= b;
    }
}

/// `load_block()`: a block from its little-endian bytes.
fn block_from_bytes(bytes: &[u8; BLOCK_SIZE]) -> Block {
    let mut b = ZERO_BLOCK;
    let (words, _) = bytes.as_chunks::<8>();
    for (w, q) in b.iter_mut().zip(words) {
        *w = u64::from_le_bytes(*q);
    }
    b
}

/// `store_block()`: a block's little-endian bytes.
fn block_to_bytes(b: &Block) -> [u8; BLOCK_SIZE] {
    let mut out = [0u8; BLOCK_SIZE];
    let (words, _) = out.as_chunks_mut::<8>();
    for (q, w) in words.iter_mut().zip(b) {
        *q = w.to_le_bytes();
    }
    out
}

/// `fBlaMka()`.
fn fblamka(x: u64, y: u64) -> u64 {
    let xy = (x & 0xFFFF_FFFF) * (y & 0xFFFF_FFFF);
    x.wrapping_add(y).wrapping_add(xy.wrapping_mul(2))
}

/// `BLAKE2_ROUND_NOMSG()` over the 16 words of `v` at `idx`.
fn blake2_round_nomsg(v: &mut [u64; QWORDS_IN_BLOCK], idx: [usize; 16]) {
    let mut g = |a: usize, b: usize, c: usize, d: usize| {
        let (a, b, c, d) = (idx[a], idx[b], idx[c], idx[d]);
        v[a] = fblamka(v[a], v[b]);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = fblamka(v[c], v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = fblamka(v[a], v[b]);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = fblamka(v[c], v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    };
    g(0, 4, 8, 12);
    g(1, 5, 9, 13);
    g(2, 6, 10, 14);
    g(3, 7, 11, 15);
    g(0, 5, 10, 15);
    g(1, 6, 11, 12);
    g(2, 7, 8, 13);
    g(3, 4, 9, 14);
}

/// `fill_block()` (and `fill_block_with_xor()` when `with_xor`) of
/// argon2-fill-block-ref.c, with the previous block kept in `state` as
/// the SIMD kernels keep it: next = P(prev ^ ref) ^ prev ^ ref (^ next),
/// which then becomes the state.
fn fill_block_ref(state: &mut Block, reference: &Block, next: &mut Block, with_xor: bool) {
    let mut r = *reference;
    xor_block(&mut r, state);
    let mut tmp = r;
    if with_xor {
        xor_block(&mut tmp, next);
    }
    for i in 0..8 {
        let b = 16 * i;
        blake2_round_nomsg(&mut r, core::array::from_fn(|k| b + k));
    }
    for i in 0..8 {
        let b = 2 * i;
        blake2_round_nomsg(
            &mut r,
            [
                b,
                b + 1,
                b + 16,
                b + 17,
                b + 32,
                b + 33,
                b + 48,
                b + 49,
                b + 64,
                b + 65,
                b + 80,
                b + 81,
                b + 96,
                b + 97,
                b + 112,
                b + 113,
            ],
        );
    }
    xor_block(&mut tmp, &r);
    *next = tmp;
    *state = tmp;
}

/// `blake2b_long()`: the variable-length hash H'.
fn blake2b_long(out: &mut [u8], input: &[u8]) {
    let outlen_bytes = (out.len() as u32).to_le_bytes();
    if out.len() <= blake2b::OUTBYTES {
        let mut st = blake2b::State::new(out.len(), &[], None, None);
        st.update(&outlen_bytes);
        st.update(input);
        st.finalize(out);
        return;
    }
    let mut out_buffer = [0u8; 64];
    let mut st = blake2b::State::new(64, &[], None, None);
    st.update(&outlen_bytes);
    st.update(input);
    st.finalize(&mut out_buffer);
    out[..32].copy_from_slice(&out_buffer[..32]);
    let mut pos = 32;
    let mut toproduce = out.len() - 32;
    while toproduce > 64 {
        let in_buffer = out_buffer;
        blake2b::hash(&mut out_buffer, &in_buffer, &[], None, None);
        out[pos..pos + 32].copy_from_slice(&out_buffer[..32]);
        pos += 32;
        toproduce -= 32;
    }
    let in_buffer = out_buffer;
    blake2b::hash(&mut out[pos..pos + toproduce], &in_buffer, &[], None, None);
}

/// `argon2_context` as far as libsodium's callers fill it.
struct Context<'a> {
    pwd: &'a [u8],
    salt: &'a [u8],
    outlen: u32,
    m_cost: u32,
    t_cost: u32,
    lanes: u32,
}

/// `validate_inputs()` (no secret, no associated data).
fn validate_inputs(ctx: &Context) -> bool {
    !(ctx.outlen < 16
        || ctx.salt.len() < 8
        || u32::try_from(ctx.salt.len()).is_err()
        || u32::try_from(ctx.pwd.len()).is_err()
        || ctx.m_cost < 2 * SYNC_POINTS
        || u64::from(ctx.m_cost) < 8 * u64::from(ctx.lanes)
        || ctx.t_cost < 1
        || ctx.lanes < 1
        || ctx.lanes > MAX_LANES)
}

struct Instance {
    /// The blocks, as words: a `Vec<u64>` is allocated zeroed by the
    /// allocator, which a vector of blocks is not.
    memory: Vec<u64>,
    passes: u32,
    memory_blocks: u32,
    segment_length: u32,
    lane_length: u32,
    lanes: u32,
    ty: Type,
}

impl Instance {
    fn blocks(&self) -> &[Block] {
        self.memory.as_chunks().0
    }

    fn blocks_mut(&mut self) -> &mut [Block] {
        self.memory.as_chunks_mut().0
    }
}

/// `initial_hash()`: H0.
fn initial_hash(ctx: &Context, ty: Type) -> [u8; PREHASH_SEED_LENGTH] {
    let mut st = blake2b::State::new(PREHASH_DIGEST_LENGTH, &[], None, None);
    for v in [
        ctx.lanes,
        ctx.outlen,
        ctx.m_cost,
        ctx.t_cost,
        VERSION_NUMBER,
        ty as u32,
        ctx.pwd.len() as u32,
    ] {
        st.update(&v.to_le_bytes());
    }
    st.update(ctx.pwd);
    st.update(&(ctx.salt.len() as u32).to_le_bytes());
    st.update(ctx.salt);
    st.update(&0u32.to_le_bytes()); // secretlen
    st.update(&0u32.to_le_bytes()); // adlen
    let mut blockhash = [0u8; PREHASH_SEED_LENGTH];
    st.finalize(&mut blockhash[..PREHASH_DIGEST_LENGTH]);
    blockhash
}

/// `index_alpha()`.
fn index_alpha(
    inst: &Instance,
    pass: u32,
    slice: u32,
    index: u32,
    pseudo_rand: u32,
    same_lane: bool,
) -> u32 {
    let reference_area_size: u32 = if pass == 0 {
        if slice == 0 {
            index - 1
        } else if same_lane {
            slice * inst.segment_length + index - 1
        } else {
            (slice * inst.segment_length).wrapping_add(if index == 0 { u32::MAX } else { 0 })
        }
    } else if same_lane {
        inst.lane_length - inst.segment_length + index - 1
    } else {
        (inst.lane_length - inst.segment_length).wrapping_add(if index == 0 { u32::MAX } else { 0 })
    };
    let mut relative_position = u64::from(pseudo_rand);
    relative_position = (relative_position * relative_position) >> 32;
    let relative_position = u64::from(reference_area_size)
        - 1
        - ((u64::from(reference_area_size) * relative_position) >> 32);
    let start_position = if pass != 0 && slice != SYNC_POINTS - 1 {
        (slice + 1) * inst.segment_length
    } else {
        0
    };
    ((u64::from(start_position) + relative_position) % u64::from(inst.lane_length)) as u32
}

/// `argon2_position_t`.
#[derive(Debug, Clone, Copy)]
struct Position {
    pass: u32,
    lane: u32,
    slice: u32,
}

/// A `fill_block()` kernel and its copy of the previous block (the
/// `state` registers of libsodium's SIMD `fill_segment_*()`).
struct Kernel<S, L, F> {
    state: S,
    /// Sets the state to a block.
    load: L,
    /// `fill_block()`/`fill_block_with_xor()`: the next block from the
    /// state and a reference block; it becomes the state.
    fill: F,
}

impl<S, L, F> Kernel<S, L, F>
where
    L: Fn(&mut S, &Block),
    F: Fn(&mut S, &Block, &mut Block, bool),
{
    /// `generate_addresses()`.
    #[inline]
    fn generate_addresses(&mut self, inst: &Instance, pos: Position, out: &mut [u64]) {
        let mut input = ZERO_BLOCK;
        input[0] = u64::from(pos.pass);
        input[1] = u64::from(pos.lane);
        input[2] = u64::from(pos.slice);
        input[3] = u64::from(inst.memory_blocks);
        input[4] = u64::from(inst.passes);
        input[5] = inst.ty as u64;
        let mut address = ZERO_BLOCK;
        for i in 0..inst.segment_length {
            if i % ADDRESSES_IN_BLOCK == 0 {
                input[6] += 1;
                // The two applications of G, each from a zero state.
                let mut tmp = ZERO_BLOCK;
                address = ZERO_BLOCK;
                (self.load)(&mut self.state, &ZERO_BLOCK);
                (self.fill)(&mut self.state, &input, &mut tmp, true);
                (self.load)(&mut self.state, &ZERO_BLOCK);
                (self.fill)(&mut self.state, &tmp, &mut address, true);
            }
            out[i as usize] = address[(i % ADDRESSES_IN_BLOCK) as usize];
        }
    }

    /// `fill_segment_ref()` and the SIMD `fill_segment_*()`.
    #[inline]
    fn fill_segment(&mut self, inst: &mut Instance, pos: Position, pseudo_rands: &mut [u64]) {
        let Position { pass, lane, slice } = pos;
        let data_independent = !(inst.ty == Type::Id && (pass != 0 || slice >= SYNC_POINTS / 2));
        if data_independent {
            self.generate_addresses(inst, pos, pseudo_rands);
        }
        let starting_index = if pass == 0 && slice == 0 { 2 } else { 0 };
        let first_offset = lane * inst.lane_length + slice * inst.segment_length + starting_index;
        let mut prev_offset = if first_offset.is_multiple_of(inst.lane_length) {
            first_offset + inst.lane_length - 1
        } else {
            first_offset - 1
        };
        (self.load)(&mut self.state, &inst.blocks()[prev_offset as usize]);
        for (i, curr_offset) in (starting_index..inst.segment_length).zip(first_offset..) {
            if curr_offset % inst.lane_length == 1 {
                prev_offset = curr_offset - 1;
            }
            let pseudo_rand = if data_independent {
                pseudo_rands[i as usize]
            } else {
                inst.blocks()[prev_offset as usize][0]
            };
            let mut ref_lane = ((pseudo_rand >> 32) % u64::from(inst.lanes)) as u32;
            if pass == 0 && slice == 0 {
                ref_lane = lane;
            }
            let ref_index = index_alpha(
                inst,
                pass,
                slice,
                i,
                (pseudo_rand & 0xFFFF_FFFF) as u32,
                ref_lane == lane,
            );
            let ref_pos = (inst.lane_length * ref_lane + ref_index) as usize;
            let (reference, next) = ref_and_next(inst.blocks_mut(), ref_pos, curr_offset as usize);
            (self.fill)(&mut self.state, reference, next, pass != 0);
            prev_offset += 1;
        }
    }
}

/// The reference block and the block being made: never the same one,
/// since `index_alpha()` leaves the current block out of the reference
/// set.
fn ref_and_next(memory: &mut [Block], r: usize, n: usize) -> (&Block, &mut Block) {
    if r < n {
        let (head, tail) = memory.split_at_mut(n);
        (&head[r], &mut tail[0])
    } else {
        let (head, tail) = memory.split_at_mut(r);
        (&tail[0], &mut head[n])
    }
}

/// `fill_segment()`: the fastest kernel this CPU runs.
fn fill_segment(inst: &mut Instance, pos: Position, pseudo_rands: &mut [u64]) {
    #[cfg(target_arch = "x86_64")]
    if avx2::fill_segment(inst, pos, pseudo_rands) || ssse3::fill_segment(inst, pos, pseudo_rands) {
        return;
    }
    fill_segment_ref(inst, pos, pseudo_rands);
}

/// `fill_segment_ref()`.
fn fill_segment_ref(inst: &mut Instance, pos: Position, pseudo_rands: &mut [u64]) {
    Kernel {
        state: ZERO_BLOCK,
        load: |s: &mut Block, b: &Block| *s = *b,
        fill: fill_block_ref,
    }
    .fill_segment(inst, pos, pseudo_rands);
}

/// `argon2_ctx()`: fills `out` with the tag.
fn argon2_ctx(ctx: &Context, ty: Type, out: &mut [u8]) -> Result<(), Error> {
    argon2_ctx_with(ctx, ty, out, fill_segment)
}

/// [`argon2_ctx`] with a given `fill_segment`.
fn argon2_ctx_with(
    ctx: &Context,
    ty: Type,
    out: &mut [u8],
    fill_segment: fn(&mut Instance, Position, &mut [u64]),
) -> Result<(), Error> {
    if !validate_inputs(ctx) {
        return Err(Error::Fail);
    }
    let mut memory_blocks = ctx.m_cost.max(2 * SYNC_POINTS * ctx.lanes);
    let segment_length = memory_blocks / (ctx.lanes * SYNC_POINTS);
    memory_blocks = segment_length * (ctx.lanes * SYNC_POINTS);
    // A size the system cannot give fails here, with an error, as
    // libsodium's mmap() does; the vector is then allocated zeroed, from
    // fresh pages like mmap()'s, instead of being filled with zeros.
    let Some(words) = (memory_blocks as usize).checked_mul(QWORDS_IN_BLOCK) else {
        return Err(Error::Fail);
    };
    if Vec::<u64>::new().try_reserve_exact(words).is_err() {
        return Err(Error::Fail);
    }
    let memory = vec![0u64; words];
    let mut inst = Instance {
        memory,
        passes: ctx.t_cost,
        memory_blocks,
        segment_length,
        lane_length: segment_length * SYNC_POINTS,
        lanes: ctx.lanes,
        ty,
    };
    let mut blockhash = initial_hash(ctx, ty);
    let mut bytes = [0u8; BLOCK_SIZE];
    for l in 0..inst.lanes {
        for k in 0..2u32 {
            blockhash[PREHASH_DIGEST_LENGTH..PREHASH_DIGEST_LENGTH + 4]
                .copy_from_slice(&k.to_le_bytes());
            blockhash[PREHASH_DIGEST_LENGTH + 4..].copy_from_slice(&l.to_le_bytes());
            blake2b_long(&mut bytes, &blockhash);
            let at = (l * inst.lane_length + k) as usize;
            inst.blocks_mut()[at] = block_from_bytes(&bytes);
        }
    }
    let mut pseudo_rands = vec![0u64; segment_length as usize];
    for pass in 0..inst.passes {
        for slice in 0..SYNC_POINTS {
            for lane in 0..inst.lanes {
                fill_segment(&mut inst, Position { pass, lane, slice }, &mut pseudo_rands);
            }
        }
    }
    let mut blockhash = inst.blocks()[(inst.lane_length - 1) as usize];
    for l in 1..inst.lanes {
        xor_block(
            &mut blockhash,
            &inst.blocks()[(l * inst.lane_length + inst.lane_length - 1) as usize],
        );
    }
    blake2b_long(out, &block_to_bytes(&blockhash));
    Ok(())
}

/// `argon2_hash()` with lanes = threads = `parallelism`.
fn hash_raw(
    t_cost: u32,
    m_cost: u32,
    parallelism: u32,
    pwd: &[u8],
    salt: &[u8],
    out: &mut [u8],
    ty: Type,
) -> Result<(), Error> {
    let Ok(outlen) = u32::try_from(out.len()) else {
        return Err(Error::Fail);
    };
    let ctx = Context {
        pwd,
        salt,
        outlen,
        m_cost,
        t_cost,
        lanes: parallelism,
    };
    // C's argon2 takes its blocks from mmap(), outside the Zend heap: they
    // count neither toward memory_get_usage() nor its peak, and trip
    // neither memory_limit nor the hard ceiling. The uncounted scope
    // leaves the huge memory area out entirely; the scratch scope keeps the
    // small allocations (all freed before it ends) from tripping the limit
    // or raising the peak.
    php_memlimit::scratch(|| php_memlimit::uncounted(|| argon2_ctx(&ctx, ty, out)))
}

/// `encode_string()`.
fn encode_string(ctx: &Context, ty: Type, hash: &[u8]) -> Vec<u8> {
    let mut s = Vec::with_capacity(STRBYTES);
    s.extend_from_slice(match ty {
        Type::Id => b"$argon2id$v=",
        Type::I => b"$argon2i$v=",
    });
    s.extend_from_slice(VERSION_NUMBER.to_string().as_bytes());
    s.extend_from_slice(b"$m=");
    s.extend_from_slice(ctx.m_cost.to_string().as_bytes());
    s.extend_from_slice(b",t=");
    s.extend_from_slice(ctx.t_cost.to_string().as_bytes());
    s.extend_from_slice(b",p=");
    s.extend_from_slice(ctx.lanes.to_string().as_bytes());
    s.push(b'$');
    s.extend_from_slice(&utils::bin2base64(ctx.salt, 3));
    s.push(b'$');
    s.extend_from_slice(&utils::bin2base64(hash, 3));
    s
}

/// The fields `decode_string()` reads.
struct Decoded {
    m_cost: u32,
    t_cost: u32,
    lanes: u32,
    salt: Vec<u8>,
    out: Vec<u8>,
}

/// `decode_decimal()` then the `DECIMAL_U32` range check.
fn decode_decimal_u32(s: &[u8], pos: &mut usize) -> Option<u32> {
    let orig = *pos;
    let mut acc: u64 = 0;
    while let Some(&c) = s.get(*pos) {
        if !c.is_ascii_digit() {
            break;
        }
        acc = acc.checked_mul(10)?.checked_add(u64::from(c - b'0'))?;
        *pos += 1;
    }
    if *pos == orig || (s[orig] == b'0' && *pos != orig + 1) {
        return None;
    }
    u32::try_from(acc).ok()
}

/// `decode_string()`. The password the caller's context carries into
/// `validate_inputs()` only has its length checked against `u32::MAX`,
/// which a PHP string never exceeds there.
fn decode_string(s: &[u8], ty: Type, maxlen: usize) -> Option<Decoded> {
    let mut pos = 0usize;
    let cc = |prefix: &[u8], pos: &mut usize| -> Option<()> {
        s[*pos..].starts_with(prefix).then(|| *pos += prefix.len())
    };
    cc(
        match ty {
            Type::Id => b"$argon2id",
            Type::I => b"$argon2i",
        },
        &mut pos,
    )?;
    cc(b"$v=", &mut pos)?;
    let version = decode_decimal_u32(s, &mut pos)?;
    if version != VERSION_NUMBER {
        return None;
    }
    cc(b"$m=", &mut pos)?;
    let m_cost = decode_decimal_u32(s, &mut pos)?;
    cc(b",t=", &mut pos)?;
    let t_cost = decode_decimal_u32(s, &mut pos)?;
    cc(b",p=", &mut pos)?;
    let lanes = decode_decimal_u32(s, &mut pos)?;
    cc(b"$", &mut pos)?;
    let d = utils::base642bin(maxlen, &s[pos..], None, 3);
    if d.ret != 0 {
        return None;
    }
    let salt = d.bin;
    pos += d.end;
    cc(b"$", &mut pos)?;
    let d = utils::base642bin(maxlen, &s[pos..], None, 3);
    if d.ret != 0 {
        return None;
    }
    let out = d.bin;
    pos += d.end;
    let check = Context {
        pwd: &[],
        salt: &salt,
        outlen: u32::try_from(out.len()).ok()?,
        m_cost,
        t_cost,
        lanes,
    };
    if !validate_inputs(&check) || pos != s.len() {
        return None;
    }
    Some(Decoded {
        m_cost,
        t_cost,
        lanes,
        salt,
        out,
    })
}

fn check_limits(ty: Type, passwdlen: usize, opslimit: u64, memlimit: u64) -> bool {
    let passwdlen = passwdlen as u64;
    !(passwdlen > PASSWD_MAX
        || opslimit > OPSLIMIT_MAX
        || memlimit > MEMLIMIT_MAX
        || opslimit < ty.opslimit_min()
        || memlimit < MEMLIMIT_MIN)
}

/// `crypto_pwhash_argon2{i,id}()`.
pub fn pwhash(
    out: &mut [u8],
    passwd: &[u8],
    salt: &[u8; SALTBYTES],
    opslimit: u64,
    memlimit: u64,
    alg: i32,
) -> Result<(), Error> {
    out.fill(0);
    let ty = match alg {
        ALG_ARGON2I13 => Type::I,
        ALG_ARGON2ID13 => Type::Id,
        _ => return Err(Error::Fail),
    };
    let outlen = out.len() as u64;
    if !(BYTES_MIN..=BYTES_MAX).contains(&outlen)
        || !check_limits(ty, passwd.len(), opslimit, memlimit)
    {
        return Err(Error::Fail);
    }
    hash_raw(
        opslimit as u32,
        (memlimit / 1024) as u32,
        1,
        passwd,
        salt,
        out,
        ty,
    )
}

/// `crypto_pwhash_argon2{i,id}_str()` with the random salt `salt`.
pub fn pwhash_str(
    passwd: &[u8],
    opslimit: u64,
    memlimit: u64,
    alg: i32,
    salt: &[u8; SALTBYTES],
) -> Result<Vec<u8>, Error> {
    let ty = match alg {
        ALG_ARGON2I13 => Type::I,
        _ => Type::Id,
    };
    if !check_limits(ty, passwd.len(), opslimit, memlimit) {
        return Err(Error::Fail);
    }
    let mut hash = [0u8; STR_HASHBYTES];
    let t_cost = opslimit as u32;
    let m_cost = (memlimit / 1024) as u32;
    hash_raw(t_cost, m_cost, 1, passwd, salt, &mut hash, ty)?;
    let ctx = Context {
        pwd: passwd,
        salt,
        outlen: STR_HASHBYTES as u32,
        m_cost,
        t_cost,
        lanes: 1,
    };
    let s = encode_string(&ctx, ty, &hash);
    if s.len() >= STRBYTES {
        return Err(Error::Fail);
    }
    Ok(s)
}

/// The C string of a PHP string: cut at the first NUL.
fn c_str(s: &[u8]) -> &[u8] {
    s.iter().position(|&b| b == 0).map_or(s, |n| &s[..n])
}

/// `crypto_pwhash_str_verify()`.
pub fn pwhash_str_verify(s: &[u8], passwd: &[u8]) -> Result<(), Error> {
    let s = c_str(s);
    let ty = if s.starts_with(Type::Id.prefix()) {
        Type::Id
    } else if s.starts_with(Type::I.prefix()) {
        Type::I
    } else {
        return Err(Error::Fail);
    };
    if passwd.len() as u64 > PASSWD_MAX {
        return Err(Error::Fail);
    }
    // argon2_verify(): salt and tag buffers of strlen(encoded) bytes.
    let d = decode_string(s, ty, s.len()).ok_or(Error::Fail)?;
    let mut out = vec![0u8; d.out.len()];
    let rc = hash_raw(d.t_cost, d.m_cost, d.lanes, passwd, &d.salt, &mut out, ty);
    if rc.is_err() || utils::memcmp(&out, &d.out) != 0 {
        return Err(Error::Mismatch);
    }
    Ok(())
}

/// `crypto_pwhash_str_needs_rehash()`: 0, 1, or -1 for an invalid string.
pub fn pwhash_str_needs_rehash(s: &[u8], opslimit: u64, memlimit: u64) -> i32 {
    let s = c_str(s);
    let ty = if s.starts_with(Type::Id.prefix()) {
        Type::Id
    } else if s.starts_with(Type::I.prefix()) {
        Type::I
    } else {
        return -1;
    };
    let memlimit = memlimit / 1024;
    if opslimit > u64::from(u32::MAX) || memlimit > u64::from(u32::MAX) || s.len() >= STRBYTES {
        return -1;
    }
    match decode_string(s, ty, s.len()) {
        None => -1,
        Some(d) if u64::from(d.t_cost) != opslimit || u64::from(d.m_cost) != memlimit => 1,
        Some(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sodium::utils::{bin2hex, hex2bin};

    /// `n` pseudo-random blocks, from `SplitMix64` seeded with `seed`.
    pub(super) fn random_blocks(seed: u64, n: usize) -> Vec<Block> {
        let mut x = seed;
        let mut next = move || {
            x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = x;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        (0..n).map(|_| core::array::from_fn(|_| next())).collect()
    }

    /// Whole hashes with the `fill_segment` kernel `kernel` against the
    /// portable one, over both types, one to four lanes, one to three
    /// passes and a few memory sizes (the smallest one, where the
    /// reference set of the first slices is tiny, included).
    pub(super) fn segments_match_portable(kernel: fn(&mut Instance, Position, &mut [u64])) {
        for ty in [Type::I, Type::Id] {
            for lanes in [1u32, 2, 3, 4] {
                for t_cost in [1u32, 2, 3] {
                    for m_cost in [8 * lanes, 64, 200] {
                        let ctx = Context {
                            pwd: b"segments",
                            salt: b"somesaltsomesalt",
                            outlen: 40,
                            m_cost,
                            t_cost,
                            lanes,
                        };
                        let (mut want, mut got) = ([0u8; 40], [0u8; 40]);
                        argon2_ctx_with(&ctx, ty, &mut want, fill_segment_ref).unwrap();
                        argon2_ctx_with(&ctx, ty, &mut got, kernel).unwrap();
                        assert_eq!(got, want, "{ty:?} p={lanes} t={t_cost} m={m_cost}");
                    }
                }
            }
        }
    }

    fn unhex(h: &[u8]) -> Vec<u8> {
        hex2bin(h.len(), h, None).bin
    }

    /// libsodium's `test/default/pwhash_argon2id.c` `tv()` vectors 4 and 6
    /// (the salt is the first 16 bytes of the hex given there), through
    /// the dispatched kernel.
    #[test]
    fn libsodium_argon2id_vectors() {
        for (passwd, salt, opslimit, memlimit, want) in [
            (
                &b"4a857e2ee8aa9b6056f2424e84d24a72473378906ee04a46cb05311502d5250b\
                   82ad86b83c8f20a23dbb74f6da60b0b6ecffd67134d45946ac8ebfb3064294bc\
                   097d43ced68642bfb8bbbdd0f50b30118f5e"[..],
                b"39d82eef32010b8b79cc5ba88ed539fb",
                3,
                1_432_947,
                &b"08d8cd330c57e1b4643241d05bb468ba4ee4e932cd0858816be9ef15360b27bb\
                   d06a87130ee92222be267a29b81f5ae8fe8613324cfc4832dc49387fd0602f1c\
                   57b4d0f3855db94fb7e12eb05f9a484aed4a4307abf586cd3d55c809bc081541\
                   e00b682772fb2066504ff935b8ebc551a2083882f874bc0fae68e56848ae34c9\
                   1097c3bf0cca8e75c0797eef3efde3f75e005815018db3cf7c109a812264c4de\
                   69dcb22322dbbcfa447f5b00ecd1b04a7be1569c8e556adb7bba48adf81d"[..],
            ),
            (
                b"b540beb016a5366524d4605156493f9874514a5aa58818cd0c6dfffaa9e90205f17b",
                b"44071f6d181561670bda728d43fb79b4",
                1,
                1_631_659,
                b"7fb72409b0987f8190c3729710e98c3f80c5a8727d425fdcde7f3644d467fe97\
                  3f5b5fee683bd3fce812cb9ae5e9921a2d06c2f1905e4e839692f2b934b682f1\
                  1a2fe2b90482ea5dd234863516dba6f52dc0702d324ec77d860c2e181f84472b\
                  d7104fedce071ffa93c5309494ad51623d214447a7b2b1462dc7d5d55a1f6fd5\
                  b54ce024118d86f0c6489d16545aaa87b6689dad9f2fb47fda9894f8e12b87d9\
                  78b483ccd4cc5fd9595cdc7a818452f915ce2f7df95ec12b1c72e3788d473441\
                  d884f9748eb14703c21b45d82fd667b85f5b2d98c13303b3fe76285531a826b6\
                  fc0fe8e3dddecf",
            ),
        ] {
            let passwd = unhex(passwd);
            let salt: [u8; SALTBYTES] = unhex(salt).try_into().unwrap();
            let mut out = vec![0u8; want.len() / 2];
            pwhash(&mut out, &passwd, &salt, opslimit, memlimit, ALG_ARGON2ID13).unwrap();
            assert_eq!(bin2hex(&out), want);
        }
    }

    /// The strings libsodium's `test/default/pwhash_argon2i.c` and
    /// `pwhash_argon2id.c` `tv3()` verify, two and three lanes included,
    /// through the dispatched kernel.
    #[test]
    fn libsodium_str_verify_vectors() {
        for (passwd, s) in [
            (
                &b""[..],
                &b"$argon2id$v=19$m=4882,t=2,p=1$bA81arsiXysd3WbTRzmEOw$Nm8QBM+7RH1DXo9rvp5cwKEOOOfD2g6JuxlXihoNcpE"[..],
            ),
            (
                b"K3S=KyH#)36_?]LxeR8QNKw6X=gFbxai$C%29V*",
                b"$argon2id$v=19$m=4096,t=1,p=3$PkEgcHJldHR5IGxvbmcgc2FsdA$HUqx5Z1b/ZypnUrvvJ5UC2Q+T6Q1WwASK/Kr9dRbGA0",
            ),
            (
                b"^T5H$JYt39n%K*j:W]!1s?vg!:jGi]Ax?..l7[p0v:1jHTpla9;]bUN;?bWyCbtqg ",
                b"$argon2i$v=19$m=4096,t=3,p=2$X1NhbHQAAAAAAAAAAAAAAA$z/QMiU4lQxGsYNc/+K/bizwsA1P11UG2dj/7+aILJ4I",
            ),
            (
                b"K3S=KyH#)36_?]LxeR8QNKw6X=gFbxai$C%29V*",
                b"$argon2i$v=19$m=4096,t=3,p=1$X1NhbHQAAAAAAAAAAAAAAA$fu2Wsecyt+yPnBvSvYN16oP5ozRmkp0ixJ1YL19V3Uo",
            ),
        ] {
            assert_eq!(pwhash_str_verify(s, passwd), Ok(()), "{}", String::from_utf8_lossy(s));
            assert_eq!(pwhash_str_verify(s, b"wrong"), Err(Error::Mismatch));
        }
    }

    /// 64-byte hashes of "pass phrase" with the salt a0..af; expected
    /// values from PHP 8.5's `sodium_crypto_pwhash()`.
    #[test]
    fn pwhash_matches_c() {
        let salt: [u8; SALTBYTES] = core::array::from_fn(|i| 0xa0 + i as u8);
        for (alg, opslimit, memlimit, want) in [
            (
                ALG_ARGON2I13,
                3,
                1 << 20,
                &b"3474423e9168f1757e13035f035bc7b4862c68ad31a40b619e6c16826d1d0b6d\
                   0b75918c0c6fa3daf9cbe4f89888ca7322a267f14396a9ee94018702af1d002f"[..],
            ),
            (
                ALG_ARGON2ID13,
                2,
                1 << 20,
                b"14f539e9add21e6367e304c5eacc7dd2cea0844de915148d7f4c9e0e21984abe\
                  563ec20c8291cb75aa04368dd84a6bf86b24f2e3893b5a6031a8441048558ed2",
            ),
            (
                ALG_ARGON2ID13,
                1,
                16384,
                b"59ddb902d553bbf8ce85934b76024f45035777a34bc54a0d9e02b253cae51421\
                  920a4ba2cb494a824cdda0f748bcfaa9ae0f7dfc65b971034ac7d01d073b96c9",
            ),
        ] {
            let mut out = [0u8; 64];
            pwhash(&mut out, b"pass phrase", &salt, opslimit, memlimit, alg).unwrap();
            assert_eq!(bin2hex(&out), want, "alg {alg} t={opslimit} m={memlimit}");
        }
    }

    #[test]
    fn portable_segments_match_dispatched() {
        segments_match_portable(fill_segment);
    }

    #[test]
    fn rfc9106_argon2id_parameters_shape() {
        // libsodium's own test vector (test/default/pwhash_argon2id.c, tv 0
        // shortened): the encoding round-trips and verifies.
        let salt = [0x5bu8; SALTBYTES];
        let s = pwhash_str(b"password", 2, 65536, ALG_ARGON2ID13, &salt).unwrap();
        assert!(s.starts_with(b"$argon2id$v=19$m=64,t=2,p=1$"));
        assert_eq!(pwhash_str_verify(&s, b"password"), Ok(()));
        assert_eq!(pwhash_str_verify(&s, b"passwore"), Err(Error::Mismatch));
        assert_eq!(pwhash_str_needs_rehash(&s, 2, 65536), 0);
        assert_eq!(pwhash_str_needs_rehash(&s, 3, 65536), 1);
        assert_eq!(pwhash_str_needs_rehash(b"$argon2id$v=19$m=x", 2, 65536), -1);
    }

    #[test]
    fn argon2i_known_answer() {
        // The reference implementation's test.c: argon2i v=0x13, t=2,
        // m=2^16 KiB, p=1, "password"/"somesalt".
        let mut out = [0u8; 32];
        let ctx_pwd = b"password";
        hash_raw(2, 1 << 16, 1, ctx_pwd, b"somesalt", &mut out, Type::I).unwrap();
        assert_eq!(
            bin2hex(&out),
            b"c1628832147d9720c5bd1cfd61367078729f6dfb6f8fea9ff98158e0d7816ed0"
        );
    }

    /// The fixed workload for instruction counts (`perf stat -e
    /// instructions:u` on the release test binary, run with `--ignored
    /// --exact sodium::argon2::tests::workload_argon2id_t3_m64mib`): one
    /// Argon2id with opslimit 3 and memlimit 64 MiB.  Expected value from
    /// PHP 8.5's `sodium_crypto_pwhash()`.
    #[test]
    #[ignore = "performance workload"]
    fn workload_argon2id_t3_m64mib() {
        let salt: [u8; SALTBYTES] = core::array::from_fn(|i| i as u8);
        let mut out = [0u8; 32];
        pwhash(&mut out, b"password", &salt, 3, 64 << 20, ALG_ARGON2ID13).unwrap();
        assert_eq!(
            bin2hex(&out),
            b"def6fd068289b9a0cf1114f8e978a2c4dab6faef377d895b9c2d59fc93fc5653"
        );
    }
}
