// Derived from php-src ext/bz2/bz2_filter.c. Similarity metric to original: 14%
//   Copyright © The PHP Group and Contributors. Authors: Sara Golemon (pollita@php.net)
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The `bzip2.compress` and `bzip2.decompress` stream filters
//! (`ext/bz2/bz2_filter.c`) for `php-streams`. Register them with
//! [`register_filters`].

use std::rc::Rc;

use php_streams::diag::{self, Diagnostic, Severity};
use php_streams::filter::{
    parse_write_seek_mode, Brigade, Bucket, FilterEnv, FilterFactory, FilterFlags, FilterRegistry,
    FilterStatus, Seekable, StreamFilter,
};
use php_streams::value::Value;

use crate::bzip2::{account, BzStream};
use crate::conv::{find, try_get_long, type_name};
use crate::{
    BZ_FINISH, BZ_FINISH_OK, BZ_FLUSH, BZ_FLUSH_OK, BZ_OK, BZ_RUN, BZ_RUN_OK, BZ_STREAM_END,
};

/// The filters' input and output buffer size (`inbuf_len`, `outbuf_len`).
const BUF_LEN: usize = 2048;
/// `sizeof(php_bz2_filter_data)` on LP64 targets. C allocates one with
/// `pecalloc()` for each filter, before its two buffers and libbz2's
/// state; each filter's box here takes its place and is padded to its
/// size, so that `memory_get_usage()` with a filter open is C's.
const FILTER_DATA_SIZE: usize = 128;
/// `PHP_BZ2_FILTER_DEFAULT_BLOCKSIZE`.
pub const DEFAULT_BLOCKSIZE: i32 = 4;
/// `PHP_BZ2_FILTER_DEFAULT_WORKFACTOR`.
pub const DEFAULT_WORKFACTOR: i32 = 0;

/// Registers the `bzip2.*` factory (`PHP_MINIT_FUNCTION(bz2)`).
pub fn register_filters(reg: &mut FilterRegistry) -> bool {
    reg.register("bzip2.*", Rc::new(Bz2FilterFactory))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Uninitialized,
    Running,
    Finished,
}

/// Queues `outbuf[..produced]` as a bucket. C copies it with `estrndup()`,
/// a byte longer for the NUL, and so allocates the bucket's buffer here:
/// `memory_get_usage()` and the peak while output buckets queue up are
/// C's.
fn emit(outbuf: &[u8], produced: usize, output: &mut Brigade) -> bool {
    if produced > 0 {
        let mut data = Vec::with_capacity(produced + 1);
        data.extend_from_slice(&outbuf[..produced]);
        output.push_back(Bucket::new(data));
        true
    } else {
        false
    }
}

/// A filter's `inbuf` and `outbuf`, `BUF_LEN` bytes each. Like C's
/// `pemalloc()` ones, they count toward `memory_limit` unless the filter
/// is persistent (`counted` false).
#[derive(Debug)]
struct Buffers {
    inbuf: Vec<u8>,
    outbuf: Vec<u8>,
    counted: bool,
}

impl Buffers {
    /// Not allocated yet: [`Buffers::alloc`] does it once the filter's
    /// box is, in `php_bz2_filter_data_new()`'s order.
    fn new(counted: bool) -> Self {
        Buffers {
            inbuf: Vec::new(),
            outbuf: Vec::new(),
            counted,
        }
    }

    fn alloc(&mut self) {
        account(self.counted, || {
            self.inbuf = vec![0; BUF_LEN];
            self.outbuf = vec![0; BUF_LEN];
        });
    }
}

impl Drop for Buffers {
    fn drop(&mut self) {
        let bufs = (
            std::mem::take(&mut self.inbuf),
            std::mem::take(&mut self.outbuf),
        );
        account(self.counted, || drop(bufs));
    }
}

/// The `bzip2.decompress` filter's state (`php_bz2_filter_data`). Its
/// fields drop in `php_bz2_decompress_dtor()`'s order: libbz2's state,
/// then the buffers.
#[derive(Debug)]
struct DecompressState {
    strm: Option<BzStream>,
    bufs: Buffers,
    state: State,
    small: bool,
    concatenated: bool,
    write_seekable: Seekable,
}

