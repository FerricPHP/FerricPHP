// Derived from php-src ext/gd/libgd/gd_intern.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! gd_intern.h: internal utilities shared by the libgd files.
//!
//! The prototypes gd_intern.h declares for other files
//! (gdImageRotate90/180/270, gdImageJpegPtrWithMetadataNoSubsampling) live in
//! the files that define them (`gd_rotate.rs`, `gd_jpeg.rs`).
//!
//! It also has [`double_to_int`] and [`float_to_int`]: C's `(int)` cast of a
//! floating value as gcc compiles it on x86-64 (`cvttsd2si`), where an
//! out-of-range value or NaN gives `INT_MIN`. Rust's `as i32` saturates
//! instead; use these where a value can leave the `int` range.

// Items are used by the other libgd files and the PHP binding; the casts
// are C's conversions.
#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::gd_h::{gd_image_sx, gd_image_sy, GdImage};

/// `MIN(a, b)`: `((a) < (b) ? (a) : (b))`.
#[inline]
pub(crate) fn min<T: PartialOrd>(a: T, b: T) -> T {
    if a < b {
        a
    } else {
        b
    }
}

/// `MAX(a, b)`: `((a) < (b) ? (b) : (a))`.
#[inline]
pub(crate) fn max<T: PartialOrd>(a: T, b: T) -> T {
    if a < b {
        b
    } else {
        a
    }
}

/// `MIN3(a, b, c)`: `((a) < (b) ? (MIN(a, c)) : (MIN(b, c)))`.
#[inline]
pub(crate) fn min3<T: PartialOrd>(a: T, b: T, c: T) -> T {
    if a < b {
        min(a, c)
    } else {
        min(b, c)
    }
}

/// `MAX3(a, b, c)`: `((a) < (b) ? (MAX(b, c)) : (MAX(a, c)))`.
#[inline]
pub(crate) fn max3<T: PartialOrd>(a: T, b: T, c: T) -> T {
    if a < b {
        max(b, c)
    } else {
        max(a, c)
    }
}

/// `CLAMP(x, low, high)`: `(((x) > (high)) ? (high) : (((x) < (low)) ? (low) : (x)))`.
#[inline]
pub(crate) fn clamp<T: PartialOrd>(x: T, low: T, high: T) -> T {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}

/// `gdAxis`.
pub(crate) type GdAxis = i32;
pub(crate) const HORIZONTAL: GdAxis = 0;
pub(crate) const VERTICAL: GdAxis = 1;

/// C's `(int)` of a `double` as gcc compiles it on x86-64: truncation toward
/// zero, and `INT_MIN` for NaN or a value outside the `int` range.
#[inline]
#[must_use]
pub(crate) fn double_to_int(v: f64) -> i32 {
    if v.is_nan() || v >= 2_147_483_648.0 || v <= -2_147_483_649.0 {
        i32::MIN
    } else {
        v as i32
    }
}

/// C's `(int)` of a `float` (see [`double_to_int`]).
#[inline]
#[must_use]
pub(crate) fn float_to_int(v: f32) -> i32 {
    double_to_int(f64::from(v))
}

/// C's `(long)` of a `double` on x86-64 (`cvttsd2si` with a 64-bit
/// destination): `LONG_MIN` for NaN or out-of-range values.
#[inline]
#[must_use]
pub(crate) fn double_to_long(v: f64) -> i64 {
    if v.is_nan() || v >= 9_223_372_036_854_775_808.0 || v < -9_223_372_036_854_775_808.0 {
        i64::MIN
    } else {
        v as i64
    }
}

/// `uchar_clamp`: converts a double to an unsigned char, rounding to the
/// nearest integer and clamping the result to `[0, max]`.
///
/// C converts with `(unsigned short)(short)(clr + 0.5)`, so a negative value
/// becomes a large unsigned one and clamps to 0.
#[inline]
#[must_use]
pub(crate) fn uchar_clamp(clr: f64, max: u8) -> u8 {
    // (short)(double) goes through a 32-bit cvttsd2si, then keeps the low
    // 16 bits.
    let result = double_to_int(clr + 0.5) as i16 as u16;
    if result > u16::from(max) {
        if clr < 0.0 {
            0
        } else {
            max
        }
    } else {
        // result <= max <= 255
        result as u8
    }
}

