// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! One-shot compression: `zlib_encode()`, `gzdeflate()`, `gzencode()`,
//! `gzcompress()` and their decoding counterparts (`php_zlib_encode()`,
//! `php_zlib_decode()`, `php_zlib_inflate_rounds()`).
//!
//! The `*_zstr` functions write into the block of the string they return
//! (`OutBuf`); the ones without the suffix copy it to a `Vec<u8>`, for
//! callers outside the VM.
//!
//! Each thread keeps one deflate and one inflate state for the next call
//! (`with_deflate()`, `with_inflate()`). C allocates and frees them on the
//! Zend heap in each call, so they are left out of `memory_get_usage()`, as
//! they are there once the function has returned. A deflate state is large
//! (`DEFLATE_STATE_SIZE`): a call fails where C's allocation of it would
//! exceed `memory_limit`.

use std::cell::Cell;
use std::mem::MaybeUninit;

use php_runtime::string::{INLINE_MAX, INLINE_SHORT};
use php_runtime::ZStr;

use crate::constants::{
    z_error, MAX_MEM_LEVEL, ZLIB_ENCODING_ANY, ZLIB_ENCODING_DEFLATE, ZLIB_ENCODING_GZIP,
    ZLIB_ENCODING_RAW,
};
use crate::error::{arg_value_error, Error, Result};
use crate::zlib::{
    DeflateState, InflateState, Step, Z_BUF_ERROR, Z_DATA_ERROR, Z_DEFLATED, Z_FINISH, Z_MEM_ERROR,
    Z_NO_FLUSH, Z_OK, Z_STREAM_END,
};

/// `_ZSTR_HEADER_SIZE`: a `zend_string`'s bytes start after it.
const ZSTR_HEADER: usize = 24;

/// `ZEND_MM_MAX_LARGE_SIZE`: a bigger block is a mapping of its own, which
/// grows in place when it can.
const MAX_LARGE_SIZE: usize = CHUNK_SIZE - 4096;

/// `ZEND_MM_CHUNK_SIZE`: what the heap grows by.
const CHUNK_SIZE: usize = 2 << 20;

/// What `deflateInit2()` allocates for a 32K window and `MAX_MEM_LEVEL`, in
/// whole pages as `zend_mm` counts them: the state, the window, `prev`,
/// `head` and the pending buffer.
const DEFLATE_STATE_SIZE: usize = 8192 + 65536 + 65536 + 131_072 + 131_072;

/// `_ZSTR_STRUCT_SIZE(len)`, in 8-byte words.
fn zstr_words(len: usize) -> usize {
    (ZSTR_HEADER + len + 1).div_ceil(8)
}

/// A `zend_string` under construction: its block, with room for the header,
/// and the number of bytes written after it. Nothing is zeroed first.
///
/// `words` is as long as the header and the written bytes need, so those
/// words are initialized and move along when the block grows.
struct OutBuf {
    words: Vec<u64>,
    len: usize,
}

impl OutBuf {
    fn new() -> Self {
        OutBuf {
            words: Vec::new(),
            len: 0,
        }
    }

    /// Room for a string of `total` bytes, through a fallible allocation
    /// (`zend_string_falloc()`): `false` when it would exceed
    /// `memory_limit`. The violation stays recorded (see
    /// [`fallible_resize`]).
    fn reserve(&mut self, total: usize) -> bool {
        let words = zstr_words(total);
        if words <= self.words.capacity() {
            return true;
        }
        let more = words - self.words.len();
        if php_memlimit::fallible(|| self.words.try_reserve_exact(more)).is_err() {
            return false;
        }
        if self.words.is_empty() {
            self.words.resize(ZSTR_HEADER / 8, 0);
        }
        true
    }

    /// [`reserve`](Self::reserve) for a buffer that grows by an eighth at a
    /// time: a block that `zend_mm` cannot grow in place is doubled, if
    /// there is memory to spare. Nearer the limit, and for huge blocks, the
    /// sizes are C's, and so is the size a refusal names.
    fn reserve_more(&mut self, total: usize) -> bool {
        let doubled = self.words.capacity() * 16;
        if zstr_words(total) > self.words.capacity()
            && ZSTR_HEADER + total < doubled
            && doubled <= MAX_LARGE_SIZE
            && php_memlimit::would_fit(doubled)
        {
            return self.reserve(doubled - ZSTR_HEADER - 1);
        }
        self.reserve(total)
    }