/// The `bzip2.decompress` filter.
#[derive(Debug)]
pub struct DecompressFilter {
    s: DecompressState,
    /// Pads the box to C's `php_bz2_filter_data`.
    _c_size: [u8; FILTER_DATA_SIZE - std::mem::size_of::<DecompressState>()],
}

impl DecompressFilter {
    /// Creates the filter (`small` = low-memory decompression,
    /// `concatenated` = keep decoding after the end of a stream,
    /// `counted` = bzip2's memory counts toward `memory_limit`, as C's
    /// `pemalloc()` does unless the stream is persistent). libbz2's state
    /// is allocated with the first data, as in C.
    pub fn new(
        small: bool,
        concatenated: bool,
        write_seekable: Seekable,
        counted: bool,
    ) -> Box<Self> {
        let mut f = Box::new(DecompressFilter {
            s: DecompressState {
                strm: None,
                bufs: Buffers::new(counted),
                state: State::Uninitialized,
                small,
                concatenated,
                write_seekable,
            },
            _c_size: [0; FILTER_DATA_SIZE - std::mem::size_of::<DecompressState>()],
        });
        f.s.bufs.alloc();
        f
    }
}

impl DecompressState {
    /// Decompresses the first `len` bytes of `inbuf` into `outbuf`.
    fn decompress(&mut self, len: usize) -> (i32, usize, usize) {
        let Some(strm) = self.strm.as_mut() else {
            return (crate::BZ_SEQUENCE_ERROR, 0, 0);
        };
        let st = strm.decompress(&self.bufs.inbuf[..len], &mut self.bufs.outbuf);
        (st.status, st.consumed, st.produced)
    }

    fn end(&mut self) {
        if let Some(mut s) = self.strm.take() {
            s.end();
        }
    }

    fn filter(
        &mut self,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: Option<&mut usize>,
        flags: FilterFlags,
    ) -> FilterStatus {
        let mut exit = FilterStatus::FeedMe;
        let mut total = 0usize;
        while let Some(bucket) = input.pop_front() {
            let data = bucket.data;
            let mut bin = 0usize;
            while bin < data.len() {
                // Output is unbounded relative to the input: stop once a
                // memory_limit violation is pending (`ZEND_HAS_OOM()`).
                if php_memlimit::is_pending() {
                    break;
                }
                if self.state == State::Uninitialized {
                    match BzStream::decompress_init(self.small, self.bufs.counted) {
                        Ok(s) => self.strm = Some(s),
                        Err(_) => return FilterStatus::ErrFatal,
                    }
                    self.state = State::Running;
                }
                if self.state != State::Running {
                    total += data.len();
                    break;
                }
                let desired = (data.len() - bin).min(BUF_LEN);
                self.bufs.inbuf[..desired].copy_from_slice(&data[bin..bin + desired]);
                let (status, used, produced) = self.decompress(desired);
                if status == BZ_STREAM_END {
                    self.end();
                    self.state = if self.concatenated {
                        State::Uninitialized
                    } else {
                        State::Finished
                    };
                } else if status != BZ_OK {
                    diag::notice("bzip2 decompression failed");
                    return FilterStatus::ErrFatal;
                }
                total += used;
                bin += used;
                if emit(&self.bufs.outbuf, produced, output) {
                    exit = FilterStatus::PassOn;
                } else if status == BZ_STREAM_END {
                    // No more data to decompress and nothing was produced.
                    return FilterStatus::PassOn;
                }
            }
        }
        if self.state == State::Running && flags.is_closing() {
            let mut status = BZ_OK;
            while status == BZ_OK && !php_memlimit::is_pending() {
                let (st, _, produced) = self.decompress(0);
                status = st;
                if emit(&self.bufs.outbuf, produced, output) {
                    exit = FilterStatus::PassOn;
                } else if status == BZ_OK {
                    break;
                }
            }
        }
        if let Some(c) = consumed {
            *c = total;
        }
        exit
    }
}

