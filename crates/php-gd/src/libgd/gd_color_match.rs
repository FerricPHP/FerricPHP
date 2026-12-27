// Derived from php-src ext/gd/libgd/gd_color_match.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! `gdImageColorMatch`: brings the palette colors of a palette image closer
//! to the truecolor image it was made from.

// Items are used by the other libgd files and the PHP binding; the casts
// are C's conversions.
#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::gd_h::{
    gd_true_color_get_alpha, gd_true_color_get_blue, gd_true_color_get_green,
    gd_true_color_get_red, GdImage, GD_MAX_COLORS,
};

/// `gdImageColorMatch`: sets each palette entry of `im2` to the average of
/// the `im1` pixels drawn with it. Returns 0 on success, -1 if `im1` is not
/// truecolor, -2 if `im2` is not a palette image, -3 if the sizes differ, -4
/// if `im2` has no colors.
pub(crate) fn gd_image_color_match(im1: &GdImage, im2: &mut GdImage) -> i32 {
    if im1.true_color == 0 {
        return -1; // im1 must be True Color
    }
    if im2.true_color != 0 {
        return -2; // im2 must be indexed
    }
    if im1.sx != im2.sx || im1.sy != im2.sy {
        return -3; // the images are meant to be the same dimensions
    }
    if im2.colors_total < 1 {
        return -4; // At least 1 color must be allocated
    }
    // count, red, green, blue, alpha sums per palette entry (unsigned long)
    let mut buf = [[0u64; 5]; GD_MAX_COLORS];

    for x in 0..im1.sx {
        for y in 0..im1.sy {
            let (xu, yu) = (x as usize, y as usize);
            let color = usize::from(im2.pixels[yu][xu]);
            let rgb = im1.tpixels[yu][xu];
            let bp = &mut buf[color];
            bp[0] = bp[0].wrapping_add(1);
            // int added to unsigned long: sign-extended, as C converts it.
            bp[1] = bp[1].wrapping_add(gd_true_color_get_red(rgb) as u64);
            bp[2] = bp[2].wrapping_add(gd_true_color_get_green(rgb) as u64);
            bp[3] = bp[3].wrapping_add(gd_true_color_get_blue(rgb) as u64);
            bp[4] = bp[4].wrapping_add(gd_true_color_get_alpha(rgb) as u64);
        }
    }
    for color in 0..im2.colors_total as usize {
        let bp = &buf[color];
        if let Some(count) = std::num::NonZeroU64::new(bp[0]) {
            im2.red[color] = (bp[1] / count) as i32;
            im2.green[color] = (bp[2] / count) as i32;
            im2.blue[color] = (bp[3] / count) as i32;
            im2.alpha[color] = (bp[4] / count) as i32;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::super::gd_h::gd_true_color_alpha;
    use super::*;

    #[test]
    fn averages_pixels_per_entry() {
        let mut tc = GdImage {
            sx: 2,
            sy: 1,
            true_color: 1,
            tpixels: vec![vec![
                gd_true_color_alpha(10, 20, 30, 0),
                gd_true_color_alpha(20, 40, 61, 10),
            ]],
            ..GdImage::default()
        };
        let mut pal = GdImage {
            sx: 2,
            sy: 1,
            colors_total: 2,
            pixels: vec![vec![1, 1]],
            ..GdImage::default()
        };
        pal.red[0] = 99;
        assert_eq!(gd_image_color_match(&tc, &mut pal), 0);
        assert_eq!(
            (pal.red[1], pal.green[1], pal.blue[1], pal.alpha[1]),
            (15, 30, 45, 5)
        );
        // Unused entries keep their values.
        assert_eq!(pal.red[0], 99);

        tc.sx = 3;
        assert_eq!(gd_image_color_match(&tc, &mut pal), -3);
        assert_eq!(gd_image_color_match(&pal.clone(), &mut pal), -1);
    }
}
