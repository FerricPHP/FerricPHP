// The two pass scaling function is based on:
// Filtered Image Rescaling
// Based on Gems III
//  - Schumacher general filtered image rescaling
// (pp. 414-424)
// by Dale Schumacher
//
// 	Additional changes by Ray Gardener, Daylon Graphics Ltd.
// 	December 4, 1999
//
// 	Ported to libgd by Pierre Joye. Support for multiple channels
// 	added (argb for now).
//
// 	Initial sources code is avaibable in the Gems Source Code Packages:
// 	http://www.acm.org/pubs/tog/GraphicsGems/GGemsIII.tar.gz
//
// Derived from php-src ext/gd/libgd/gd_interpolation.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! Interpolation kernels, scaling (two-pass filtered, nearest neighbour,
//! bilinear, bicubic), rotation by any angle, and affine transformation of
//! images.
//!
//! - Horizontal filter contributions are calculated per destination line, as
//!   each column is mapped from the source to the destination image.
//! - Filter weight sums are rounded to the nearest channel value instead of
//!   truncated.
//!
//! Floating point follows C exactly: `double` is `f64`, `float` literals in
//! `double` expressions are the `f32` value widened, and operations keep C's
//! order. C's `(int)` of a `double` is `double_to_int`, which gives the x86
//! result (`INT_MIN`) where C's conversion is undefined.

// The ports keep C's variable names (x, y, r, g, b, a, new_r, new_g, ...).
#![allow(clippy::many_single_char_names, clippy::similar_names)]

use std::f64::consts::PI;

use super::gd::{
    gd_image_alpha_blending, gd_image_clone, gd_image_create_true_color, gd_image_filled_rectangle,
    gd_image_palette_to_true_color, gd_image_set_clip, gd_image_set_pixel,
};
use super::gd_h::{
    gd_true_color_alpha, gd_true_color_get_alpha, gd_true_color_get_blue, gd_true_color_get_green,
    gd_true_color_get_red, GdImage, GdInterpolationMethod, GdPointF, GdRect, InterpolationMethod,
    GD_ALPHA_MAX, GD_ALPHA_TRANSPARENT, GD_BELL, GD_BESSEL, GD_BICUBIC, GD_BICUBIC_FIXED,
    GD_BILINEAR_FIXED, GD_BLACKMAN, GD_BLACKMAN_BESSEL, GD_BLACKMAN_SINC, GD_BOX, GD_BSPLINE,
    GD_CATMULLROM, GD_COSINE, GD_CUBIC_SPLINE, GD_DEFAULT, GD_GAUSSIAN, GD_GENERALIZED_CUBIC,
    GD_HAMMING, GD_HANNING, GD_HERMITE, GD_LANCZOS3, GD_LANCZOS8, GD_LINEAR, GD_MAX_COLORS,
    GD_METHOD_COUNT, GD_MITCHELL, GD_NEAREST_NEIGHBOUR, GD_POWER, GD_QUADRATIC,
    GD_QUADRATIC_BSPLINE, GD_SINC, GD_TRIANGLE, GD_WEIGHTED4, GD_WELSH,
};
use super::gd_intern::{double_to_int, double_to_long, uchar_clamp};
use super::gd_matrix::{
    gd_affine_apply_to_point_f, gd_affine_concat, gd_affine_invert, gd_affine_rotate,
    gd_affine_translate,
};
use super::gd_security::overflow2;

// ---------------------------------------------------------------------------
// C conversions
// ---------------------------------------------------------------------------

/// `(double)` of a channel value or small count: exact.
fn dbl(v: i32) -> f64 {
    f64::from(v)
}

/// `gd_intern.h`'s `CLAMP(x, low, high)` for ints: never panics, unlike
/// `Ord::clamp`, when low > high.
fn clamp_c(x: i32, low: i32, high: i32) -> i32 {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}

/// `CLAMP(x, 0, high)` for doubles (NaN stays NaN, as in C).
fn clamp_d(x: f64, high: f64) -> f64 {
    if x > high {
        high
    } else if x < 0.0 {
        0.0
    } else {
        x
    }
}

/// `gdClampInt`
fn gd_clamp_int(value: i32, min: i32, max: i32) -> i32 {
    if value < min {
        min
    } else if value > max {
        max
    } else {
        value
    }
}

/// gd.h's `gdImageBoundsSafe` macro: inside the clipping rectangle.
fn bounds_safe(im: &GdImage, x: i32, y: i32) -> bool {
    !((y < im.cy1 || y > im.cy2) || (x < im.cx1 || x > im.cx2))
}

/// `gd_intern.h`'s `gdAxis`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GdAxis {
    Horizontal,
    Vertical,
}

// ---------------------------------------------------------------------------
// Kernels
// ---------------------------------------------------------------------------

/// `float` literal widened to `double`, as C does when it meets a `double`.
fn fl(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::unreadable_literal, clippy::excessive_precision)]
fn kernel_bessel_j1(x: f64) -> f64 {
    const PONE: [f64; 9] = [
        0.581199354001606143928050809e+21,
        -0.6672106568924916298020941484e+20,
        0.2316433580634002297931815435e+19,
        -0.3588817569910106050743641413e+17,
        0.2908795263834775409737601689e+15,
        -0.1322983480332126453125473247e+13,
        0.3413234182301700539091292655e+10,
        -0.4695753530642995859767162166e+7,
        0.270112271089232341485679099e+4,
    ];
    const QONE: [f64; 9] = [
        0.11623987080032122878585294e+22,
        0.1185770712190320999837113348e+20,
        0.6092061398917521746105196863e+17,
        0.2081661221307607351240184229e+15,
        0.5243710262167649715406728642e+12,
        0.1013863514358673989967045588e+10,
        0.1501793594998585505921097578e+7,
        0.1606931573481487801970916749e+4,
        0.1e+1,
    ];

    let mut p = PONE[8];
    let mut q = QONE[8];
    // i from 7 down to 0
    for (pi, qi) in PONE[..8].iter().zip(&QONE[..8]).rev() {
        p = p * x * x + pi;
        q = q * x * x + qi;
    }
    p / q
}

#[allow(clippy::unreadable_literal, clippy::excessive_precision)]
fn kernel_bessel_p1(x: f64) -> f64 {
    const PONE: [f64; 6] = [
        0.352246649133679798341724373e+5,
        0.62758845247161281269005675e+5,
        0.313539631109159574238669888e+5,
        0.49854832060594338434500455e+4,
        0.2111529182853962382105718e+3,
        0.12571716929145341558495e+1,
    ];
    const QONE: [f64; 6] = [
        0.352246649133679798068390431e+5,
        0.626943469593560511888833731e+5,
        0.312404063819041039923015703e+5,
        0.4930396490181088979386097e+4,
        0.2030775189134759322293574e+3,
        0.1e+1,
    ];

    let mut p = PONE[5];
    let mut q = QONE[5];
    // i from 4 down to 0
    for (pi, qi) in PONE[..5].iter().zip(&QONE[..5]).rev() {
        p = p * (8.0 / x) * (8.0 / x) + pi;
        q = q * (8.0 / x) * (8.0 / x) + qi;
    }
    p / q
}

#[allow(clippy::unreadable_literal, clippy::excessive_precision)]
fn kernel_bessel_q1(x: f64) -> f64 {
    const PONE: [f64; 6] = [
        0.3511751914303552822533318e+3,
        0.7210391804904475039280863e+3,
        0.4259873011654442389886993e+3,
        0.831898957673850827325226e+2,
        0.45681716295512267064405e+1,
        0.3532840052740123642735e-1,
    ];
    const QONE: [f64; 6] = [
        0.74917374171809127714519505e+4,
        0.154141773392650970499848051e+5,
        0.91522317015169922705904727e+4,
        0.18111867005523513506724158e+4,
        0.1038187585462133728776636e+3,
        0.1e+1,
    ];

    let mut p = PONE[5];
    let mut q = QONE[5];
    // i from 4 down to 0
    for (pi, qi) in PONE[..5].iter().zip(&QONE[..5]).rev() {
        p = p * (8.0 / x) * (8.0 / x) + pi;
        q = q * (8.0 / x) * (8.0 / x) + qi;
    }
    p / q
}

fn kernel_bessel_order1(mut x: f64) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    let p = x;
    if x < 0.0 {
        x = -x;
    }
    if x < 8.0 {
        return p * kernel_bessel_j1(x);
    }
    let mut q = (2.0 / (PI * x)).sqrt()
        * (kernel_bessel_p1(x) * (1.0 / 2.0f64.sqrt() * (x.sin() - x.cos()))
            - 8.0 / x * kernel_bessel_q1(x) * (-1.0 / 2.0f64.sqrt() * (x.sin() + x.cos())));
    if p < 0.0 {
        q = -q;
    }
    q
}

fn filter_sinc(x: f64, _support: f64) -> f64 {
    // X-scaled Sinc(x) function.
    if x == 0.0 {
        return 1.0;
    }
    (PI * x).sin() / (PI * x)
}

fn filter_bessel(x: f64, _support: f64) -> f64 {
    if x == 0.0 {
        return PI / 4.0;
    }
    kernel_bessel_order1(PI * x) / (2.0 * x)
}

fn filter_blackman(x: f64, _support: f64) -> f64 {
    fl(0.42) + 0.5 * (PI * x).cos() + fl(0.08) * (2.0 * PI * x).cos()
}

fn filter_linear(x: f64, _support: f64) -> f64 {
    let ax = x.abs();
    if ax < 1.0 {
        return 1.0 - ax;
    }
    0.0
}

fn filter_blackman_bessel(x: f64, support: f64) -> f64 {
    filter_blackman(x / support, support) * filter_bessel(x, support)
}

fn filter_blackman_sinc(x: f64, support: f64) -> f64 {
    filter_blackman(x / support, support) * filter_sinc(x, support)
}

/// Generalized cubic kernel (for a=-1 it is the same as `BicubicKernel`):
/// h(t) = (a+2)|t|^3 - (a+3)|t|^2 + 1 for |t| <= 1,
/// a|t|^3 - 5a|t|^2 + 8a|t| - 4a for 1 < |t| <= 2, 0 otherwise.
fn filter_generalized_cubic(t: f64, support: f64) -> f64 {
    let a = -support;
    let abs_t = t.abs();
    let abs_t_sq = abs_t * abs_t;
    if abs_t < 1.0 {
        return (a + 2.0) * abs_t_sq * abs_t - (a + 3.0) * abs_t_sq + 1.0;
    }
    if abs_t < 2.0 {
        return a * abs_t_sq * abs_t - 5.0 * a * abs_t_sq + 8.0 * a * abs_t - 4.0 * a;
    }
    0.0
}

/// `CubicSpline` filter, default radius 2
fn filter_cubic_spline(x1: f64, _support: f64) -> f64 {
    let x = if x1 < 0.0 { -x1 } else { x1 };

    if x < 1.0 {
        let x2 = x * x;
        return 0.5 * x2 * x - x2 + 2.0 / 3.0;
    }
    if x < 2.0 {
        return (2.0 - x).powf(3.0) / 6.0;
    }
    0.0
}

