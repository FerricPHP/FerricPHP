// io_dp.c
//
// Implements the dynamic pointer interface.
//
// Based on GD.pm code by Lincoln Stein for interfacing to libgd.
// Added support for reading as well as support for 'tell' and 'seek'.
//
// As with all I/O modules, most functions are for local use only (called
// via function pointers in the I/O context).
//
// gdDPExtractData is the exception to this: it will return the pointer to
// the internal data, and reset the internal storage.
//
// Written/Modified 1999, Philip Warner.
//
// Derived from php-src ext/gd/libgd/gd_io_dp.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! The in-memory ("dynamic pointer") I/O context: a growable byte buffer
//! that can be written, read, sought and told.
//!
//! C keeps a raw block (`data`, `realSize`) plus a logical size and a
//! position. Here `data` is a `Vec<u8>` whose length is always
//! `max(real_size, 0)`, so every access stays in bounds while the sizes keep
//! C's `int` arithmetic, including the cases where a seek leaves `pos` or
//! `logical_size` beyond `real_size`.

use super::gd_io_h::{GdIoCtx, EOF};
use super::gd_security::overflow2;
use super::gdhelpers::gd_alloc_fits;

/// dynamicPtr
#[derive(Debug)]
struct DynamicPtr {
    data: Vec<u8>,
    logical_size: i32,
    real_size: i32,
    data_good: bool,
    pos: i32,
    free_ok: bool,
}

/// dpIOCtx: gdNewDynamicCtx's context.
#[derive(Debug)]
pub(crate) struct DynamicCtx {
    dp: DynamicPtr,
}

/// gdNewDynamicCtx: a context that owns (and may grow) its buffer. With
/// `data`, the context starts holding `initial_size` bytes of it, positioned
/// at 0; without, it starts empty with `initial_size` bytes reserved.
pub(crate) fn gd_new_dynamic_ctx(initial_size: i32, data: Option<Vec<u8>>) -> DynamicCtx {
    gd_new_dynamic_ctx_ex(initial_size, data, true)
}

/// gdNewDynamicCtxEx: as [`gd_new_dynamic_ctx`]; with `free_ok` false the
/// buffer is the caller's, so it is never grown or trimmed (PHP reads image
/// strings through such a context).
///
/// C returns NULL when the initial allocation fails (a negative
/// `initial_size` without data); this context then reports every write as
/// failed and extracts no data, which is what C's callers do on NULL.
pub(crate) fn gd_new_dynamic_ctx_ex(
    initial_size: i32,
    data: Option<Vec<u8>>,
    free_ok: bool,
) -> DynamicCtx {
    DynamicCtx {
        dp: new_dynamic(initial_size, data, free_ok),
    }
}

/// gdDPExtractData: the data written (its logical size), resetting the
/// context's storage. Empty when the context's data went bad.
pub(crate) fn gd_dp_extract_data(ctx: &mut DynamicCtx) -> Vec<u8> {
    let dp = &mut ctx.dp;
    let data = if dp.data_good {
        trim_dynamic(dp);
        let mut data = std::mem::take(&mut dp.data);
        // logical_size can exceed the block only after a seek past its
        // end; C's realloc leaves those bytes undefined, here they are 0.
        data.resize(usize::try_from(dp.logical_size).unwrap_or(0), 0);
        data
    } else {
        Vec::new()
    };
    dp.data = Vec::new();
    dp.real_size = 0;
    dp.logical_size = 0;
    data
}

impl DynamicCtx {
    /// The size gdDPExtractData would report, without extracting.
    pub(crate) fn logical_size(&self) -> i32 {
        if self.dp.data_good {
            self.dp.logical_size
        } else {
            0
        }
    }
}

/// newDynamic
fn new_dynamic(initial_size: i32, data: Option<Vec<u8>>, free_ok: bool) -> DynamicPtr {
    let mut dp = DynamicPtr {
        data: Vec::new(),
        logical_size: 0,
        real_size: 0,
        data_good: false,
        pos: 0,
        free_ok,
    };
    alloc_dynamic(&mut dp, initial_size, data);
    dp.pos = 0;
    dp.free_ok = free_ok;
    dp
}