impl StreamFilter for DecompressFilter {
    fn label(&self) -> &'static str {
        "bzip2.decompress"
    }

    fn filter(
        &mut self,
        _env: &mut FilterEnv,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: Option<&mut usize>,
        flags: FilterFlags,
    ) -> FilterStatus {
        self.s.filter(input, output, consumed, flags)
    }

    fn seek(&mut self, _env: &mut FilterEnv, _offset: i64, _whence: i32) -> bool {
        self.s.end();
        self.s.state = State::Uninitialized;
        true
    }

    fn read_seekable(&self) -> Seekable {
        Seekable::Start
    }

    fn write_seekable(&self) -> Seekable {
        self.s.write_seekable
    }
}

/// The `bzip2.compress` filter's state (`php_bz2_filter_data`), dropped
/// in `php_bz2_compress_dtor()`'s order as [`DecompressState`] is.
#[derive(Debug)]
struct CompressState {
    strm: Option<BzStream>,
    bufs: Buffers,
    block_size: i32,
    work_factor: i32,
    is_flushed: bool,
    write_seekable: Seekable,
}

/// The `bzip2.compress` filter.
#[derive(Debug)]
pub struct CompressFilter {
    s: CompressState,
    /// Pads the box to C's `php_bz2_filter_data`.
    _c_size: [u8; FILTER_DATA_SIZE - std::mem::size_of::<CompressState>()],
}

impl CompressFilter {
    /// Creates the filter; `None` if bzip2 rejects the parameters
    /// (`counted` as for [`DecompressFilter::new`]). The box, the buffers
    /// and libbz2's state are allocated in C's order.
    pub fn new(
        block_size: i32,
        work_factor: i32,
        write_seekable: Seekable,
        counted: bool,
    ) -> Option<Box<Self>> {
        let mut f = Box::new(CompressFilter {
            s: CompressState {
                strm: None,
                bufs: Buffers::new(counted),
                block_size,
                work_factor,
                is_flushed: true,
                write_seekable,
            },
            _c_size: [0; FILTER_DATA_SIZE - std::mem::size_of::<CompressState>()],
        });
        f.s.bufs.alloc();
        f.s.strm = Some(BzStream::compress_init(block_size, work_factor, counted).ok()?);
        Some(f)
    }
}

impl CompressState {
    /// Compresses the first `len` bytes of `inbuf` into `outbuf`.
    fn compress(&mut self, len: usize, action: i32) -> (i32, usize, usize) {
        let Some(strm) = self.strm.as_mut() else {
            return (crate::BZ_SEQUENCE_ERROR, 0, 0);
        };
        let st = strm.compress(&self.bufs.inbuf[..len], &mut self.bufs.outbuf, action);
        (st.status, st.consumed, st.produced)
    }

    fn filter(
        &mut self,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: Option<&mut usize>,
        flags: FilterFlags,
    ) -> FilterStatus {
        let mut exit = FilterStatus::FeedMe;
        let mut total = 0usize;
        let action = match flags {
            FilterFlags::FlushClose => BZ_FINISH,
            FilterFlags::FlushInc => BZ_FLUSH,
            FilterFlags::Normal => BZ_RUN,
        };
        while let Some(bucket) = input.pop_front() {
            let data = bucket.data;
            let mut bin = 0usize;
            while bin < data.len() {
                let desired = (data.len() - bin).min(BUF_LEN);
                self.bufs.inbuf[..desired].copy_from_slice(&data[bin..bin + desired]);
                self.is_flushed = action != BZ_RUN;
                let (status, used, produced) = self.compress(desired, action);
                if status != BZ_RUN_OK && status != BZ_FLUSH_OK && status != BZ_FINISH_OK {
                    return FilterStatus::ErrFatal;
                }
                total += used;
                bin += used;
                if emit(&self.bufs.outbuf, produced, output) {
                    exit = FilterStatus::PassOn;
                }
            }
        }
        if flags.is_closing() || (flags == FilterFlags::FlushInc && !self.is_flushed) {
            let (act, again) = if flags.is_closing() {
                (BZ_FINISH, BZ_FINISH_OK)
            } else {
                (BZ_FLUSH, BZ_FLUSH_OK)
            };
            loop {
                let (status, _, produced) = self.compress(0, act);
                self.is_flushed = true;
                if emit(&self.bufs.outbuf, produced, output) {
                    exit = FilterStatus::PassOn;
                }
                if status != again {
                    break;
                }
            }
        }
        if let Some(c) = consumed {
            *c = total;
        }
        exit
    }

