// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The `bzip2.compress` / `bzip2.decompress` stream filters with their
//! default parameters, as phar uses them, over php-bz2's safe Rust bzip2.
//!
//! phar creates the filters non-persistent, so their memory counts
//! against `memory_limit` as C's `php_bz2_alloc()` does.

use php_bz2::{BzStream, BZ_FINISH, BZ_FINISH_OK, BZ_FLUSH_OK, BZ_OK, BZ_RUN_OK, BZ_STREAM_END};

/// Compresses like the `bzip2.compress` filter with default parameters
/// (block size 9, work factor 0).
pub fn compress(data: &[u8]) -> Option<Vec<u8>> {
    let mut s = BzStream::compress_init(9, 0, true).ok()?;
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    let mut buf = vec![0u8; 8192];
    let mut pos = 0usize;
    loop {
        let st = s.compress(&data[pos..], &mut buf, BZ_FINISH);
        pos += st.consumed;
        out.extend_from_slice(&buf[..st.produced]);
        match st.status {
            BZ_STREAM_END => return Some(out),
            BZ_FINISH_OK | BZ_RUN_OK | BZ_FLUSH_OK => {}
            _ => return None,
        }
    }
}

/// Decompresses like the `bzip2.decompress` filter. Returns the output
/// produced and whether the stream ended cleanly.
pub fn decompress(data: &[u8]) -> (Vec<u8>, bool) {
    let Ok(mut s) = BzStream::decompress_init(false, true) else {
        return (Vec::new(), false);
    };
    let mut out = Vec::with_capacity(data.len() * 3);
    let mut buf = vec![0u8; 8192];
    let mut pos = 0usize;
    loop {
        let st = s.decompress(&data[pos..], &mut buf);
        pos += st.consumed;
        out.extend_from_slice(&buf[..st.produced]);
        match st.status {
            BZ_STREAM_END => return (out, true),
            BZ_OK if st.consumed > 0 || st.produced > 0 => {}
            _ => return (out, false),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        let data = b"hello hello hello hello bzip2".repeat(50);
        let c = super::compress(&data).expect("compress");
        assert!(c.starts_with(b"BZh9"));
        let (d, ok) = super::decompress(&c);
        assert!(ok);
        assert_eq!(d, data);
        let (_, ok) = super::decompress(b"BZh9garbage");
        assert!(!ok);
    }
}
