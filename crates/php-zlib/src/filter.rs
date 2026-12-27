// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The `zlib.inflate` and `zlib.deflate` stream filters
//! (`ext/zlib/zlib_filter.c`), implementing `php-streams`'
//! [`StreamFilter`] protocol. Register them with [`register_filters`].

use std::rc::Rc;

use php_streams::diag::{self, Diagnostic, Severity};
use php_streams::filter::{
    parse_write_seek_mode, Brigade, Bucket, FilterEnv, FilterFactory, FilterFlags, FilterRegistry,
    FilterStatus, Seekable, StreamFilter,
};
use php_streams::value::Value;

use crate::constants::{z_error, MAX_MEM_LEVEL, MAX_WBITS};
use crate::zlib::ZStream;

const Z_OK: i32 = 0;
const Z_STREAM_END: i32 = 1;
const Z_BUF_ERROR: i32 = -5;
const Z_NO_FLUSH: i32 = 0;
const Z_SYNC_FLUSH: i32 = 2;
const Z_FULL_FLUSH: i32 = 3;
const Z_FINISH: i32 = 4;

/// Size of the filters' input and output buffers (`inbuf_len`,
/// `outbuf_len`).
const BUF_LEN: usize = 0x8000;

/// `sizeof(php_zlib_filter_data)` on LP64 targets: the 112-byte
/// `z_stream`, the two buffers and their lengths, `windowBits`,
/// `persistent` and `finished`. C allocates one with `pecalloc()` for each
/// filter, then its two buffers, then zlib's state; each filter's box here
/// takes its place and is padded to its size, so that `memory_get_usage()`
/// with a filter open is C's.
const FILTER_DATA_SIZE: usize = 152;

/// Registers the `zlib.*` filter factory (`PHP_MINIT_FUNCTION(zlib)`).
pub fn register_filters(reg: &mut FilterRegistry) -> bool {
    reg.register("zlib.*", Rc::new(ZlibFilterFactory))
}

/// `php_zlib_filter_data`, less what C keeps only to free with the right
/// allocator. Its fields drop in the dtors' order: zlib's state, then the
/// buffers.
#[derive(Debug)]
struct Data {
    z: ZStream,
    /// Input is copied here before each `inflate()`/`deflate()` call, as C
    /// copies each bucket's bytes into `inbuf`.
    inbuf: Vec<u8>,
    outbuf: Vec<u8>,
    window_bits: i32,
    finished: bool,
    write_seekable: Seekable,
}

impl Data {
    /// `php_zlib_filter_data_new()`: the data, then `inbuf`, then
    /// `outbuf`. zlib's state comes after, from the caller.
    fn alloc<T>(
        window_bits: i32,
        write_seekable: Seekable,
        wrap: impl FnOnce(Data) -> T,
    ) -> Box<T> {
        Box::new(wrap(Data {
            z: ZStream::ended(),
            inbuf: Vec::new(),
            outbuf: Vec::new(),
            window_bits,
            finished: false,
            write_seekable,
        }))
    }

    fn buffers(&mut self) {
        self.inbuf = vec![0; BUF_LEN];
        self.outbuf = vec![0; BUF_LEN];
    }

    /// Copies up to `BUF_LEN` bytes of `src` into `inbuf` and runs one
    /// `inflate()` or `deflate()` call on them into `outbuf`; the output,
    /// if any, goes to `out` as one bucket.
    fn step(
        &mut self,
        src: &[u8],
        flush: i32,
        inflate: bool,
        out: &mut Brigade,
    ) -> (i32, usize, bool) {
        let n = src.len().min(BUF_LEN);
        self.inbuf[..n].copy_from_slice(&src[..n]);
        let step = if inflate {
            self.z.inflate(&self.inbuf[..n], &mut self.outbuf, flush)
        } else {
            self.z.deflate(&self.inbuf[..n], &mut self.outbuf, flush)
        };
        let emitted = step.produced > 0;
        if emitted {
            out.push_back(Bucket::new(&self.outbuf[..step.produced]));
        }
        (step.status, step.consumed, emitted)
    }
}