    /// `php_bz2_compress_seek()`: ends the stream, then starts a new one
    /// with the same parameters.
    fn reset(&mut self) -> bool {
        if let Some(mut s) = self.strm.take() {
            s.end();
        }
        self.is_flushed = true;
        let Ok(s) = BzStream::compress_init(self.block_size, self.work_factor, self.bufs.counted)
        else {
            diag::warning("bzip2.compress: failed to reset compression state");
            return false;
        };
        self.strm = Some(s);
        true
    }
}

impl StreamFilter for CompressFilter {
    fn label(&self) -> &'static str {
        "bzip2.compress"
    }

    fn filter(
        &mut self,
        _env: &mut FilterEnv,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: Option<&mut usize>,
        flags: FilterFlags,
    ) -> FilterStatus {
        self.s.filter(input, output, consumed, flags)
    }

    fn seek(&mut self, _env: &mut FilterEnv, _offset: i64, _whence: i32) -> bool {
        self.s.reset()
    }

    fn read_seekable(&self) -> Seekable {
        Seekable::Start
    }

    fn write_seekable(&self) -> Seekable {
        self.s.write_seekable
    }
}

/// The `bzip2.*` factory (`php_bz2_filter_create()`).
///
/// An object parameter is reported with PHP's deprecation and, because
/// [`Value::Object`] carries no properties, treated as an empty table; the
/// VM should pass objects' properties as an array to get PHP's behaviour.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bz2FilterFactory;

fn deprecate_object(name: &str) {
    diag::emit(Diagnostic::new(
        Severity::Deprecated,
        format!(
            "Passing an object for filter parameters for {name} is deprecated, call get_object_vars() first instead"
        ),
    ));
}

fn table(params: &Value) -> &[(php_streams::value::Key, Value)] {
    params.as_array().unwrap_or(&[])
}

fn create_decompress(params: Option<&Value>, persistent: bool) -> Option<Box<dyn StreamFilter>> {
    let mut write_seekable = Seekable::Always;
    let mut small = false;
    let mut concatenated = false;
    if let Some(p) = params {
        match p {
            Value::Bool(b) => small = *b,
            Value::Array(_) | Value::Object { .. } => {
                if matches!(p, Value::Object { .. }) {
                    deprecate_object("bzip2.decompress");
                }
                write_seekable = parse_write_seek_mode(Some(p))?;
                if let Some(v) = find(table(p), "concatenated") {
                    concatenated = v.is_true();
                }
                if let Some(v) = find(table(p), "small") {
                    small = v.is_true();
                }
            }
            other => {
                diag::warning(format!(
                    "Filter parameters for bzip2.decompress filter must be of type array|object|bool, {} given",
                    type_name(other)
                ));
                return None;
            }
        }
    }
    Some(DecompressFilter::new(
        small,
        concatenated,
        write_seekable,
        !persistent,
    ))
}

fn int_param(
    params: &Value,
    key: &str,
    type_msg: &str,
    range: std::ops::RangeInclusive<i64>,
    range_msg: &str,
) -> Result<Option<i32>, ()> {
    let Some(v) = find(table(params), key) else {
        return Ok(None);
    };
    let Some(n) = try_get_long(v) else {
        diag::warning(format!(
            "{type_msg} must be of type int, {} given",
            type_name(v)
        ));
        return Err(());
    };
    if !range.contains(&n) {
        diag::warning(format!("{range_msg}, {n} given"));
        return Err(());
    }
    Ok(i32::try_from(n).ok())
}

