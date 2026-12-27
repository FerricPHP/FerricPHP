// WBMP
// ----
// WBMP Level 0: B/W, Uncompressed
// This implements the WBMP format as specified in WAPSpec 1.1 and 1.2.
// It does not support ExtHeaders as defined in the spec. The spec states
// that a WAP client does not need to implement ExtHeaders.
//
// (c) 2000 Johan Van den Brande <johan@vandenbrande.com>
//
// Derived from php-src ext/gd/libgd/wbmp.c and wbmp.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! The WBMP codec. C passes `getin`/`putout` function pointers with a
//! `void *` context; here they are closures.

use super::gd_security::overflow2;
use super::gdhelpers::gd_malloc_filled;

pub(crate) const WBMP_WHITE: i32 = 1;
pub(crate) const WBMP_BLACK: i32 = 0;

/// Wbmp: a wireless bitmap. `bitmap` holds `width * height` pels,
/// row-major: 0 = WHITE, 1 = BLACK as the header comment says, though the
/// values used are [`WBMP_WHITE`] and [`WBMP_BLACK`].
#[derive(Debug, Clone)]
pub(crate) struct Wbmp {
    pub(crate) type_: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) bitmap: Vec<i32>,
}

/// getmbi: a multibyte integer; -1 at EOF.
pub(crate) fn getmbi(getin: &mut dyn FnMut() -> i32) -> i32 {
    let mut mbi: u32 = 0;
    loop {
        let i = getin();
        if i < 0 {
            return -1;
        }
        mbi = (mbi << 7) | (i as u32 & 0x7f);
        if i & 0x80 == 0 {
            break;
        }
    }
    mbi as i32
}

/// putmbi: writes a multibyte integer.
pub(crate) fn putmbi(i: i32, putout: &mut dyn FnMut(i32)) {
    // Get number of septets
    let mut accu: i32 = 0;
    let mut cnt: u32 = 0;
    while accu != i {
        accu = accu.wrapping_add(i & 0x7f_i32.wrapping_shl(7 * cnt));
        cnt += 1;
    }

    // Produce the multibyte output
    let mut l = i64::from(cnt) - 1;
    while l > 0 {
        let sh = 7 * l as u32;
        putout(0x80 | (i & 0x7f_i32.wrapping_shl(sh)).wrapping_shr(sh));
        l -= 1;
    }
    putout(i & 0x7f);
}

/// skipheader: skips the `ExtHeader`; -1 at EOF, else 0.
pub(crate) fn skipheader(getin: &mut dyn FnMut() -> i32) -> i32 {
    loop {
        let i = getin();
        if i < 0 {
            return -1;
        }
        if i & 0x80 == 0 {
            return 0;
        }
    }
}

/// createwbmp: an empty wbmp filled with `color`.
pub(crate) fn createwbmp(width: i32, height: i32, color: i32) -> Option<Wbmp> {
    if overflow2(4, width) {
        return None;
    }
    if overflow2(4 * width, height) {
        return None;
    }
    let n = usize::try_from(width).ok()? * usize::try_from(height).ok()?;
    Some(Wbmp {
        // gdMalloc leaves the type unset; nothing reads it.
        type_: 0,
        width,
        height,
        bitmap: gd_malloc_filled(n, color)?,
    })
}

/// readwbmp: reads a WBMP; None where C returns -1.
pub(crate) fn readwbmp(getin: &mut dyn FnMut() -> i32) -> Option<Wbmp> {
    let type_ = getin();
    if type_ != 0 {
        return None;
    }
    if skipheader(getin) != 0 {
        return None;
    }
    let width = getmbi(getin);
    if width == -1 {
        return None;
    }
    let height = getmbi(getin);
    if height == -1 {
        return None;
    }

    if overflow2(4, width) || overflow2(4 * width, height) {
        return None;
    }

    let n = usize::try_from(width).ok()? * usize::try_from(height).ok()?;
    let mut bitmap = gd_malloc_filled(n, WBMP_BLACK)?;

    let mut pos = 0usize;
    for _row in 0..height {
        let mut col = 0;
        while col < width {
            // EOF (-1) is not checked: it reads as all bits set.
            let byte = getin();
            for pel in (0..=7).rev() {
                let inside = col < width;
                col += 1;
                if inside {
                    bitmap[pos] = if byte & (1 << pel) != 0 {
                        WBMP_WHITE
                    } else {
                        WBMP_BLACK
                    };
                    pos += 1;
                }
            }
        }
    }

    Some(Wbmp {
        type_,
        width,
        height,
        bitmap,
    })
}

