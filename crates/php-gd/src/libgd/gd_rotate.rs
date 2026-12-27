// Rotate function Added on 2003/12
// by Pierre-Alain Joye (pierre@php.net)
//
// Derived from php-src ext/gd/libgd/gd_rotate.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! Rotation by multiples of 90 degrees (counterclockwise), always into a new
//! truecolor image.

// The ports keep C's variable names (x, y, r, g, b, a, new_r, new_g, ...).
#![allow(clippy::many_single_char_names, clippy::similar_names)]

use super::gd::{
    gd_image_create_true_color, gd_image_get_pixel, gd_image_get_true_color_pixel,
    gd_image_set_pixel,
};
use super::gd_h::{
    gd_image_alpha, gd_image_blue, gd_image_green, gd_image_red, gd_true_color_alpha, GdImage,
};

/// The shared body of `gdImageRotate90`/180/270: creates a `dst_sx` x `dst_sy`
/// truecolor image and writes each source pixel `(x, y)`, visited row by row,
/// to `place(dst_sx, dst_sy, x, y)`.
fn rotate_into(
    src: &GdImage,
    ignoretransparent: bool,
    dst_sx: i32,
    dst_sy: i32,
    place: impl Fn(i32, i32, i32, i32) -> (i32, i32),
) -> Option<Box<GdImage>> {
    let f: fn(&GdImage, i32, i32) -> i32 = if src.true_color != 0 {
        gd_image_get_true_color_pixel
    } else {
        gd_image_get_pixel
    };
    let mut dst = gd_image_create_true_color(dst_sx, dst_sy)?;

    let old_blendmode = dst.alpha_blending_flag;
    dst.alpha_blending_flag = 0;
    dst.save_alpha_flag = 1;
    dst.transparent = src.transparent;

    // C calls gdImagePaletteCopy(dst, src) here; it returns at once because
    // dst is truecolor.

    for u_y in 0..src.sy {
        for u_x in 0..src.sx {
            let mut c = f(src, u_x, u_y);
            if src.true_color == 0 {
                let r = gd_image_red(src, c);
                let g = gd_image_green(src, c);
                let b = gd_image_blue(src, c);
                let a = gd_image_alpha(src, c);
                c = gd_true_color_alpha(r, g, b, a);
            }
            let (x, y) = place(dst.sx, dst.sy, u_x, u_y);
            if ignoretransparent && c == dst.transparent {
                let t = dst.transparent;
                gd_image_set_pixel(&mut dst, x, y, t);
            } else {
                gd_image_set_pixel(&mut dst, x, y, c);
            }
        }
    }
    dst.alpha_blending_flag = old_blendmode;

    Some(dst)
}

/// `gdImageRotate90`: rotates by 90 degrees counterclockwise.
pub(crate) fn gd_image_rotate90(src: &GdImage, ignoretransparent: bool) -> Option<Box<GdImage>> {
    rotate_into(
        src,
        ignoretransparent,
        src.sy,
        src.sx,
        |_, dsy, u_x, u_y| (u_y, dsy - u_x - 1),
    )
}

/// `gdImageRotate180`: rotates by 180 degrees.
pub(crate) fn gd_image_rotate180(src: &GdImage, ignoretransparent: bool) -> Option<Box<GdImage>> {
    rotate_into(
        src,
        ignoretransparent,
        src.sx,
        src.sy,
        |dsx, dsy, u_x, u_y| (dsx - u_x - 1, dsy - u_y - 1),
    )
}

/// `gdImageRotate270`: rotates by 270 degrees counterclockwise.
pub(crate) fn gd_image_rotate270(src: &GdImage, ignoretransparent: bool) -> Option<Box<GdImage>> {
    rotate_into(
        src,
        ignoretransparent,
        src.sy,
        src.sx,
        |dsx, _, u_x, u_y| (dsx - u_y - 1, u_x),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Box<GdImage> {
        // 3 x 2, each pixel a distinct colour.
        let mut im = gd_image_create_true_color(3, 2).expect("image");
        for y in 0..2 {
            for x in 0..3 {
                gd_image_set_pixel(&mut im, x, y, (y * 3 + x + 1) * 0x10);
            }
        }
        im
    }

    #[test]
    fn rotate90() {
        let im = sample();
        let r = gd_image_rotate90(&im, false).expect("rotate");
        assert_eq!((r.sx, r.sy), (2, 3));
        // (x, y) -> (y, sy' - x - 1)
        assert_eq!(gd_image_get_pixel(&r, 0, 2), 0x10);
        assert_eq!(gd_image_get_pixel(&r, 1, 0), 0x60);
    }

    #[test]
    fn rotate180() {
        let im = sample();
        let r = gd_image_rotate180(&im, false).expect("rotate");
        assert_eq!((r.sx, r.sy), (3, 2));
        assert_eq!(gd_image_get_pixel(&r, 2, 1), 0x10);
        assert_eq!(gd_image_get_pixel(&r, 0, 0), 0x60);
    }

    #[test]
    fn rotate270() {
        let im = sample();
        let r = gd_image_rotate270(&im, false).expect("rotate");
        assert_eq!((r.sx, r.sy), (2, 3));
        // (x, y) -> (sx' - y - 1, x)
        assert_eq!(gd_image_get_pixel(&r, 1, 0), 0x10);
        assert_eq!(gd_image_get_pixel(&r, 0, 2), 0x60);
    }
}
