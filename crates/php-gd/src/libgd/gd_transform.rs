// Derived from php-src ext/gd/libgd/gd_transform.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! Transformations: mirroring an image in place.

use super::gd_h::GdImage;

/// `gdImageFlipVertical`: mirrors the image upside-down.
pub(crate) fn gd_image_flip_vertical(im: &mut GdImage) {
    let sy = usize::try_from(im.sy).unwrap_or(0);
    // Swapping row y with row sy-1-y for every y < sy/2 swaps every pixel of
    // the two rows, as C's per-pixel loop does.
    if im.true_color != 0 {
        for y in 0..sy / 2 {
            im.tpixels.swap(y, sy - 1 - y);
        }
    } else {
        for y in 0..sy / 2 {
            im.pixels.swap(y, sy - 1 - y);
        }
    }
}

/// `gdImageFlipHorizontal`: mirrors the image left-right.
pub(crate) fn gd_image_flip_horizontal(im: &mut GdImage) {
    let sx = usize::try_from(im.sx).unwrap_or(0);
    // Reversing the first sx pixels performs C's sx>>1 pairwise swaps.
    if im.true_color != 0 {
        for row in &mut im.tpixels {
            row[..sx].reverse();
        }
    } else {
        for row in &mut im.pixels {
            row[..sx].reverse();
        }
    }
}

/// `gdImageFlipBoth`: mirrors the image upside-down and left-right.
pub(crate) fn gd_image_flip_both(im: &mut GdImage) {
    gd_image_flip_vertical(im);
    gd_image_flip_horizontal(im);
}

#[cfg(test)]
mod tests {
    use super::super::gd::{gd_image_create, gd_image_create_true_color, gd_image_get_pixel};
    use super::*;

    fn rows(im: &GdImage) -> Vec<Vec<i32>> {
        (0..im.sy)
            .map(|y| (0..im.sx).map(|x| gd_image_get_pixel(im, x, y)).collect())
            .collect()
    }

    #[test]
    fn flips_truecolor() {
        let mut im = gd_image_create_true_color(3, 3).expect("image");
        for (y, row) in im.tpixels.iter_mut().enumerate() {
            for (x, pixel) in row.iter_mut().enumerate() {
                *pixel = i32::try_from(y * 3 + x).expect("small");
            }
        }
        gd_image_flip_vertical(&mut im);
        assert_eq!(rows(&im), [[6, 7, 8], [3, 4, 5], [0, 1, 2]]);
        gd_image_flip_horizontal(&mut im);
        assert_eq!(rows(&im), [[8, 7, 6], [5, 4, 3], [2, 1, 0]]);
        gd_image_flip_both(&mut im);
        assert_eq!(rows(&im), [[0, 1, 2], [3, 4, 5], [6, 7, 8]]);
    }

    #[test]
    fn flips_palette() {
        let mut im = gd_image_create(2, 2).expect("image");
        im.pixels[0][0] = 1;
        im.pixels[1][1] = 2;
        gd_image_flip_horizontal(&mut im);
        assert_eq!(rows(&im), [[0, 1], [2, 0]]);
        gd_image_flip_vertical(&mut im);
        assert_eq!(rows(&im), [[2, 0], [0, 1]]);
    }
}