/// `gdImageClipCopy`: clips a `w`×`h` copy at (`dst_x`, `dst_y`) to `dst`,
/// moving the source origin by the same amount. Returns false when nothing
/// is left to copy.
pub(crate) fn gd_image_clip_copy(
    dst: &GdImage,
    dst_x: &mut i32,
    dst_y: &mut i32,
    src_x: &mut i32,
    src_y: &mut i32,
    w: &mut i32,
    h: &mut i32,
) -> bool {
    // overflow-safe dst rect: [dstX, dstY] to [dstX+w, dstY+h]
    let x1 = *dst_x;
    let y1 = *dst_y;

    // check w/h are positive
    if *w <= 0 || *h <= 0 {
        return false;
    }

    // overflow check for dstX+w and dstY+h
    let x2 = if *dst_x > 0 && *w > i32::MAX - *dst_x {
        i32::MAX
    } else {
        dst_x.wrapping_add(*w)
    };
    let y2 = if *dst_y > 0 && *h > i32::MAX - *dst_y {
        i32::MAX
    } else {
        dst_y.wrapping_add(*h)
    };

    // entirely outside dst?
    if x1 >= gd_image_sx(dst) || y1 >= gd_image_sy(dst) || x2 <= 0 || y2 <= 0 {
        return false;
    }

    // clip left
    if x1 < 0 {
        *src_x = src_x.wrapping_sub(x1); // advance srcX by the same amount
        *w = w.wrapping_add(x1); // reduce width
        *dst_x = 0;
    }

    // clip top
    if y1 < 0 {
        *src_y = src_y.wrapping_sub(y1);
        *h = h.wrapping_add(y1);
        *dst_y = 0;
    }

    // clip right
    if dst_x.wrapping_add(*w) > gd_image_sx(dst) {
        *w = gd_image_sx(dst) - *dst_x;
    }

    // clip bottom
    if dst_y.wrapping_add(*h) > gd_image_sy(dst) {
        *h = gd_image_sy(dst) - *dst_y;
    }

    // sanity: clipping may have reduced w/h to zero
    if *w <= 0 || *h <= 0 {
        return false;
    }

    true
}

