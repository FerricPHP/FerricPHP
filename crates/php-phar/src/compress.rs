// Derived from php-src ext/phar/phar.c. Similarity metric to original: 0%
//   Copyright © The PHP Group and Contributors.
//   Authors: Gregory Beaver <cellog@php.net>
//            Marcus Boerger <helly@php.net>
//   Also from ext/phar/util.c (the same notice), ext/phar/tar.c
//   (Copyright © The PHP Group and Contributors. Authors: Dmitry Stogov
//   <dmitry@php.net>, Gregory Beaver <cellog@php.net>) and ext/phar/zip.c
//   (Copyright © The PHP Group and Contributors. Authors: Gregory Beaver
//   <cellog@php.net>).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Compression exactly as phar applies it: through the `zlib.deflate` /
//! `zlib.inflate` and `bzip2.compress` / `bzip2.decompress` stream filters,
//! created by name with the parameters phar.c, tar.c, zip.c and util.c pass.
//!
//! C never calls zlib or libbz2 itself: it creates a filter with
//! `php_stream_filter_create()`, appends it to a stream's write chain,
//! copies the data through it, finishes it with
//! `php_stream_filter_flush(filter, 1)` and frees it with
//! `php_stream_filter_remove(filter, 1)`. So the bytes written are the
//! filters' (the bzip2 block size is the filter default, 4, not 9) and so
//! is the memory they take while they run.

use php_streams::filter::{
    Brigade, Bucket, ChainKind, FilterEnv, FilterFlags, FilterStatus, StreamFilter,
};
use php_streams::stream::Stream;
use php_streams::value::{Key, Value};

/// zconf.h's `MAX_WBITS`.
const MAX_WBITS: i64 = 15;

/// A filter phar creates, with its parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// `zlib.deflate` without parameters: raw deflate (window -15, level
    /// -1, `MAX_MEM_LEVEL`), as entries are compressed
    /// (`phar_get_compress_filter_name()`).
    DeflateRaw,
    /// `zlib.inflate` without parameters: raw inflate, as entries are
    /// read (`phar_get_decompress_filter_name()`).
    InflateRaw,
    /// `zlib.deflate` with `window` `MAX_WBITS + 16`: gzip, as whole
    /// archives are compressed (`phar_flush_ex()`, `phar_tar_flush()`).
    Gzip,
    /// `zlib.inflate` with `window` `MAX_WBITS + 32`: zlib or gzip header
    /// detection, as whole archives are read (`phar_open_from_fp()`).
    Gunzip,
    /// `zlib.inflate` with `window` `MAX_WBITS`, `phar_open_from_fp()`'s
    /// fallback when the `Gunzip` filter cannot be created.
    GunzipFallback,
    /// `bzip2.compress` without parameters (block size 4, work factor 0).
    Bzip2,
    /// `bzip2.decompress` without parameters.
    Bunzip2,
}

impl Codec {
    /// The filter name and its parameters (`array_init()` plus
    /// `add_assoc_long()`, freed once the filter is created).
    fn spec(self) -> (&'static str, Option<Value>) {
        let window = |w: i64| Some(Value::Array(vec![(Key::str("window"), Value::Int(w))]));
        match self {
            Codec::DeflateRaw => ("zlib.deflate", None),
            Codec::InflateRaw => ("zlib.inflate", None),
            Codec::Gzip => ("zlib.deflate", window(MAX_WBITS + 16)),
            Codec::Gunzip => ("zlib.inflate", window(MAX_WBITS + 32)),
            Codec::GunzipFallback => ("zlib.inflate", window(MAX_WBITS)),
            Codec::Bzip2 => ("bzip2.compress", None),
            Codec::Bunzip2 => ("bzip2.decompress", None),
        }
    }

    /// `php_stream_filter_create(name, params, 0)` against the active
    /// filter registry; emits its warnings when the filter is missing.
    pub fn create(self) -> Option<Box<dyn StreamFilter>> {
        let (name, params) = self.spec();
        php_streams::wrapper::create_filter(name, params.as_ref(), false)
    }
}

/// What running data through a filter gave.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Filtered {
    /// Everything the filter passed on.
    pub out: Vec<u8>,
    /// False when the filter failed (`PSFS_ERR_FATAL`), which fails C's
    /// `php_stream_copy_to_stream_ex()` or flush.
    pub ok: bool,
}

/// Runs `data` through a new `codec` filter as phar does with a temporary
/// file as the destination: the data goes in as one bucket
/// (`php_stream_copy_to_stream_ex()` maps the source and passes it to one
/// `php_stream_write()`), then the filter is finished, the stream flushed
/// and the filter freed. `None` when the filter cannot be created.
pub fn run(codec: Codec, data: Vec<u8>) -> Option<Filtered> {
    codec.create().map(|f| run_filter(f, data))
}

