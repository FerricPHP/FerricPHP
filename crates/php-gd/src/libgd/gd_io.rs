// io.c
//
// Implements the simple I/O 'helper' routines.
//
// Not really essential, but these routines were used extensively in GD,
// so they were moved here. They also make IOCtx calls look better...
//
// Written (or, at least, moved) 1999, Philip Warner.
//
// Derived from php-src ext/gd/libgd/gd_io.c and gd_io.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! The byte/word/int helpers over a [`GdIoCtx`]. Readers return `None` where
//! C returns 0 (end of input before the value was complete).

use super::gd_io_h::{GdIoCtx, EOF};

/// gdPutC
pub(crate) fn gd_put_c(c: u8, ctx: &mut dyn GdIoCtx) {
    ctx.put_c(i32::from(c));
}

/// gdPutWord: big-endian 16-bit.
pub(crate) fn gd_put_word(w: i32, ctx: &mut dyn GdIoCtx) {
    ctx.put_c(i32::from((w >> 8) as u8));
    ctx.put_c(w & 0xFF);
}

/// gdPutInt: big-endian 32-bit.
pub(crate) fn gd_put_int(w: i32, ctx: &mut dyn GdIoCtx) {
    ctx.put_c(i32::from((w >> 24) as u8));
    ctx.put_c((w >> 16) & 0xFF);
    ctx.put_c((w >> 8) & 0xFF);
    ctx.put_c(w & 0xFF);
}

/// Putword: little-endian 16-bit (declared in `gd_io.h`; the GIF writer's
/// helper, writing the two bytes with one putBuf as libgd always has).
pub(crate) fn putword(w: i32, ctx: &mut dyn GdIoCtx) {
    let buf = [(w & 0xff) as u8, ((w / 256) & 0xff) as u8];
    ctx.put_buf(&buf);
}

/// Putchar: one byte (declared in `gd_io.h`).
pub(crate) fn putchar(c: i32, ctx: &mut dyn GdIoCtx) {
    ctx.put_c(c & 0xff);
}

/// gdGetC
pub(crate) fn gd_get_c(ctx: &mut dyn GdIoCtx) -> i32 {
    ctx.get_c()
}

/// gdGetByte
pub(crate) fn gd_get_byte(ctx: &mut dyn GdIoCtx) -> Option<i32> {
    let r = ctx.get_c();
    if r == EOF {
        return None;
    }
    Some(r)
}

/// gdGetWord: big-endian 16-bit, unsigned.
pub(crate) fn gd_get_word(ctx: &mut dyn GdIoCtx) -> Option<i32> {
    let r = ctx.get_c();
    if r == EOF {
        return None;
    }
    let mut result = r << 8;
    let r = ctx.get_c();
    if r == EOF {
        return None;
    }
    result += r;
    Some(result)
}

/// gdGetWordLSB: little-endian 16-bit, stored into a `signed short`.
pub(crate) fn gd_get_word_lsb(ctx: &mut dyn GdIoCtx) -> Option<i16> {
    let low = ctx.get_c();
    if low == EOF {
        return None;
    }
    let high = ctx.get_c();
    if high == EOF {
        return None;
    }
    // C: *result = (high << 8) | low; the int is converted to signed short.
    Some(((high << 8) | low) as i16)
}

/// gdGetInt: big-endian 32-bit.
pub(crate) fn gd_get_int(ctx: &mut dyn GdIoCtx) -> Option<i32> {
    let mut value: u32 = 0;
    for shift in [24u32, 16, 8, 0] {
        let r = ctx.get_c();
        if r == EOF {
            return None;
        }
        value |= (r as u32) << shift;
    }
    Some(value as i32)
}

/// gdGetIntLSB: little-endian 32-bit.
pub(crate) fn gd_get_int_lsb(ctx: &mut dyn GdIoCtx) -> Option<i32> {
    let mut r: u32 = 0;
    for shift in [0u32, 8, 16, 24] {
        let c = ctx.get_c();
        if c == EOF {
            return None;
        }
        r |= (c as u32) << shift;
    }
    Some(r as i32)
}

/// gdPutBuf
pub(crate) fn gd_put_buf(buf: &[u8], ctx: &mut dyn GdIoCtx) -> i32 {
    ctx.put_buf(buf)
}

/// gdGetBuf
pub(crate) fn gd_get_buf(buf: &mut [u8], ctx: &mut dyn GdIoCtx) -> i32 {
    ctx.get_buf(buf)
}

/// gdSeek
pub(crate) fn gd_seek(ctx: &mut dyn GdIoCtx, pos: i32) -> i32 {
    ctx.seek(pos)
}

/// gdTell
pub(crate) fn gd_tell(ctx: &mut dyn GdIoCtx) -> i64 {
    ctx.tell()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal in-memory ctx for the helpers' tests.
    struct Mem {
        data: Vec<u8>,
        pos: usize,
    }

    impl GdIoCtx for Mem {
        fn get_c(&mut self) -> i32 {
            match self.data.get(self.pos) {
                Some(&b) => {
                    self.pos += 1;
                    i32::from(b)
                }
                None => EOF,
            }
        }
        fn get_buf(&mut self, buf: &mut [u8]) -> i32 {
            let n = buf.len().min(self.data.len().saturating_sub(self.pos));
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            i32::try_from(n).unwrap_or(i32::MAX)
        }
        fn put_c(&mut self, c: i32) {
            self.data.push(c as u8);
        }
        fn put_buf(&mut self, buf: &[u8]) -> i32 {
            self.data.extend_from_slice(buf);
            i32::try_from(buf.len()).unwrap_or(i32::MAX)
        }
        fn seek(&mut self, pos: i32) -> i32 {
            match usize::try_from(pos) {
                Ok(p) => {
                    self.pos = p;
                    1
                }
                Err(_) => 0,
            }
        }
        fn tell(&mut self) -> i64 {
            self.pos as i64
        }
    }

    fn mem(data: &[u8]) -> Mem {
        Mem {
            data: data.to_vec(),
            pos: 0,
        }
    }

    #[test]
    fn put_word_and_int_are_big_endian() {
        let mut m = mem(&[]);
        gd_put_word(0x1234, &mut m);
        gd_put_int(0x0102_0304, &mut m);
        gd_put_int(-2, &mut m);
        assert_eq!(m.data, [0x12, 0x34, 1, 2, 3, 4, 0xff, 0xff, 0xff, 0xfe]);
    }

    #[test]
    fn putword_is_little_endian() {
        let mut m = mem(&[]);
        putword(0x1234, &mut m);
        putchar(0x1ff, &mut m);
        assert_eq!(m.data, [0x34, 0x12, 0xff]);
    }

    #[test]
    fn get_helpers() {
        let mut m = mem(&[0xff, 0xfe, 0x80, 0, 0, 1, 0x01, 0x80, 7]);
        assert_eq!(gd_get_word(&mut m), Some(0xfffe));
        assert_eq!(gd_get_int(&mut m), Some(i32::MIN + 1));
        assert_eq!(gd_get_word_lsb(&mut m), Some(-32767));
        assert_eq!(gd_get_byte(&mut m), Some(7));
        assert_eq!(gd_get_byte(&mut m), None);
    }

    #[test]
    fn get_int_lsb_and_short_reads() {
        let mut m = mem(&[1, 2, 3, 0x84, 9]);
        assert_eq!(gd_get_int_lsb(&mut m), Some(0x8403_0201_u32 as i32));
        assert_eq!(gd_get_word(&mut m), None);
        let mut m = mem(&[1, 2, 3]);
        assert_eq!(gd_get_int(&mut m), None);
    }
}