fn filter_box(x: f64, support: f64) -> f64 {
    if x < -support {
        return 0.0;
    }
    if x < support {
        return 1.0;
    }
    0.0
}

fn filter_catmullrom(x: f64, _support: f64) -> f64 {
    if x < -2.0 {
        return 0.0;
    }
    if x < -1.0 {
        return 0.5 * (4.0 + x * (8.0 + x * (5.0 + x)));
    }
    if x < 0.0 {
        return 0.5 * (2.0 + x * x * (-5.0 - 3.0 * x));
    }
    if x < 1.0 {
        return 0.5 * (2.0 + x * x * (-5.0 + 3.0 * x));
    }
    if x < 2.0 {
        return 0.5 * (4.0 + x * (-8.0 + x * (5.0 - x)));
    }
    0.0
}

/// Lanczos8 filter, default radius 8
fn filter_lanczos8(x1: f64, support: f64) -> f64 {
    let x = if x1 < 0.0 { -x1 } else { x1 };

    if x == 0.0 {
        return 1.0;
    }

    if x < support {
        return support * (x * PI).sin() * (x * PI / support).sin() / (x * PI * x * PI);
    }
    0.0
}

fn filter_lanczos3(x1: f64, support: f64) -> f64 {
    if x1 < -3.0 {
        return 0.0;
    }
    if x1 < 0.0 {
        return filter_sinc(-x1, support) * filter_sinc(-x1 / 3.0, support);
    }
    if x1 < 3.0 {
        return filter_sinc(x1, support) * filter_sinc(x1 / 3.0, support);
    }
    0.0
}

/// Hermite filter, default radius 1
fn filter_hermite(x1: f64, _support: f64) -> f64 {
    let x = if x1 < 0.0 { -x1 } else { x1 };

    if x < 1.0 {
        return (2.0 * x - 3.0) * x * x + 1.0;
    }
    0.0
}

/// Triangle filter, default radius 1
fn filter_triangle(x1: f64, _support: f64) -> f64 {
    let x = if x1 < 0.0 { -x1 } else { x1 };

    if x < 1.0 {
        return 1.0 - x;
    }
    0.0
}

/// Bell filter, default radius 1.5
fn filter_bell(x1: f64, _support: f64) -> f64 {
    let x = if x1 < 0.0 { -x1 } else { x1 };

    if x < 0.5 {
        return 0.75 - x * x;
    }
    if x < 1.5 {
        return 0.5 * (x - 1.5).powf(2.0);
    }
    0.0
}

// Mitchell filter constants: C computes these `float` expressions in `float`
// and widens them where they meet a `double`.
const KM_B: f32 = 1.0 / 3.0;
const KM_C: f32 = 1.0 / 3.0;
const KM_P0: f32 = (6.0 - 2.0 * KM_B) / 6.0;
const KM_P2: f32 = (-18.0 + 12.0 * KM_B + 6.0 * KM_C) / 6.0;
const KM_P3: f32 = (12.0 - 9.0 * KM_B - 6.0 * KM_C) / 6.0;
const KM_Q0: f32 = (8.0 * KM_B + 24.0 * KM_C) / 6.0;
const KM_Q1: f32 = (-12.0 * KM_B - 48.0 * KM_C) / 6.0;
const KM_Q2: f32 = (6.0 * KM_B + 30.0 * KM_C) / 6.0;
const KM_Q3: f32 = (-1.0 * KM_B - 6.0 * KM_C) / 6.0;

/// Mitchell filter, default radius 2.0
fn filter_mitchell(x: f64, _support: f64) -> f64 {
    if x < -2.0 {
        return 0.0;
    }
    if x < -1.0 {
        return fl(KM_Q0) - x * (fl(KM_Q1) - x * (fl(KM_Q2) - x * fl(KM_Q3)));
    }
    if x < 0.0 {
        return fl(KM_P0) + x * x * (fl(KM_P2) - x * fl(KM_P3));
    }
    if x < 1.0 {
        return fl(KM_P0) + x * x * (fl(KM_P2) + x * fl(KM_P3));
    }
    if x < 2.0 {
        return fl(KM_Q0) + x * (fl(KM_Q1) + x * (fl(KM_Q2) + x * fl(KM_Q3)));
    }
    0.0
}

/// Cosine filter, default radius 1
fn filter_cosine(x: f64, _support: f64) -> f64 {
    if (-1.0..=1.0).contains(&x) {
        return ((x * PI).cos() + 1.0) / 2.0;
    }
    0.0
}

/// Quadratic filter, default radius 1.5
fn filter_quadratic(x1: f64, _support: f64) -> f64 {
    let x = if x1 < 0.0 { -x1 } else { x1 };
    if x <= 0.5 {
        return -2.0 * x * x + 1.0;
    }
    if x <= 1.5 {
        return x * x - 2.5 * x + 1.5;
    }
    0.0
}

fn filter_bspline(x: f64, _support: f64) -> f64 {
    if x > 2.0 {
        return 0.0;
    }
    // Was calculated anyway cause the "if((x-1.0f) < 0)"
    let xm1 = x - 1.0;
    let xp1 = x + 1.0;
    let xp2 = x + 2.0;

    let a = if xp2 <= 0.0 { 0.0 } else { xp2 * xp2 * xp2 };
    let b = if xp1 <= 0.0 { 0.0 } else { xp1 * xp1 * xp1 };
    let c = if x <= 0.0 { 0.0 } else { x * x * x };
    let d = if xm1 <= 0.0 { 0.0 } else { xm1 * xm1 * xm1 };

    #[allow(clippy::excessive_precision)]
    let sixth = fl(0.166_666_666_666_666_666_67);
    sixth * (a - (4.0 * b) + (6.0 * c) - (4.0 * d))
}

/// `QuadraticBSpline` filter, default radius 1.5
fn filter_quadratic_bspline(x1: f64, _support: f64) -> f64 {
    let x = if x1 < 0.0 { -x1 } else { x1 };
    if x <= 0.5 {
        return -x * x + 0.75;
    }
    if x <= 1.5 {
        return 0.5 * x * x - 1.5 * x + 1.125;
    }
    0.0
}

fn filter_gaussian(x: f64, _support: f64) -> f64 {
    // return(exp((double) (-2.0 * x * x)) * sqrt(2.0 / M_PI));
    #[allow(clippy::excessive_precision)]
    let k = fl(0.797_884_560_802_87);
    (-2.0 * x * x).exp() * k
}

fn filter_hanning(x: f64, _support: f64) -> f64 {
    // A Cosine windowing function
    0.5 + 0.5 * (PI * x).cos()
}

fn filter_hamming(x: f64, _support: f64) -> f64 {
    // should be (0.54+0.46*cos(M_PI*(double) x)); but this approximation is
    // sufficient
    if x < -1.0 {
        return 0.0;
    }
    if x < 0.0 {
        return fl(0.92) * (-2.0 * x - 3.0) * x * x + 1.0;
    }
    if x < 1.0 {
        return fl(0.92) * (2.0 * x - 3.0) * x * x + 1.0;
    }
    0.0
}

fn filter_power(x: f64, _support: f64) -> f64 {
    let a = 2.0;
    if x.abs() > 1.0 {
        return 0.0;
    }
    1.0 - x.powf(a).abs()
}

fn filter_welsh(x: f64, _support: f64) -> f64 {
    // Welsh parabolic windowing filter
    if x < 1.0 {
        return 1.0 - x * x;
    }
    0.0
}

// ---------------------------------------------------------------------------
// Pixel access
// ---------------------------------------------------------------------------

/// `colorIndex2RGBA`: a palette entry as a truecolor value.
fn color_index_2_rgba(im: &GdImage, c: i32) -> i32 {
    let c = usize::try_from(c).unwrap_or(0);
    gd_true_color_alpha(im.red[c], im.green[c], im.blue[c], im.alpha[c])
}

/// `getPixelOverflowTC`
fn get_pixel_overflow_tc(im: &GdImage, x: i32, y: i32, bg_color: i32) -> i32 {
    if bounds_safe(im, x, y) {
        // The clipping rectangle lies inside the image, so x and y are valid.
        #[allow(clippy::cast_sign_loss)]
        let c = im.tpixels[y as usize][x as usize];
        if c == im.transparent {
            return if bg_color == -1 {
                gd_true_color_alpha(0, 0, 0, 127)
            } else {
                bg_color
            };
        }
        c // 31bit ARGB TC
    } else {
        bg_color // 31bit ARGB TC
    }
}

/// Whether (x, y) lies outside `clip` (the test of `getPixelOverflow*Clipped`).
fn outside_clip(x: i32, y: i32, clip: Option<&GdRect>) -> bool {
    clip.is_some_and(|c| {
        x < c.x || y < c.y || x >= c.x.wrapping_add(c.width) || y >= c.y.wrapping_add(c.height)
    })
}

/// `getPixelOverflowTCClipped`
fn get_pixel_overflow_tc_clipped(
    im: &GdImage,
    x: i32,
    y: i32,
    bg_color: i32,
    clip: Option<&GdRect>,
) -> i32 {
    if outside_clip(x, y, clip) {
        return bg_color;
    }
    get_pixel_overflow_tc(im, x, y, bg_color)
}

/// `getPixelOverflowPalette`
fn get_pixel_overflow_palette(im: &GdImage, x: i32, y: i32, bg_color: i32) -> i32 {
    if bounds_safe(im, x, y) {
        // The clipping rectangle lies inside the image, so x and y are valid.
        #[allow(clippy::cast_sign_loss)]
        let c = i32::from(im.pixels[y as usize][x as usize]);
        if c == im.transparent {
            return if bg_color == -1 {
                gd_true_color_alpha(0, 0, 0, 127)
            } else {
                bg_color
            };
        }
        color_index_2_rgba(im, c)
    } else {
        bg_color // 31bit ARGB TC
    }
}

/// `getPixelOverflowPaletteClipped`
fn get_pixel_overflow_palette_clipped(
    im: &GdImage,
    x: i32,
    y: i32,
    bg_color: i32,
    clip: Option<&GdRect>,
) -> i32 {
    if outside_clip(x, y, clip) {
        return bg_color;
    }
    get_pixel_overflow_palette(im, x, y, bg_color)
}

/// The getter `im->trueColor == 1 ? ...TCClipped : ...PaletteClipped`.
fn get_pixel_overflow_clipped(
    im: &GdImage,
    x: i32,
    y: i32,
    bg_color: i32,
    clip: Option<&GdRect>,
) -> i32 {
    if im.true_color == 1 {
        get_pixel_overflow_tc_clipped(im, x, y, bg_color, clip)
    } else {
        get_pixel_overflow_palette_clipped(im, x, y, bg_color, clip)
    }
}