/// [`run`] with a filter already created.
pub fn run_filter(mut filter: Box<dyn StreamFilter>, data: Vec<u8>) -> Filtered {
    let mut env = FilterEnv::detached(ChainKind::Write);
    let mut res = Filtered {
        out: Vec::new(),
        ok: true,
    };
    let mut pass =
        |filter: &mut dyn StreamFilter, input: Brigade, flags: FilterFlags, out: &mut Vec<u8>| {
            let mut input = input;
            let mut output = Brigade::new();
            match filter.filter(&mut env, &mut input, &mut output, None, flags) {
                FilterStatus::PassOn => {
                    for b in output {
                        out.extend_from_slice(&b.data);
                    }
                    true
                }
                FilterStatus::FeedMe => true,
                FilterStatus::ErrFatal => false,
            }
        };
    if !data.is_empty() {
        let mut input = Brigade::new();
        input.push_back(Bucket::new(data));
        res.ok = pass(&mut *filter, input, FilterFlags::Normal, &mut res.out);
    }
    if res.ok {
        // php_stream_filter_flush(filter, 1), then php_stream_flush().
        res.ok = pass(
            &mut *filter,
            Brigade::new(),
            FilterFlags::FlushClose,
            &mut res.out,
        );
        pass(
            &mut *filter,
            Brigade::new(),
            FilterFlags::FlushInc,
            &mut res.out,
        );
    }
    // php_stream_filter_remove(filter, 1).
    filter.close();
    drop(filter);
    res
}

/// Writes `data` to `out` through a new `codec` filter on its write chain,
/// as `phar_flush_ex()` and `phar_tar_flush()` write a compressed archive:
/// append, `php_stream_copy_to_stream_ex()`, `php_stream_filter_flush(filter,
/// 1)`, `php_stream_filter_remove(filter, 1)`. False when the filter cannot
/// be created; write errors are not reported, as C does not check them.
pub fn write_through(codec: Codec, out: &mut Stream, data: &[u8]) -> bool {
    let Some(filter) = codec.create() else {
        return false;
    };
    let Some(id) = out.append_filter(ChainKind::Write, filter) else {
        return false;
    };
    let _ = out.write(data);
    out.flush_filter(id, true);
    out.free_filter(id);
    true
}

/// Raw deflate, as an entry is compressed.
pub fn deflate_raw(data: &[u8]) -> Option<Vec<u8>> {
    run(Codec::DeflateRaw, data.to_vec()).and_then(|r| r.ok.then_some(r.out))
}

/// Raw inflate, as an entry is read. `None` when the filter cannot be
/// created; a failing filter keeps what it produced, which is then too
/// short for the entry (C's "actual filesize mismatch").
pub fn inflate_raw(data: &[u8]) -> Option<Vec<u8>> {
    run(Codec::InflateRaw, data.to_vec()).map(|r| if r.ok { r.out } else { Vec::new() })
}

/// bzip2 with the filter defaults, as an entry is compressed.
pub fn bzip2(data: &[u8]) -> Option<Vec<u8>> {
    run(Codec::Bzip2, data.to_vec()).and_then(|r| r.ok.then_some(r.out))
}

/// bunzip2, as an entry is read; like [`inflate_raw`].
pub fn bunzip2(data: &[u8]) -> Option<Vec<u8>> {
    run(Codec::Bunzip2, data.to_vec()).map(|r| if r.ok { r.out } else { Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    fn register() {
        php_streams::wrapper::register_filter_global(
            "zlib.*",
            Rc::new(php_zlib::filter::ZlibFilterFactory),
        );
        php_streams::wrapper::register_filter_global(
            "bzip2.*",
            Rc::new(php_bz2::filter::Bz2FilterFactory),
        );
    }

    fn md5(data: &[u8]) -> String {
        use std::fmt::Write as _;
        php_hash::md5(data).iter().fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
    }

    /// 3000 lines of `"The quick brown fox jumps over the lazy dog.
    /// 0123456789\n"`, as in the oracle script below.
    fn text() -> Vec<u8> {
        b"The quick brown fox jumps over the lazy dog. 0123456789\n".repeat(3000)
    }

    /// The expected digests are C's (PHP 8.5.13, `-n -d extension=bz2`):
    /// `md5(bzcompress($t, 4))`, `md5(gzdeflate($t))`, `md5(gzencode($t))`,
    /// which C's phar writes byte for byte (`.tar.bz2`/`.phar.bz2` are
    /// `bzcompress($archive, 4)`, whole-archive gzip is `gzencode()`'s,
    /// entries `bzcompress($content, 4)` and `gzdeflate($content)`).
    #[test]
    fn bytes_are_cs() {
        register();
        let t = text();
        let bz = bzip2(&t).unwrap();
        assert_eq!(&bz[..4], b"BZh4");
        assert_eq!(md5(&bz), "cde571b46024aa85700822c4ad1d6123");
        assert_eq!(
            md5(&deflate_raw(&t).unwrap()),
            "507eff2deadbc65871e6118b03febd7e"
        );
        let gz = run(Codec::Gzip, t.clone()).unwrap();
        assert!(gz.ok);
        assert_eq!(md5(&gz.out), "602472cbb9b391fb636dbfdda775fede");
        assert_eq!(
            md5(&bzip2(b"").unwrap()),
            "7a80350d44f7af1e2f1c4d7c4b31315c"
        );
        assert_eq!(
            md5(&deflate_raw(b"").unwrap()),
            "598f4fe64aefab8f00bcbea4c9239abf"
        );
    }

    #[test]
    fn roundtrips() {
        register();
        let data = b"phar phar phar phar".repeat(20);
        assert_eq!(inflate_raw(&deflate_raw(&data).unwrap()).unwrap(), data);
        let gz = run(Codec::Gzip, data.clone()).unwrap().out;
        assert_eq!(&gz[..3], b"\x1f\x8b\x08");
        assert_eq!(run(Codec::Gunzip, gz).unwrap().out, data);
        assert_eq!(bunzip2(&bzip2(&data).unwrap()).unwrap(), data);
        // A corrupt stream fails the filter: nothing comes back.
        assert_eq!(bunzip2(b"BZh9garbage").unwrap(), b"");
    }
}