    /// Runs `f` on the free room up to byte `end` of the string, and takes
    /// the bytes it produced.
    ///
    /// # Safety
    /// `f` initializes the first `produced` bytes of its argument.
    unsafe fn fill(&mut self, end: usize, f: impl FnOnce(&mut [MaybeUninit<u8>]) -> Step) -> Step {
        let at = ZSTR_HEADER + self.len;
        let room = end - self.len;
        assert!(at + room <= self.words.capacity() * 8);
        let block = self.words.as_mut_ptr().cast::<u8>();
        // SAFETY: the room is in the block (asserted), which `self` owns.
        let step = f(unsafe { std::slice::from_raw_parts_mut(block.add(at).cast(), room) });
        assert!(step.produced <= room);
        self.len += step.produced;
        let used = ZSTR_HEADER + self.len;
        let words = used.div_ceil(8);
        // SAFETY: `used`, and so its last word, is within the capacity; `f`
        // initialized the bytes up to `used` (contract), and the rest of
        // that word is zeroed.
        unsafe {
            block.add(used).write_bytes(0, words * 8 - used);
            self.words.set_len(words);
        }
        step
    }

    /// The string, its block cut to size (`zend_string_truncate()`).
    fn finish(mut self) -> ZStr {
        // (A string stored in its handle keeps no block.)
        if !INLINE_SHORT || self.len > INLINE_MAX {
            self.words.shrink_to(zstr_words(self.len));
        }
        ZStr::from_block_buffer(self.words, self.len)
    }
}

thread_local! {
    /// The state [`with_deflate`] uses next, its hash heads empty.
    static DEFLATE: Cell<Option<Box<DeflateState>>> = const { Cell::new(None) };
    /// The state [`with_inflate`] uses next, with its window.
    static INFLATE: Cell<Option<Box<InflateState>>> = const { Cell::new(None) };
}

/// Runs `f` between `deflateInit2(level, window_bits, MAX_MEM_LEVEL)` and
/// `deflateEnd()`, on the thread's state or, the first time, on a new one,
/// which the thread keeps. `window_bits` is a `ZLIB_ENCODING_*` value: they
/// all mean a 32K window. `f` leaves the hash heads empty
/// ([`DeflateState::clear_hash_of`]).
fn with_deflate<R>(
    level: i32,
    window_bits: i32,
    f: impl FnOnce(&mut DeflateState) -> R,
) -> std::result::Result<R, i32> {
    let mut state = if let Some(mut state) = DEFLATE.take() {
        state.reinit(level, window_bits);
        state
    } else {
        php_memlimit::persistent(|| {
            DeflateState::new(level, Z_DEFLATED, window_bits, MAX_MEM_LEVEL, 0)
        })?
    };
    let r = f(&mut state);
    if let Some(other) = DEFLATE.replace(Some(state)) {
        php_memlimit::persistent(|| drop(other));
    }
    Ok(r)
}

/// Runs `f` between `inflateInit2(window_bits)` and `inflateEnd()`, as
/// [`with_deflate`] does.
fn with_inflate<R>(
    window_bits: i32,
    f: impl FnOnce(&mut InflateState) -> std::result::Result<R, i32>,
) -> std::result::Result<R, i32> {
    let mut state = if let Some(mut state) = INFLATE.take() {
        state.reset2(window_bits);
        state
    } else {
        php_memlimit::persistent(|| {
            let mut state = InflateState::new(window_bits)?;
            state.reserve_window();
            Ok::<_, i32>(state)
        })?
    };
    let r = f(&mut state);
    if let Some(other) = INFLATE.replace(Some(state)) {
        php_memlimit::persistent(|| drop(other));
    }
    r
}

/// zlib's `zError()` text as a warning.
fn warning(status: i32) -> Error {
    Error::Warning(z_error(status).into())
}

/// `PHP_ZLIB_BUFFER_SIZE_GUESS()`: `in_len * 1.015 + 23`.
pub(crate) fn buffer_size_guess(in_len: usize) -> usize {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let scaled = (in_len as f64 * 1.015) as usize;
    scaled + 10 + 8 + 4 + 1
}

/// Whether `encoding` is one of the three userland encodings.
pub(crate) fn valid_encoding(encoding: i64) -> bool {
    matches!(
        encoding,
        ZLIB_ENCODING_RAW | ZLIB_ENCODING_GZIP | ZLIB_ENCODING_DEFLATE
    )
}