/// `gdImageGetEffectiveInterpolation`
fn gd_image_get_effective_interpolation(im: &GdImage) -> Option<InterpolationMethod> {
    match im.interpolation_id {
        GD_DEFAULT | GD_BILINEAR_FIXED | GD_LINEAR => Some(filter_linear),
        GD_BICUBIC | GD_BICUBIC_FIXED => Some(filter_cubic_spline),
        _ => im.interpolation,
    }
}

/// `getPixelInterpolateWeightClipped` (`GD_WEIGHTED4`)
fn get_pixel_interpolate_weight_clipped(
    im: &GdImage,
    x: f64,
    y: f64,
    bg_color: i32,
    clip: Option<&GdRect>,
) -> i32 {
    // Closest pixel <= (xf,yf)
    let sx = double_to_int(x);
    let sy = double_to_int(y);
    let xf = x - dbl(sx);
    let yf = y - dbl(sy);
    let nxf = 1.0 - xf;
    let nyf = 1.0 - yf;
    let m1 = xf * yf;
    let m2 = nxf * yf;
    let m3 = xf * nyf;
    let m4 = nxf * nyf;

    // get color values of neighbouring pixels
    let c1 = get_pixel_overflow_clipped(im, sx, sy, bg_color, clip);
    let c2 = get_pixel_overflow_clipped(im, sx.wrapping_sub(1), sy, bg_color, clip);
    let c3 = get_pixel_overflow_clipped(im, sx, sy.wrapping_sub(1), bg_color, clip);
    // C reads (sx, sy - 1) again here for palette images.
    let c4 = if im.true_color == 1 {
        get_pixel_overflow_tc_clipped(im, sx.wrapping_sub(1), sy.wrapping_sub(1), bg_color, clip)
    } else {
        get_pixel_overflow_palette_clipped(im, sx, sy.wrapping_sub(1), bg_color, clip)
    };

    // component-wise summing-up of color values
    let sum = |get: fn(i32) -> i32| {
        double_to_int(m1 * dbl(get(c1)) + m2 * dbl(get(c2)) + m3 * dbl(get(c3)) + m4 * dbl(get(c4)))
    };
    let r = sum(gd_true_color_get_red);
    let g = sum(gd_true_color_get_green);
    let b = sum(gd_true_color_get_blue);
    let a = sum(gd_true_color_get_alpha);

    let r = clamp_c(r, 0, 255);
    let g = clamp_c(g, 0, 255);
    let b = clamp_c(b, 0, 255);
    let a = clamp_c(a, 0, GD_ALPHA_MAX);
    gd_true_color_alpha(r, g, b, a)
}

/// `getPixelInterpolatedClipped`: the colour at (x, y) under the image's
/// interpolation method, always as truecolor; -1 when the method has no
/// kernel.
fn get_pixel_interpolated_clipped(
    im: &GdImage,
    x: f64,
    y: f64,
    bg_color: i32,
    clip: Option<&GdRect>,
) -> i32 {
    let xi = double_to_int(x);
    let yi = double_to_int(y);
    let mut kernel_x = [0.0f64; 4];
    let mut kernel_y = [0.0f64; 4];
    let mut new_r = 0.0f64;
    let mut new_g = 0.0f64;
    let mut new_b = 0.0f64;
    let mut new_a = 0.0f64;
    let interpolation = gd_image_get_effective_interpolation(im);

    // These methods use special implementations
    if im.interpolation_id == GD_NEAREST_NEIGHBOUR {
        let sx = gd_clamp_int(double_to_int((x + 0.5).floor()), 0, im.sx - 1);
        let sy = gd_clamp_int(double_to_int((y + 0.5).floor()), 0, im.sy - 1);

        return get_pixel_overflow_clipped(im, sx, sy, bg_color, clip);
    }

    if im.interpolation_id == GD_WEIGHTED4 {
        return get_pixel_interpolate_weight_clipped(im, x, y, bg_color, clip);
    }

    let Some(interpolation) = interpolation else {
        return -1;
    };
    for (i, (kx, ky)) in (0i32..).zip(kernel_x.iter_mut().zip(kernel_y.iter_mut())) {
        *kx = interpolation(dbl(xi.wrapping_add(i).wrapping_sub(1)) - x, 1.0);
        *ky = interpolation(dbl(yi.wrapping_add(i).wrapping_sub(1)) - y, 1.0);
    }

    // TODO: use the known fast rgba multiplication implementation once the
    // new formats are in place
    let tc = im.true_color != 0;
    for (yo, &kernel_cache_y) in (-1i32..).zip(kernel_y.iter()) {
        let yii = yi.wrapping_add(yo);
        for (xo, &kx) in (-1i32..).zip(kernel_x.iter()) {
            let xii = xi.wrapping_add(xo);
            let rgbs = if tc {
                get_pixel_overflow_tc_clipped(im, xii, yii, bg_color, clip)
            } else {
                get_pixel_overflow_palette_clipped(im, xii, yii, bg_color, clip)
            };

            let kernel = kernel_cache_y * kx;
            new_r += kernel * dbl(gd_true_color_get_red(rgbs));
            new_g += kernel * dbl(gd_true_color_get_green(rgbs));
            new_b += kernel * dbl(gd_true_color_get_blue(rgbs));
            new_a += kernel * dbl(gd_true_color_get_alpha(rgbs));
        }
    }

    new_r = clamp_d(new_r, 255.0);
    new_g = clamp_d(new_g, 255.0);
    new_b = clamp_d(new_b, 255.0);
    new_a = clamp_d(new_a, dbl(GD_ALPHA_MAX));

    gd_true_color_alpha(
        double_to_int(new_r + 0.5),
        double_to_int(new_g + 0.5),
        double_to_int(new_b + 0.5),
        double_to_int(new_a + 0.5),
    )
}

/// `getPixelInterpolated`
fn get_pixel_interpolated(im: &GdImage, x: f64, y: f64, bg_color: i32) -> i32 {
    get_pixel_interpolated_clipped(im, x, y, bg_color, None)
}

// ---------------------------------------------------------------------------
// Two-pass filtered scaling
// ---------------------------------------------------------------------------

/// `ContributionType`: the source window of one destination pixel.
#[derive(Clone, Copy, Default)]
struct ContributionType {
    /// Bounds of source pixels window
    left: i32,
    right: i32,
}

/// `LineContribType`: per destination pixel of a line, its source window and
/// normalized weights. The weights of pixel `u` are
/// `weights[u * window_size..][..window_size]`.
struct LineContribType {
    contrib_row: Vec<ContributionType>,
    weights: Vec<f64>,
    window_size: usize,
}

/// Sizes C passes to overflow2: sizeof(double) and sizeof(ContributionType)
/// (a pointer and two ints on LP64).
const SIZEOF_DOUBLE: i32 = 8;
const SIZEOF_CONTRIBUTION_TYPE: i32 = 16;

/// A zeroed vector, or None where C's fallible `gdMalloc` would fail.
fn try_zeroed<T: Clone + Default>(n: usize) -> Option<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).ok()?;
    v.resize(n, T::default());
    Some(v)
}

/// `_gdContributionsAlloc`
#[allow(clippy::cast_possible_wrap)]
fn gd_contributions_alloc(line_length: u32, windows_size: u32) -> Option<LineContribType> {
    // C passes the unsigned values to overflow2's int parameters.
    if overflow2(windows_size as i32, SIZEOF_DOUBLE) {
        return None;
    }
    if overflow2(line_length as i32, SIZEOF_CONTRIBUTION_TYPE) {
        return None;
    }
    let lines = usize::try_from(line_length).ok()?;
    let window_size = usize::try_from(windows_size).ok()?;
    let contrib_row = try_zeroed(lines)?;
    let weights = try_zeroed(lines.checked_mul(window_size)?)?;
    Some(LineContribType {
        contrib_row,
        weights,
        window_size,
    })
}

/// `_gdContributionsCalc`
#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
fn gd_contributions_calc(
    line_size: u32,
    src_size: u32,
    scale_d: f64,
    support: f64,
    p_filter: InterpolationMethod,
) -> Option<LineContribType> {
    let mut scale_f_d = 1.0;
    let filter_width_d = support;

    let width_d = if scale_d < 1.0 {
        scale_f_d = scale_d;
        filter_width_d / scale_d
    } else {
        filter_width_d
    };

    let windows_size = double_to_int(width_d.ceil())
        .wrapping_mul(2)
        .wrapping_add(1);
    let mut res = gd_contributions_alloc(line_size, windows_size as u32)?;
    // (int)src_size
    let src_size_i = src_size as i32;
    for u in 0..line_size {
        let d_center = f64::from(u) / scale_d;
        // get the significant edge points affecting the pixel
        let mut i_left = double_to_int((d_center - width_d).floor()).max(0);
        let mut i_right =
            double_to_int((d_center + width_d).ceil()).min(src_size_i.wrapping_sub(1));
        let mut d_total_weight = 0.0;

        // Cut edge points to fit in filter window in case of spill-off. (C
        // compares with `(int)src_size - 1 / 2`, and 1 / 2 is 0.)
        if i_right.wrapping_sub(i_left).wrapping_add(1) > windows_size {
            if i_left < src_size_i {
                i_left += 1;
            } else {
                i_right -= 1;
            }
        }

        let u = u as usize;
        res.contrib_row[u] = ContributionType {
            left: i_left,
            right: i_right,
        };

        let base = u * res.window_size;
        for i_src in i_left..=i_right {
            let w = scale_f_d * p_filter(scale_f_d * (d_center - dbl(i_src)), support);
            res.weights[base + (i_src - i_left) as usize] = w;
            d_total_weight += w;
        }

        if d_total_weight < 0.0 {
            return None;
        }

        if d_total_weight > 0.0 {
            for i_src in i_left..=i_right {
                res.weights[base + (i_src - i_left) as usize] /= d_total_weight;
            }
        }
    }
    Some(res)
}

/// `_gdScaleOneAxis`: one line (a row for horizontal, a column for vertical).
#[allow(clippy::cast_sign_loss)]
fn gd_scale_one_axis(
    p_src: &GdImage,
    dst: &mut GdImage,
    dst_len: u32,
    row: u32,
    contrib: &LineContribType,
    axis: GdAxis,
) {
    let row = row as usize;
    for ndx in 0..dst_len as usize {
        let mut r = 0.0f64;
        let mut g = 0.0f64;
        let mut b = 0.0f64;
        let mut a = 0.0f64;
        let ContributionType { left, right } = contrib.contrib_row[ndx];
        let weights = &contrib.weights[ndx * contrib.window_size..];

        // Accumulate each channel
        for i in left..=right {
            let w = weights[(i - left) as usize];
            let srcpx = if axis == GdAxis::Horizontal {
                p_src.tpixels[row][i as usize]
            } else {
                p_src.tpixels[i as usize][row]
            };

            r += w * dbl(gd_true_color_get_red(srcpx));
            g += w * dbl(gd_true_color_get_green(srcpx));
            b += w * dbl(gd_true_color_get_blue(srcpx));
            a += w * dbl(gd_true_color_get_alpha(srcpx));
        }

        let px = gd_true_color_alpha(
            i32::from(uchar_clamp(r, 0xFF)),
            i32::from(uchar_clamp(g, 0xFF)),
            i32::from(uchar_clamp(b, 0xFF)),
            i32::from(uchar_clamp(a, 0x7F)), // alpha is 0..127
        );
        if axis == GdAxis::Horizontal {
            dst.tpixels[row][ndx] = px;
        } else {
            dst.tpixels[ndx][row] = px;
        }
    }
}