/// allocDynamic
fn alloc_dynamic(dp: &mut DynamicPtr, initial_size: i32, data: Option<Vec<u8>>) -> bool {
    match data {
        None => {
            dp.logical_size = 0;
            dp.data_good = false;
            let Ok(size) = usize::try_from(initial_size) else {
                // gdMalloc of a negative int (a huge size_t) fails.
                dp.real_size = 0;
                return false;
            };
            if !gd_alloc_fits(size) {
                dp.real_size = 0;
                return false;
            }
            dp.data = vec![0; size];
        }
        Some(mut data) => {
            dp.logical_size = initial_size;
            // The caller's block holds initial_size bytes.
            data.resize(usize::try_from(initial_size).unwrap_or(0), 0);
            dp.data = data;
        }
    }
    dp.real_size = initial_size;
    dp.data_good = true;
    dp.pos = 0;
    true
}

/// appendDynamic: append bytes at the position.
fn append_dynamic(dp: &mut DynamicPtr, src: &[u8]) -> bool {
    if !dp.data_good {
        return false;
    }
    let size = i32::try_from(src.len()).unwrap_or(i32::MAX);
    let bytes_needed = dp.pos.wrapping_add(size);

    if bytes_needed > dp.real_size {
        // 2.0.21
        if !dp.free_ok {
            return false;
        }
        if overflow2(dp.real_size, 2) {
            return false;
        }
        if !gd_realloc_dynamic(dp, bytes_needed.wrapping_mul(2)) {
            dp.data_good = false;
            return false;
        }
    }

    // pos >= 0 here: it is only ever set from a non-negative seek or grown
    // by appends that fit the block.
    let Ok(start) = usize::try_from(dp.pos) else {
        return false;
    };
    let Some(dst) = dp.data.get_mut(start..start + src.len()) else {
        return false;
    };
    dst.copy_from_slice(src);
    dp.pos = dp.pos.wrapping_add(size);

    if dp.pos > dp.logical_size {
        dp.logical_size = dp.pos;
    }
    true
}

/// gdReallocDynamic: grow (or shrink) the block to `required` bytes.
fn gd_realloc_dynamic(dp: &mut DynamicPtr, required: i32) -> bool {
    let Ok(size) = usize::try_from(required) else {
        // realloc/malloc of a negative int (a huge size_t) fails.
        dp.data_good = false;
        return false;
    };
    // gdRealloc
    if size > dp.data.len() && !gd_alloc_fits(size) {
        dp.data_good = false;
        return false;
    }
    dp.data.resize(size, 0);
    dp.real_size = required;
    true
}

/// trimDynamic: make the real and logical sizes match.
fn trim_dynamic(dp: &mut DynamicPtr) -> bool {
    // 2.0.21: we don't reallocate memory we don't own
    if !dp.free_ok {
        return true;
    }
    let logical = dp.logical_size;
    gd_realloc_dynamic(dp, logical)
}

/// dynamicGetbuf: the number of bytes actually read; 0 on EOF and error.
fn dynamic_getbuf(dp: &mut DynamicPtr, buf: &mut [u8]) -> i32 {
    let len = i32::try_from(buf.len()).unwrap_or(i32::MAX);

    if dp.pos < 0 || dp.pos >= dp.real_size {
        return 0;
    }

    let remain = dp.logical_size.wrapping_sub(dp.pos);
    let mut rlen = if remain >= len {
        len
    } else {
        if remain <= 0 {
            return 0;
        }
        remain
    };

    if dp.pos.wrapping_add(rlen) > dp.real_size {
        rlen = dp.real_size - dp.pos;
    }

    let (Ok(start), Ok(n)) = (usize::try_from(dp.pos), usize::try_from(rlen)) else {
        return 0;
    };
    let Some(src) = dp.data.get(start..start + n) else {
        return 0;
    };
    buf[..n].copy_from_slice(src);
    dp.pos += rlen;
    rlen
}