/// The `zlib.inflate` filter.
#[derive(Debug)]
pub struct InflateFilter {
    d: Data,
    /// Pads the box to C's `php_zlib_filter_data`.
    _c_size: [u8; FILTER_DATA_SIZE - std::mem::size_of::<Data>()],
}

impl InflateFilter {
    /// Creates the filter with the given `windowBits` (`-15` = raw deflate,
    /// `15` zlib, `31` gzip, `47` auto-detect).
    pub fn new(window_bits: i32, write_seekable: Seekable) -> Option<Box<Self>> {
        let mut f = Data::alloc(window_bits, write_seekable, |d| InflateFilter {
            d,
            _c_size: [0; FILTER_DATA_SIZE - std::mem::size_of::<Data>()],
        });
        f.d.buffers();
        f.d.z = ZStream::inflate_init(window_bits).ok()?;
        Some(f)
    }
}

impl StreamFilter for InflateFilter {
    fn label(&self) -> &'static str {
        "zlib.inflate"
    }

    fn filter(
        &mut self,
        _env: &mut FilterEnv,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: Option<&mut usize>,
        flags: FilterFlags,
    ) -> FilterStatus {
        let d = &mut self.d;
        let mut exit = FilterStatus::FeedMe;
        let mut total = 0usize;
        let flush = if flags.is_closing() {
            Z_FINISH
        } else {
            Z_SYNC_FLUSH
        };
        while let Some(bucket) = input.pop_front() {
            let data = bucket.data;
            let mut bin = 0usize;
            while bin < data.len() && !d.finished {
                // Output is unbounded relative to the input: stop once a
                // memory_limit violation is pending (`ZEND_HAS_OOM()`).
                if php_memlimit::is_pending() {
                    break;
                }
                let (status, used, emitted) = d.step(&data[bin..], flush, true, output);
                if status == Z_STREAM_END {
                    d.z.end();
                    d.finished = true;
                    exit = FilterStatus::PassOn;
                } else if status != Z_OK && status != Z_BUF_ERROR {
                    drop(data);
                    diag::notice(format!("zlib: {}", z_error(status)));
                    return FilterStatus::ErrFatal;
                }
                bin += used;
                if emitted {
                    exit = FilterStatus::PassOn;
                }
            }
            total += data.len();
        }
        if !d.finished && flags.is_closing() {
            let mut status = Z_OK;
            while status == Z_OK && !php_memlimit::is_pending() {
                let (st, _, emitted) = d.step(&[], Z_FINISH, true, output);
                status = st;
                if emitted {
                    exit = FilterStatus::PassOn;
                }
            }
        }
        if let Some(c) = consumed {
            *c = total;
        }
        exit
    }

    fn seek(&mut self, _env: &mut FilterEnv, _offset: i64, _whence: i32) -> bool {
        let d = &mut self.d;
        if d.finished {
            if d.z.inflate_reinit(d.window_bits) != Z_OK {
                diag::warning("zlib.inflate: failed to reinitialize inflation state");
                return false;
            }
        } else if d.z.reset() != Z_OK {
            diag::warning("zlib.inflate: failed to reset inflation state");
            return false;
        }
        d.finished = false;
        true
    }

    fn read_seekable(&self) -> Seekable {
        Seekable::Start
    }

    fn write_seekable(&self) -> Seekable {
        self.d.write_seekable
    }
}

/// The `zlib.deflate` filter.
#[derive(Debug)]
pub struct DeflateFilter {
    /// Its `finished` says no flush is pending.
    d: Data,
    /// Pads the box to C's `php_zlib_filter_data`.
    _c_size: [u8; FILTER_DATA_SIZE - std::mem::size_of::<Data>()],
}

