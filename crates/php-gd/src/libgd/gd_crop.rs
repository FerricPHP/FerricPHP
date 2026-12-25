// Derived from php-src ext/gd/libgd/gd_crop.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! Cropping: to a rectangle, automatically (detecting the border colour), or
//! to a given colour within a tolerance.

// The ports keep C's variable names (x, y, r, g, b, a, new_r, new_g, ...).
#![allow(clippy::many_single_char_names, clippy::similar_names)]

use super::gd::{
    gd_image_alpha_blending, gd_image_color_closest_alpha, gd_image_copy, gd_image_create,
    gd_image_create_true_color, gd_image_get_pixel,
};
use super::gd_color::gd_color_match;
use super::gd_h::{
    gd_image_alpha, gd_image_blue, gd_image_green, gd_image_red, GdCropMode, GdImage, GdRect,
    GD_CROP_BLACK, GD_CROP_SIDES, GD_CROP_TRANSPARENT, GD_CROP_WHITE, GD_EFFECT_REPLACE,
};

/// `gdImageCrop`: copies the `crop` rectangle of `src` into a new image of the
/// same kind (palette or truecolor).
pub(crate) fn gd_image_crop(src: &GdImage, crop: &GdRect) -> Option<Box<GdImage>> {
    let mut dst = if src.true_color != 0 {
        gd_image_create_true_color(crop.width, crop.height)
    } else {
        gd_image_create(crop.width, crop.height)
    }?;
    let alpha_blending_flag = dst.alpha_blending_flag;
    gd_image_alpha_blending(&mut dst, GD_EFFECT_REPLACE);
    gd_image_copy(&mut dst, src, 0, 0, crop.x, crop.y, crop.width, crop.height);
    gd_image_alpha_blending(&mut dst, alpha_blending_flag);

    Some(dst)
}

/// Finds the bounding box of the pixels for which `is_border` is false and
/// crops to it; None when every pixel is border. This is the scan both
/// `gdImageCropAuto` and `gdImageCropThreshold` do, with C's loop variables and
/// their final values kept as they are.
fn crop_to_content(
    im: &GdImage,
    mut is_border: impl FnMut(&GdImage, i32) -> bool,
) -> Option<Box<GdImage>> {
    let width = im.sx;
    let height = im.sy;
    let mut crop = GdRect::default();

    let mut x = 0;
    let mut y = 0;
    'break1: while y < height {
        x = 0;
        while x < width {
            if !is_border(im, gd_image_get_pixel(im, x, y)) {
                break 'break1;
            }
            x += 1;
        }
        y += 1;
    }

    // Whole image would be cropped > bye
    if y == height && x == width {
        return None;
    }

    crop.y = y;

    y = height - 1;
    'break2: while y >= 0 {
        x = 0;
        while x < width {
            if !is_border(im, gd_image_get_pixel(im, x, y)) {
                break 'break2;
            }
            x += 1;
        }
        y -= 1;
    }

    crop.height = y - crop.y + 1;

    x = 0;
    'break3: while x < width {
        y = crop.y;
        while y < crop.y + crop.height {
            if !is_border(im, gd_image_get_pixel(im, x, y)) {
                break 'break3;
            }
            y += 1;
        }
        x += 1;
    }

    crop.x = x;

    x = width - 1;
    'break4: while x >= 0 {
        y = crop.y;
        while y < crop.y + crop.height {
            if !is_border(im, gd_image_get_pixel(im, x, y)) {
                break 'break4;
            }
            y += 1;
        }
        x -= 1;
    }

    crop.width = x - crop.x + 1;

    gd_image_crop(im, &crop)
}

/// `gdImageCropAuto`: crops away the border whose colour `mode` selects
/// (see `GdCropMode`).
pub(crate) fn gd_image_crop_auto(im: &GdImage, mode: GdCropMode) -> Option<Box<GdImage>> {
    let color = match mode {
        GD_CROP_TRANSPARENT => im.transparent,
        GD_CROP_BLACK => gd_image_color_closest_alpha(im, 0, 0, 0, 0),
        GD_CROP_WHITE => gd_image_color_closest_alpha(im, 255, 255, 255, 0),
        GD_CROP_SIDES => gd_guess_background_color_from_corners(im).1,
        // GD_CROP_DEFAULT and anything else
        _ => im.transparent,
    };

    crop_to_content(im, |_, pixel| color == pixel)
}