/// `FilterInfo`: a kernel and its support.
#[derive(Clone, Copy)]
struct FilterInfo {
    function: Option<InterpolationMethod>,
    support: f64,
}

/// `_gdScalePass`
fn gd_scale_pass(
    p_src: &GdImage,
    src_len: u32,
    p_dst: &mut GdImage,
    dst_len: u32,
    num_lines: u32,
    axis: GdAxis,
    filter: &FilterInfo,
) -> bool {
    // Same dim, just copy it. (C asserts; the callers never pass equal sizes.)
    debug_assert_ne!(dst_len, src_len);

    // C calls the table's function pointer unchecked; no caller reaches an
    // entry without one.
    let Some(function) = filter.function else {
        return false;
    };
    let Some(contrib) = gd_contributions_calc(
        dst_len,
        src_len,
        f64::from(dst_len) / f64::from(src_len),
        filter.support,
        function,
    ) else {
        return false;
    };

    // Scale each line
    for line_ndx in 0..num_lines {
        gd_scale_one_axis(p_src, p_dst, dst_len, line_ndx, &contrib, axis);
    }
    true
}

const fn fi(function: InterpolationMethod, support: f64) -> FilterInfo {
    FilterInfo {
        function: Some(function),
        support,
    }
}

const NO_FILTER: FilterInfo = FilterInfo {
    function: None,
    support: 0.0,
};

/// The kernel and support per interpolation method id.
#[allow(clippy::cast_sign_loss)]
static FILTERS: [FilterInfo; GD_METHOD_COUNT as usize + 1] = [
    fi(filter_box, 0.0),
    fi(filter_bell, 1.5),
    fi(filter_bessel, 0.0),
    NO_FILTER, // NA bilenear/bilinear fixed
    NO_FILTER, // NA bicubic
    NO_FILTER, // NA bicubic fixed
    fi(filter_blackman, 1.0),
    fi(filter_box, 0.5),
    fi(filter_bspline, 1.5),
    fi(filter_catmullrom, 2.0),
    fi(filter_gaussian, 1.25),
    fi(filter_generalized_cubic, 0.5),
    fi(filter_hermite, 1.0),
    fi(filter_hamming, 1.0),
    fi(filter_hanning, 1.0),
    fi(filter_mitchell, 2.0),
    NO_FILTER, // NA Nearest
    fi(filter_power, 0.0),
    fi(filter_quadratic, 1.5),
    fi(filter_sinc, 1.0),
    fi(filter_triangle, 1.0),
    FilterInfo {
        function: None,
        support: 1.0,
    }, // NA weighted4
    fi(filter_linear, 1.0),
    fi(filter_lanczos3, 3.0),
    fi(filter_lanczos8, 8.0),
    fi(filter_blackman_bessel, 3.2383),
    fi(filter_blackman_sinc, 4.0),
    fi(filter_quadratic_bspline, 1.5),
    fi(filter_cubic_spline, 0.0),
    fi(filter_cosine, 0.0),
    fi(filter_welsh, 0.0),
];

/// `_get_filterinfo_for_id`
fn get_filterinfo_for_id(id: GdInterpolationMethod) -> &'static FilterInfo {
    let id = if id >= GD_METHOD_COUNT {
        GD_DEFAULT
    } else {
        id
    };
    &FILTERS[usize::try_from(id).unwrap_or(0)]
}

/// `gdImageScaleTwoPass`
#[allow(clippy::cast_sign_loss, clippy::cast_possible_wrap)]
fn gd_image_scale_two_pass(
    src: &mut GdImage,
    new_width: u32,
    new_height: u32,
) -> Option<Box<GdImage>> {
    let src_width = src.sx as u32;
    let src_height = src.sy as u32;
    let filter = get_filterinfo_for_id(src.interpolation_id);

    // First, handle the trivial case.
    if src_width == new_width && src_height == new_height {
        return gd_image_clone(src);
    }

    // Convert to truecolor if it isn't; this code requires it.
    if src.true_color == 0 {
        let _ = gd_image_palette_to_true_color(src);
        // C goes on with a palette image when the conversion fails, and
        // reads its missing truecolor rows; fail instead.
        if src.true_color == 0 {
            return None;
        }
    }

    // Scale horizontally unless sizes are the same.
    let tmp_im = if src_width == new_width {
        None
    } else {
        let mut tmp = gd_image_create_true_color(new_width as i32, src_height as i32)?;
        gd_image_set_interpolation_method(&mut tmp, src.interpolation_id);

        if !gd_scale_pass(
            src,
            src_width,
            &mut tmp,
            new_width,
            src_height,
            GdAxis::Horizontal,
            filter,
        ) {
            return None;
        }
        Some(tmp)
    };

    // If vertical sizes match, we're done. (tmp_im is the scaled copy: equal
    // widths and heights returned above.)
    if src_height == new_height {
        return tmp_im;
    }

    // Otherwise, we need to scale vertically.
    let mut dst = gd_image_create_true_color(new_width as i32, new_height as i32)?;
    gd_image_set_interpolation_method(&mut dst, src.interpolation_id);
    let tmp_ref: &GdImage = tmp_im.as_deref().unwrap_or(src);
    if !gd_scale_pass(
        tmp_ref,
        src_height,
        &mut dst,
        new_height,
        new_width,
        GdAxis::Vertical,
        filter,
    ) {
        return None;
    }

    Some(dst)
}

// ---------------------------------------------------------------------------
// Nearest neighbour, bilinear and bicubic scaling
// ---------------------------------------------------------------------------

/// `gdImageScaleNearestNeighbour`
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn gd_image_scale_nearest_neighbour(im: &GdImage, width: u32, height: u32) -> Option<Box<GdImage>> {
    let new_width = u64::from(width.max(1));
    let new_height = u64::from(height.max(1));
    let dx = dbl(im.sx) / new_width as f64;
    let dy = dbl(im.sy) / new_height as f64;

    // C passes the unsigned long sizes to gdImageCreateTrueColor's ints.
    let mut dst_img = gd_image_create_true_color(new_width as i32, new_height as i32)?;

    for i in 0..new_height as u32 {
        let m = gd_clamp_int(double_to_int(f64::from(i) * dy), 0, im.sy - 1) as usize;
        let dst_row = &mut dst_img.tpixels[i as usize];
        if im.true_color != 0 {
            let src_row = &im.tpixels[m];
            for j in 0..new_width as u32 {
                let n = gd_clamp_int(double_to_int(f64::from(j) * dx), 0, im.sx - 1) as usize;
                dst_row[j as usize] = src_row[n];
            }
        } else {
            for j in 0..new_width as u32 {
                let n = gd_clamp_int(double_to_int(f64::from(j) * dx), 0, im.sx - 1) as usize;
                dst_row[j as usize] = color_index_2_rgba(im, i32::from(im.pixels[m][n]));
            }
        }
    }
    Some(dst_img)
}

/// The bilinear blend of four truecolor pixels, as `gdImageScaleBilinear*`
/// computes it.
fn bilinear_blend(w: [f64; 4], p: [i32; 4]) -> i32 {
    let ch = |get: fn(i32) -> i32, max: u8| {
        uchar_clamp(
            w[0] * dbl(get(p[0]))
                + w[1] * dbl(get(p[1]))
                + w[2] * dbl(get(p[2]))
                + w[3] * dbl(get(p[3])),
            max,
        )
    };
    let red = ch(gd_true_color_get_red, 0xFF);
    let green = ch(gd_true_color_get_green, 0xFF);
    let blue = ch(gd_true_color_get_blue, 0xFF);
    let alpha = ch(gd_true_color_get_alpha, 0x7F);
    gd_true_color_alpha(
        i32::from(red),
        i32::from(green),
        i32::from(blue),
        i32::from(alpha),
    )
}

/// The four bilinear weights for fractions `f_f` (y) and `f_g` (x).
fn bilinear_weights(f_f: f64, f_g: f64) -> [f64; 4] {
    [
        (1.0 - f_f) * (1.0 - f_g),
        (1.0 - f_f) * f_g,
        f_f * (1.0 - f_g),
        f_f * f_g,
    ]
}

/// `gdImageScaleBilinearPalette`
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn gd_image_scale_bilinear_palette(
    im: &GdImage,
    new_width: u32,
    new_height: u32,
) -> Option<Box<GdImage>> {
    let width = i64::from(new_width.max(1));
    let height = i64::from(new_height.max(1));
    let dx = dbl(im.sx) / width as f64;
    let dy = dbl(im.sy) / height as f64;
    let transparent = im.transparent;

    let mut new_img = gd_image_create_true_color(new_width as i32, new_height as i32)?;

    if transparent < 0 {
        // uninitialized
        new_img.transparent = -1;
    } else {
        new_img.transparent = color_index_2_rgba(im, transparent);
    }

    for i in 0..height {
        let src_y = i as f64 * dy;
        let m = gd_clamp_int(double_to_int(src_y), 0, im.sy - 1);
        let dst_row = &mut new_img.tpixels[i as usize];

        for (j, dst_px) in (0..width).zip(dst_row.iter_mut()) {
            // Update bitmap
            let src_x = j as f64 * dx;
            let n = gd_clamp_int(double_to_int(src_x), 0, im.sx - 1);
            let f_f = src_y - dbl(m);
            let f_g = src_x - dbl(n);
            let w = bilinear_weights(f_f, f_g);

            // 0 for bgColor; (n,m) is supposed to be valid anyway
            let pixel1 = get_pixel_overflow_palette(im, n, m, 0);
            let pixel2 = get_pixel_overflow_palette(im, n + 1, m, pixel1);
            let pixel3 = get_pixel_overflow_palette(im, n, m + 1, pixel1);
            let pixel4 = get_pixel_overflow_palette(im, n + 1, m + 1, pixel1);

            *dst_px = bilinear_blend(w, [pixel1, pixel2, pixel3, pixel4]);
        }
    }
    Some(new_img)
}