const ENCODING_MSG: &str =
    "must be one of ZLIB_ENCODING_RAW, ZLIB_ENCODING_GZIP, or ZLIB_ENCODING_DEFLATE";

/// The buffer for a result of up to `guess` bytes, or `None` when
/// `memory_limit` has no room for it and, as C allocates that first, for a
/// deflate state.
fn encode_buffer(guess: usize) -> Option<OutBuf> {
    let mut state = Vec::<u8>::new();
    // With two chunks to spare both fit, wherever the heap puts them.
    if !php_memlimit::would_fit(guess + 2 * CHUNK_SIZE)
        && php_memlimit::fallible(|| state.try_reserve_exact(DEFLATE_STATE_SIZE)).is_err()
    {
        return None;
    }
    // (Or the compiler may leave the unused allocation out.)
    std::hint::black_box(&state);
    let mut out = OutBuf::new();
    out.reserve(guess).then_some(out)
}

/// `php_zlib_encode()`: a single `deflate(Z_FINISH)` into a string of
/// [`buffer_size_guess`] bytes, with `MAX_MEM_LEVEL` and the default
/// strategy, cut to the result. `encoding` is the window-bits value (one of
/// the `ZLIB_ENCODING_*` constants); it and `level` must already be valid.
fn encode(data: &[u8], encoding: i32, level: i32) -> Result<ZStr> {
    let guess = buffer_size_guess(data.len());
    let mut out = encode_buffer(guess).ok_or_else(oom_error)?;
    let status = with_deflate(level, encoding, |z| {
        // SAFETY: `step` initializes the bytes it produces.
        let step = unsafe { out.fill(guess, |room| z.step(data, room, Z_FINISH)) };
        z.clear_hash_of(data);
        step.status
    })
    .map_err(warning)?;
    if status == Z_STREAM_END {
        Ok(out.finish())
    } else {
        Err(warning(status))
    }
}

/// `PHP_ZLIB_ENCODE_FUNC` argument validation and encoding.
fn encode_func(
    func: &str,
    data: &[u8],
    level: i64,
    encoding: i64,
    level_arg: u32,
    encoding_arg: u32,
) -> Result<ZStr> {
    if !(-1..=9).contains(&level) {
        return Err(arg_value_error(
            func,
            level_arg,
            "level",
            "must be between -1 and 9",
        ));
    }
    if !valid_encoding(encoding) {
        return Err(arg_value_error(
            func,
            encoding_arg,
            "encoding",
            ENCODING_MSG,
        ));
    }
    // Both values were range-checked above.
    let (enc, lvl) = (
        i32::try_from(encoding).unwrap_or_default(),
        i32::try_from(level).unwrap_or_default(),
    );
    encode(data, enc, lvl)
}

/// A result of a `*_zstr` function as a `Vec<u8>`.
fn to_vec(r: Result<ZStr>) -> Result<Vec<u8>> {
    r.map(|s| s.as_bytes().to_vec())
}

/// `zlib_encode(string $data, int $encoding, int $level = -1)`.
pub fn zlib_encode_zstr(data: &[u8], encoding: i64, level: i64) -> Result<ZStr> {
    encode_func("zlib_encode", data, level, encoding, 3, 2)
}

/// [`zlib_encode_zstr`] as a `Vec<u8>`.
pub fn zlib_encode(data: &[u8], encoding: i64, level: i64) -> Result<Vec<u8>> {
    to_vec(zlib_encode_zstr(data, encoding, level))
}

/// `gzdeflate(string $data, int $level = -1, int $encoding = ZLIB_ENCODING_RAW)`.
pub fn gzdeflate_zstr(data: &[u8], level: i64, encoding: i64) -> Result<ZStr> {
    encode_func("gzdeflate", data, level, encoding, 2, 3)
}

/// [`gzdeflate_zstr`] as a `Vec<u8>`.
pub fn gzdeflate(data: &[u8], level: i64, encoding: i64) -> Result<Vec<u8>> {
    to_vec(gzdeflate_zstr(data, level, encoding))
}

/// `gzencode(string $data, int $level = -1, int $encoding = ZLIB_ENCODING_GZIP)`.
pub fn gzencode_zstr(data: &[u8], level: i64, encoding: i64) -> Result<ZStr> {
    encode_func("gzencode", data, level, encoding, 2, 3)
}