/// `gdImageClipCopyResized`: clips a resized copy to `dst`, shrinking the
/// source rectangle in proportion. Returns false when nothing is left.
#[allow(clippy::too_many_arguments)]
pub(crate) fn gd_image_clip_copy_resized(
    dst: &GdImage,
    dst_x: &mut i32,
    dst_y: &mut i32,
    dst_w: &mut i32,
    dst_h: &mut i32,
    src_x: &mut i32,
    src_y: &mut i32,
    src_w: &mut i32,
    src_h: &mut i32,
) -> bool {
    let orig_dst_w = *dst_w;
    let orig_dst_h = *dst_h;

    if *dst_w <= 0 || *dst_h <= 0 || *src_w <= 0 || *src_h <= 0 {
        return false;
    }
    if *dst_x >= gd_image_sx(dst)
        || *dst_y >= gd_image_sy(dst)
        || dst_x.wrapping_add(*dst_w) <= 0
        || dst_y.wrapping_add(*dst_h) <= 0
    {
        return false;
    }

    // clip left — adjust srcX proportionally
    if *dst_x < 0 {
        let d = dst_x.wrapping_neg().wrapping_mul(*src_w) / orig_dst_w;
        *src_x = src_x.wrapping_add(d);
        let d = dst_x.wrapping_neg().wrapping_mul(*src_w) / orig_dst_w;
        *src_w = src_w.wrapping_sub(d);
        *dst_w = dst_w.wrapping_add(*dst_x);
        *dst_x = 0;
    }
    // clip top
    if *dst_y < 0 {
        let d = dst_y.wrapping_neg().wrapping_mul(*src_h) / orig_dst_h;
        *src_y = src_y.wrapping_add(d);
        let d = dst_y.wrapping_neg().wrapping_mul(*src_h) / orig_dst_h;
        *src_h = src_h.wrapping_sub(d);
        *dst_h = dst_h.wrapping_add(*dst_y);
        *dst_y = 0;
    }
    // clip right
    if dst_x.wrapping_add(*dst_w) > gd_image_sx(dst) {
        let clip = dst_x.wrapping_add(*dst_w) - gd_image_sx(dst);
        *src_w = src_w.wrapping_sub(clip.wrapping_mul(*src_w) / orig_dst_w);
        *dst_w = gd_image_sx(dst) - *dst_x;
    }
    // clip bottom
    if dst_y.wrapping_add(*dst_h) > gd_image_sy(dst) {
        let clip = dst_y.wrapping_add(*dst_h) - gd_image_sy(dst);
        *src_h = src_h.wrapping_sub(clip.wrapping_mul(*src_h) / orig_dst_h);
        *dst_h = gd_image_sy(dst) - *dst_y;
    }

    if *dst_w <= 0 || *dst_h <= 0 {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(sx: i32, sy: i32) -> GdImage {
        GdImage {
            sx,
            sy,
            ..GdImage::default()
        }
    }

    #[test]
    fn min_max_follow_c_macros() {
        assert_eq!(min(3, 2), 2);
        assert_eq!(max(3, 2), 3);
        assert_eq!(min3(5, 1, 3), 1);
        assert_eq!(max3(5, 1, 3), 5);
        assert_eq!(clamp(7, 0, 5), 5);
        assert_eq!(clamp(-1, 0, 5), 0);
        // NaN: `(a) < (b)` is false, so MIN returns b and MAX returns a.
        assert!(min(f32::NAN, 1.0) == 1.0);
        assert!(max(f32::NAN, 1.0).is_nan());
    }

    #[test]
    fn c_casts() {
        assert_eq!(double_to_int(2.9), 2);
        assert_eq!(double_to_int(-2.9), -2);
        assert_eq!(double_to_int(f64::NAN), i32::MIN);
        assert_eq!(double_to_int(3e9), i32::MIN);
        assert_eq!(double_to_int(-3e9), i32::MIN);
        assert_eq!(double_to_int(2_147_483_647.5), i32::MAX);
        assert_eq!(float_to_int(1.5), 1);
    }

    #[test]
    fn uchar_clamp_rounds_and_clamps() {
        assert_eq!(uchar_clamp(0.0, 255), 0);
        assert_eq!(uchar_clamp(127.4, 255), 127);
        assert_eq!(uchar_clamp(127.5, 255), 128);
        assert_eq!(uchar_clamp(300.0, 255), 255);
        assert_eq!(uchar_clamp(-3.0, 255), 0);
        assert_eq!(uchar_clamp(200.0, 127), 127);
        // -0.4 + 0.5 = 0.1 truncates to 0.
        assert_eq!(uchar_clamp(-0.4, 255), 0);
    }

    #[test]
    fn clip_copy() {
        let dst = image(10, 10);
        let (mut dx, mut dy, mut sx, mut sy, mut w, mut h) = (-2, -3, 0, 0, 5, 5);
        assert!(gd_image_clip_copy(
            &dst, &mut dx, &mut dy, &mut sx, &mut sy, &mut w, &mut h
        ));
        assert_eq!((dx, dy, sx, sy, w, h), (0, 0, 2, 3, 3, 2));

        let (mut dx, mut dy, mut sx, mut sy, mut w, mut h) = (8, 9, 0, 0, 5, 5);
        assert!(gd_image_clip_copy(
            &dst, &mut dx, &mut dy, &mut sx, &mut sy, &mut w, &mut h
        ));
        assert_eq!((w, h), (2, 1));

        let (mut dx, mut dy, mut sx, mut sy, mut w, mut h) = (10, 0, 0, 0, 5, 5);
        assert!(!gd_image_clip_copy(
            &dst, &mut dx, &mut dy, &mut sx, &mut sy, &mut w, &mut h
        ));

        let (mut dx, mut dy, mut sx, mut sy, mut w, mut h) = (0, 0, 0, 0, 0, 5);
        assert!(!gd_image_clip_copy(
            &dst, &mut dx, &mut dy, &mut sx, &mut sy, &mut w, &mut h
        ));
    }

    #[test]
    fn clip_copy_resized() {
        let dst = image(10, 10);
        let (mut dx, mut dy, mut dw, mut dh) = (-5, 0, 20, 10);
        let (mut sx, mut sy, mut sw, mut sh) = (0, 0, 40, 20);
        assert!(gd_image_clip_copy_resized(
            &dst, &mut dx, &mut dy, &mut dw, &mut dh, &mut sx, &mut sy, &mut sw, &mut sh
        ));
        // left: srcX += 5*40/20 = 10, srcW = 30, dstW = 15; right: clip 5,
        // srcW -= 5*30/20 = 7 -> 23, dstW = 10.
        assert_eq!((dx, dy, dw, dh), (0, 0, 10, 10));
        assert_eq!((sx, sy, sw, sh), (10, 0, 23, 20));
    }
}