/// `gdImageScaleBilinearTC`
#[allow(
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn gd_image_scale_bilinear_tc(
    im: &GdImage,
    new_width: u32,
    new_height: u32,
) -> Option<Box<GdImage>> {
    let dst_w = i64::from(new_width.max(1));
    let dst_h = i64::from(new_height.max(1));
    let dx = dbl(im.sx) / dst_w as f64;
    let dy = dbl(im.sy) / dst_h as f64;

    let mut new_img = gd_image_create_true_color(new_width as i32, new_height as i32)?;

    for i in 0..dst_h {
        let dst_row = &mut new_img.tpixels[i as usize];
        for (j, dst_px) in (0..dst_w).zip(dst_row.iter_mut()) {
            // Update bitmap
            let src_y = i as f64 * dy;
            let src_x = j as f64 * dx;
            let m = gd_clamp_int(double_to_int(src_y), 0, im.sy - 1);
            let n = gd_clamp_int(double_to_int(src_x), 0, im.sx - 1);
            let f_f = src_y - dbl(m);
            let f_g = src_x - dbl(n);
            let w = bilinear_weights(f_f, f_g);

            // 0 for bgColor; (n,m) is supposed to be valid anyway
            let pixel1 = get_pixel_overflow_tc(im, n, m, 0);
            let pixel2 = get_pixel_overflow_tc(im, n + 1, m, pixel1);
            let pixel3 = get_pixel_overflow_tc(im, n, m + 1, pixel1);
            let pixel4 = get_pixel_overflow_tc(im, n + 1, m + 1, pixel1);

            *dst_px = bilinear_blend(w, [pixel1, pixel2, pixel3, pixel4]);
        }
    }
    Some(new_img)
}

/// `gdImageScaleBilinear`
fn gd_image_scale_bilinear(im: &GdImage, new_width: u32, new_height: u32) -> Option<Box<GdImage>> {
    if im.true_color != 0 {
        gd_image_scale_bilinear_tc(im, new_width, new_height)
    } else {
        gd_image_scale_bilinear_palette(im, new_width, new_height)
    }
}

/// `gdImageScaleBicubicFixed` (floating point despite its name). Converts a
/// palette `src` to truecolor first, as C does.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn gd_image_scale_bicubic_fixed(
    src: &mut GdImage,
    width: u32,
    height: u32,
) -> Option<Box<GdImage>> {
    let new_width = i64::from(width.max(1));
    let new_height = i64::from(height.max(1));
    let src_w = src.sx;
    let src_h = src.sy;
    let dx = dbl(src_w) / new_width as f64;
    let dy = dbl(src_h) / new_height as f64;
    let gamma = 1.04;

    // impact perf a bit, but not that much. Implementation for palette
    // images can be done at a later point.
    if src.true_color == 0 {
        let _ = gd_image_palette_to_true_color(src);
        // C reads the missing truecolor rows when the conversion fails.
        if src.true_color == 0 {
            return None;
        }
    }

    // C passes the long sizes to gdImageCreateTrueColor's ints.
    let mut dst = gd_image_create_true_color(new_width as i32, new_height as i32)?;

    dst.save_alpha_flag = 1;

    for i in 0..new_height {
        let src_y = i as f64 * dy;
        let m = gd_clamp_int(double_to_int(src_y), 0, src_h - 1);
        let f_f = src_y - dbl(m);
        let dst_row = &mut dst.tpixels[i as usize];

        for (j, dst_px) in (0..new_width).zip(dst_row.iter_mut()) {
            let src_x = j as f64 * dx;
            let n = gd_clamp_int(double_to_int(src_x), 0, src_w - 1);
            let f_g = src_x - dbl(n);
            let mut red_acc = 0.0f64;
            let mut green_acc = 0.0f64;
            let mut blue_acc = 0.0f64;
            let mut alpha_acc = 0.0f64;

            for k in -1i32..3 {
                let src_y_sample = gd_clamp_int(m + k, 0, src_h - 1) as usize;
                let weight_y = filter_cubic_spline(dbl(k) - f_f, 0.0);

                for l in -1i32..3 {
                    let src_x_sample = gd_clamp_int(n + l, 0, src_w - 1) as usize;
                    let weight = weight_y * filter_cubic_spline(dbl(l) - f_g, 0.0);
                    let c = src.tpixels[src_y_sample][src_x_sample];

                    red_acc += weight * dbl(gd_true_color_get_red(c));
                    green_acc += weight * dbl(gd_true_color_get_green(c));
                    blue_acc += weight * dbl(gd_true_color_get_blue(c));
                    alpha_acc += weight * dbl(gd_true_color_get_alpha(c));
                }
            }

            let red = uchar_clamp(red_acc * gamma, 0xFF);
            let green = uchar_clamp(green_acc * gamma, 0xFF);
            let blue = uchar_clamp(blue_acc * gamma, 0xFF);
            let alpha = uchar_clamp(alpha_acc * gamma, 0x7F);

            *dst_px = gd_true_color_alpha(
                i32::from(red),
                i32::from(green),
                i32::from(blue),
                i32::from(alpha),
            );
        }
    }
    Some(dst)
}

/// `gdImageScale`: a new image of `new_width` x `new_height` scaled with the
/// image's interpolation method. `GD_WEIGHTED4` is not supported (None).
///
/// Bicubic and the generic filters convert a palette `src` to truecolor in
/// place, as C does.
#[allow(clippy::cast_possible_wrap)]
pub(crate) fn gd_image_scale(
    src: &mut GdImage,
    new_width: u32,
    new_height: u32,
) -> Option<Box<GdImage>> {
    // (uintmax_t)src->interpolation_id >= GD_METHOD_COUNT
    if src.interpolation_id < 0 || src.interpolation_id >= GD_METHOD_COUNT {
        return None;
    }

    if new_width == 0 || new_height == 0 {
        return None;
    }
    if new_width as i32 == src.sx && new_height as i32 == src.sy {
        return gd_image_clone(src);
    }
    match src.interpolation_id {
        // Special cases, optimized implementations
        GD_NEAREST_NEIGHBOUR => gd_image_scale_nearest_neighbour(src, new_width, new_height),

        GD_BILINEAR_FIXED | GD_LINEAR => gd_image_scale_bilinear(src, new_width, new_height),

        GD_BICUBIC_FIXED | GD_BICUBIC => gd_image_scale_bicubic_fixed(src, new_width, new_height),

        // generic
        _ => {
            if src.interpolation.is_none() {
                return None;
            }
            gd_image_scale_two_pass(src, new_width, new_height)
        }
    }
}

// ---------------------------------------------------------------------------
// Rotation
// ---------------------------------------------------------------------------

/// `gdRotatedImageSize`: the bounding box of `src` rotated by `angle` degrees.
fn gd_rotated_image_size(src: &GdImage, angle: f32, bbox: &mut GdRect) -> bool {
    let mut m = [0.0f64; 6];

    gd_affine_rotate(&mut m, f64::from(angle));
    let src_area = GdRect {
        x: 0,
        y: 0,
        width: src.sx,
        height: src.sy,
    };
    gd_transform_affine_bounding_box(&src_area, &m, bbox)
}

/// The rotation set-up both rotate helpers share: the angle's cosine and
/// sine, the source centre, and the destination size. C leaves the bounding
/// box uninitialised when `gdRotatedImageSize` fails (a non-finite angle);
/// here it is then empty, so creating the destination fails.
#[allow(clippy::cast_sign_loss)]
fn rotation_setup(src: &GdImage, degrees: f32) -> (f64, f64, f64, f64, u32, u32) {
    let angle = (f64::from(-degrees) / 180.0) * PI;
    let h = dbl(src.sy / 2);
    let w = dbl(src.sx / 2);
    let cos_angle = (-angle).cos();
    let sin_angle = (-angle).sin();
    let mut bbox = GdRect::default();

    // C ignores the result.
    let _ = gd_rotated_image_size(src, degrees, &mut bbox);
    (
        cos_angle,
        sin_angle,
        h,
        w,
        bbox.width as u32,
        bbox.height as u32,
    )
}

/// `gdImageRotateNearestNeighbour` (`src` is truecolor)
#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
fn gd_image_rotate_nearest_neighbour(
    src: &GdImage,
    degrees: f32,
    bg_color: i32,
) -> Option<Box<GdImage>> {
    let src_w = src.sx;
    let src_h = src.sy;
    let (cos_angle, sin_angle, h, w, new_width, new_height) = rotation_setup(src, degrees);

    let mut dst = gd_image_create_true_color(new_width as i32, new_height as i32)?;
    dst.save_alpha_flag = 1;
    for i in 0..new_height {
        let dst_row = &mut dst.tpixels[i as usize];
        for (j, dst_px) in (0..new_width).zip(dst_row.iter_mut()) {
            let dst_y = dbl((i as i32).wrapping_sub(new_height as i32 / 2));
            let dst_x = dbl((j as i32).wrapping_sub(new_width as i32 / 2));
            let src_y = dst_x * sin_angle + dst_y * cos_angle + h;
            let src_x = dst_x * cos_angle - dst_y * sin_angle + w;
            let m = double_to_long((src_y + 0.5).floor());
            let n = double_to_long((src_x + 0.5).floor());

            *dst_px = if m > 0 && m < i64::from(src_h - 1) && n > 0 && n < i64::from(src_w - 1) {
                src.tpixels[m as usize][n as usize]
            } else {
                bg_color
            };
        }
    }
    Some(dst)
}

/// `gdImageRotateGeneric` (`src` is truecolor)
#[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
fn gd_image_rotate_generic(src: &GdImage, degrees: f32, bg_color: i32) -> Option<Box<GdImage>> {
    let src_w = src.sx;
    let src_h = src.sy;

    if bg_color < 0 {
        return None;
    }

    let (cos_angle, sin_angle, h, w, new_width, new_height) = rotation_setup(src, degrees);

    let mut dst = gd_image_create_true_color(new_width as i32, new_height as i32)?;
    dst.save_alpha_flag = 1;

    for i in 0..new_height {
        let dst_row = &mut dst.tpixels[i as usize];
        for (j, dst_px) in (0..new_width).zip(dst_row.iter_mut()) {
            let dst_y = dbl((i as i32).wrapping_sub(new_height as i32 / 2));
            let dst_x = dbl((j as i32).wrapping_sub(new_width as i32 / 2));
            let src_y = dst_x * sin_angle + dst_y * cos_angle + h;
            let src_x = dst_x * cos_angle - dst_y * sin_angle + w;
            let m = double_to_long(src_y.floor());
            let n = double_to_long(src_x.floor());

            *dst_px = if m < -1 || n < -1 || m >= i64::from(src_h) || n >= i64::from(src_w) {
                bg_color
            } else {
                get_pixel_interpolated(src, src_x, src_y, bg_color)
            };
        }
    }
    Some(dst)
}