/// `gdImageCropThreshold`: crops away the border of `color`, counting a pixel
/// as border when it is within `threshold` percent of it (RGBA distance).
pub(crate) fn gd_image_crop_threshold(
    im: &GdImage,
    color: u32,
    threshold: f32,
) -> Option<Box<GdImage>> {
    // To crop everything sounds bad
    if threshold > 100.0 {
        return None;
    }

    // C compares as unsigned int.
    #[allow(clippy::cast_sign_loss)]
    let colors_total = im.colors_total as u32;
    if im.true_color == 0 && color >= colors_total {
        return None;
    }

    // C passes the unsigned colour to gdColorMatch's int parameter.
    #[allow(clippy::cast_possible_wrap)]
    let color = color as i32;
    crop_to_content(im, |im, pixel| {
        gd_color_match(im, color, pixel, threshold) != 0
    })
}

/// `gdGuessBackgroundColorFromCorners`: the pnmcrop heuristic. Returns how
/// many corners agreed (3, 2, or 0 when the colour is the corners' average)
/// and the colour.
fn gd_guess_background_color_from_corners(im: &GdImage) -> (i32, i32) {
    let tl = gd_image_get_pixel(im, 0, 0);
    let tr = gd_image_get_pixel(im, im.sx - 1, 0);
    let bl = gd_image_get_pixel(im, 0, im.sy - 1);
    let br = gd_image_get_pixel(im, im.sx - 1, im.sy - 1);

    if tr == bl && tr == br {
        (3, tr)
    } else if (tl == bl && tl == br) || (tl == tr && tl == br) || (tl == tr && tl == bl) {
        (3, tl)
    } else if tl == tr || tl == bl || tl == br {
        (2, tl)
    } else if tr == bl || tr == br {
        (2, tr)
    } else if br == bl {
        (2, bl)
    } else {
        let r = (2
            + gd_image_red(im, tl)
            + gd_image_red(im, tr)
            + gd_image_red(im, bl)
            + gd_image_red(im, br))
            / 4;
        let g = (2
            + gd_image_green(im, tl)
            + gd_image_green(im, tr)
            + gd_image_green(im, bl)
            + gd_image_green(im, br))
            / 4;
        let b = (2
            + gd_image_blue(im, tl)
            + gd_image_blue(im, tr)
            + gd_image_blue(im, bl)
            + gd_image_blue(im, br))
            / 4;
        let a = (2
            + gd_image_alpha(im, tl)
            + gd_image_alpha(im, tr)
            + gd_image_alpha(im, bl)
            + gd_image_alpha(im, br))
            / 4;
        (0, gd_image_color_closest_alpha(im, r, g, b, a))
    }
}

#[cfg(test)]
mod tests {
    use super::super::gd::{gd_image_create_true_color, gd_image_set_pixel};
    use super::*;

    fn white_with_box() -> Box<GdImage> {
        let mut im = gd_image_create_true_color(10, 8).expect("image");
        for y in 0..8 {
            for x in 0..10 {
                gd_image_set_pixel(&mut im, x, y, 0x00ff_ffff);
            }
        }
        for y in 2..5 {
            for x in 3..7 {
                gd_image_set_pixel(&mut im, x, y, 0x0000_00ff);
            }
        }
        im
    }

    #[test]
    fn crop_rect() {
        let im = white_with_box();
        let rect = GdRect {
            x: 3,
            y: 2,
            width: 4,
            height: 3,
        };
        let c = gd_image_crop(&im, &rect).expect("crop");
        assert_eq!((c.sx, c.sy), (4, 3));
        assert_eq!(gd_image_get_pixel(&c, 0, 0), 0x0000_00ff);
    }

    #[test]
    fn crop_auto_sides_and_white() {
        let im = white_with_box();
        let c = gd_image_crop_auto(&im, GD_CROP_SIDES).expect("crop");
        assert_eq!((c.sx, c.sy), (4, 3));
        let c = gd_image_crop_auto(&im, GD_CROP_WHITE).expect("crop");
        assert_eq!((c.sx, c.sy), (4, 3));
        // Nothing black on the border: the black crop keeps everything.
        let c = gd_image_crop_auto(&im, GD_CROP_BLACK).expect("crop");
        assert_eq!((c.sx, c.sy), (10, 8));
    }

    #[test]
    fn crop_threshold() {
        let im = white_with_box();
        let c = gd_image_crop_threshold(&im, 0x00ff_ffff, 0.5).expect("crop");
        assert_eq!((c.sx, c.sy), (4, 3));
        assert!(gd_image_crop_threshold(&im, 0x00ff_ffff, 100.5).is_none());
        // Everything within 100% of white: the whole image would go.
        assert!(gd_image_crop_threshold(&im, 0x00ff_ffff, 100.0).is_none());
    }

    #[test]
    fn guess_background() {
        let im = white_with_box();
        assert_eq!(
            gd_guess_background_color_from_corners(&im),
            (3, 0x00ff_ffff)
        );
    }
}