fn create_compress(params: Option<&Value>, persistent: bool) -> Option<Box<dyn StreamFilter>> {
    let mut write_seekable = Seekable::Always;
    let mut block_size = DEFAULT_BLOCKSIZE;
    let mut work_factor = DEFAULT_WORKFACTOR;
    if let Some(p) = params {
        if !matches!(p, Value::Array(_) | Value::Object { .. }) {
            diag::warning(format!(
                "Filter parameters for bzip2.compress filter must be of type array|object, {} given",
                type_name(p)
            ));
            return None;
        }
        if matches!(p, Value::Object { .. }) {
            deprecate_object("bzip2.compress");
        }
        write_seekable = parse_write_seek_mode(Some(p))?;
        if let Some(b) = int_param(
            p,
            "blocks",
            "Number of blocks parameter",
            1..=9,
            "Number of blocks to allocate must be between 1 and 9",
        )
        .ok()?
        {
            block_size = b;
        }
        if let Some(w) = int_param(
            p,
            "work",
            "Work factor parameter",
            0..=250,
            "Work factor must be between 0 and 250",
        )
        .ok()?
        {
            work_factor = w;
        }
    }
    CompressFilter::new(block_size, work_factor, write_seekable, !persistent)
        .map(|f| f as Box<dyn StreamFilter>)
}