/// `gdImageRotateInterpolated`: a new truecolor image, `src` rotated
/// counterclockwise by `angle` degrees with the image's interpolation
/// method; uncovered areas get `bgcolor`.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
pub(crate) fn gd_image_rotate_interpolated(
    src: &GdImage,
    angle: f32,
    mut bgcolor: i32,
) -> Option<Box<GdImage>> {
    // round to two decimals and keep the 100x multiplication to use it in the
    // common square angles case later. Keep the two decimal precisions so
    // smaller rotation steps can be done, useful for slow animations, f.e.
    // C: fmod((int)floorf(angle * 100), 360 * 100), assigned to an int (the
    // remainder is within +/-36000, so the final cast is exact).
    let angle_rounded =
        (f64::from(double_to_int(f64::from((angle * 100.0).floor()))) % 36000.0) as i32;
    if bgcolor < 0 {
        return None;
    }

    let src_cloned = if src.true_color == 0 {
        if bgcolor < GD_MAX_COLORS as i32 {
            let c = bgcolor as usize;
            bgcolor = gd_true_color_alpha(src.red[c], src.green[c], src.blue[c], src.alpha[c]);
        }
        // C goes on with a NULL clone, and crashes; fail instead.
        let mut tc = gd_image_clone(src)?;
        let _ = gd_image_palette_to_true_color(&mut tc);
        Some(tc)
    } else {
        None
    };

    // 0 && 90 degrees multiple rotation, 0 rotation simply clones the return
    // image and convert it to truecolor, as we must return truecolor image.
    match angle_rounded {
        0 => {
            return match src_cloned {
                Some(tc) => Some(tc),
                None => gd_image_clone(src),
            };
        }
        -27000 | 9000 => return super::gd_rotate::gd_image_rotate90(src, false),
        -18000 | 18000 => return super::gd_rotate::gd_image_rotate180(src, false),
        -9000 | 27000 => return super::gd_rotate::gd_image_rotate270(src, false),
        _ => {}
    }

    if src.interpolation_id < 1 || src.interpolation_id > GD_METHOD_COUNT {
        return None;
    }

    let src_tc: &GdImage = src_cloned.as_deref().unwrap_or(src);
    // C would read truecolor rows the failed conversion never made.
    if src_tc.true_color == 0 {
        return None;
    }
    match src.interpolation_id {
        GD_NEAREST_NEIGHBOUR => gd_image_rotate_nearest_neighbour(src_tc, angle, bgcolor),
        // GD_BILINEAR_FIXED, GD_BICUBIC_FIXED and the rest
        _ => gd_image_rotate_generic(src_tc, angle, bgcolor),
    }
}

// ---------------------------------------------------------------------------
// Affine transformation
// ---------------------------------------------------------------------------

/// `gdImageClipRectangle`: clips `r` to the image's clipping rectangle.
fn gd_image_clip_rectangle(im: &GdImage, r: &mut GdRect) {
    let (c1x, c1y, c2x, c2y) = (im.cx1, im.cy1, im.cx2, im.cy2);
    let x1 = r.x.wrapping_add(r.width).wrapping_sub(1);
    let y1 = r.y.wrapping_add(r.height).wrapping_sub(1);
    r.x = clamp_c(r.x, c1x, c2x);
    r.y = clamp_c(r.y, c1y, c2y);
    r.width = clamp_c(x1, c1x, c2x) - r.x + 1;
    r.height = clamp_c(y1, c1y, c2y) - r.y + 1;
}

/// `gdTransformAffineGetImage`: a new truecolor image holding the whole of
/// `src_area` (all of `src` when None) transformed by `affine`; uncovered
/// pixels are transparent. Converts a palette `src` to truecolor in place,
/// as C does. None is C's `GD_FALSE`.
pub(crate) fn gd_transform_affine_get_image(
    src: &mut GdImage,
    src_area: Option<&GdRect>,
    affine: &[f64; 6],
) -> Option<Box<GdImage>> {
    let mut m = [0.0f64; 6];
    let mut bbox = GdRect::default();
    // gdTransformAffineCopy clips the area in place; C hands it the caller's
    // rectangle, whose later value nothing reads.
    let mut area = match src_area {
        Some(r) => *r,
        None => GdRect {
            x: 0,
            y: 0,
            width: src.sx,
            height: src.sy,
        },
    };

    if !gd_transform_affine_bounding_box(&area, affine, &mut bbox) {
        return None;
    }

    let mut dst = gd_image_create_true_color(bbox.width, bbox.height)?;
    dst.save_alpha_flag = 1;
    gd_image_alpha_blending(&mut dst, 0);
    // The API has no background-color parameter, so uncovered output starts
    // transparent.
    gd_image_filled_rectangle(
        &mut dst,
        0,
        0,
        bbox.width - 1,
        bbox.height - 1,
        gd_true_color_alpha(0, 0, 0, GD_ALPHA_TRANSPARENT),
    );

    if src.true_color == 0 {
        let _ = gd_image_palette_to_true_color(src);
    }

    // Translate to dst origin (0,0)
    gd_affine_translate(
        &mut m,
        dbl(bbox.x.wrapping_neg()),
        dbl(bbox.y.wrapping_neg()),
    );
    let translate = m;
    gd_affine_concat(&mut m, affine, &translate);

    if gd_transform_affine_copy(&mut dst, 0, 0, src, &mut area, &m) {
        Some(dst)
    } else {
        None
    }
}

/// `getPixelRgbInterpolated`: the palette index of a truecolor value, added to
/// the palette when missing; -1 when the palette is full.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn get_pixel_rgb_interpolated(im: &mut GdImage, tcolor: i32) -> i32 {
    let b = i32::from(tcolor as u8);
    let g = i32::from((tcolor >> 8) as u8);
    let r = i32::from((tcolor >> 16) as u8);
    let a = i32::from((tcolor >> 24) as u8);

    for i in 0..usize::try_from(im.colors_total).unwrap_or(0) {
        if im.red[i] == r && im.green[i] == g && im.blue[i] == b && im.alpha[i] == a {
            return i as i32;
        }
    }

    let ct = im.colors_total;
    if ct == GD_MAX_COLORS as i32 {
        return -1;
    }

    im.colors_total += 1;
    let c = ct as usize;
    im.red[c] = r;
    im.green[c] = g;
    im.blue[c] = b;
    im.alpha[c] = a;
    im.open[c] = 0;

    ct
}

const GD_AFFINE_KERNEL_SUPPORT: f64 = 2.0;

/// `gdAffineSampleContext`
struct GdAffineSampleContext<'a> {
    src: &'a GdImage,
    clip: &'a GdRect,
    bg_color: i32,
}

/// `gdAffineSampleIntersectsRegion`: whether (x, y) is within the kernel's
/// reach of `region`.
fn gd_affine_sample_intersects_region(x: f64, y: f64, region: &GdRect) -> bool {
    let left = dbl(region.x) - GD_AFFINE_KERNEL_SUPPORT;
    let top = dbl(region.y) - GD_AFFINE_KERNEL_SUPPORT;
    let right = dbl(region.x.wrapping_add(region.width).wrapping_sub(1)) + GD_AFFINE_KERNEL_SUPPORT;
    let bottom =
        dbl(region.y.wrapping_add(region.height).wrapping_sub(1)) + GD_AFFINE_KERNEL_SUPPORT;

    x >= left && x <= right && y >= top && y <= bottom
}

/// `gdAffineSample`: the interpolated source colour at (x, y), or None when
/// it lies outside the region or is fully transparent.
fn gd_affine_sample(ctx: &GdAffineSampleContext<'_>, x: f64, y: f64) -> Option<i32> {
    if !gd_affine_sample_intersects_region(x, y, ctx.clip) {
        return None;
    }

    let c = get_pixel_interpolated_clipped(ctx.src, x, y, ctx.bg_color, Some(ctx.clip));
    if gd_true_color_get_alpha(c) == GD_ALPHA_TRANSPARENT {
        return None;
    }

    Some(c)
}

/// `gdTransformAffineCopy`: draws `src_region` of `src` (clipped in place to
/// src's clipping rectangle), transformed by `affine`, into `dst` at
/// (`dst_x`, `dst_y`). `src`'s clipping rectangle is narrowed to the region
/// while sampling and restored afterwards.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn gd_transform_affine_copy(
    dst: &mut GdImage,
    dst_x: i32,
    dst_y: i32,
    src: &mut GdImage,
    src_region: &mut GdRect,
    affine: &[f64; 6],
) -> bool {
    let mut backclip = false;
    let mut inv = [0.0f64; 6];
    let mut src_pt = GdPointF { x: 0.0, y: 0.0 };
    let mut bbox = GdRect::default();
    let transparent = gd_true_color_alpha(0, 0, 0, GD_ALPHA_TRANSPARENT);

    gd_image_clip_rectangle(src, src_region);

    let backup = (src.cx1, src.cy1, src.cx2, src.cy2);
    if src_region.x > 0
        || src_region.y > 0
        || src_region.width < src.sx
        || src_region.height < src.sy
    {
        backclip = true;

        gd_image_set_clip(
            src,
            src_region.x,
            src_region.y,
            src_region.x.wrapping_add(src_region.width).wrapping_sub(1),
            src_region.y.wrapping_add(src_region.height).wrapping_sub(1),
        );
    }
    let restore = |src: &mut GdImage| {
        if backclip {
            gd_image_set_clip(src, backup.0, backup.1, backup.2, backup.3);
        }
    };

    if !gd_transform_affine_bounding_box(src_region, affine, &mut bbox) {
        restore(src);
        return false;
    }

    let end_x = bbox.width.wrapping_add(bbox.x.wrapping_abs());
    let end_y = bbox.height.wrapping_add(bbox.y.wrapping_abs());

    // Get inverse affine to let us work with destination -> source
    if !gd_affine_invert(&mut inv, affine) {
        restore(src);
        return false;
    }

    let src_offset_x = dbl(src_region.x);
    let src_offset_y = dbl(src_region.y);
    {
        let sample_ctx = GdAffineSampleContext {
            src,
            clip: src_region,
            bg_color: transparent,
        };

        if dst.alpha_blending_flag != 0 {
            for y in bbox.y..=end_y {
                let pt_y = dbl(y) + 0.5;
                for x in bbox.x..=end_x {
                    let pt = GdPointF {
                        x: dbl(x) + 0.5,
                        y: pt_y,
                    };
                    gd_affine_apply_to_point_f(&mut src_pt, &pt, &inv);
                    let sample_x = src_offset_x + src_pt.x;
                    let sample_y = src_offset_y + src_pt.y;
                    let Some(c) = gd_affine_sample(&sample_ctx, sample_x, sample_y) else {
                        continue;
                    };
                    gd_image_set_pixel(dst, dst_x.wrapping_add(x), dst_y.wrapping_add(y), c);
                }
            }
        } else {
            for y in bbox.y..=end_y {
                let pt_y = dbl(y) + 0.5;
                let row = dst_y.wrapping_add(y);
                if row < 0 || row > dst.sy - 1 {
                    continue;
                }
                let row = row as usize;

                for x in bbox.x..=end_x {
                    let pt = GdPointF {
                        x: dbl(x) + 0.5,
                        y: pt_y,
                    };
                    gd_affine_apply_to_point_f(&mut src_pt, &pt, &inv);

                    let col = dst_x.wrapping_add(x);
                    if col < 0 || col > dst.sx - 1 {
                        break;
                    }
                    let col = col as usize;
                    let sample_x = src_offset_x + src_pt.x;
                    let sample_y = src_offset_y + src_pt.y;

                    let Some(c) = gd_affine_sample(&sample_ctx, sample_x, sample_y) else {
                        continue;
                    };
                    if dst.true_color != 0 {
                        dst.tpixels[row][col] = c;
                    } else {
                        let pc = get_pixel_rgb_interpolated(dst, c);
                        if pc >= 0 {
                            dst.pixels[row][col] = pc as u8;
                        }
                    }
                }
            }
        }
    }

    // Restore clip if required
    restore(src);

    true
}