impl GdIoCtx for DynamicCtx {
    /// dynamicGetchar
    fn get_c(&mut self) -> i32 {
        let mut b = [0u8; 1];
        if dynamic_getbuf(&mut self.dp, &mut b) == 1 {
            i32::from(b[0])
        } else {
            EOF
        }
    }

    /// dynamicGetbuf
    fn get_buf(&mut self, buf: &mut [u8]) -> i32 {
        dynamic_getbuf(&mut self.dp, buf)
    }

    /// dynamicPutchar
    fn put_c(&mut self, c: i32) {
        append_dynamic(&mut self.dp, &[c as u8]);
    }

    /// dynamicPutbuf
    fn put_buf(&mut self, buf: &[u8]) -> i32 {
        append_dynamic(&mut self.dp, buf);
        if self.dp.data_good {
            i32::try_from(buf.len()).unwrap_or(i32::MAX)
        } else {
            -1
        }
    }

    /// dynamicSeek
    fn seek(&mut self, pos: i32) -> i32 {
        if pos < 0 {
            return 0;
        }
        let dp = &mut self.dp;
        if !dp.data_good {
            return 0;
        }

        let bytes_needed = pos;
        if bytes_needed > dp.real_size {
            // 2.0.21
            if !dp.free_ok {
                return 0;
            }
            if overflow2(dp.real_size, 2) {
                return 0;
            }
            let doubled = dp.real_size * 2;
            if !gd_realloc_dynamic(dp, doubled) {
                dp.data_good = false;
                return 0;
            }
        }

        // Extend the logical size if we seek beyond EOF.
        if pos > dp.logical_size {
            dp.logical_size = pos;
        }
        dp.pos = pos;
        1
    }

    /// dynamicTell
    fn tell(&mut self) -> i64 {
        i64::from(self.dp.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_then_extract() {
        let mut ctx = gd_new_dynamic_ctx(2, None);
        ctx.put_c(0x141);
        assert_eq!(ctx.put_buf(b"bcdef"), 5);
        assert_eq!(ctx.tell(), 6);
        assert_eq!(gd_dp_extract_data(&mut ctx), b"Abcdef");
        assert_eq!(gd_dp_extract_data(&mut ctx), b"");
    }

    #[test]
    fn read_borrowed_data() {
        let mut ctx = gd_new_dynamic_ctx_ex(3, Some(b"xyz".to_vec()), false);
        assert_eq!(ctx.get_c(), i32::from(b'x'));
        let mut buf = [0u8; 8];
        assert_eq!(ctx.get_buf(&mut buf), 2);
        assert_eq!(&buf[..2], b"yz");
        assert_eq!(ctx.get_c(), EOF);
        assert_eq!(ctx.get_buf(&mut buf), 0);
        // A caller-owned block is never grown.
        assert_eq!(ctx.seek(10), 0);
        assert_eq!(ctx.seek(1), 1);
        ctx.put_c(i32::from(b'Q'));
        assert_eq!(ctx.seek(0), 1);
        assert_eq!(ctx.get_c(), i32::from(b'x'));
        assert_eq!(ctx.get_c(), i32::from(b'Q'));
        ctx.seek(2);
        // Writing past the end of a caller block fails but keeps data good.
        assert_eq!(ctx.put_buf(b"12"), 2);
        assert_eq!(gd_dp_extract_data(&mut ctx), b"xQz");
    }

    #[test]
    fn seek_back_and_overwrite() {
        let mut ctx = gd_new_dynamic_ctx(4, None);
        ctx.put_buf(b"0123456789");
        assert_eq!(ctx.seek(2), 1);
        ctx.put_buf(b"ab");
        assert_eq!(ctx.tell(), 4);
        assert_eq!(gd_dp_extract_data(&mut ctx), b"01ab456789");
    }

    #[test]
    fn seek_past_end_extends_logical_size() {
        let mut ctx = gd_new_dynamic_ctx(4, None);
        ctx.put_buf(b"ab");
        assert_eq!(ctx.seek(6), 1);
        ctx.put_c(i32::from(b'z'));
        assert_eq!(gd_dp_extract_data(&mut ctx), b"ab\0\0\0\0z");
        assert_eq!(ctx.seek(-1), 0);
    }
}