impl DeflateFilter {
    /// Creates the filter (`deflateInit2(level, Z_DEFLATED, window_bits,
    /// mem_level, Z_DEFAULT_STRATEGY)`).
    pub fn new(
        level: i32,
        window_bits: i32,
        mem_level: i32,
        write_seekable: Seekable,
    ) -> Option<Box<Self>> {
        let mut f = Data::alloc(window_bits, write_seekable, |d| DeflateFilter {
            d,
            _c_size: [0; FILTER_DATA_SIZE - std::mem::size_of::<Data>()],
        });
        f.d.buffers();
        f.d.z = ZStream::deflate_init(level, window_bits, mem_level, 0).ok()?;
        f.d.finished = true;
        Some(f)
    }
}

impl StreamFilter for DeflateFilter {
    fn label(&self) -> &'static str {
        "zlib.deflate"
    }

    fn filter(
        &mut self,
        _env: &mut FilterEnv,
        input: &mut Brigade,
        output: &mut Brigade,
        consumed: Option<&mut usize>,
        flags: FilterFlags,
    ) -> FilterStatus {
        let d = &mut self.d;
        let mut exit = FilterStatus::FeedMe;
        let mut total = 0usize;
        let flush_mode = match flags {
            FilterFlags::FlushClose => Z_FULL_FLUSH,
            FilterFlags::FlushInc => Z_SYNC_FLUSH,
            FilterFlags::Normal => Z_NO_FLUSH,
        };
        while let Some(bucket) = input.pop_front() {
            let data = bucket.data;
            let mut bin = 0usize;
            while bin < data.len() {
                d.finished = flush_mode != Z_NO_FLUSH;
                let (status, used, emitted) = d.step(&data[bin..], flush_mode, false, output);
                if status != Z_OK {
                    return FilterStatus::ErrFatal;
                }
                bin += used;
                if emitted {
                    exit = FilterStatus::PassOn;
                }
            }
            total += data.len();
        }
        if flags.is_closing() || (flags == FilterFlags::FlushInc && !d.finished) {
            let flush = if flags.is_closing() {
                Z_FINISH
            } else {
                Z_SYNC_FLUSH
            };
            let mut status = Z_OK;
            while status == Z_OK {
                let (st, _, emitted) = d.step(&[], flush, false, output);
                status = st;
                d.finished = true;
                if emitted {
                    exit = FilterStatus::PassOn;
                }
            }
        }
        if let Some(c) = consumed {
            *c = total;
        }
        exit
    }

    fn seek(&mut self, _env: &mut FilterEnv, _offset: i64, _whence: i32) -> bool {
        if self.d.z.reset() != Z_OK {
            diag::warning("zlib.deflate: failed to reset deflation state");
            return false;
        }
        self.d.finished = true;
        true
    }

    fn read_seekable(&self) -> Seekable {
        Seekable::Start
    }

    fn write_seekable(&self) -> Seekable {
        self.d.write_seekable
    }
}

/// The `zlib.*` factory (`php_zlib_filter_create()`).
///
/// PHP reads an object parameter's properties after a deprecation; since
/// [`Value::Object`] carries no properties, an object is treated as an empty
/// table here (the VM should convert objects to arrays first to get PHP's
/// full behaviour).
#[derive(Debug, Clone, Copy, Default)]
pub struct ZlibFilterFactory;

fn options_of(params: &Value) -> &[(php_streams::value::Key, Value)] {
    params.as_array().unwrap_or(&[])
}

fn warn_compression(msg: String) {
    diag::warning(msg);
}

fn check_level(tmp: i64) -> Option<i32> {
    if (-1..=9).contains(&tmp) {
        Some(i32::try_from(tmp).unwrap_or(-1))
    } else {
        warn_compression(format!(
            "Compression level must be between -1 and 9, {tmp} given"
        ));
        None
    }
}