/// `gdTransformAffineBoundingBox`: the bounding box of the `src` rectangle
/// (from the origin, `src.width` x `src.height`) under `affine`. False, with
/// `bbox` untouched, when the box is not finite or does not fit in ints.
#[allow(clippy::cast_possible_truncation)]
pub(crate) fn gd_transform_affine_bounding_box(
    src: &GdRect,
    affine: &[f64; 6],
    bbox: &mut GdRect,
) -> bool {
    let mut extent = [
        GdPointF { x: 0.0, y: 0.0 },
        GdPointF {
            x: dbl(src.width),
            y: 0.0,
        },
        GdPointF {
            x: dbl(src.width),
            y: dbl(src.height),
        },
        GdPointF {
            x: 0.0,
            y: dbl(src.height),
        },
    ];

    for e in &mut extent {
        let point = GdPointF { x: e.x, y: e.y };
        if !gd_affine_apply_to_point_f(e, &point, affine) {
            return false;
        }
    }
    let mut min = GdPointF {
        x: extent[0].x,
        y: extent[0].y,
    };
    let mut max = GdPointF {
        x: extent[0].x,
        y: extent[0].y,
    };

    for e in &extent[1..] {
        if min.x > e.x {
            min.x = e.x;
        }
        if min.y > e.y {
            min.y = e.y;
        }
        if max.x < e.x {
            max.x = e.x;
        }
        if max.y < e.y {
            max.y = e.y;
        }
    }
    let bbox_x_d = min.x.floor();
    let bbox_y_d = min.y.floor();
    let bbox_width_d = max.x.ceil() - bbox_x_d;
    let bbox_height_d = max.y.ceil() - bbox_y_d;
    let int_min = f64::from(i32::MIN);
    let int_max = f64::from(i32::MAX);
    if !bbox_x_d.is_finite()
        || !bbox_y_d.is_finite()
        || !bbox_width_d.is_finite()
        || !bbox_height_d.is_finite()
        || bbox_x_d < int_min
        || bbox_x_d > int_max
        || bbox_y_d < int_min
        || bbox_y_d > int_max
        || bbox_width_d < 0.0
        || bbox_width_d > int_max
        || bbox_height_d < 0.0
        || bbox_height_d > int_max
    {
        return false;
    }
    // In range: checked above.
    let bbox_x = bbox_x_d as i32;
    let bbox_y = bbox_y_d as i32;
    let bbox_width = bbox_width_d as i32;
    let bbox_height = bbox_height_d as i32;
    if (bbox_x < 0 && bbox_width > i32::MAX + bbox_x)
        || (bbox_x > 0 && bbox_width > i32::MAX - bbox_x)
        || (bbox_y < 0 && bbox_height > i32::MAX + bbox_y)
        || (bbox_y > 0 && bbox_height > i32::MAX - bbox_y)
    {
        return false;
    }
    bbox.x = bbox_x;
    bbox.y = bbox_y;
    bbox.width = bbox_width;
    bbox.height = bbox_height;

    true
}

// ---------------------------------------------------------------------------
// Interpolation method
// ---------------------------------------------------------------------------

/// `gdImageSetInterpolationMethod`: sets the method for later scaling,
/// rotation and affine operations. `GD_DEFAULT` selects `GD_LINEAR`. False for
/// an unknown id.
pub(crate) fn gd_image_set_interpolation_method(
    im: &mut GdImage,
    id: GdInterpolationMethod,
) -> bool {
    // (uintmax_t)id > GD_METHOD_COUNT
    if id < 0 || id > GD_METHOD_COUNT {
        return false;
    }

    let mut id = id;
    let interpolation: Option<InterpolationMethod> = match id {
        GD_NEAREST_NEIGHBOUR | GD_WEIGHTED4 => None,

        // generic versions; GD_BILINEAR_FIXED and GD_BICUBIC_FIXED are kept
        // for BC reasons
        GD_BILINEAR_FIXED | GD_LINEAR => Some(filter_linear),
        GD_BELL => Some(filter_bell),
        GD_BESSEL => Some(filter_bessel),
        // no interpolation as gdImageScale calls a dedicated function
        GD_BICUBIC_FIXED | GD_BICUBIC => None,
        GD_BLACKMAN => Some(filter_blackman),
        GD_BOX => Some(filter_box),
        GD_BSPLINE => Some(filter_bspline),
        GD_CATMULLROM => Some(filter_catmullrom),
        GD_GAUSSIAN => Some(filter_gaussian),
        GD_GENERALIZED_CUBIC => Some(filter_generalized_cubic),
        GD_HERMITE => Some(filter_hermite),
        GD_HAMMING => Some(filter_hamming),
        GD_HANNING => Some(filter_hanning),
        GD_MITCHELL => Some(filter_mitchell),
        GD_POWER => Some(filter_power),
        GD_QUADRATIC => Some(filter_quadratic),
        GD_SINC => Some(filter_sinc),
        GD_TRIANGLE => Some(filter_triangle),
        GD_LANCZOS3 => Some(filter_lanczos3),
        GD_LANCZOS8 => Some(filter_lanczos8),
        GD_BLACKMAN_BESSEL => Some(filter_blackman_bessel),
        GD_BLACKMAN_SINC => Some(filter_blackman_sinc),
        GD_QUADRATIC_BSPLINE => Some(filter_quadratic_bspline),
        GD_CUBIC_SPLINE => Some(filter_cubic_spline),
        GD_COSINE => Some(filter_cosine),
        GD_WELSH => Some(filter_welsh),
        GD_DEFAULT => {
            id = GD_LINEAR;
            Some(filter_linear)
        }
        _ => return false,
    };
    im.interpolation = interpolation;
    im.interpolation_id = id;
    true
}

/// `gdImageGetInterpolationMethod`
pub(crate) fn gd_image_get_interpolation_method(im: &GdImage) -> GdInterpolationMethod {
    im.interpolation_id
}

#[cfg(test)]
mod tests {
    use super::super::gd::gd_image_get_pixel;
    use super::*;

    #[test]
    fn simple_kernels() {
        assert_eq!(filter_linear(0.25, 1.0), 0.75);
        assert_eq!(filter_linear(-1.5, 1.0), 0.0);
        assert_eq!(filter_box(0.0, 0.5), 1.0);
        assert_eq!(filter_box(0.5, 0.5), 0.0);
        assert_eq!(filter_box(-0.5, 0.5), 1.0);
        assert_eq!(filter_triangle(-0.25, 1.0), 0.75);
        assert_eq!(filter_hermite(0.5, 1.0), 0.5);
        assert_eq!(filter_cubic_spline(0.0, 0.0), 2.0 / 3.0);
        assert_eq!(filter_cubic_spline(1.0, 0.0), 1.0 / 6.0);
        assert_eq!(filter_cubic_spline(2.0, 0.0), 0.0);
        assert_eq!(filter_sinc(0.0, 1.0), 1.0);
        assert_eq!(filter_bessel(0.0, 0.0), PI / 4.0);
        assert_eq!(filter_welsh(0.5, 0.0), 0.75);
        assert_eq!(filter_power(0.5, 0.0), 0.75);
        assert_eq!(filter_bell(1.0, 1.5), 0.125);
        assert_eq!(filter_quadratic(0.5, 1.5), 0.5);
        assert_eq!(filter_quadratic_bspline(1.5, 1.5), 0.0);
        assert_eq!(filter_generalized_cubic(0.0, 0.5), 1.0);
        assert_eq!(filter_catmullrom(0.0, 2.0), 1.0);
        assert_eq!(filter_cosine(0.0, 0.0), 1.0);
    }

    #[test]
    fn float_literal_kernels() {
        // The float constants are widened from f32, as C promotes them.
        assert_eq!(
            filter_mitchell(0.0, 2.0),
            f64::from((6.0f32 - 2.0 * (1.0 / 3.0)) / 6.0)
        );
        assert_eq!(
            filter_hamming(0.0, 1.0),
            f64::from(0.92f32) * -3.0 * 0.0 * 0.0 + 1.0
        );
        #[allow(clippy::excessive_precision)]
        let k = 0.797_884_560_802_87_f32;
        assert_eq!(filter_gaussian(0.0, 1.25), f64::from(k));
        assert_eq!(
            filter_blackman(0.0, 1.0),
            f64::from(0.42f32) + 0.5 + f64::from(0.08f32)
        );
        assert_ne!(filter_blackman(0.0, 1.0), 1.0);
    }