/// writewbmp: writes a WBMP; 0 on success.
pub(crate) fn writewbmp(wbmp: &Wbmp, putout: &mut dyn FnMut(i32)) -> i32 {
    // Generate the header
    putout(0); // WBMP Type 0: B/W, Uncompressed bitmap
    putout(0); // FixHeaderField

    // Size of the image
    putmbi(wbmp.width, putout); // width
    putmbi(wbmp.height, putout); // height

    // Image data
    let w = usize::try_from(wbmp.width).unwrap_or(0);
    for row in 0..usize::try_from(wbmp.height).unwrap_or(0) {
        let mut bitpos = 8;
        let mut octet = 0;
        for col in 0..w {
            bitpos -= 1;
            let bit = if wbmp.bitmap[row * w + col] == 1 {
                WBMP_WHITE
            } else {
                WBMP_BLACK
            };
            octet |= bit << bitpos;
            if bitpos == 0 {
                bitpos = 8;
                putout(octet);
                octet = 0;
            }
        }
        if bitpos != 8 {
            putout(octet);
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mbi_bytes(i: i32) -> Vec<u8> {
        let mut out = Vec::new();
        putmbi(i, &mut |c| out.push(c as u8));
        out
    }

    #[test]
    fn mbi_round_trip() {
        assert_eq!(mbi_bytes(0), [0]);
        assert_eq!(mbi_bytes(0x7f), [0x7f]);
        assert_eq!(mbi_bytes(0x80), [0x81, 0x00]);
        assert_eq!(mbi_bytes(300), [0x82, 0x2c]);
        assert_eq!(mbi_bytes(i32::MAX), [0x87, 0xff, 0xff, 0xff, 0x7f]);
        for v in [0, 1, 127, 128, 300, 16384, 1 << 28, i32::MAX] {
            let bytes = mbi_bytes(v);
            let mut it = bytes.iter();
            let got = getmbi(&mut || it.next().map_or(-1, |&b| i32::from(b)));
            assert_eq!(got, v);
        }
        let mut empty = std::iter::empty::<i32>();
        assert_eq!(getmbi(&mut || empty.next().unwrap_or(-1)), -1);
    }

    #[test]
    fn write_then_read() {
        let mut w = createwbmp(10, 2, WBMP_WHITE).unwrap_or_else(|| unreachable!());
        w.bitmap[0] = WBMP_BLACK;
        w.bitmap[9] = WBMP_BLACK;
        w.bitmap[12] = WBMP_BLACK;
        let mut out = Vec::new();
        assert_eq!(writewbmp(&w, &mut |c| out.push(c as u8)), 0);
        assert_eq!(out, [0, 0, 10, 2, 0x7f, 0x80, 0xdf, 0xc0]);
        let mut it = out.iter();
        let r = readwbmp(&mut || it.next().map_or(-1, |&b| i32::from(b)))
            .unwrap_or_else(|| unreachable!());
        assert_eq!((r.width, r.height), (10, 2));
        // The read keeps the padding bits out and reports pels as written.
        assert_eq!(r.bitmap, w.bitmap);
    }

    #[test]
    fn truncated_data_reads_white() {
        let data = [0u8, 0, 3, 1];
        let mut it = data.iter();
        let r = readwbmp(&mut || it.next().map_or(-1, |&b| i32::from(b)))
            .unwrap_or_else(|| unreachable!());
        assert_eq!(r.bitmap, [WBMP_WHITE; 3]);
    }
}