impl FilterFactory for ZlibFilterFactory {
    #[allow(clippy::too_many_lines)]
    fn create(
        &self,
        name: &str,
        params: Option<&Value>,
        _persistent: bool,
    ) -> Option<Box<dyn StreamFilter>> {
        if name.eq_ignore_ascii_case("zlib.inflate") {
            let mut write_seekable = Seekable::Always;
            let mut window_bits = -MAX_WBITS;
            if let Some(p) = params {
                match p {
                    Value::Array(_) | Value::Object { .. } => {
                        if matches!(p, Value::Object { .. }) {
                            diag::emit(Diagnostic::new(
                                Severity::Deprecated,
                                "Passing an object for filter parameters for zlib.inflate is deprecated, call get_object_vars() first instead",
                            ));
                        }
                        write_seekable = parse_write_seek_mode(params)?;
                        if let Some(v) = crate::conv::find(options_of(p), "window") {
                            let Some(tmp) = crate::conv::try_get_long(v) else {
                                warn_compression(format!(
                                    "Window size must be of type int, {} given",
                                    crate::conv::type_name(v)
                                ));
                                return None;
                            };
                            if (-i64::from(MAX_WBITS)..=i64::from(MAX_WBITS) + 32).contains(&tmp) {
                                window_bits = i32::try_from(tmp).unwrap_or(-MAX_WBITS);
                            } else {
                                warn_compression(format!(
                                    "Window size must be between {} and {}, {tmp} given",
                                    -MAX_WBITS,
                                    MAX_WBITS + 32
                                ));
                                return None;
                            }
                        }
                    }
                    _ => {
                        warn_compression(format!(
                            "Filter parameters for zlib.inflate filter must be of type array, {} given",
                            crate::conv::type_name(p)
                        ));
                        return None;
                    }
                }
            }
            InflateFilter::new(window_bits, write_seekable).map(|f| f as Box<dyn StreamFilter>)
        } else if name.eq_ignore_ascii_case("zlib.deflate") {
            let mut write_seekable = Seekable::Always;
            let mut level = -1i32;
            let mut window_bits = -MAX_WBITS;
            let mut mem_level = MAX_MEM_LEVEL;
            match params {
                None => {}
                Some(p @ (Value::Array(_) | Value::Object { .. })) => {
                    if matches!(p, Value::Object { .. }) {
                        diag::emit(Diagnostic::new(
                            Severity::Deprecated,
                            "Passing an object for filter parameters for zlib.deflate is deprecated, call get_object_vars() first instead",
                        ));
                    }
                    write_seekable = parse_write_seek_mode(params)?;
                    let ht = options_of(p);
                    if let Some(v) = crate::conv::find(ht, "memory") {
                        let Some(tmp) = crate::conv::try_get_long(v) else {
                            warn_compression(format!(
                                "Memory level must be of type int, {} given",
                                crate::conv::type_name(v)
                            ));
                            return None;
                        };
                        if (1..=i64::from(MAX_MEM_LEVEL)).contains(&tmp) {
                            mem_level = i32::try_from(tmp).unwrap_or(MAX_MEM_LEVEL);
                        } else {
                            warn_compression(format!(
                                "Memory level must be between 1 and {MAX_MEM_LEVEL}, {tmp} given"
                            ));
                            return None;
                        }
                    }
                    if let Some(v) = crate::conv::find(ht, "window") {
                        let Some(tmp) = crate::conv::try_get_long(v) else {
                            warn_compression(format!(
                                "Window size must be of type int, {} given",
                                crate::conv::type_name(v)
                            ));
                            return None;
                        };
                        if (-i64::from(MAX_WBITS)..=i64::from(MAX_WBITS) + 16).contains(&tmp) {
                            window_bits = i32::try_from(tmp).unwrap_or(-MAX_WBITS);
                        } else {
                            warn_compression(format!(
                                "Window size must be between {} and {}, {tmp} given",
                                -MAX_WBITS,
                                MAX_WBITS + 16
                            ));
                            return None;
                        }
                    }
                    if let Some(v) = crate::conv::find(ht, "level") {
                        let Some(tmp) = crate::conv::try_get_long(v) else {
                            warn_compression(format!(
                                "Compression level must be of type int, {} given",
                                crate::conv::type_name(v)
                            ));
                            return None;
                        };
                        level = check_level(tmp)?;
                    }
                }
                Some(v @ (Value::Str(_) | Value::Float(_) | Value::Int(_))) => {
                    let Some(tmp) = crate::conv::try_get_long(v) else {
                        warn_compression(format!(
                            "Filter parameters for zlib.deflate filter must be of type array|int, {} given",
                            crate::conv::type_name(v)
                        ));
                        return None;
                    };
                    level = check_level(tmp)?;
                }
                Some(v) => {
                    warn_compression(format!(
                        "Filter parameters for zlib.deflate filter must be of type array|int, {} given",
                        crate::conv::type_name(v)
                    ));
                    return None;
                }
            }
            DeflateFilter::new(level, window_bits, mem_level, write_seekable)
                .map(|f| f as Box<dyn StreamFilter>)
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

    fn run(
        f: &mut dyn StreamFilter,
        chunks: &[&[u8]],
        flags: FilterFlags,
    ) -> (FilterStatus, Vec<u8>) {
        let mut env = FilterEnv::detached(ChainKind::Read);
        let mut input: Brigade = chunks.iter().map(|c| Bucket::new(*c)).collect();
        let mut out = Brigade::new();
        let st = f.filter(&mut env, &mut input, &mut out, None, flags);
        (st, out.into_iter().flat_map(|b| b.data).collect())
    }

    fn create(name: &str, params: Option<&Value>) -> Option<Box<dyn StreamFilter>> {
        ZlibFilterFactory.create(name, params, false)
    }

    #[test]
    fn deflate_then_inflate() {
        let text = b"I am the very model of a modern major general, I've information vegetable, animal, and mineral.";
        let mut d = create("zlib.deflate", None).unwrap();
        let (st, mid) = run(d.as_mut(), &[text], FilterFlags::Normal);
        assert_eq!(st, FilterStatus::FeedMe);
        assert_eq!(mid, [] as [u8; 0]);
        let (st, packed) = run(d.as_mut(), &[], FilterFlags::FlushClose);
        assert_eq!(st, FilterStatus::PassOn);
        assert_eq!(crate::codec::gzinflate(&packed, 0).unwrap(), text);
        // PHP: fwrite + fclose through zlib.deflate on php://memory.
        assert_eq!(
            packed,
            crate::codec::gzdeflate(text, -1, crate::constants::ZLIB_ENCODING_RAW).unwrap()
        );
        let mut i = create("ZLIB.INFLATE", None).unwrap();
        let (st, plain) = run(
            i.as_mut(),
            &[&packed[..10], &packed[10..]],
            FilterFlags::Normal,
        );
        assert_eq!(st, FilterStatus::PassOn);
        assert_eq!(plain, text);
    }

    #[test]
    fn inflate_error_notice() {
        let _ = diag::take();
        let mut i = create("zlib.inflate", None).unwrap();
        let (st, _) = run(
            i.as_mut(),
            &[b"\xff\xff\xff\xff garbage"],
            FilterFlags::Normal,
        );
        assert_eq!(st, FilterStatus::ErrFatal);
        let d = diag::take();
        assert_eq!(d[0].text(), "zlib: data error");
        assert_eq!(d[0].severity, Severity::Notice);
    }

    #[test]
    fn gzip_window_param() {
        let gz = crate::codec::gzencode(b"The quick brown fox", -1, 31).unwrap();
        let p = Value::Array(vec![(Key::str("window"), Value::Int(31))]);
        let mut i = create("zlib.inflate", Some(&p)).unwrap();
        let (_, plain) = run(i.as_mut(), &[&gz], FilterFlags::Normal);
        assert_eq!(plain, b"The quick brown fox");
        let mut d = create("zlib.deflate", Some(&p)).unwrap();
        let (_, out) = run(d.as_mut(), &[b"abc"], FilterFlags::FlushClose);
        assert_eq!(crate::codec::gzdecode(&out, 0).unwrap(), b"abc");
    }

    #[test]
    fn param_warnings() {
        let _ = diag::take();
        assert!(create("zlib.deflate", Some(&Value::Int(10))).is_none());
        assert!(create("zlib.deflate", Some(&Value::Bool(true))).is_none());
        assert!(create(
            "zlib.deflate",
            Some(&Value::Array(vec![(Key::str("memory"), Value::Int(0))]))
        )
        .is_none());
        assert!(create(
            "zlib.deflate",
            Some(&Value::Array(vec![(Key::str("window"), Value::Int(99))]))
        )
        .is_none());
        assert!(create(
            "zlib.deflate",
            Some(&Value::Array(vec![(Key::str("level"), Value::Int(-5))]))
        )
        .is_none());
        let p = Value::Array(vec![(Key::str("window"), Value::Int(48))]);
        assert!(create("zlib.inflate", Some(&p)).is_none());
        let texts: Vec<String> = diag::take().iter().map(Diagnostic::text).collect();
        assert_eq!(
            texts,
            [
                "Compression level must be between -1 and 9, 10 given",
                "Filter parameters for zlib.deflate filter must be of type array|int, bool given",
                "Memory level must be between 1 and 9, 0 given",
                "Window size must be between -15 and 31, 99 given",
                "Compression level must be between -1 and 9, -5 given",
                "Window size must be between -15 and 47, 48 given",
            ]
        );
        assert!(create("zlib.nope", None).is_none());
        let obj = Value::Object {
            class: "stdClass".into(),
            string_value: None,
        };
        assert!(create("zlib.inflate", Some(&obj)).is_some());
        assert_eq!(
            diag::take()[0].text(),
            "Passing an object for filter parameters for zlib.inflate is deprecated, call get_object_vars() first instead"
        );
        let bad = Value::Array(vec![(Key::str("write_seek_mode"), Value::str("nope"))]);
        assert!(create("zlib.deflate", Some(&bad)).is_none());
    }

    #[test]
    fn seek_resets() {
        let packed = crate::codec::gzdeflate(b"hello world", -1, -15).unwrap();
        let mut i = create("zlib.inflate", None).unwrap();
        let mut env = FilterEnv::detached(ChainKind::Read);
        assert_eq!(
            run(i.as_mut(), &[&packed], FilterFlags::Normal).1,
            b"hello world"
        );
        assert!(i.seek(&mut env, 0, 0));
        assert_eq!(
            run(i.as_mut(), &[&packed], FilterFlags::Normal).1,
            b"hello world"
        );
        assert_eq!(i.read_seekable(), Seekable::Start);
        let mut d = create("zlib.deflate", None).unwrap();
        run(d.as_mut(), &[b"xxx"], FilterFlags::Normal);
        assert!(d.seek(&mut env, 0, 0));
        let (_, out) = run(d.as_mut(), &[b"abc"], FilterFlags::FlushClose);
        assert_eq!(crate::codec::gzinflate(&out, 0).unwrap(), b"abc");
    }

    #[test]
    fn oracle_fflush_sequence() {
        // fwrite, fflush, fwrite, stream_filter_remove() (PHP 8.3 oracle).
        let mut d = create("zlib.deflate", Some(&Value::Int(9))).unwrap();
        let mut all = run(d.as_mut(), &[b"hello world "], FilterFlags::Normal).1;
        all.extend(run(d.as_mut(), &[], FilterFlags::FlushInc).1);
        all.extend(run(d.as_mut(), &[b"hello again"], FilterFlags::Normal).1);
        all.extend(run(d.as_mut(), &[], FilterFlags::FlushClose).1);
        let hex: String = all.iter().fold(String::new(), |mut acc, b| {
            use std::fmt::Write as _;
            let _ = write!(acc, "{b:02x}");
            acc
        });
        assert_eq!(
            hex,
            "ca48cdc9c95728cf2fca495100000000ffffcb00b313d31333f300"
        );
    }

    /// Runs `f` on a thread with an allocator of its own, so that the
    /// other tests' allocations do not show in its counts.
    fn on_own_heap<R: Send>(f: impl FnOnce() -> R + Send) -> R {
        std::thread::scope(|s| {
            s.spawn(|| {
                let _attached = php_memlimit::attach_thread().expect("a free memlimit slot");
                php_memlimit::request_start(None).expect("no limit");
                let r = f();
                php_memlimit::request_end();
                r
            })
            .join()
            .expect("the test thread")
        })
    }

    /// Each filter allocates C's `php_zlib_filter_data` (152 bytes on
    /// x86-64, served from the 160-byte bin), `inbuf` and `outbuf` (32 KiB
    /// each) and zlib's state. Inflate's window comes with its first
    /// output, and `inflateEnd()` at the end of the stream frees it with
    /// the state. The creation figures are PHP 8.5's `memory_get_usage()`
    /// deltas for `stream_filter_append()` on `php://temp`, less the 112
    /// bytes any filter costs there (the `string.rot13` control).
    #[test]
    fn filters_allocate_as_c() {
        use php_memlimit::usage;
        let text = b"I am the very model of a modern major general. ".repeat(2000);
        let packed =
            crate::codec::gzdeflate(&text, -1, crate::constants::ZLIB_ENCODING_RAW).unwrap();
        let level9_mem1 = Value::Array(vec![
            (Key::str("window"), Value::Int(15)),
            (Key::str("level"), Value::Int(9)),
            (Key::str("memory"), Value::Int(1)),
        ]);
        let window9 = Value::Array(vec![
            (Key::str("window"), Value::Int(-9)),
            (Key::str("memory"), Value::Int(8)),
        ]);
        on_own_heap(|| {
            assert_eq!(std::mem::size_of::<InflateFilter>(), FILTER_DATA_SIZE);
            assert_eq!(std::mem::size_of::<DeflateFilter>(), FILTER_DATA_SIZE);
            let base = usage();
            for (params, cost) in [
                (None, 467_104),
                (Some(&level9_mem1), 205_984),
                (Some(&window9), 207_008),
            ] {
                let mut d = create("zlib.deflate", params).unwrap();
                assert_eq!(usage() - base, cost);
                let (_, out) = run(d.as_mut(), &[&text], FilterFlags::FlushClose);
                drop(out);
                assert_eq!(usage() - base, cost);
                drop(d);
                assert_eq!(usage(), base);
            }

            let mut i = create("zlib.inflate", None).unwrap();
            assert_eq!(usage() - base, 73_888);
            let (_, first) = run(
                i.as_mut(),
                &[&packed[..packed.len() / 2]],
                FilterFlags::Normal,
            );
            let first_len = first.len();
            assert!(first_len > 0);
            drop(first);
            assert_eq!(usage() - base, 73_888 + 32_768);
            let (_, rest) = run(
                i.as_mut(),
                &[&packed[packed.len() / 2..]],
                FilterFlags::Normal,
            );
            assert_eq!(first_len + rest.len(), text.len());
            drop(rest);
            // The stream ended: the state and the window are gone.
            assert_eq!(usage() - base, 160 + 2 * 32_768);
            drop(i);
            assert_eq!(usage(), base);
        });
    }

    #[test]
    fn registry() {
        let mut reg = FilterRegistry::new();
        assert!(register_filters(&mut reg));
        let mut chain = FilterChain::default();
        chain.push_back(reg.create("zlib.deflate", None, false).unwrap());
        chain.push_back(reg.create("zlib.inflate", None, false).unwrap());
        let mut env = FilterEnv::detached(ChainKind::Write);
        let (st, out) = chain.run(
            0,
            &mut env,
            Brigade::from(vec![Bucket::new("round trip")]),
            None,
            FilterFlags::FlushClose,
        );
        assert_eq!(st, FilterStatus::PassOn);
        assert_eq!(
            out.into_iter().flat_map(|b| b.data).collect::<Vec<_>>(),
            b"round trip"
        );
    }
}
