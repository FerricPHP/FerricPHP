// Derived from php-src ext/gd/libgd/gd_color.c and gd_color.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! `gdColorMatch`: whether two colors of an image are within a threshold.

// Items are used by the other libgd files and the PHP binding; the casts
// are C's conversions.
#![allow(
    dead_code,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use super::gd_h::{gd_image_alpha, gd_image_blue, gd_image_green, gd_image_red, GdImage};
use super::gd_intern::float_to_int;

const GD_MAX_COLOR_DIST_SQ: i32 = 260_100;

/// `gdColorMatch`: 1 if the squared distance of `col1` and `col2` (alpha
/// weighted double) is within `threshold` percent of the maximum, else 0.
///
/// The threshold method works relatively well for border cropping purposes.
#[must_use]
pub(crate) fn gd_color_match(im: &GdImage, col1: i32, col2: i32, threshold: f32) -> i32 {
    let dr = gd_image_red(im, col1) - gd_image_red(im, col2);
    let dg = gd_image_green(im, col1) - gd_image_green(im, col2);
    let db = gd_image_blue(im, col1) - gd_image_blue(im, col2);
    let da = (gd_image_alpha(im, col1) - gd_image_alpha(im, col2)) * 2;
    let dist = dr * dr + dg * dg + db * db + da * da;

    let t = threshold / 100.0_f32;
    // GD_MAX_COLOR_DIST_SQ (int) converts to float.
    i32::from(dist <= float_to_int(t * t * GD_MAX_COLOR_DIST_SQ as f32))
}

#[cfg(test)]
mod tests {
    use super::super::gd_h::gd_true_color_alpha;
    use super::*;

    fn truecolor() -> GdImage {
        GdImage {
            true_color: 1,
            ..GdImage::default()
        }
    }

    #[test]
    fn exact_match_at_zero_threshold() {
        let im = truecolor();
        let c = gd_true_color_alpha(10, 20, 30, 0);
        assert_eq!(gd_color_match(&im, c, c, 0.0), 1);
        assert_eq!(gd_color_match(&im, c, c + 1, 0.0), 0);
    }

    #[test]
    fn threshold_scales_max_distance() {
        let im = truecolor();
        let black = gd_true_color_alpha(0, 0, 0, 0);
        let white = gd_true_color_alpha(255, 255, 255, 0);
        // dist = 3 * 255^2 = 195075; 100% allows 260100.
        assert_eq!(gd_color_match(&im, black, white, 100.0), 1);
        // 86%: 0.86^2 * 260100 = 192369.96 -> 192369 < 195075.
        assert_eq!(gd_color_match(&im, black, white, 86.0), 0);
        // alpha counts double: dist = (127*2)^2 = 64516.
        let clear = gd_true_color_alpha(0, 0, 0, 127);
        assert_eq!(gd_color_match(&im, black, clear, 50.0), 1);
        assert_eq!(gd_color_match(&im, black, clear, 49.0), 0);
    }
}