/// [`gzencode_zstr`] as a `Vec<u8>`.
pub fn gzencode(data: &[u8], level: i64, encoding: i64) -> Result<Vec<u8>> {
    to_vec(gzencode_zstr(data, level, encoding))
}

/// `gzcompress(string $data, int $level = -1, int $encoding = ZLIB_ENCODING_DEFLATE)`.
pub fn gzcompress_zstr(data: &[u8], level: i64, encoding: i64) -> Result<ZStr> {
    encode_func("gzcompress", data, level, encoding, 2, 3)
}

/// [`gzcompress_zstr`] as a `Vec<u8>`.
pub fn gzcompress(data: &[u8], level: i64, encoding: i64) -> Result<Vec<u8>> {
    to_vec(gzcompress_zstr(data, level, encoding))
}

/// Resizes `buf` to `new_len` bytes (zero-filled) through a fallible
/// allocation, like PHP's `safe_ferealloc(..., fallible)` /
/// `zend_string_fextend(..., fallible)`: `false`, with `buf` unchanged,
/// when the growth would exceed `memory_limit`. The violation stays
/// recorded (`ZEND_HAS_OOM()`), so the VM raises "Allowed memory size of N
/// bytes exhausted" once the builtin returns (and suppresses the builtin's
/// own warnings meanwhile).
pub(crate) fn fallible_resize(buf: &mut Vec<u8>, new_len: usize) -> bool {
    let additional = new_len.saturating_sub(buf.len());
    if php_memlimit::fallible(|| buf.try_reserve(additional)).is_err() {
        return false;
    }
    buf.resize(new_len, 0);
    true
}

/// The failure of a fallible allocation (`RETURN_OOM()`): zlib's
/// `"insufficient memory"` warning, which the VM drops while the
/// `memory_limit` fatal is pending.
pub(crate) fn oom_error() -> Error {
    warning(Z_MEM_ERROR)
}

/// One `inflate()` call of `php_zlib_inflate_rounds()`, with room up to
/// byte `size` of `out`: its status. `pos` is the input position.
///
/// PHP passes the NUL that ends every `zend_string` along with `data`
/// (`avail_in = in_len + 1`), which completes a stream cut short by a zero
/// byte. Here the NUL is in a second call, made when the first took all of
/// `data` without an end or an error, so that `data` is not copied to
/// append it; the two together do what C's one call does.
fn inflate_round(
    z: &mut InflateState,
    data: &[u8],
    pos: &mut usize,
    out: &mut OutBuf,
    size: usize,
) -> i32 {
    let first = *pos < data.len();
    if first {
        let rest = &data[*pos..];
        // SAFETY: `step` initializes the bytes it produces.
        let step = unsafe { out.fill(size, |room| z.step(rest, room, Z_NO_FLUSH)) };
        *pos += step.consumed;
        if step.status != Z_OK || *pos < data.len() {
            return step.status;
        }
    }
    let nul = &[0u8][*pos - data.len()..];
    // SAFETY: as above.
    let step = unsafe { out.fill(size, |room| z.step(nul, room, Z_NO_FLUSH)) };
    *pos += step.consumed;
    if first && step.status == Z_BUF_ERROR {
        // No progress on the NUL (the output is full); the first call made
        // some.
        return Z_OK;
    }
    step.status
}

/// `php_zlib_inflate_rounds()`: inflates `data` and its NUL with a growing
/// buffer, at most 100 rounds; `max` (0 = unlimited) caps the buffer. The
/// buffer grows through fallible allocations: past `memory_limit` the round
/// fails with `Z_MEM_ERROR`.
fn inflate_rounds(z: &mut InflateState, data: &[u8], max: usize) -> std::result::Result<ZStr, i32> {
    let avail_in = data.len() + 1;
    let mut status;
    let mut round = 0;
    let mut pos = 0;
    let mut out = OutBuf::new();
    let mut size = if max != 0 && max < avail_in {
        max
    } else {
        avail_in
    };
    loop {
        if (max != 0 && max <= out.len) || !out.reserve_more(size) {
            status = Z_MEM_ERROR;
        } else {
            status = inflate_round(z, data, &mut pos, &mut out, size);
            size += (size >> 3) + 1;
        }
        let more = status == Z_BUF_ERROR || (status == Z_OK && pos < avail_in);
        round += 1;
        if !(more && round < 100) {
            break;
        }
    }
    match status {
        Z_STREAM_END => Ok(out.finish()),
        // zpipe.c hack: a stream that ends early is a data error.
        Z_OK => Err(Z_DATA_ERROR),
        status => Err(status),
    }
}