    /// Kernel values bit for bit, from the C kernels compiled with gcc -O2
    /// on x86-64 against glibc's libm.
    #[test]
    fn kernels_match_c_bits() {
        let cases: [(InterpolationMethod, f64, f64, u64); 60] = [
            (filter_blackman, 0.3, 1.0, 0x3fe6_0db0_dfad_aa00),
            (filter_bessel, 0.3, 0.0, 0x3fe6_718d_a812_1e22),
            (filter_bessel, 0.3 * 9.0, 0.0, 0x3fa9_e022_c68d_28a0),
            (filter_mitchell, 0.3, 2.0, 0x3fe7_b144_0cfd_f3b6),
            (filter_mitchell, -0.3, 2.0, 0x3fe7_b144_0cfd_f3b6),
            (filter_gaussian, 0.3, 1.25, 0x3fe5_538d_5313_ab10),
            (filter_hamming, 0.3, 1.0, 0x3fe9_a415_f26e_978d),
            (filter_bspline, 0.3, 1.5, 0x3fe2_e2a5_3e02_0c41),
            (filter_lanczos8, 0.3, 8.0, 0x3feb_67b4_c65f_9160),
            (filter_lanczos3, 0.3, 3.0, 0x3feb_04dc_0639_8f6c),
            (filter_cubic_spline, 0.3, 0.0, 0x3fe2_e2a5_3490_b9af),
            (filter_blackman_bessel, 0.3, 3.2383, 0x3fe5_ad0b_e221_0e99),
            (filter_blackman_sinc, 0.3, 4.0, 0x3fea_d97f_c91d_5b49),
            (filter_generalized_cubic, 0.3, 0.5, 0x3fea_1893_74bc_6a7f),
            (filter_catmullrom, 0.3, 2.0, 0x3fea_1893_74bc_6a7f),
            (filter_blackman, -0.7, 1.0, 0x3fb9_f46e_d9c2_7d12),
            (filter_bessel, -0.7, 0.0, 0x3fd9_6bd4_370a_15f5),
            (filter_bessel, -0.7 * 9.0, 0.0, 0x3f64_6d4c_6583_0610),
            (filter_mitchell, -0.7, 2.0, 0x3fd3_c790_ec6a_7efc),
            (filter_mitchell, 0.7, 2.0, 0x3fd3_c790_ec6a_7efc),
            (filter_gaussian, -0.7, 1.25, 0x3fd3_2a45_0d3e_bef9),
            (filter_hamming, -0.7, 1.0, 0x3fd1_d68c_5b22_d0e6),
            (filter_bspline, -0.7, 1.5, 0x3fd6_485c_e2dd_2f1c),
            (filter_lanczos8, -0.7, 8.0, 0x3fd7_3fc5_b913_0efc),
            (filter_lanczos3, -0.7, 3.0, 0x3fd5_7dea_57cb_05ad),
            (filter_cubic_spline, -0.7, 0.0, 0x3fd6_485c_d7b9_00ae),
            (filter_blackman_bessel, -0.7, 3.2383, 0x3fd4_ff26_1b32_05f1),
            (filter_blackman_sinc, -0.7, 4.0, 0x3fd4_c804_1696_8fb0),
            (filter_generalized_cubic, -0.7, 0.5, 0x3fd2_872b_020c_49ba),
            (filter_catmullrom, -0.7, 2.0, 0x3fd2_872b_020c_49ba),
            (filter_blackman, 1.25, 1.0, 0x3fb1_02a4_e603_10ca),
            (filter_bessel, 1.25, 0.0, 0xbf8f_028b_d0e3_c226),
            (filter_bessel, 1.25 * 9.0, 0.0, 0xbf10_9664_b93b_857d),
            (filter_mitchell, 1.25, 2.0, 0xbf97_fff5_6800_0000),
            (filter_mitchell, -1.25, 2.0, 0xbf97_fff5_6800_0000),
            (filter_gaussian, 1.25, 1.25, 0x3fa1_f2f0_5e0d_b137),
            (filter_hamming, 1.25, 1.0, 0x0000_0000_0000_0000),
            (filter_bspline, 1.25, 1.5, 0x3fb2_0000_0900_0000),
            (filter_lanczos8, 1.25, 8.0, 0xbfc6_2232_9d69_3ff8),
            (filter_lanczos3, 1.25, 3.0, 0xbfc1_01ea_e33b_69c6),
            (filter_cubic_spline, 1.25, 0.0, 0x3fb2_0000_0000_0000),
            (filter_blackman_bessel, 1.25, 3.2383, 0xbf80_9678_b0ed_629b),
            (filter_blackman_sinc, 1.25, 4.0, 0xbfbe_c107_5ad0_55d8),
            (filter_generalized_cubic, 1.25, 0.5, 0xbfb2_0000_0000_0000),
            (filter_catmullrom, 1.25, 2.0, 0xbfb2_0000_0000_0000),
            (filter_blackman, 1.7, 1.0, 0x3fe6_0db0_dfad_a9ff),
            (filter_bessel, 1.7, 0.0, 0xbfba_0f68_81f4_5912),
            (filter_bessel, 1.7 * 9.0, 0.0, 0xbf44_3ab4_9e9d_1179),
            (filter_mitchell, 1.7, 2.0, 0xbf93_f7bd_4000_0000),
            (filter_mitchell, -1.7, 2.0, 0xbf93_f7bd_4000_0000),
            (filter_gaussian, 1.7, 1.25, 0x3f64_304d_4b8c_c7ab),
            (filter_hamming, 1.7, 1.0, 0x0000_0000_0000_0000),
            (filter_bspline, 1.7, 1.5, 0x3f72_6e97_9687_2147),
            (filter_lanczos8, 1.7, 8.0, 0xbfc1_fb2a_3a47_9786),
            (filter_lanczos3, 1.7, 3.0, 0xbfb5_4ea2_5ec0_c709),
            (filter_cubic_spline, 1.7, 0.0, 0x3f72_6e97_8d4f_df3e),
            (filter_blackman_bessel, 1.7, 3.2383, 0xbf9f_75d9_cb19_1c1f),
            (filter_blackman_sinc, 1.7, 4.0, 0xbfb2_0caa_420a_8812),
            (filter_generalized_cubic, 1.7, 0.5, 0xbfa0_20c4_9ba5_e380),
            (filter_catmullrom, 1.7, 2.0, 0xbfa0_20c4_9ba5_e380),
        ];
        for (i, &(f, x, support, bits)) in cases.iter().enumerate() {
            let got = f(x, support);
            assert_eq!(got.to_bits(), bits, "case {i}: f({x}, {support}) = {got}");
        }
    }

    #[test]
    fn filter_table() {
        assert_eq!(FILTERS.len(), 31);
        assert!(get_filterinfo_for_id(GD_NEAREST_NEIGHBOUR)
            .function
            .is_none());
        assert_eq!(get_filterinfo_for_id(GD_CATMULLROM).support, 2.0);
        assert_eq!(get_filterinfo_for_id(GD_BLACKMAN_BESSEL).support, 3.2383);
        // GD_WELSH == GD_METHOD_COUNT falls back to GD_DEFAULT's entry.
        assert_eq!(get_filterinfo_for_id(GD_WELSH).support, 0.0);
    }

    #[test]
    fn contributions_normalized() {
        let c = gd_contributions_calc(4, 8, 0.5, 1.0, filter_linear).expect("contrib");
        assert_eq!(c.window_size, 5);
        for (u, row) in c.contrib_row.iter().enumerate() {
            let w = &c.weights[u * c.window_size..];
            let n = usize::try_from(row.right - row.left + 1).expect("window");
            let total: f64 = w[..n].iter().sum();
            assert!((total - 1.0).abs() < 1e-12, "row {u}: {total}");
        }
        // Pixel 0 of a halving: centre 0, window [0, 2].
        assert_eq!((c.contrib_row[0].left, c.contrib_row[0].right), (0, 2));
    }

    #[test]
    fn bounding_box() {
        let mut m = [0.0; 6];
        gd_affine_rotate(&mut m, 90.0);
        let src = GdRect {
            x: 0,
            y: 0,
            width: 10,
            height: 20,
        };
        let mut bbox = GdRect::default();
        assert!(gd_transform_affine_bounding_box(&src, &m, &mut bbox));
        // cos(90 degrees) is 6.1e-17, not 0: the box grows by one pixel each
        // way, which is why rotation special-cases square angles.
        assert_eq!((bbox.x, bbox.y, bbox.width, bbox.height), (-20, 0, 21, 11));

        let inf = [f64::INFINITY, 0.0, 0.0, 1.0, 0.0, 0.0];
        let mut untouched = GdRect {
            x: 7,
            y: 7,
            width: 7,
            height: 7,
        };
        assert!(!gd_transform_affine_bounding_box(
            &src,
            &inf,
            &mut untouched
        ));
        assert_eq!(untouched.x, 7);
    }

    #[test]
    fn clip_rectangle() {
        let im = gd_image_create_true_color(10, 10).expect("image");
        let mut r = GdRect {
            x: -5,
            y: 3,
            width: 30,
            height: 4,
        };
        gd_image_clip_rectangle(&im, &mut r);
        assert_eq!((r.x, r.y, r.width, r.height), (0, 3, 10, 4));
    }

    #[test]
    fn set_interpolation_method() {
        let mut im = gd_image_create_true_color(2, 2).expect("image");
        assert!(gd_image_set_interpolation_method(&mut im, GD_DEFAULT));
        assert_eq!(gd_image_get_interpolation_method(&im), GD_LINEAR);
        assert!(im.interpolation.is_some());
        assert!(gd_image_set_interpolation_method(
            &mut im,
            GD_NEAREST_NEIGHBOUR
        ));
        assert!(im.interpolation.is_none());
        assert!(gd_image_set_interpolation_method(&mut im, GD_WELSH));
        assert!(!gd_image_set_interpolation_method(&mut im, -1));
        assert!(!gd_image_set_interpolation_method(
            &mut im,
            GD_METHOD_COUNT + 1
        ));
        assert_eq!(gd_image_get_interpolation_method(&im), GD_WELSH);
    }

    fn checker(w: i32, h: i32) -> Box<GdImage> {
        let mut im = gd_image_create_true_color(w, h).expect("image");
        for y in 0..h {
            for x in 0..w {
                let c = if (x + y) % 2 == 0 { 0x00ff_ffff } else { 0 };
                gd_image_set_pixel(&mut im, x, y, c);
            }
        }
        im
    }

    #[test]
    fn scale_methods_give_requested_size() {
        for id in [
            GD_NEAREST_NEIGHBOUR,
            GD_BILINEAR_FIXED,
            GD_BICUBIC,
            GD_CATMULLROM,
            GD_MITCHELL,
            GD_LANCZOS3,
        ] {
            let mut im = checker(8, 6);
            assert!(gd_image_set_interpolation_method(&mut im, id));
            let s = gd_image_scale(&mut im, 5, 9).expect("scaled");
            assert_eq!((s.sx, s.sy), (5, 9), "method {id}");
        }
        let mut im = checker(8, 6);
        assert!(gd_image_scale(&mut im, 0, 9).is_none());
        assert!(gd_image_set_interpolation_method(&mut im, GD_WEIGHTED4));
        assert!(gd_image_scale(&mut im, 4, 4).is_none());
    }

    #[test]
    fn scale_nearest_picks_pixels() {
        let mut im = checker(4, 4);
        assert!(gd_image_set_interpolation_method(
            &mut im,
            GD_NEAREST_NEIGHBOUR
        ));
        let s = gd_image_scale(&mut im, 8, 8).expect("scaled");
        assert_eq!(gd_image_get_pixel(&s, 0, 0), 0x00ff_ffff);
        assert_eq!(gd_image_get_pixel(&s, 1, 1), 0x00ff_ffff);
        assert_eq!(gd_image_get_pixel(&s, 2, 0), 0);
    }

    #[test]
    fn rotate_square_angles_and_size() {
        let im = checker(6, 4);
        let r = gd_image_rotate_interpolated(&im, 90.0, 0).expect("rotated");
        assert_eq!((r.sx, r.sy), (4, 6));
        let r = gd_image_rotate_interpolated(&im, 0.004, 0).expect("rotated");
        assert_eq!((r.sx, r.sy), (6, 4));
        assert!(gd_image_rotate_interpolated(&im, 30.0, -1).is_none());
        let r = gd_image_rotate_interpolated(&im, 45.0, 0x0012_3456).expect("rotated");
        assert!(r.sx > 6 && r.sy > 4);
        assert_eq!(gd_image_get_pixel(&r, 0, 0), 0x0012_3456);
    }

    #[test]
    fn affine_identity_copies() {
        let mut im = checker(5, 3);
        let mut id = [0.0; 6];
        super::super::gd_matrix::gd_affine_identity(&mut id);
        let out = gd_transform_affine_get_image(&mut im, None, &id).expect("image");
        assert_eq!((out.sx, out.sy), (5, 3));
    }
}