impl FilterFactory for Bz2FilterFactory {
    fn create(
        &self,
        name: &str,
        params: Option<&Value>,
        persistent: bool,
    ) -> Option<Box<dyn StreamFilter>> {
        if name.eq_ignore_ascii_case("bzip2.decompress") {
            create_decompress(params, persistent)
        } else if name.eq_ignore_ascii_case("bzip2.compress") {
            create_compress(params, persistent)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use php_streams::filter::{ChainKind, FilterChain};
    use php_streams::value::Key;

    const TEXT: &[u8] = b"I am the very model of a modern major general, I've information vegetable, animal, and mineral.";
    const B64: &str = "QlpoNDFBWSZTWRN6QG0AAAoVgECFACA395UgIABIintI1N6mpowIQ0E1MTTAQGYTNcRyMZm5kgW3ib7hVboE7Tmqj3ToGZ5G3q1ZauD2G58hibSck8KS95EEAbx1Cn+LuSKcKEgJvSA2gA==";

    fn b64(s: &str) -> Vec<u8> {
        let alpha = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = Vec::new();
        let mut acc = 0u32;
        let mut bits = 0;
        for c in s.bytes().filter(|&c| c != b'=') {
            let v = u32::try_from(alpha.iter().position(|&a| a == c).unwrap()).unwrap();
            acc = (acc << 6) | v;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push(u8::try_from((acc >> bits) & 0xff).unwrap());
            }
        }
        out
    }

    fn run(
        f: &mut dyn StreamFilter,
        chunks: &[&[u8]],
        flags: FilterFlags,
    ) -> (FilterStatus, Vec<u8>) {
        let mut env = FilterEnv::detached(ChainKind::Write);
        let mut input: Brigade = chunks.iter().map(|c| Bucket::new(*c)).collect();
        let mut out = Brigade::new();
        let st = f.filter(&mut env, &mut input, &mut out, None, flags);
        (st, out.into_iter().flat_map(|b| b.data).collect())
    }

    fn create(name: &str, params: Option<&Value>) -> Option<Box<dyn StreamFilter>> {
        Bz2FilterFactory.create(name, params, false)
    }

    #[test]
    fn compress_matches_phpt() {
        // bz2_filter_compress.phpt: fwrite + fclose.
        let mut c = create("bzip2.compress", None).unwrap();
        let (st, a) = run(c.as_mut(), &[TEXT], FilterFlags::Normal);
        assert_eq!(st, FilterStatus::FeedMe);
        let (_, b) = run(c.as_mut(), &[], FilterFlags::FlushClose);
        assert_eq!([a, b].concat(), b64(B64));
    }

    #[test]
    fn decompress_matches_phpt() {
        let mut d = create("bzip2.decompress", None).unwrap();
        let data = b64(B64);
        let (_, out) = run(d.as_mut(), &[&data[..30], &data[30..]], FilterFlags::Normal);
        assert_eq!(out, TEXT);
    }

    #[test]
    fn bug75776_prefix() {
        let text = b"0123456789abcdef".repeat(1000);
        let mut c = create("bzip2.compress", None).unwrap();
        let (st, out) = run(c.as_mut(), &[&text], FilterFlags::Normal);
        assert_eq!((st, out.len()), (FilterStatus::FeedMe, 0));
        // rewind() flushes the write chain incrementally (BZ_FLUSH).
        let (_, out) = run(c.as_mut(), &[], FilterFlags::FlushInc);
        let hex = out.iter().fold(String::new(), |mut acc, b| {
            use std::fmt::Write as _;
            let _ = write!(acc, "{b:02x}");
            acc
        });
        assert_eq!(hex, "425a68343141592653599fe7bbbf0001f389007fe03f002000902980026826aa80003ea9061520c6a41954833a9069520d6a41b54837a9071520e6a41d5483ba9079520f6a41f548");
    }

    #[test]
    fn concatenated_streams() {
        let crate::Output::Data(one) = crate::bzcompress(b"first ", 4, 0).unwrap() else {
            unreachable!()
        };
        let crate::Output::Data(two) = crate::bzcompress(b"second", 4, 0).unwrap() else {
            unreachable!()
        };
        let both = [one, two].concat();
        let p = Value::Array(vec![(Key::str("concatenated"), Value::Bool(true))]);
        let mut d = create("bzip2.decompress", Some(&p)).unwrap();
        assert_eq!(
            run(d.as_mut(), &[&both], FilterFlags::Normal).1,
            b"first second"
        );
        let mut d = create("bzip2.decompress", Some(&Value::Bool(true))).unwrap();
        assert_eq!(run(d.as_mut(), &[&both], FilterFlags::Normal).1, b"first ");
    }

    #[test]
    fn corrupt_and_truncated() {
        let _ = diag::take();
        let plain = b"The quick brown fox jumps over the lazy dog.";
        let crate::Output::Data(c) = crate::bzcompress(plain, 4, 0).unwrap() else {
            unreachable!()
        };
        assert_eq!(c.len(), 81);
        let mut bad = c.clone();
        bad[81 - 15] = b'X';
        let mut d = create("bzip2.decompress", None).unwrap();
        assert_eq!(
            run(d.as_mut(), &[&bad], FilterFlags::Normal).0,
            FilterStatus::ErrFatal
        );
        assert_eq!(diag::take()[0].text(), "bzip2 decompression failed");
        let mut d = create("bzip2.decompress", None).unwrap();
        let (st, out) = run(d.as_mut(), &[&c[..61]], FilterFlags::FlushClose);
        assert_eq!(st, FilterStatus::FeedMe);
        assert_eq!(out, b"");
    }

    #[test]
    fn param_errors() {
        let _ = diag::take();
        let cases: Vec<(Value, &str)> = vec![
            (Value::str("not an array"), "Filter parameters for bzip2.compress filter must be of type array|object, string given"),
            (Value::Array(vec![(Key::str("blocks"), Value::str("not an int"))]), "Number of blocks parameter must be of type int, string given"),
            (Value::Array(vec![(Key::str("blocks"), Value::str("15"))]), "Number of blocks to allocate must be between 1 and 9, 15 given"),
            (Value::Array(vec![(Key::str("blocks"), Value::str("0"))]), "Number of blocks to allocate must be between 1 and 9, 0 given"),
            (Value::Array(vec![(Key::str("work"), Value::str("not an int"))]), "Work factor parameter must be of type int, string given"),
            (Value::Array(vec![(Key::str("work"), Value::str("251"))]), "Work factor must be between 0 and 250, 251 given"),
            (Value::Array(vec![(Key::str("work"), Value::str("-1"))]), "Work factor must be between 0 and 250, -1 given"),
            (Value::Array(vec![(Key::str("write_seek_mode"), Value::str("nope"))]), "\"write_seek_mode\" filter parameter must be one of \"preserve\", \"reset\", or \"strict\""),
        ];
        for (p, msg) in cases {
            assert!(create("bzip2.compress", Some(&p)).is_none());
            assert_eq!(diag::take()[0].text(), msg);
        }
        assert!(create("bzip2.decompress", Some(&Value::str("x"))).is_none());
        assert_eq!(
            diag::take()[0].text(),
            "Filter parameters for bzip2.decompress filter must be of type array|object|bool, string given"
        );
        assert!(create("bzip2.i_dont_exist", None).is_none());
        let obj = Value::Object {
            class: "ParamsCompress".into(),
            string_value: None,
        };
        assert!(create("bzip2.compress", Some(&obj)).is_some());
        assert!(create("bzip2.decompress", Some(&obj)).is_some());
        let d: Vec<String> = diag::take().iter().map(Diagnostic::text).collect();
        assert_eq!(d, [
            "Passing an object for filter parameters for bzip2.compress is deprecated, call get_object_vars() first instead",
            "Passing an object for filter parameters for bzip2.decompress is deprecated, call get_object_vars() first instead",
        ]);
        let p = Value::Array(vec![(Key::str("write_seek_mode"), Value::str("strict"))]);
        assert_eq!(
            create("bzip2.compress", Some(&p)).unwrap().write_seekable(),
            Seekable::Never
        );
    }

    #[test]
    fn seek_and_chain() {
        let mut env = FilterEnv::detached(ChainKind::Read);
        let mut d = create("bzip2.decompress", None).unwrap();
        let data = b64(B64);
        assert_eq!(
            &run(d.as_mut(), &[&data], FilterFlags::Normal).1[..20],
            b"I am the very model "
        );
        assert!(d.seek(&mut env, 0, 0));
        assert_eq!(run(d.as_mut(), &[&data], FilterFlags::Normal).1, TEXT);
        let mut c = create("bzip2.compress", None).unwrap();
        run(c.as_mut(), &[b"discard me"], FilterFlags::Normal);
        assert!(c.seek(&mut env, 0, 0));
        let (_, a) = run(c.as_mut(), &[TEXT], FilterFlags::Normal);
        let (_, b) = run(c.as_mut(), &[], FilterFlags::FlushClose);
        assert_eq!([a, b].concat(), b64(B64));

        let mut reg = FilterRegistry::new();
        assert!(register_filters(&mut reg));
        let mut chain = FilterChain::default();
        chain.push_back(reg.create("bzip2.compress", None, false).unwrap());
        chain.push_back(reg.create("bzip2.decompress", None, false).unwrap());
        let mut env = FilterEnv::detached(ChainKind::Write);
        // fwrite() (normal), then fclose() (closing flush with no data).
        let (st, out) = chain.run(
            0,
            &mut env,
            Brigade::from(vec![Bucket::new("Hello world, hopefully not broken\n")]),
            None,
            FilterFlags::Normal,
        );
        assert_eq!((st, out.len()), (FilterStatus::FeedMe, 0));
        let (st, out) = chain.run(0, &mut env, Brigade::new(), None, FilterFlags::FlushClose);
        assert_eq!(st, FilterStatus::PassOn);
        assert_eq!(
            out.into_iter().flat_map(|b| b.data).collect::<Vec<_>>(),
            b"Hello world, hopefully not broken\n"
        );
        // Like PHP, data arriving together with the closing flush makes
        // BZ2_bzCompress() return BZ_STREAM_END, which the filter treats as
        // a failure.
        let mut c = create("bzip2.compress", None).unwrap();
        assert_eq!(
            run(c.as_mut(), &[b"x"], FilterFlags::FlushClose).0,
            FilterStatus::ErrFatal
        );
    }

    /// Each filter allocates C's `php_bz2_filter_data` (128 bytes on
    /// x86-64), `inbuf` and `outbuf` (2048 each) and libbz2's state,
    /// counted unless the stream is persistent, and frees them when
    /// destroyed. The figures are PHP 8.5's `memory_get_usage()` deltas,
    /// less the 112 bytes any filter costs (the `string.rot13` control).
    #[test]
    fn filters_allocate_as_c() {
        use crate::charge::{noise, on_own_heap, usage};
        on_own_heap(|| {
            assert_eq!(std::mem::size_of::<DecompressFilter>(), FILTER_DATA_SIZE);
            assert_eq!(std::mem::size_of::<CompressFilter>(), FILTER_DATA_SIZE);
            // The stream of bz2_filter_compress.phpt, block size 4.
            let data = b64(B64);
            let base = usage();
            let mut d = create("bzip2.decompress", None).unwrap();
            assert_eq!(usage() - base, 4224);
            // libbz2's state, then `tt` with the stream header; both go
            // at the end of the stream.
            let (_, out) = run(d.as_mut(), &[&data[..4]], FilterFlags::Normal);
            assert_eq!(out, b"");
            assert_eq!(usage() - base, 4224 + 65_536 + 1_601_536);
            assert_eq!(run(d.as_mut(), &[&data[4..]], FilterFlags::Normal).1, TEXT);
            assert_eq!(usage() - base, 4224);
            drop(d);
            assert_eq!(usage(), base);

            let p = Value::Array(vec![(Key::str("blocks"), Value::Int(1))]);
            let noise = noise(150_000);
            let base = usage();
            let mut c = create("bzip2.compress", Some(&p)).unwrap();
            assert_eq!(usage() - base, 1_130_624);
            for (chunk, flags) in [
                (TEXT, FilterFlags::FlushInc),
                (&noise[..], FilterFlags::Normal),
                (b"", FilterFlags::FlushClose),
            ] {
                let (_, out) = run(c.as_mut(), &[chunk], flags);
                drop(out);
                assert_eq!(usage() - base, 1_130_624);
            }
            drop(c);
            assert_eq!(usage(), base);

            // Persistent: only the box counts here (C counts nothing).
            let f = Bz2FilterFactory
                .create("bzip2.compress", None, true)
                .unwrap();
            assert_eq!(usage() - base, FILTER_DATA_SIZE);
            drop(f);
            let f = Bz2FilterFactory
                .create("bzip2.decompress", None, true)
                .unwrap();
            assert_eq!(usage() - base, FILTER_DATA_SIZE);
            drop(f);
            assert_eq!(usage(), base);
        });
    }

    /// C copies each output bucket with `estrndup()`: a byte longer, so
    /// a full 2048-byte one takes the 2560-byte size class.
    #[test]
    fn output_buckets_are_estrndup_sized() {
        use crate::charge::{noise, of, on_own_heap};
        /// The buckets of one filter call.
        fn buckets(f: &mut dyn StreamFilter, data: &[u8], flags: FilterFlags) -> Brigade {
            let mut env = FilterEnv::detached(ChainKind::Write);
            let mut input: Brigade = [Bucket::new(data)].into();
            let mut out = Brigade::new();
            f.filter(&mut env, &mut input, &mut out, None, flags);
            out
        }
        on_own_heap(|| {
            assert_eq!((of(2048), of(2048 + 1)), (2048, 2560));
            let p = Value::Array(vec![(Key::str("blocks"), Value::Int(1))]);
            let noise = noise(150_000);
            let mut c = create("bzip2.compress", Some(&p)).unwrap();
            let mut out = buckets(c.as_mut(), &noise, FilterFlags::Normal);
            out.extend(buckets(c.as_mut(), b"", FilterFlags::FlushClose));
            let z: Vec<u8> = out.iter().flat_map(|b| b.data.iter().copied()).collect();
            let mut d = create("bzip2.decompress", None).unwrap();
            let back = buckets(d.as_mut(), &z, FilterFlags::Normal);
            for (name, out) in [("compress", &out), ("decompress", &back)] {
                assert!(
                    out.iter().filter(|b| b.data.len() == BUF_LEN).count() > 50,
                    "{name}"
                );
                for b in out {
                    assert_eq!(b.data.capacity(), b.data.len() + 1, "{name}");
                }
            }
            let back: Vec<u8> = back.into_iter().flat_map(|b| b.data).collect();
            assert_eq!(back, noise);
        });
    }

    #[test]
    fn fflush_then_close() {
        // bug81092: fwrite + fflush + stream_filter_remove.
        let data: Vec<u8> = (0..8192u32)
            .map(|i| u8::try_from(i * 7 % 251).unwrap())
            .collect();
        let p = Value::Array(vec![
            (Key::str("blocks"), Value::Int(9)),
            (Key::str("work"), Value::Int(0)),
        ]);
        let mut c = create("bzip2.compress", Some(&p)).unwrap();
        let mut all = run(c.as_mut(), &[&data], FilterFlags::Normal).1;
        all.extend(run(c.as_mut(), &[], FilterFlags::FlushInc).1);
        all.extend(run(c.as_mut(), &[], FilterFlags::FlushClose).1);
        let crate::Output::Data(back) = crate::bzdecompress(&all, false).unwrap() else {
            panic!()
        };
        assert_eq!(back, data);
    }
}