/// `php_zlib_decode()`: inflates `data` with window bits `encoding`
/// (`ZLIB_ENCODING_ANY` auto-detects gzip/zlib and falls back to raw
/// deflate). `max` 0 means unlimited. On failure the warning text is
/// `zError()` of the final status (`"data error"`, `"insufficient
/// memory"`, `"buffer error"`).
fn decode(data: &[u8], encoding: i64, max: usize) -> Result<ZStr> {
    if data.is_empty() {
        return Err(warning(Z_DATA_ERROR));
    }
    let inflate = |encoding: i64| {
        with_inflate(i32::try_from(encoding).unwrap_or(15), |z| {
            inflate_rounds(z, data, max)
        })
    };
    let r = match inflate(encoding) {
        // Raw deflated data?
        Err(Z_DATA_ERROR) if encoding == ZLIB_ENCODING_ANY => inflate(ZLIB_ENCODING_RAW),
        r => r,
    };
    let s = r.map_err(warning)?;
    // C copies the buffer to the returned string (`RETVAL_STRINGL()`), and
    // that allocation has to fit `memory_limit` next to it.
    if php_memlimit::try_reserve(zstr_words(s.len()) * 8).is_err() {
        return Err(oom_error());
    }
    Ok(s)
}

/// `PHP_ZLIB_DECODE_FUNC` argument validation and decoding.
fn decode_func(func: &str, data: &[u8], max_length: i64, encoding: i64) -> Result<ZStr> {
    let Ok(max) = usize::try_from(max_length) else {
        return Err(arg_value_error(
            func,
            2,
            "max_length",
            "must be greater than or equal to 0",
        ));
    };
    decode(data, encoding, max)
}

/// `zlib_decode(string $data, int $max_length = 0)`: any encoding.
pub fn zlib_decode_zstr(data: &[u8], max_length: i64) -> Result<ZStr> {
    decode_func("zlib_decode", data, max_length, ZLIB_ENCODING_ANY)
}

/// [`zlib_decode_zstr`] as a `Vec<u8>`.
pub fn zlib_decode(data: &[u8], max_length: i64) -> Result<Vec<u8>> {
    to_vec(zlib_decode_zstr(data, max_length))
}

/// `gzinflate(string $data, int $max_length = 0)`: raw deflate.
pub fn gzinflate_zstr(data: &[u8], max_length: i64) -> Result<ZStr> {
    decode_func("gzinflate", data, max_length, ZLIB_ENCODING_RAW)
}

/// [`gzinflate_zstr`] as a `Vec<u8>`.
pub fn gzinflate(data: &[u8], max_length: i64) -> Result<Vec<u8>> {
    to_vec(gzinflate_zstr(data, max_length))
}

/// `gzdecode(string $data, int $max_length = 0)`: gzip.
pub fn gzdecode_zstr(data: &[u8], max_length: i64) -> Result<ZStr> {
    decode_func("gzdecode", data, max_length, ZLIB_ENCODING_GZIP)
}

/// [`gzdecode_zstr`] as a `Vec<u8>`.
pub fn gzdecode(data: &[u8], max_length: i64) -> Result<Vec<u8>> {
    to_vec(gzdecode_zstr(data, max_length))
}

/// `gzuncompress(string $data, int $max_length = 0)`: zlib.
pub fn gzuncompress_zstr(data: &[u8], max_length: i64) -> Result<ZStr> {
    decode_func("gzuncompress", data, max_length, ZLIB_ENCODING_DEFLATE)
}

/// [`gzuncompress_zstr`] as a `Vec<u8>`.
pub fn gzuncompress(data: &[u8], max_length: i64) -> Result<Vec<u8>> {
    to_vec(gzuncompress_zstr(data, max_length))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zlib::ZStream;

    #[test]
    fn guess() {
        assert_eq!(buffer_size_guess(0), 23);
        assert_eq!(buffer_size_guess(1000), 1037); // 1000 * 1.015 rounds down in binary
    }

    #[test]
    fn roundtrips() {
        let data = b"The quick brown fox jumps over the lazy dog".repeat(10);
        for enc in [ZLIB_ENCODING_RAW, ZLIB_ENCODING_GZIP, ZLIB_ENCODING_DEFLATE] {
            for level in -1..=9 {
                let c = zlib_encode(&data, enc, level).unwrap();
                assert_eq!(zlib_decode(&c, 0).unwrap(), data);
            }
        }
    }

    /// Lengths around those a string handle, a word and the sparse clearing
    /// of the hash heads hold, and inputs longer than the window.
    fn payloads() -> Vec<Vec<u8>> {
        let mut x = 1u32;
        let mut noise = || {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            x.to_be_bytes()[0]
        };
        vec![
            Vec::new(),
            b"a".to_vec(),
            b"1234567".to_vec(),
            b"12345678".to_vec(),
            b"123456789012345".to_vec(),
            b"1234567890123456".to_vec(),
            b"The quick brown fox jumps over the lazy dog. ".repeat(12),
            (0..4096).map(|_| noise()).collect(),
            (0..4097).map(|_| noise() & 3).collect(),
            b"long matches 0123456789abcdef\n".repeat(3000),
            (0..70_000).map(|_| noise()).collect(),
        ]
    }

    /// The one-shot functions give what one call on a new stream gives, for
    /// every level and encoding in turn on the thread's one state.
    #[test]
    fn encoders_match_a_new_stream_and_decoders_restore_the_input() {
        for (i, data) in payloads().iter().enumerate() {
            for enc in [ZLIB_ENCODING_RAW, ZLIB_ENCODING_GZIP, ZLIB_ENCODING_DEFLATE] {
                for level in -1..=9 {
                    let what = format!("payload {i} encoding {enc} level {level}");
                    let bits = i32::try_from(enc).unwrap();
                    let lvl = i32::try_from(level).unwrap();
                    let mut new = ZStream::deflate_init(lvl, bits, MAX_MEM_LEVEL, 0).unwrap();
                    let mut expected = vec![0; buffer_size_guess(data.len())];
                    let step = new.deflate(data, &mut expected, Z_FINISH);
                    // (Level 0's stored blocks fit the guess as well.)
                    assert_eq!(step.status, Z_STREAM_END, "{what}");
                    expected.truncate(step.produced);

                    let c = zlib_encode_zstr(data, enc, level).unwrap();
                    assert!(c.as_bytes() == expected, "{what}");
                    let any = zlib_decode_zstr(c.as_bytes(), 0).unwrap();
                    assert!(any.as_bytes() == data.as_slice(), "{what}");
                    let own = match enc {
                        ZLIB_ENCODING_RAW => gzinflate_zstr,
                        ZLIB_ENCODING_GZIP => gzdecode_zstr,
                        _ => gzuncompress_zstr,
                    };
                    let back = own(c.as_bytes(), 0).unwrap();
                    assert!(back.as_bytes() == data.as_slice(), "{what}");
                }
            }
        }
    }

    /// A stream without its last byte, a zero, is completed by the NUL after
    /// the string, also when `max_length` leaves no room for more output.
    /// (`gzinflate(substr(gzdeflate(str_repeat("a", 14)), 0, -1), $m)`.)
    #[test]
    fn a_zero_byte_cut_off_is_restored_at_any_max_length() {
        let c = gzdeflate(&[b'a'; 14], -1, ZLIB_ENCODING_RAW).unwrap();
        assert_eq!(c, b"\x4b\x4c\x44\x06\x00");
        for max in [0, 13, 14, 15] {
            let s = gzinflate_zstr(&c[..4], max).unwrap();
            assert_eq!(s.as_bytes(), [b'a'; 14], "max_length {max}");
        }
    }

    /// Cut anywhere else, or damaged, a stream is a data error, and the
    /// state it leaves behind is as good as new.
    #[test]
    fn damaged_streams_do_not_affect_the_next_call() {
        let data = b"some text, some more text, and some text again".repeat(9);
        let good = gzencode_zstr(&data, 6, ZLIB_ENCODING_GZIP).unwrap();
        let good = good.as_bytes();
        for cut in 1..good.len() - 1 {
            assert_eq!(
                gzdecode_zstr(&good[..cut], 0).unwrap_err(),
                Error::Warning("data error".into()),
                "cut to {cut}"
            );
            assert_eq!(gzdecode_zstr(good, 0).unwrap().as_bytes(), data);
        }
        // The CRC.
        let mut bad = good.to_vec();
        let at = bad.len() - 8;
        bad[at] ^= 1;
        assert_eq!(
            gzdecode_zstr(&bad, 0).unwrap_err(),
            Error::Warning("data error".into())
        );
        assert_eq!(gzdecode_zstr(good, 0).unwrap().as_bytes(), data);
    }

    #[test]
    fn zstr_encode_decode_wrappers_and_max_length() {
        let data = b"aaaaaaaaaaaaaaa"; // 15 bytes
        let raw = gzdeflate_zstr(data, -1, ZLIB_ENCODING_RAW).unwrap();
        let zlib = gzcompress_zstr(data, 6, ZLIB_ENCODING_DEFLATE).unwrap();
        let gzip = gzencode_zstr(data, 9, ZLIB_ENCODING_GZIP).unwrap();
        assert_eq!(gzinflate_zstr(raw.as_bytes(), 0).unwrap().as_bytes(), data);
        assert_eq!(gzinflate_zstr(raw.as_bytes(), 15).unwrap().as_bytes(), data);
        assert_eq!(
            gzinflate_zstr(raw.as_bytes(), 150).unwrap().as_bytes(),
            data
        );
        assert_eq!(
            gzinflate_zstr(raw.as_bytes(), 1).unwrap_err(),
            Error::Warning("insufficient memory".into())
        );
        assert_eq!(
            gzinflate_zstr(raw.as_bytes(), 14).unwrap_err(),
            Error::Warning("insufficient memory".into())
        );
        assert_eq!(
            gzuncompress_zstr(zlib.as_bytes(), 15).unwrap().as_bytes(),
            data
        );
        assert_eq!(gzdecode_zstr(gzip.as_bytes(), 15).unwrap().as_bytes(), data);
        assert_eq!(
            gzinflate_zstr(b"x", -1).unwrap_err().message(),
            "gzinflate(): Argument #2 ($max_length) must be greater than or equal to 0"
        );
    }

    /// A call inside another gets a state of its own.
    #[test]
    fn nested_calls() {
        let data = b"abcabcabcabc nested abcabcabcabc".repeat(5);
        let expected = zlib_encode(&data, ZLIB_ENCODING_DEFLATE, 9).unwrap();
        let mut out = vec![MaybeUninit::uninit(); 1000];
        let step = with_deflate(9, 15, |z| {
            assert_eq!(
                zlib_encode(&data, ZLIB_ENCODING_DEFLATE, 9).unwrap(),
                expected
            );
            let step = z.step(&data, &mut out, Z_FINISH);
            z.clear_hash_of(&data);
            step
        })
        .unwrap();
        assert_eq!((step.status, step.produced), (Z_STREAM_END, expected.len()));

        let step = with_inflate(15, |z| {
            assert_eq!(zlib_decode(&expected, 0).unwrap(), data);
            Ok(z.step(&expected, &mut out, Z_NO_FLUSH))
        })
        .unwrap();
        assert_eq!((step.status, step.produced), (Z_STREAM_END, data.len()));
        assert_eq!(
            zlib_encode(&data, ZLIB_ENCODING_DEFLATE, 9).unwrap(),
            expected
        );
        assert_eq!(zlib_decode(&expected, 0).unwrap(), data);
    }

    #[test]
    fn kept_states_are_not_in_the_memory_usage() {
        std::thread::scope(|s| {
            s.spawn(|| {
                let _attached = php_memlimit::attach_thread().expect("a free memlimit slot");
                php_memlimit::request_start(None).expect("no limit");
                let sample = b"hello world, how much memory is this? ".repeat(20);
                let base = php_memlimit::usage();
                for enc in [ZLIB_ENCODING_RAW, ZLIB_ENCODING_DEFLATE, ZLIB_ENCODING_GZIP] {
                    let c = zlib_encode_zstr(&sample, enc, 6).unwrap();
                    let d = zlib_decode_zstr(c.as_bytes(), 0).unwrap();
                    assert_eq!(d.as_bytes(), sample.as_slice());
                    drop(d);
                    drop(c);
                }
                assert_eq!(php_memlimit::usage(), base);
                php_memlimit::request_end();
            })
            .join()
            .expect("test thread");
        });
    }

    /// `memory_limit` counts the output buffer and, as in C, the deflate
    /// state and the copy of a decoded result.
    #[test]
    fn memory_limit() {
        // Not on the heap of the thread below.
        let zeros = vec![0; 30 << 20];
        let packed = gzdeflate(&zeros, 9, ZLIB_ENCODING_RAW).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| {
                let _attached = php_memlimit::attach_thread().expect("a free memlimit slot");
                php_memlimit::request_start(Some(16 << 20)).expect("above the usage");
                let oom = Error::Warning("insufficient memory".into());
                let small = &zeros[..1000];
                assert!(gzdeflate_zstr(small, 6, ZLIB_ENCODING_RAW).is_ok());
                assert!(!php_memlimit::is_pending());
                assert_eq!(
                    gzdeflate_zstr(&zeros, 6, ZLIB_ENCODING_RAW).unwrap_err(),
                    oom
                );
                assert!(php_memlimit::is_pending());
                php_memlimit::clear();
                assert_eq!(gzinflate_zstr(&packed, 0).unwrap_err(), oom);
                assert!(php_memlimit::is_pending());
                php_memlimit::clear();
                assert!(gzdeflate_zstr(small, 6, ZLIB_ENCODING_RAW).is_ok());
                assert!(!php_memlimit::is_pending());
                php_memlimit::request_end();
            })
            .join()
            .expect("test thread");
        });
    }

    #[test]
    fn validation() {
        assert_eq!(
            gzcompress(b"", 10, ZLIB_ENCODING_DEFLATE).unwrap_err(),
            Error::ValueError("gzcompress(): Argument #2 ($level) must be between -1 and 9".into())
        );
        assert_eq!(
            zlib_encode(b"", 1, 0).unwrap_err().message(),
            "zlib_encode(): Argument #2 ($encoding) must be one of ZLIB_ENCODING_RAW, ZLIB_ENCODING_GZIP, or ZLIB_ENCODING_DEFLATE"
        );
        assert_eq!(
            zlib_encode(b"", 99, -2).unwrap_err().message(),
            "zlib_encode(): Argument #3 ($level) must be between -1 and 9"
        );
        assert_eq!(
            gzinflate(b"x", -1).unwrap_err().message(),
            "gzinflate(): Argument #2 ($max_length) must be greater than or equal to 0"
        );
    }

    #[test]
    fn fallible_resize_and_oom_error() {
        let mut v = vec![7u8];
        assert!(fallible_resize(&mut v, 3));
        assert_eq!(v, [7, 0, 0]);
        assert_eq!(oom_error(), Error::Warning("insufficient memory".into()));
    }

    #[test]
    fn decode_large_expansion() {
        // 4 MiB of zeros deflate to a few KiB: many growth rounds.
        let data = vec![0u8; 4 << 20];
        let c = gzencode_zstr(&data, 9, ZLIB_ENCODING_GZIP).unwrap();
        assert!(c.len() < 16 * 1024);
        assert_eq!(gzdecode_zstr(c.as_bytes(), 0).unwrap().as_bytes(), data);
    }

    #[test]
    fn decode_errors_and_trailing_nul_quirk() {
        assert_eq!(
            gzuncompress_zstr(b"abc", 0).unwrap_err(),
            Error::Warning("data error".into())
        );
        assert_eq!(
            gzdecode_zstr(b"", 0).unwrap_err(),
            Error::Warning("data error".into())
        );
        assert_eq!(
            gzinflate_zstr(b"", 0).unwrap_err(),
            Error::Warning("data error".into())
        );
        assert_eq!(
            zlib_decode_zstr(b"", 0).unwrap_err(),
            Error::Warning("data error".into())
        );
        // Truncated zlib header and truncated raw stream.
        assert_eq!(
            gzuncompress_zstr(b"\x78\x9c", 0).unwrap_err(),
            Error::Warning("data error".into())
        );
        // Raw deflate of "" is [0x03, 0x00]; PHP feeds a trailing NUL byte so
        // the 1-byte truncated `[0x03]` completes via the trailing NUL quirk!
        assert_eq!(gzinflate_zstr(b"\x03", 0).unwrap().as_bytes(), b"");
        assert_eq!(zlib_decode_zstr(b"\x03", 0).unwrap().as_bytes(), b"");
        let packed = gzdeflate(b"aaaaaaaaaaaaaaa", -1, ZLIB_ENCODING_RAW).unwrap();
        assert_eq!(packed.len(), 5);
        assert_eq!(gzinflate(&packed, 15).unwrap(), b"aaaaaaaaaaaaaaa");
        assert_eq!(gzinflate(&packed, 150).unwrap(), b"aaaaaaaaaaaaaaa");
        assert_eq!(
            gzinflate(&packed, 1).unwrap_err(),
            Error::Warning("insufficient memory".into())
        );
    }
}
