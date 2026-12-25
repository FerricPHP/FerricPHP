// Derived from php-src ext/gd/libgd/gd.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! gd.c: the core of libgd. Image creation, the palette (allocation,
//! matching, resolving), pixels and alpha blending, lines (thick, dashed and
//! anti-aliased), rectangles, arcs and ellipses, polygons, flood fills,
//! copying (plain, merged, resized, resampled, rotated), clipping, styles,
//! brushes, tiles, the bitmap-font text functions and gd's error reporting.
//!
//! Where C compares `dst == src` (a copy within one image), the Rust API
//! has a `*_self` variant taking the one image, since one image cannot be
//! borrowed both mutably and immutably. Reads of the source then see the
//! pixels already written, as in C.
//!
//! The `as` casts below are C's conversions (int truncation, int to float,
//! unsigned char stores); [`double_to_int`] stands in for C's `(int)` of a
//! double wherever the value can leave the `int` range.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::cast_lossless,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::float_cmp,
    clippy::needless_range_loop,
    clippy::neg_cmp_op_on_partial_ord,
    dead_code
)]

use std::cell::{Cell, RefCell};

use super::gd_color::gd_color_match;
use super::gd_h::{
    gd_image_alpha, gd_image_blue, gd_image_bounds_safe, gd_image_colors_total,
    gd_image_get_transparent, gd_image_green, gd_image_red, gd_image_sx, gd_image_sy,
    gd_true_color, gd_true_color_alpha, gd_true_color_get_alpha, gd_true_color_get_blue,
    gd_true_color_get_green, gd_true_color_get_red, GdCallbackImageColor, GdErrorMethod, GdFont,
    GdImage, GdPoint, GD_ALPHA_MAX, GD_ALPHA_OPAQUE, GD_ALPHA_TRANSPARENT, GD_ANTI_ALIASED,
    GD_BILINEAR_FIXED, GD_BLUE_MAX, GD_BRUSHED, GD_CHORD, GD_CMP_COLOR, GD_CMP_IMAGE,
    GD_CMP_INTERLACE, GD_CMP_NUM_COLORS, GD_CMP_SIZE_X, GD_CMP_SIZE_Y, GD_CMP_TRANSPARENT,
    GD_CMP_TRUECOLOR, GD_DASH_SIZE, GD_EDGED, GD_EFFECT_ALPHA_BLEND, GD_EFFECT_MULTIPLY,
    GD_EFFECT_NORMAL, GD_EFFECT_OVERLAY, GD_GREEN_MAX, GD_MAX_COLORS, GD_NO_FILL, GD_RED_MAX,
    GD_RESOLUTION, GD_STYLED, GD_STYLED_BRUSHED, GD_TILED, GD_TRANSPARENT,
};
pub(crate) use super::gd_h::{GD_DEBUG, GD_ERROR, GD_INFO, GD_NOTICE, GD_WARNING};
use super::gd_intern::{
    double_to_int, double_to_long, float_to_int, gd_image_clip_copy, gd_image_clip_copy_resized,
    max3, min3,
};
use super::gd_security::{overflow2, overflow_mul3};
use super::gdhelpers::{gd_alloc_fits, gd_calloc};
use super::gdtables::{GD_COS_T, GD_SIN_T};

// ===========================================================================
// Error handling
// ===========================================================================

/// Where gd_error/gd_error_ex messages go.
#[derive(Clone, Copy)]
enum ErrorMethod {
    /// The default: queue `(priority, message)` for the PHP binding to
    /// drain with [`gd_take_errors`] (C's default prints to stderr; PHP
    /// always replaces it with php_gd_error_method).
    Queue,
    /// `gdSetErrorMethod(NULL)`: messages are dropped.
    Discard,
    /// `gdSetErrorMethod(fn)`.
    Method(GdErrorMethod),
}

thread_local! {
    static GD_ERROR_METHOD: Cell<ErrorMethod> = const { Cell::new(ErrorMethod::Queue) };
    static GD_ERRORS: RefCell<Vec<(i32, String)>> = const { RefCell::new(Vec::new()) };
}

/// `gd_stderr_error`: C's default error method, usable with
/// [`gd_set_error_method`].
pub(crate) fn gd_stderr_error(priority: i32, msg: &str) {
    use std::io::Write as _;
    let prefix = match priority {
        GD_ERROR => "GD Error: ",
        GD_WARNING => "GD Warning: ",
        GD_NOTICE => "GD Notice: ",
        GD_INFO => "GD Info: ",
        GD_DEBUG => "GD Debug: ",
        _ => "",
    };
    let mut err = std::io::stderr().lock();
    // Nothing useful can be done if stderr is gone.
    let _ = write!(err, "{prefix}{msg}");
    let _ = err.flush();
}

/// `_gd_error_ex`. Nothing is reported once an allocation went past
/// `memory_limit` ([`gd_alloc_fits`](super::gdhelpers::gd_alloc_fits)):
/// in C that `emalloc` ended the request.
fn gd_error_ex_impl(priority: i32, msg: &str) {
    if php_memlimit::is_pending() {
        return;
    }
    match GD_ERROR_METHOD.with(Cell::get) {
        ErrorMethod::Queue => GD_ERRORS.with(|q| q.borrow_mut().push((priority, msg.to_owned()))),
        ErrorMethod::Discard => {}
        ErrorMethod::Method(f) => f(priority, msg),
    }
}

/// `gd_error`: reports `msg` (already formatted) at `GD_WARNING`.
pub(crate) fn gd_error(msg: &str) {
    gd_error_ex_impl(GD_WARNING, msg);
}

/// `gd_error_ex`: reports `msg` (already formatted) at `priority`.
pub(crate) fn gd_error_ex(priority: i32, msg: &str) {
    gd_error_ex_impl(priority, msg);
}

/// `gdSetErrorMethod`: None is C's NULL (messages dropped).
pub(crate) fn gd_set_error_method(error_method: Option<GdErrorMethod>) {
    let m = match error_method {
        Some(f) => ErrorMethod::Method(f),
        None => ErrorMethod::Discard,
    };
    GD_ERROR_METHOD.with(|c| c.set(m));
}

/// `gdClearErrorMethod`: back to the default (the queue).
pub(crate) fn gd_clear_error_method() {
    GD_ERROR_METHOD.with(|c| c.set(ErrorMethod::Queue));
}

/// Drains the queued `(priority, message)` pairs, oldest first.
pub(crate) fn gd_take_errors() -> Vec<(i32, String)> {
    GD_ERRORS.with(|q| std::mem::take(&mut *q.borrow_mut()))
}

// ===========================================================================
// Creation and destruction
// ===========================================================================

/// `gdImageCreate`: a palette image of `sx`×`sy` pixels, all index 0.
pub(crate) fn gd_image_create(sx: i32, sy: i32) -> Option<Box<GdImage>> {
    if overflow2(sx, sy) {
        return None;
    }
    // sizeof(unsigned char *)
    if overflow2(8, sy) {
        return None;
    }
    if overflow2(1, sx) {
        return None;
    }

    // Row-major ever since gd 1.3
    let mut pixels: Vec<Vec<u8>> = Vec::new();
    pixels.try_reserve_exact(sy as usize).ok()?;
    for _ in 0..sy {
        pixels.push(gd_calloc::<u8>(sx as usize)?);
    }

    let mut im = Box::new(GdImage::default());
    im.pixels = pixels;
    im.sx = sx;
    im.sy = sy;
    im.colors_total = 0;
    im.transparent = -1;
    im.interlace = 0;
    im.thick = 1;
    im.aa = 0;
    im.open = [1; GD_MAX_COLORS];
    im.red = [0; GD_MAX_COLORS];
    im.green = [0; GD_MAX_COLORS];
    im.blue = [0; GD_MAX_COLORS];
    im.true_color = 0;
    im.cx1 = 0;
    im.cy1 = 0;
    im.cx2 = im.sx - 1;
    im.cy2 = im.sy - 1;
    im.res_x = GD_RESOLUTION as u32;
    im.res_y = GD_RESOLUTION as u32;
    im.interpolation = None;
    im.interpolation_id = GD_BILINEAR_FIXED;
    Some(im)
}

/// `gdImageCreatePalette` (an alternate name for gdImageCreate).
pub(crate) fn gd_image_create_palette(sx: i32, sy: i32) -> Option<Box<GdImage>> {
    gd_image_create(sx, sy)
}

/// `gdImageCreateTrueColor`: a truecolor image of `sx`×`sy` pixels, all
/// black, with alpha blending on and alpha saving off.
pub(crate) fn gd_image_create_true_color(sx: i32, sy: i32) -> Option<Box<GdImage>> {
    if overflow2(sx, sy) {
        return None;
    }
    // sizeof(int *)
    if overflow2(8, sy) {
        return None;
    }
    // sizeof(int)
    if overflow2(4, sx) {
        return None;
    }

    let mut tpixels: Vec<Vec<i32>> = Vec::new();
    tpixels.try_reserve_exact(sy as usize).ok()?;
    for _ in 0..sy {
        tpixels.push(gd_calloc::<i32>(sx as usize)?);
    }

    let mut im = Box::new(GdImage::default());
    im.tpixels = tpixels;
    im.sx = sx;
    im.sy = sy;
    im.transparent = -1;
    im.interlace = 0;
    im.true_color = 1;
    // 2.0.2: alpha blending is now on by default, and saving of alpha is
    // off by default.
    im.save_alpha_flag = 0;
    im.alpha_blending_flag = 1;
    im.thick = 1;
    im.aa = 0;
    im.cx1 = 0;
    im.cy1 = 0;
    im.cx2 = im.sx - 1;
    im.cy2 = im.sy - 1;
    im.res_x = GD_RESOLUTION as u32;
    im.res_y = GD_RESOLUTION as u32;
    im.interpolation = None;
    im.interpolation_id = GD_BILINEAR_FIXED;
    Some(im)
}

/// `gdImageDestroy`: frees the image (dropping it does the same).
pub(crate) fn gd_image_destroy(im: Box<GdImage>) {
    drop(im);
}

// ===========================================================================
// Color
// ===========================================================================

/// `gdImageColorClosest`: [`gd_image_color_closest_alpha`] with opaque alpha.
pub(crate) fn gd_image_color_closest(im: &GdImage, r: i32, g: i32, b: i32) -> i32 {
    gd_image_color_closest_alpha(im, r, g, b, GD_ALPHA_OPAQUE)
}

/// `gdImageColorClosestAlpha`: the allocated palette entry nearest to the
/// color (the first one on ties), -1 if none; the truecolor value for a
/// truecolor image.
pub(crate) fn gd_image_color_closest_alpha(im: &GdImage, r: i32, g: i32, b: i32, a: i32) -> i32 {
    let mut ct = -1;
    let mut first = true;
    let mut mindist: i64 = 0;

    if im.true_color != 0 {
        return gd_true_color_alpha(r, g, b, a);
    }
    for i in 0..im.colors_total.clamp(0, GD_MAX_COLORS as i32) as usize {
        if im.open[i] != 0 {
            continue;
        }
        let rd = i64::from(im.red[i].wrapping_sub(r));
        let gd = i64::from(im.green[i].wrapping_sub(g));
        let bd = i64::from(im.blue[i].wrapping_sub(b));
        let ad = i64::from(im.alpha[i].wrapping_sub(a));
        let dist = rd * rd + gd * gd + bd * bd + ad * ad;
        if first || dist < mindist {
            mindist = dist;
            ct = i as i32;
            first = false;
        }
    }
    ct
}

/// `RGBType`.
#[derive(Clone, Copy)]
struct RgbType {
    r: f32,
    g: f32,
    b: f32,
}

/// `HWBType`.
#[derive(Clone, Copy)]
struct HwbType {
    h: f32,
    w: f32,
    b: f32,
}

const HWB_UNDEFINED: f32 = -1.0;

/// `SETUP_RGB`: `s.R = r / 255.0` (double, stored as float).
fn setup_rgb(r: i32, g: i32, b: i32) -> RgbType {
    RgbType {
        r: (f64::from(r) / 255.0) as f32,
        g: (f64::from(g) / 255.0) as f32,
        b: (f64::from(b) / 255.0) as f32,
    }
}

/// `RGB_to_HWB`: RGB on [0, 1] to hue on [0, 6] (UNDEFINED for grey),
/// whiteness and blackness on [0, 1].
fn rgb_to_hwb(rgb: RgbType) -> HwbType {
    let (r, g, b) = (rgb.r, rgb.g, rgb.b);
    let w = min3(r, g, b);
    let v = max3(r, g, b);
    let bb = 1.0_f32 - v;
    if v == w {
        return HwbType {
            h: HWB_UNDEFINED,
            w,
            b: bb,
        };
    }
    let f = if r == w {
        g - b
    } else if g == w {
        b - r
    } else {
        r - g
    };
    let i: i32 = if r == w {
        3
    } else if g == w {
        5
    } else {
        1
    };
    HwbType {
        h: i as f32 - f / (v - w),
        w,
        b: bb,
    }
}

/// `HWB_Diff`.
fn hwb_diff(r1: i32, g1: i32, b1: i32, r2: i32, g2: i32, b2: i32) -> f32 {
    let hwb1 = rgb_to_hwb(setup_rgb(r1, g1, b1));
    let hwb2 = rgb_to_hwb(setup_rgb(r2, g2, b2));

    let mut diff: f32 = if hwb1.h == HWB_UNDEFINED || hwb2.h == HWB_UNDEFINED {
        0.0 // Undefined hues always match...
    } else {
        // fabs() on the promoted float
        let d = f64::from(hwb1.h - hwb2.h).abs() as f32;
        if d > 3.0 {
            6.0 - d // Remember, it's a colour circle
        } else {
            d
        }
    };

    diff =
        diff * diff + (hwb1.w - hwb2.w) * (hwb1.w - hwb2.w) + (hwb1.b - hwb2.b) * (hwb1.b - hwb2.b);
    diff
}

/// `gdImageColorClosestHWB`: the allocated palette entry nearest in HWB
/// space, -1 if none; the truecolor value for a truecolor image.
pub(crate) fn gd_image_color_closest_hwb(im: &GdImage, r: i32, g: i32, b: i32) -> i32 {
    let mut ct = -1;
    let mut first = true;
    let mut mindist: f32 = 0.0;
    if im.true_color != 0 {
        return gd_true_color(r, g, b);
    }
    for i in 0..im.colors_total.clamp(0, GD_MAX_COLORS as i32) as usize {
        if im.open[i] != 0 {
            continue;
        }
        let dist = hwb_diff(im.red[i], im.green[i], im.blue[i], r, g, b);
        if first || dist < mindist {
            mindist = dist;
            ct = i as i32;
            first = false;
        }
    }
    ct
}

/// `gdImageColorExact`: [`gd_image_color_exact_alpha`] with opaque alpha.
pub(crate) fn gd_image_color_exact(im: &GdImage, r: i32, g: i32, b: i32) -> i32 {
    gd_image_color_exact_alpha(im, r, g, b, GD_ALPHA_OPAQUE)
}

/// `gdImageColorExactAlpha`: the first allocated entry equal to the color,
/// -1 if none; the truecolor value for a truecolor image.
pub(crate) fn gd_image_color_exact_alpha(im: &GdImage, r: i32, g: i32, b: i32, a: i32) -> i32 {
    if im.true_color != 0 {
        return gd_true_color_alpha(r, g, b, a);
    }
    for i in 0..im.colors_total.clamp(0, GD_MAX_COLORS as i32) as usize {
        if im.open[i] != 0 {
            continue;
        }
        if im.red[i] == r && im.green[i] == g && im.blue[i] == b && im.alpha[i] == a {
            return i as i32;
        }
    }
    -1
}

/// `gdImageColorAllocate`: [`gd_image_color_allocate_alpha`] with opaque
/// alpha.
pub(crate) fn gd_image_color_allocate(im: &mut GdImage, r: i32, g: i32, b: i32) -> i32 {
    gd_image_color_allocate_alpha(im, r, g, b, GD_ALPHA_OPAQUE)
}

/// `gdImageColorAllocateAlpha`: takes the first open palette slot, or a new
/// one; -1 when all 256 are in use. For a truecolor image, the color value.
pub(crate) fn gd_image_color_allocate_alpha(
    im: &mut GdImage,
    r: i32,
    g: i32,
    b: i32,
    a: i32,
) -> i32 {
    let mut ct: i32 = -1;
    if im.true_color != 0 {
        return gd_true_color_alpha(r, g, b, a);
    }
    for i in 0..im.colors_total.clamp(0, GD_MAX_COLORS as i32) as usize {
        if im.open[i] != 0 {
            ct = i as i32;
            break;
        }
    }
    if ct == -1 {
        ct = im.colors_total;
        if ct == GD_MAX_COLORS as i32 {
            return -1;
        }
        im.colors_total += 1;
    }
    let Ok(c) = usize::try_from(ct) else {
        return -1;
    };
    if c >= GD_MAX_COLORS {
        return -1;
    }
    im.red[c] = r;
    im.green[c] = g;
    im.blue[c] = b;
    im.alpha[c] = a;
    im.open[c] = 0;

    ct
}

/// `gdImageColorResolve`: [`gd_image_color_resolve_alpha`] with opaque
/// alpha.
pub(crate) fn gd_image_color_resolve(im: &mut GdImage, r: i32, g: i32, b: i32) -> i32 {
    gd_image_color_resolve_alpha(im, r, g, b, GD_ALPHA_OPAQUE)
}

/// `gdImageColorResolveAlpha`: an exact match if there is one, else a newly
/// allocated entry (the last open slot seen, or a new one), else the
/// closest entry. Never resolves to the transparent index.
pub(crate) fn gd_image_color_resolve_alpha(
    im: &mut GdImage,
    r: i32,
    g: i32,
    b: i32,
    a: i32,
) -> i32 {
    let mut ct: i32 = -1;
    let mut op: i32 = -1;
    let mut mindist: i64 = 4 * 255 * 255; // init to max poss dist
    if im.true_color != 0 {
        return gd_true_color_alpha(r, g, b, a);
    }

    for c in 0..im.colors_total.clamp(0, GD_MAX_COLORS as i32) {
        let cu = c as usize;
        if im.open[cu] != 0 {
            op = c; // Save open slot
            continue; // Color not in use
        }
        if c == im.transparent {
            // don't ever resolve to the color that has been designated as
            // the transparent color
            continue;
        }
        let rd = i64::from(im.red[cu].wrapping_sub(r));
        let gd = i64::from(im.green[cu].wrapping_sub(g));
        let bd = i64::from(im.blue[cu].wrapping_sub(b));
        let ad = i64::from(im.alpha[cu].wrapping_sub(a));
        let dist = rd * rd + gd * gd + bd * bd + ad * ad;
        if dist < mindist {
            if dist == 0 {
                return c; // Return exact match color
            }
            mindist = dist;
            ct = c;
        }
    }
    // no exact match. We now know closest, but first try to allocate exact
    if op == -1 {
        op = im.colors_total;
        if op == GD_MAX_COLORS as i32 {
            // No room for more colors
            return ct; // Return closest available color
        }
        im.colors_total += 1;
    }
    let Ok(o) = usize::try_from(op) else {
        return ct;
    };
    if o >= GD_MAX_COLORS {
        return ct;
    }
    im.red[o] = r;
    im.green[o] = g;
    im.blue[o] = b;
    im.alpha[o] = a;
    im.open[o] = 0;
    op // Return newly allocated color
}

/// `gdImageColorDeallocate`: marks a palette entry open.
pub(crate) fn gd_image_color_deallocate(im: &mut GdImage, color: i32) {
    if im.true_color != 0 || color >= GD_MAX_COLORS as i32 || color < 0 {
        return;
    }
    // Mark it open.
    im.open[color as usize] = 1;
}

/// `gdImageColorTransparent`: sets (or with -1 resets) the transparent
/// color. For a palette image, the old transparent entry becomes opaque and
/// the new one fully transparent.
pub(crate) fn gd_image_color_transparent(im: &mut GdImage, color: i32) {
    // Reset ::transparent
    if color == -1 {
        im.transparent = -1;
        return;
    }
    if color < -1 {
        return;
    }

    if im.true_color != 0 {
        im.transparent = color;
        return;
    }

    // Palette Image
    if color >= GD_MAX_COLORS as i32 {
        return;
    }
    if im.transparent != -1 {
        if let Some(a) = usize::try_from(im.transparent)
            .ok()
            .and_then(|t| im.alpha.get_mut(t))
        {
            *a = GD_ALPHA_OPAQUE;
        }
    }
    im.alpha[color as usize] = GD_ALPHA_TRANSPARENT;
    im.transparent = color;
}

/// `gdImagePaletteCopy`: remaps the pixels of `to` to the closest colors of
/// `from`'s palette, then copies that palette into `to`.
pub(crate) fn gd_image_palette_copy(to: &mut GdImage, from: &GdImage) {
    let mut xlate = [-1i32; 256];
    if to.true_color != 0 || from.true_color != 0 {
        return;
    }

    for y in 0..to.sy.max(0) as usize {
        for x in 0..to.sx.max(0) as usize {
            // Optimization: no gdImageGetPixel
            let p = usize::from(to.pixels[y][x]);
            if xlate[p] == -1 {
                // This ought to use HWB, but we don't have an alpha-aware
                // version of that yet.
                xlate[p] = gd_image_color_closest_alpha(
                    from,
                    to.red[p],
                    to.green[p],
                    to.blue[p],
                    to.alpha[p],
                );
            }
            // Optimization: no gdImageSetPixel
            to.pixels[y][x] = xlate[p] as u8;
        }
    }

    let from_total = from.colors_total.clamp(0, GD_MAX_COLORS as i32);
    for i in 0..from_total as usize {
        to.red[i] = from.red[i];
        to.blue[i] = from.blue[i];
        to.green[i] = from.green[i];
        to.alpha[i] = from.alpha[i];
        to.open[i] = 0;
    }

    for i in from_total..to.colors_total.clamp(0, GD_MAX_COLORS as i32) {
        to.open[i as usize] = 1;
    }

    to.colors_total = from.colors_total;
}

/// `gdImagePaletteCopy(im, im)`: C's call with one image as both arguments.
pub(crate) fn gd_image_palette_copy_self(im: &mut GdImage) {
    // The palette `from` reads is not changed until the remapping is done,
    // so a snapshot of it behaves as the shared one.
    let from = GdImage {
        colors_total: im.colors_total,
        red: im.red,
        green: im.green,
        blue: im.blue,
        alpha: im.alpha,
        open: im.open,
        true_color: im.true_color,
        ..GdImage::default()
    };
    gd_image_palette_copy(im, &from);
}

/// Reads the pixel the replacement loops compare: `gdImageTrueColorPixel`
/// or `gdImagePalettePixel`.
fn raw_pixel(im: &GdImage, x: i32, y: i32) -> i32 {
    let (Ok(xu), Ok(yu)) = (usize::try_from(x), usize::try_from(y)) else {
        return 0;
    };
    if im.true_color != 0 {
        im.tpixels
            .get(yu)
            .and_then(|r| r.get(xu))
            .copied()
            .unwrap_or(0)
    } else {
        im.pixels
            .get(yu)
            .and_then(|r| r.get(xu))
            .map_or(0, |&p| i32::from(p))
    }
}

/// `gdImageColorReplace`: replaces every pixel of color `src` within the
/// clipping rectangle by `dst`. Returns the number replaced.
pub(crate) fn gd_image_color_replace(im: &mut GdImage, src: i32, dst: i32) -> i32 {
    let mut n = 0;
    if src == dst {
        return 0;
    }
    for y in im.cy1..=im.cy2 {
        for x in im.cx1..=im.cx2 {
            if raw_pixel(im, x, y) == src {
                gd_image_set_pixel(im, x, y, dst);
                n += 1;
            }
        }
    }
    n
}

/// `gdImageColorReplaceThreshold`: as [`gd_image_color_replace`], for every
/// pixel [`gd_color_match`]ing `src` within `threshold`.
pub(crate) fn gd_image_color_replace_threshold(
    im: &mut GdImage,
    src: i32,
    dst: i32,
    threshold: f32,
) -> i32 {
    let mut n = 0;
    if src == dst {
        return 0;
    }
    for y in im.cy1..=im.cy2 {
        for x in im.cx1..=im.cx2 {
            let p = raw_pixel(im, x, y);
            if gd_color_match(im, src, p, threshold) != 0 {
                gd_image_set_pixel(im, x, y, dst);
                n += 1;
            }
        }
    }
    n
}

/// glibc's `bsearch` over `(src, dst)` pairs sorted by `src`.
fn bsearch_pair(pairs: &[(i32, i32)], key: i32) -> Option<i32> {
    let (mut l, mut u) = (0usize, pairs.len());
    while l < u {
        let idx = (l + u) / 2;
        let p = pairs[idx].0;
        if key < p {
            u = idx;
        } else if key > p {
            l = idx + 1;
        } else {
            return Some(pairs[idx].1);
        }
    }
    None
}

/// `gdImageColorReplaceArray`: replaces each pixel whose color is in
/// `src[..len]` by the matching `dst` entry. Returns the number replaced, or
/// -1 if `len` overflows.
///
/// C sorts the pairs with `qsort`, which is not stable; with duplicate
/// colors in `src`, which `dst` wins can differ from C's (a stable sort is
/// used here).
pub(crate) fn gd_image_color_replace_array(
    im: &mut GdImage,
    len: i32,
    src: &[i32],
    dst: &[i32],
) -> i32 {
    let mut n = 0;
    if len <= 0 || std::ptr::eq(src, dst) {
        return 0;
    }
    if len == 1 {
        let (Some(&s), Some(&d)) = (src.first(), dst.first()) else {
            return 0;
        };
        return gd_image_color_replace(im, s, d);
    }
    // sizeof(int) << 1
    if overflow2(len, 8) {
        return -1;
    }
    let len = (len as usize).min(src.len()).min(dst.len());
    let mut base: Vec<(i32, i32)> = src[..len]
        .iter()
        .copied()
        .zip(dst[..len].iter().copied())
        .collect();
    base.sort_by_key(|&(s, _)| s);

    for y in im.cy1..=im.cy2 {
        for x in im.cx1..=im.cx2 {
            let c = raw_pixel(im, x, y);
            if let Some(d) = bsearch_pair(&base, c) {
                gd_image_set_pixel(im, x, y, d);
                n += 1;
            }
        }
    }
    n
}

/// `gdImageColorReplaceCallback`: replaces each color `c` by `callback(c)`.
/// Returns the number of pixels changed.
pub(crate) fn gd_image_color_replace_callback(
    im: &mut GdImage,
    callback: Option<GdCallbackImageColor>,
) -> i32 {
    let mut n = 0;
    let Some(callback) = callback else {
        return 0;
    };
    if im.true_color != 0 {
        for y in im.cy1..=im.cy2 {
            for x in im.cx1..=im.cx2 {
                let c = raw_pixel(im, x, y);
                let d = callback(im, c);
                if d != c {
                    gd_image_set_pixel(im, x, y, d);
                    n += 1;
                }
            }
        }
    } else {
        // palette
        let mut sarr: Vec<i32> = Vec::new();
        for c in 0..im.colors_total.clamp(0, GD_MAX_COLORS as i32) {
            if im.open[c as usize] == 0 {
                sarr.push(c);
            }
        }
        let mut darr: Vec<i32> = Vec::with_capacity(sarr.len());
        for &s in &sarr {
            darr.push(callback(im, s));
        }
        n = gd_image_color_replace_array(im, sarr.len() as i32, &sarr, &darr);
    }
    n
}

// ===========================================================================
// Pixels
// ===========================================================================

/// `clip_1d`: clips the line (x0, y0)-(x1, y1) to `mindim..=maxdim` in x
/// (call with the coordinates swapped for y). Returns false if the line
/// misses the window.
fn clip_1d(
    x0: &mut i32,
    y0: &mut i32,
    x1: &mut i32,
    y1: &mut i32,
    mindim: i32,
    maxdim: i32,
) -> bool {
    // gradient of line
    let slope = |x0: i32, y0: i32, x1: i32, y1: i32| -> f64 {
        f64::from(y1.wrapping_sub(y0)) / f64::from(x1.wrapping_sub(x0))
    };
    if *x0 < mindim {
        // start of line is left of window
        if *x1 < mindim {
            // as is the end, so the line never cuts the window
            return false;
        }
        let m = slope(*x0, *y0, *x1, *y1);
        // adjust x0 to be on the left boundary (ie to be zero), and y0 to
        // match
        *y0 = y0.wrapping_sub(double_to_int(m * f64::from(x0.wrapping_sub(mindim))));
        *x0 = mindim;
        // now, perhaps, adjust the far end of the line as well
        if *x1 > maxdim {
            *y1 = y1.wrapping_add(double_to_int(m * f64::from(maxdim.wrapping_sub(*x1))));
            *x1 = maxdim;
        }
        return true;
    }
    if *x0 > maxdim {
        // start of line is right of window - complement of above
        if *x1 > maxdim {
            // as is the end, so the line misses the window
            return false;
        }
        let m = slope(*x0, *y0, *x1, *y1);
        // adjust so point is on the right boundary
        *y0 = y0.wrapping_add(double_to_int(m * f64::from(maxdim.wrapping_sub(*x0))));
        *x0 = maxdim;
        // now, perhaps, adjust the end of the line
        if *x1 < mindim {
            *y1 = y1.wrapping_sub(double_to_int(m * f64::from(x1.wrapping_sub(mindim))));
            *x1 = mindim;
        }
        return true;
    }
    // the final case - the start of the line is inside the window
    if *x1 > maxdim {
        // other end is outside to the right
        let m = slope(*x0, *y0, *x1, *y1);
        *y1 = y1.wrapping_add(double_to_int(m * f64::from(maxdim.wrapping_sub(*x1))));
        *x1 = maxdim;
        return true;
    }
    if *x1 < mindim {
        // other end is outside to the left
        let m = slope(*x0, *y0, *x1, *y1);
        *y1 = y1.wrapping_sub(double_to_int(m * f64::from(x1.wrapping_sub(mindim))));
        *x1 = mindim;
        return true;
    }
    // only get here if both points are inside the window
    true
}

/// Stores `color` at (x, y) without any check beyond the storage bounds
/// (`gdImageTrueColorPixel(im, x, y) = color`).
#[inline]
fn store_tpixel(im: &mut GdImage, x: i32, y: i32, f: impl FnOnce(i32) -> i32) {
    if let (Ok(xu), Ok(yu)) = (usize::try_from(x), usize::try_from(y)) {
        if let Some(p) = im.tpixels.get_mut(yu).and_then(|r| r.get_mut(xu)) {
            *p = f(*p);
        }
    }
}

/// `gdImageSetPixel`: draws `color` at (x, y), or applies the special
/// colors (style, brush, tile, anti-aliased). Truecolor pixels are combined
/// according to the alpha blending mode.
pub(crate) fn gd_image_set_pixel(im: &mut GdImage, x: i32, y: i32, color: i32) {
    match color {
        GD_STYLED => {
            if im.style.is_empty() {
                // Refuse to draw if no style is set.
                return;
            }
            let p = style_next(im);
            if p != GD_TRANSPARENT {
                gd_image_set_pixel(im, x, y, p);
            }
            if im.style_length != 0 {
                im.style_pos %= im.style_length;
            }
        }
        GD_STYLED_BRUSHED => {
            if im.style.is_empty() {
                // Refuse to draw if no style is set.
                return;
            }
            let p = style_next(im);
            if p != GD_TRANSPARENT && p != 0 {
                gd_image_set_pixel(im, x, y, GD_BRUSHED);
            }
            if im.style_length != 0 {
                im.style_pos %= im.style_length;
            }
        }
        GD_BRUSHED => gd_image_brush_apply(im, x, y),
        GD_TILED => gd_image_tile_apply(im, x, y),
        GD_ANTI_ALIASED => {
            // This shouldn't happen (2.0.26) because we just call
            // gdImageAALine now, but do something sane.
            let c = im.aa_color;
            gd_image_set_pixel(im, x, y, c);
        }
        _ => {
            if gd_image_bounds_safe(im, x, y) {
                if im.true_color != 0 {
                    match im.alpha_blending_flag {
                        GD_EFFECT_ALPHA_BLEND | GD_EFFECT_NORMAL => {
                            store_tpixel(im, x, y, |d| gd_alpha_blend(d, color));
                        }
                        GD_EFFECT_OVERLAY => {
                            store_tpixel(im, x, y, |d| gd_layer_overlay(d, color));
                        }
                        GD_EFFECT_MULTIPLY => {
                            store_tpixel(im, x, y, |d| gd_layer_multiply(d, color));
                        }
                        // default and gdEffectReplace
                        _ => store_tpixel(im, x, y, |_| color),
                    }
                } else if let Some(p) = im
                    .pixels
                    .get_mut(y as usize)
                    .and_then(|r| r.get_mut(x as usize))
                {
                    *p = color as u8;
                }
            }
        }
    }
}

/// `im->style[im->stylePos++]`.
fn style_next(im: &mut GdImage) -> i32 {
    let p = usize::try_from(im.style_pos)
        .ok()
        .and_then(|i| im.style.get(i))
        .copied()
        .unwrap_or(0);
    im.style_pos = im.style_pos.wrapping_add(1);
    p
}

/// `gdImageBrushApply`: stamps the brush centered on (x, y).
fn gd_image_brush_apply(im: &mut GdImage, x: i32, y: i32) {
    let Some(brush) = im.brush.take() else {
        return;
    };
    let hy = gd_image_sy(&brush) / 2;
    let y1 = y.wrapping_sub(hy);
    let y2 = y1.wrapping_add(gd_image_sy(&brush));
    let hx = gd_image_sx(&brush) / 2;
    let x1 = x.wrapping_sub(hx);
    let x2 = x1.wrapping_add(gd_image_sx(&brush));
    let mut srcy = 0;
    let transparent = gd_image_get_transparent(&brush);
    if im.true_color != 0 {
        if brush.true_color != 0 {
            for ly in y1..y2 {
                let mut srcx = 0;
                for lx in x1..x2 {
                    let p = gd_image_get_true_color_pixel(&brush, srcx, srcy);
                    // 2.0.9, Thomas Winzig: apply simple full transparency
                    if p != transparent {
                        gd_image_set_pixel(im, lx, ly, p);
                    }
                    srcx += 1;
                }
                srcy += 1;
            }
        } else {
            // 2.0.12: Brush palette, image truecolor
            for ly in y1..y2 {
                let mut srcx = 0;
                for lx in x1..x2 {
                    let p = gd_image_get_pixel(&brush, srcx, srcy);
                    let tc = gd_image_get_true_color_pixel(&brush, srcx, srcy);
                    // 2.0.9, Thomas Winzig: apply simple full transparency
                    if p != transparent {
                        gd_image_set_pixel(im, lx, ly, tc);
                    }
                    srcx += 1;
                }
                srcy += 1;
            }
        }
    } else {
        for ly in y1..y2 {
            let mut srcx = 0;
            for lx in x1..x2 {
                let p = gd_image_get_pixel(&brush, srcx, srcy);
                // Allow for non-square brushes!
                if p != transparent {
                    if brush.true_color != 0 {
                        let c = gd_image_color_resolve_alpha(
                            im,
                            gd_true_color_get_red(p),
                            gd_true_color_get_green(p),
                            gd_true_color_get_blue(p),
                            gd_true_color_get_alpha(p),
                        );
                        gd_image_set_pixel(im, lx, ly, c);
                    } else {
                        let c = color_map_entry(&im.brush_color_map, p);
                        gd_image_set_pixel(im, lx, ly, c);
                    }
                }
                srcx += 1;
            }
            srcy += 1;
        }
    }
    im.brush = Some(brush);
}

/// `map[p]` for a palette index read from a brush or tile.
fn color_map_entry(map: &[i32; GD_MAX_COLORS], p: i32) -> i32 {
    usize::try_from(p)
        .ok()
        .and_then(|i| map.get(i))
        .copied()
        .unwrap_or(0)
}

/// `tile->red[p]` etc. for a palette index.
fn palette_rgba(im: &GdImage, p: i32) -> (i32, i32, i32, i32) {
    match usize::try_from(p) {
        Ok(i) if i < GD_MAX_COLORS => (im.red[i], im.green[i], im.blue[i], im.alpha[i]),
        _ => (0, 0, 0, 0),
    }
}

/// `gdImageTileApply`: draws the tile pixel that falls on (x, y).
fn gd_image_tile_apply(im: &mut GdImage, x: i32, y: i32) {
    let Some(tile) = im.tile.take() else {
        return;
    };
    if gd_image_sx(&tile) <= 0 || gd_image_sy(&tile) <= 0 {
        // C divides by zero here; an empty tile draws nothing.
        im.tile = Some(tile);
        return;
    }
    let srcx = x % gd_image_sx(&tile);
    let srcy = y % gd_image_sy(&tile);
    if im.true_color != 0 {
        let mut p = gd_image_get_pixel(&tile, srcx, srcy);
        if p != gd_image_get_transparent(&tile) {
            if tile.true_color == 0 {
                let (r, g, b, a) = palette_rgba(&tile, p);
                p = gd_true_color_alpha(r, g, b, a);
            }
            gd_image_set_pixel(im, x, y, p);
        }
    } else {
        let p = gd_image_get_pixel(&tile, srcx, srcy);
        // Allow for transparency
        if p != gd_image_get_transparent(&tile) {
            if tile.true_color != 0 {
                // Truecolor tile. Very slow on a palette destination.
                let c = gd_image_color_resolve_alpha(
                    im,
                    gd_true_color_get_red(p),
                    gd_true_color_get_green(p),
                    gd_true_color_get_blue(p),
                    gd_true_color_get_alpha(p),
                );
                gd_image_set_pixel(im, x, y, c);
            } else {
                let c = color_map_entry(&im.tile_color_map, p);
                gd_image_set_pixel(im, x, y, c);
            }
        }
    }
    im.tile = Some(tile);
}

/// `gdImageGetPixel`: the palette index or truecolor value at (x, y), 0
/// outside the clipping rectangle.
pub(crate) fn gd_image_get_pixel(im: &GdImage, x: i32, y: i32) -> i32 {
    if gd_image_bounds_safe(im, x, y) {
        raw_pixel(im, x, y)
    } else {
        0
    }
}

/// `gdImageGetTrueColorPixel`: the pixel at (x, y) as a truecolor value;
/// the transparent palette index reads as fully transparent.
pub(crate) fn gd_image_get_true_color_pixel(im: &GdImage, x: i32, y: i32) -> i32 {
    let p = gd_image_get_pixel(im, x, y);
    if im.true_color == 0 {
        let (r, g, b, a) = palette_rgba(im, p);
        gd_true_color_alpha(
            r,
            g,
            b,
            if im.transparent == p {
                GD_ALPHA_TRANSPARENT
            } else {
                a
            },
        )
    } else {
        p
    }
}

/// `gdImageAABlend`: a no-op kept for compatibility.
pub(crate) fn gd_image_aa_blend(im: &mut GdImage) {
    let _ = im;
}

// ===========================================================================
// Lines
// ===========================================================================

/// `gdImageHLine`.
fn gd_image_h_line(im: &mut GdImage, y: i32, mut x1: i32, mut x2: i32, col: i32) {
    if im.thick > 1 {
        let thickhalf = im.thick >> 1;
        let thick = im.thick;
        gd_image_filled_h_rectangle(
            im,
            x1,
            y.wrapping_sub(thickhalf),
            x2,
            y.wrapping_add(thick)
                .wrapping_sub(thickhalf)
                .wrapping_sub(1),
            col,
        );
    } else {
        if x2 < x1 {
            std::mem::swap(&mut x1, &mut x2);
        }
        for x in x1..=x2 {
            gd_image_set_pixel(im, x, y, col);
        }
    }
}

/// `gdImageVLine`.
fn gd_image_v_line(im: &mut GdImage, x: i32, mut y1: i32, mut y2: i32, col: i32) {
    if im.thick > 1 {
        let thickhalf = im.thick >> 1;
        let thick = im.thick;
        gd_image_filled_rectangle(
            im,
            x.wrapping_sub(thickhalf),
            y1,
            x.wrapping_add(thick)
                .wrapping_sub(thickhalf)
                .wrapping_sub(1),
            y2,
            col,
        );
    } else {
        if y2 < y1 {
            std::mem::swap(&mut y1, &mut y2);
        }
        for y in y1..=y2 {
            gd_image_set_pixel(im, x, y, col);
        }
    }
}

/// `gdImageLine`: Bresenham's line, `thick` pixels wide, clipped to the
/// clipping rectangle. `gdAntiAliased` draws with gdImageAALine.
pub(crate) fn gd_image_line(
    im: &mut GdImage,
    mut x1: i32,
    mut y1: i32,
    mut x2: i32,
    mut y2: i32,
    color: i32,
) {
    let thick = im.thick;

    if color == GD_ANTI_ALIASED {
        // gdAntiAliased passed as color: use the much faster, much cheaper
        // and equally attractive gdImageAALine implementation. That clips
        // too, so don't clip twice.
        let c = im.aa_color;
        gd_image_aa_line(im, x1, y1, x2, y2, c);
        return;
    }
    // 2.0.10: Nick Atty: clip to edges of drawing rectangle, return if no
    // points need to be drawn. 2.0.26, TBB: clip to edges of clipping
    // rectangle.
    let (cx1, cx2, cy1, cy2) = (im.cx1, im.cx2, im.cy1, im.cy2);
    if !clip_1d(&mut x1, &mut y1, &mut x2, &mut y2, cx1, cx2) {
        return;
    }
    if !clip_1d(&mut y1, &mut x1, &mut y2, &mut x2, cy1, cy2) {
        return;
    }

    let dx = x2.wrapping_sub(x1).wrapping_abs();
    let dy = y2.wrapping_sub(y1).wrapping_abs();

    if dx == 0 {
        gd_image_v_line(im, x1, y1, y2, color);
        return;
    } else if dy == 0 {
        gd_image_h_line(im, y1, x1, x2, color);
        return;
    }

    if dy <= dx {
        // More-or-less horizontal. use wid for vertical stroke
        // Doug Claar: watch out for NaN in atan2 (2.0.5)
        let mut wid;
        if dx == 0 && dy == 0 {
            wid = 1;
        } else {
            // 2.0.12: Michael Schwartz: divide rather than multiply;
            // TBB: but watch out for /0!
            let ac = f64::from(dy).atan2(f64::from(dx)).cos();
            if ac != 0.0 {
                wid = double_to_int(f64::from(thick) / ac);
            } else {
                wid = 1;
            }
            if wid == 0 {
                wid = 1;
            }
        }
        let mut d = 2 * dy - dx;
        let incr1 = 2 * dy;
        let incr2 = 2 * (dy - dx);
        let (mut x, mut y, ydirflag, xend);
        if x1 > x2 {
            x = x2;
            y = y2;
            ydirflag = -1;
            xend = x1;
        } else {
            x = x1;
            y = y1;
            ydirflag = 1;
            xend = x2;
        }

        // Set up line thickness
        let wstart = y.wrapping_sub(wid / 2);
        for w in wstart..wstart.wrapping_add(wid) {
            gd_image_set_pixel(im, x, w, color);
        }

        let ystep = if y2.wrapping_sub(y1).wrapping_mul(ydirflag) > 0 {
            1
        } else {
            -1
        };
        while x < xend {
            x += 1;
            if d < 0 {
                d += incr1;
            } else {
                y += ystep;
                d += incr2;
            }
            let wstart = y.wrapping_sub(wid / 2);
            for w in wstart..wstart.wrapping_add(wid) {
                gd_image_set_pixel(im, x, w, color);
            }
        }
    } else {
        // More-or-less vertical. use wid for horizontal stroke
        // 2.0.12: Michael Schwartz: divide rather than multiply;
        // TBB: but watch out for /0!
        let as_ = f64::from(dy).atan2(f64::from(dx)).sin();
        let mut wid = if as_ != 0.0 {
            double_to_int(f64::from(thick) / as_)
        } else {
            1
        };
        if wid == 0 {
            wid = 1;
        }

        let mut d = 2 * dx - dy;
        let incr1 = 2 * dx;
        let incr2 = 2 * (dx - dy);
        let (mut x, mut y, yend, xdirflag);
        if y1 > y2 {
            y = y2;
            x = x2;
            yend = y1;
            xdirflag = -1;
        } else {
            y = y1;
            x = x1;
            yend = y2;
            xdirflag = 1;
        }

        // Set up line thickness
        let wstart = x.wrapping_sub(wid / 2);
        for w in wstart..wstart.wrapping_add(wid) {
            gd_image_set_pixel(im, w, y, color);
        }

        let xstep = if x2.wrapping_sub(x1).wrapping_mul(xdirflag) > 0 {
            1
        } else {
            -1
        };
        while y < yend {
            y += 1;
            if d < 0 {
                d += incr1;
            } else {
                x += xstep;
                d += incr2;
            }
            let wstart = x.wrapping_sub(wid / 2);
            for w in wstart..wstart.wrapping_add(wid) {
                gd_image_set_pixel(im, w, y, color);
            }
        }
    }
}

/// `gdImageDashedLine`: a line drawn `gdDashSize` pixels on, then off.
/// Not clipped (gdImageSetPixel checks each pixel).
pub(crate) fn gd_image_dashed_line(
    im: &mut GdImage,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    color: i32,
) {
    let mut dash_step = 0;
    let mut on = true;
    let thick = im.thick;

    let dx = x2.wrapping_sub(x1).wrapping_abs();
    let dy = y2.wrapping_sub(y1).wrapping_abs();
    if dy <= dx {
        // More-or-less horizontal. use wid for vertical stroke
        // 2.0.12: Michael Schwartz: divide rather than multiply;
        // TBB: but watch out for /0!
        let as_ = f64::from(dy).atan2(f64::from(dx)).sin();
        let wid = if as_ != 0.0 {
            double_to_int(f64::from(thick) / as_)
        } else {
            1
        };
        let vert = true;

        let mut d = 2 * dy - dx;
        let incr1 = 2 * dy;
        let incr2 = 2 * (dy - dx);
        let (mut x, mut y, ydirflag, xend);
        if x1 > x2 {
            x = x2;
            y = y2;
            ydirflag = -1;
            xend = x1;
        } else {
            x = x1;
            y = y1;
            ydirflag = 1;
            xend = x2;
        }
        dashed_set(im, x, y, color, &mut on, &mut dash_step, wid, vert);
        let ystep = if y2.wrapping_sub(y1).wrapping_mul(ydirflag) > 0 {
            1
        } else {
            -1
        };
        while x < xend {
            x += 1;
            if d < 0 {
                d += incr1;
            } else {
                y += ystep;
                d += incr2;
            }
            dashed_set(im, x, y, color, &mut on, &mut dash_step, wid, vert);
        }
    } else {
        // 2.0.12: Michael Schwartz: divide rather than multiply;
        // TBB: but watch out for /0!
        let as_ = f64::from(dy).atan2(f64::from(dx)).sin();
        let wid = if as_ != 0.0 {
            double_to_int(f64::from(thick) / as_)
        } else {
            1
        };
        let vert = false;

        let mut d = 2 * dx - dy;
        let incr1 = 2 * dx;
        let incr2 = 2 * (dx - dy);
        let (mut x, mut y, yend, xdirflag);
        if y1 > y2 {
            y = y2;
            x = x2;
            yend = y1;
            xdirflag = -1;
        } else {
            y = y1;
            x = x1;
            yend = y2;
            xdirflag = 1;
        }
        dashed_set(im, x, y, color, &mut on, &mut dash_step, wid, vert);
        let xstep = if x2.wrapping_sub(x1).wrapping_mul(xdirflag) > 0 {
            1
        } else {
            -1
        };
        while y < yend {
            y += 1;
            if d < 0 {
                d += incr1;
            } else {
                x += xstep;
                d += incr2;
            }
            dashed_set(im, x, y, color, &mut on, &mut dash_step, wid, vert);
        }
    }
}

/// `dashedSet`.
fn dashed_set(
    im: &mut GdImage,
    x: i32,
    y: i32,
    color: i32,
    on_p: &mut bool,
    dash_step_p: &mut i32,
    wid: i32,
    vert: bool,
) {
    let mut dash_step = *dash_step_p;
    let mut on = *on_p;

    dash_step += 1;
    if dash_step == GD_DASH_SIZE {
        dash_step = 0;
        on = !on;
    }
    if on {
        if vert {
            let wstart = y.wrapping_sub(wid / 2);
            for w in wstart..wstart.wrapping_add(wid) {
                gd_image_set_pixel(im, x, w, color);
            }
        } else {
            let wstart = x.wrapping_sub(wid / 2);
            for w in wstart..wstart.wrapping_add(wid) {
                gd_image_set_pixel(im, w, y, color);
            }
        }
    }
    *dash_step_p = dash_step;
    *on_p = on;
}

// ===========================================================================
// Bitmap-font text
// ===========================================================================

/// `f->data[i]`, 0 past the end of the font data.
fn font_bit(f: &GdFont, i: i32) -> bool {
    usize::try_from(i)
        .ok()
        .and_then(|i| f.data.get(i))
        .is_some_and(|&b| b != 0)
}

/// `gdImageChar`: draws character `c` of font `f` with its top left at
/// (x, y).
pub(crate) fn gd_image_char(im: &mut GdImage, f: &GdFont, x: i32, y: i32, c: i32, color: i32) {
    let xuppper = if x > i32::MAX - f.w {
        i32::MAX
    } else {
        x + f.w
    };
    let yuppper = if y > i32::MAX - f.h {
        i32::MAX
    } else {
        y + f.h
    };
    let mut cx = 0;
    let mut cy = 0;
    if c < f.offset || c >= f.offset.wrapping_add(f.nchars) {
        return;
    }
    let fline = (c - f.offset).wrapping_mul(f.h).wrapping_mul(f.w);
    let mut py = y;
    while py < yuppper {
        let mut px = x;
        while px < xuppper {
            if font_bit(f, fline.wrapping_add(cy * f.w).wrapping_add(cx)) {
                gd_image_set_pixel(im, px, py, color);
            }
            cx += 1;
            px += 1;
        }
        cx = 0;
        cy += 1;
        py += 1;
    }
}

/// `gdImageCharUp`: draws character `c` rotated 90° counter-clockwise,
/// with its bottom left at (x, y).
pub(crate) fn gd_image_char_up(im: &mut GdImage, f: &GdFont, x: i32, y: i32, c: i32, color: i32) {
    let xuppper = if x > i32::MAX - f.h {
        i32::MAX
    } else {
        x + f.h
    };
    let ylower = if y < i32::MIN + f.w {
        i32::MIN
    } else {
        y - f.w
    };
    let mut cx = 0;
    let mut cy = 0;
    if c < f.offset || c >= f.offset.wrapping_add(f.nchars) {
        return;
    }
    let fline = (c - f.offset).wrapping_mul(f.h).wrapping_mul(f.w);
    let mut py = y;
    while py > ylower {
        let mut px = x;
        while px < xuppper {
            if font_bit(f, fline.wrapping_add(cy * f.w).wrapping_add(cx)) {
                gd_image_set_pixel(im, px, py, color);
            }
            cy += 1;
            px += 1;
        }
        cy = 0;
        cx += 1;
        py -= 1;
    }
}

/// The bytes of a C string: up to the first NUL.
fn c_str(s: &[u8]) -> &[u8] {
    match s.iter().position(|&c| c == 0) {
        Some(n) => &s[..n],
        None => s,
    }
}

/// `gdImageString`: draws the string `s` (up to its first NUL) left to
/// right.
pub(crate) fn gd_image_string(
    im: &mut GdImage,
    f: &GdFont,
    mut x: i32,
    y: i32,
    s: &[u8],
    color: i32,
) {
    for &ch in c_str(s) {
        gd_image_char(im, f, x, y, i32::from(ch), color);
        x = x.wrapping_add(f.w);
    }
}

/// `gdImageStringUp`: draws the string `s` (up to its first NUL) bottom to
/// top.
pub(crate) fn gd_image_string_up(
    im: &mut GdImage,
    f: &GdFont,
    x: i32,
    mut y: i32,
    s: &[u8],
    color: i32,
) {
    for &ch in c_str(s) {
        gd_image_char_up(im, f, x, y, i32::from(ch), color);
        y = y.wrapping_sub(f.w);
    }
}

/// `strlen16`.
fn strlen16(s: &[u16]) -> usize {
    s.iter().position(|&c| c == 0).unwrap_or(s.len())
}

/// `gdImageString16`: [`gd_image_string`] for 16-bit characters.
pub(crate) fn gd_image_string16(
    im: &mut GdImage,
    f: &GdFont,
    mut x: i32,
    y: i32,
    s: &[u16],
    color: i32,
) {
    for &ch in &s[..strlen16(s)] {
        gd_image_char(im, f, x, y, i32::from(ch), color);
        x = x.wrapping_add(f.w);
    }
}

/// `gdImageStringUp16`: [`gd_image_string_up`] for 16-bit characters.
pub(crate) fn gd_image_string_up16(
    im: &mut GdImage,
    f: &GdFont,
    x: i32,
    mut y: i32,
    s: &[u16],
    color: i32,
) {
    for &ch in &s[..strlen16(s)] {
        gd_image_char_up(im, f, x, y, i32::from(ch), color);
        y = y.wrapping_sub(f.w);
    }
}

/// `lsqrt`: `(long)sqrt((double)n)`.
#[must_use]
pub(crate) fn lsqrt(n: i64) -> i64 {
    double_to_long((n as f64).sqrt())
}

// ===========================================================================
// Arcs and ellipses
// ===========================================================================

/// `gdImageArc`: the outline of an arc from `s` to `e` degrees.
pub(crate) fn gd_image_arc(
    im: &mut GdImage,
    cx: i32,
    cy: i32,
    w: i32,
    h: i32,
    s: i32,
    e: i32,
    color: i32,
) {
    gd_image_filled_arc(im, cx, cy, w, h, s, e, color, GD_NO_FILL);
}

/// Writes `pts[i]`, growing the array if C's fixed `pts[363]` would be
/// overrun.
fn pt_set(pts: &mut Vec<GdPoint>, i: i32, x: i32, y: i32) {
    let Ok(i) = usize::try_from(i) else {
        return;
    };
    if i >= pts.len() {
        pts.resize(i + 1, GdPoint::default());
    }
    pts[i] = GdPoint { x, y };
}

/// Writes `pts[i].x`.
fn pt_set_x(pts: &mut Vec<GdPoint>, i: i32, x: i32) {
    let Ok(iu) = usize::try_from(i) else {
        return;
    };
    if iu >= pts.len() {
        pts.resize(iu + 1, GdPoint::default());
    }
    pts[iu].x = x;
}

/// Reads `pts[i]`.
fn pt_get(pts: &[GdPoint], i: i32) -> GdPoint {
    usize::try_from(i)
        .ok()
        .and_then(|i| pts.get(i))
        .copied()
        .unwrap_or_default()
}

/// `gdImageFilledArc`: an arc, pie slice or chord from `s` to `e` degrees
/// (clockwise from 3 o'clock), outlined or filled according to `style`
/// (`gdArc`/`gdPie`, `gdChord`, `gdNoFill`, `gdEdged`).
pub(crate) fn gd_image_filled_arc(
    im: &mut GdImage,
    cx: i32,
    cy: i32,
    w: i32,
    h: i32,
    mut s: i32,
    mut e: i32,
    color: i32,
    style: i32,
) {
    let mut pts = vec![GdPoint::default(); 363];
    let (mut lx, mut ly) = (0, 0);
    let (mut fx, mut fy) = (0, 0);
    let (mut startx, mut starty, mut endx, mut endy) = (-1, -1, -1, -1);

    if (s % 360) == (e % 360) {
        s = 0;
        e = 360;
    } else {
        if s > 360 {
            s %= 360;
        }

        if e > 360 {
            e %= 360;
        }

        while s < 0 {
            s += 360;
        }

        while e < s {
            e += 360;
        }
        if s == e {
            s = 0;
            e = 360;
        }
    }

    let mut i = s;
    let mut pti: i32 = 1;
    while i <= e {
        let k = (i % 360) as usize;
        let x = ((i64::from(GD_COS_T[k]) * i64::from(w) / (2 * 1024)) + i64::from(cx)) as i32;
        let y = ((i64::from(GD_SIN_T[k]) * i64::from(h) / (2 * 1024)) + i64::from(cy)) as i32;
        endx = x;
        endy = y;
        if i != s {
            if style & GD_CHORD == 0 {
                if style & GD_NO_FILL != 0 {
                    gd_image_line(im, lx, ly, x, y, color);
                } else if y == ly {
                    pti -= 1; // don't add this point
                    if ((i > 270 || i < 90) && x > lx) || ((i > 90 && i < 270) && x < lx) {
                        // replace the old x coord, if increasing on the
                        // right side or decreasing on the left side
                        pt_set_x(&mut pts, pti, x);
                    }
                } else {
                    pt_set(&mut pts, pti, x, y);
                }
            }
        } else {
            fx = x;
            fy = y;
            if style & (GD_CHORD | GD_NO_FILL) == 0 {
                pt_set(&mut pts, 0, cx, cy);
                startx = x;
                starty = y;
                pt_set(&mut pts, pti, x, y);
            }
        }
        lx = x;
        ly = y;
        i += 1;
        pti += 1;
    }
    if style & GD_CHORD != 0 {
        if style & GD_NO_FILL != 0 {
            if style & GD_EDGED != 0 {
                gd_image_line(im, cx, cy, lx, ly, color);
                gd_image_line(im, cx, cy, fx, fy, color);
            }
            gd_image_line(im, fx, fy, lx, ly, color);
        } else {
            pt_set(&mut pts, 0, fx, fy);
            pt_set(&mut pts, 1, lx, ly);
            pt_set(&mut pts, 2, cx, cy);
            gd_image_filled_polygon(im, &pts, 3, color);
        }
    } else if style & GD_NO_FILL != 0 {
        if style & GD_EDGED != 0 {
            gd_image_line(im, cx, cy, lx, ly, color);
            gd_image_line(im, cx, cy, fx, fy, color);
        }
    } else {
        if e - s < 360 {
            let p1 = pt_get(&pts, 1);
            if p1.x != startx && p1.y == starty {
                // start point has been removed due to y-coord fix => insert it
                let mut j = pti;
                while j > 1 {
                    let prev = pt_get(&pts, j - 1);
                    pt_set(&mut pts, j, prev.x, prev.y);
                    j -= 1;
                }
                pt_set(&mut pts, 1, startx, starty);
                pti += 1;
            }
            let plast = pt_get(&pts, pti - 1);
            if plast.x != endx && plast.y == endy {
                // end point has been removed due to y-coord fix => insert it
                pt_set(&mut pts, pti, endx, endy);
                pti += 1;
            }
        }
        pt_set(&mut pts, pti, cx, cy);
        gd_image_filled_polygon(im, &pts, pti + 1, color);
    }
}

/// `gdImageEllipse`: the outline of an ellipse centered on (mx, my).
pub(crate) fn gd_image_ellipse(im: &mut GdImage, mx: i32, my: i32, w: i32, h: i32, c: i32) {
    let a: i64 = i64::from(w >> 1);
    let b: i64 = i64::from(h >> 1);
    if overflow_mul3(a as i32, b as i32, b as i32) || overflow_mul3(b as i32, a as i32, a as i32) {
        return;
    }
    gd_image_set_pixel(im, (i64::from(mx) + a) as i32, my, c);
    gd_image_set_pixel(im, (i64::from(mx) - a) as i32, my, c);
    let mut mx1: i32 = (i64::from(mx) - a) as i32;
    let mut my1: i32 = my;
    let mut mx2: i32 = (i64::from(mx) + a) as i32;
    let mut my2: i32 = my;

    let aq = a * a;
    let bq = b * b;
    let dx = aq << 1;
    let dy = bq << 1;
    let mut r = a * bq;
    let mut rx = r << 1;
    let mut ry: i64 = 0;
    let mut x: i32 = a as i32;
    while x > 0 {
        if r > 0 {
            my1 = my1.wrapping_add(1);
            my2 = my2.wrapping_sub(1);
            ry += dx;
            r -= ry;
        }
        if r <= 0 {
            x -= 1;
            mx1 = mx1.wrapping_add(1);
            mx2 = mx2.wrapping_sub(1);
            rx -= dy;
            r += rx;
        }
        gd_image_set_pixel(im, mx1, my1, c);
        gd_image_set_pixel(im, mx1, my2, c);
        gd_image_set_pixel(im, mx2, my1, c);
        gd_image_set_pixel(im, mx2, my2, c);
    }
}

/// `gdImageFilledEllipse`: a filled ellipse centered on (mx, my).
pub(crate) fn gd_image_filled_ellipse(im: &mut GdImage, mx: i32, my: i32, w: i32, h: i32, c: i32) {
    let a: i64 = i64::from(w >> 1);
    let b: i64 = i64::from(h >> 1);
    if overflow_mul3(a as i32, b as i32, b as i32) || overflow_mul3(b as i32, a as i32, a as i32) {
        return;
    }
    // for (x = mx - a; x <= mx + a; x++): x is an int compared with a
    // 64-bit bound.
    let mut xx = i64::from((i64::from(mx) - a) as i32);
    while xx <= i64::from(mx) + a {
        gd_image_set_pixel(im, xx as i32, my, c);
        xx += 1;
    }

    let mut mx1: i32 = (i64::from(mx) - a) as i32;
    let mut my1: i32 = my;
    let mut mx2: i32 = (i64::from(mx) + a) as i32;
    let mut my2: i32 = my;

    let aq = a * a;
    let bq = b * b;
    let dx = aq << 1;
    let dy = bq << 1;
    let mut r = a * bq;
    let mut rx = r << 1;
    let mut ry: i64 = 0;
    let mut x: i32 = a as i32;
    let mut old_y2: i32 = -2;
    while x > 0 {
        if r > 0 {
            my1 = my1.wrapping_add(1);
            my2 = my2.wrapping_sub(1);
            ry += dx;
            r -= ry;
        }
        if r <= 0 {
            x -= 1;
            mx1 = mx1.wrapping_add(1);
            mx2 = mx2.wrapping_sub(1);
            rx -= dy;
            r += rx;
        }
        if old_y2 != my2 {
            for i in mx1..=mx2 {
                gd_image_set_pixel(im, i, my1, c);
                gd_image_set_pixel(im, i, my2, c);
            }
        }
        old_y2 = my2;
    }
}

// ===========================================================================
// Flood fills
// ===========================================================================

/// `gdImageFillToBorder`: fills outward from (x, y) until pixels of color
/// `border` (recursive, as in C).
pub(crate) fn gd_image_fill_to_border(
    im: &mut GdImage,
    mut x: i32,
    mut y: i32,
    border: i32,
    color: i32,
) {
    if border < 0 || color < 0 {
        // Refuse to fill to a non-solid border
        return;
    }

    if im.true_color == 0
        && (color > (im.colors_total - 1) || border > (im.colors_total - 1) || color < 0)
    {
        return;
    }

    let mut left_limit = -1;

    let restore_alpha_blending = im.alpha_blending_flag;
    im.alpha_blending_flag = 0;

    if x >= im.sx {
        x = im.sx - 1;
    } else if x < 0 {
        x = 0;
    }
    if y >= im.sy {
        y = im.sy - 1;
    } else if y < 0 {
        y = 0;
    }

    // Seek left
    let mut i = x;
    while i >= 0 {
        if gd_image_get_pixel(im, i, y) == border {
            break;
        }
        gd_image_set_pixel(im, i, y, color);
        left_limit = i;
        i -= 1;
    }
    if left_limit == -1 {
        im.alpha_blending_flag = restore_alpha_blending;
        return;
    }
    // Seek right
    let mut right_limit = x;
    let mut i = x + 1;
    while i < im.sx {
        if gd_image_get_pixel(im, i, y) == border {
            break;
        }
        gd_image_set_pixel(im, i, y, color);
        right_limit = i;
        i += 1;
    }
    // Look at lines above and below and start paints
    // Above
    if y > 0 {
        let mut last_border = true;
        for i in left_limit..=right_limit {
            let c = gd_image_get_pixel(im, i, y - 1);
            if last_border {
                if c != border && c != color {
                    gd_image_fill_to_border(im, i, y - 1, border, color);
                    last_border = false;
                }
            } else if c == border || c == color {
                last_border = true;
            }
        }
    }
    // Below
    if y < im.sy - 1 {
        let mut last_border = true;
        for i in left_limit..=right_limit {
            let c = gd_image_get_pixel(im, i, y + 1);
            if last_border {
                if c != border && c != color {
                    gd_image_fill_to_border(im, i, y + 1, border, color);
                    last_border = false;
                }
            } else if c == border || c == color {
                last_border = true;
            }
        }
    }
    im.alpha_blending_flag = restore_alpha_blending;
}

/// `gdImageTileGet`: the color the tile gives (x, y), resolved into `im`.
fn gd_image_tile_get(im: &mut GdImage, tile: &GdImage, x: i32, y: i32) -> i32 {
    if gd_image_sx(tile) <= 0 || gd_image_sy(tile) <= 0 {
        // C divides by zero here.
        return im.transparent;
    }
    let srcx = x % gd_image_sx(tile);
    let srcy = y % gd_image_sy(tile);
    let p = gd_image_get_pixel(tile, srcx, srcy);
    if p == tile.transparent {
        im.transparent
    } else if im.true_color != 0 {
        if tile.true_color != 0 {
            p
        } else {
            gd_true_color_alpha(
                gd_image_red(tile, p),
                gd_image_green(tile, p),
                gd_image_blue(tile, p),
                gd_image_alpha(tile, p),
            )
        }
    } else if tile.true_color != 0 {
        gd_image_color_resolve_alpha(
            im,
            gd_true_color_get_red(p),
            gd_true_color_get_green(p),
            gd_true_color_get_blue(p),
            gd_true_color_get_alpha(p),
        )
    } else {
        gd_image_color_resolve_alpha(
            im,
            gd_image_red(tile, p),
            gd_image_green(tile, p),
            gd_image_blue(tile, p),
            gd_image_alpha(tile, p),
        )
    }
}

/// `struct seg`: a filled segment on the fill stack.
#[derive(Clone, Copy)]
struct Seg {
    y: i32,
    xl: i32,
    xr: i32,
    dy: i32,
}

/// The segment stack of gdImageFill: C allocates `FILL_MAX` entries and
/// silently drops pushes beyond them.
struct FillStack {
    segs: Vec<Seg>,
    fill_max: usize,
    wy2: i32,
}

impl FillStack {
    /// Allocates the stack as C's `gdMalloc(sizeof(struct seg) * FILL_MAX)`
    /// does; None where that allocation fails.
    fn new(fill_max: i32, wy2: i32) -> Option<Self> {
        let fill_max = usize::try_from(fill_max).unwrap_or(0);
        let mut segs = Vec::new();
        segs.try_reserve_exact(fill_max).ok()?;
        Some(FillStack {
            segs,
            fill_max,
            wy2,
        })
    }

    /// `FILL_PUSH(Y, XL, XR, DY)`.
    fn push(&mut self, y: i32, xl: i32, xr: i32, dy: i32) {
        if self.segs.len() < self.fill_max
            && y.wrapping_add(dy) >= 0
            && y.wrapping_add(dy) < self.wy2
        {
            self.segs.push(Seg { y, xl, xr, dy });
        }
    }

    /// `FILL_POP(Y, XL, XR, DY)`: `(y + dy, xl, xr, dy)`.
    fn pop(&mut self) -> Option<(i32, i32, i32, i32)> {
        let s = self.segs.pop()?;
        Some((s.y.wrapping_add(s.dy), s.xl, s.xr, s.dy))
    }
}

/// `gdImageFill`: flood fills the region of the color at (x, y) with `nc`
/// (or the tile, for `gdTiled`).
pub(crate) fn gd_image_fill(im: &mut GdImage, mut x: i32, mut y: i32, nc: i32) {
    if im.true_color == 0 && nc > (im.colors_total - 1) {
        return;
    }

    let alphablending_bak = im.alpha_blending_flag;
    im.alpha_blending_flag = 0;

    if nc == GD_TILED {
        gd_image_fill_tiled(im, x, y, nc);
        im.alpha_blending_flag = alphablending_bak;
        return;
    }

    let wx2 = im.sx;
    let wy2 = im.sy;
    let oc = gd_image_get_pixel(im, x, y); // old pixel value
    if oc == nc || x < 0 || x > wx2 || y < 0 || y > wy2 {
        im.alpha_blending_flag = alphablending_bak;
        return;
    }

    // Do not use the 4 neighbors implementation with small images
    if im.sx < 4 {
        let (mut ix, mut iy) = (x, y);
        'done: loop {
            loop {
                let c = gd_image_get_pixel(im, ix, iy);
                if c != oc {
                    break 'done;
                }
                gd_image_set_pixel(im, ix, iy, nc);
                let cont = ix < im.sx - 1;
                ix += 1;
                if !cont {
                    break;
                }
            }
            ix = x;
            let cont = iy < im.sy - 1;
            iy += 1;
            if !cont {
                break;
            }
        }
        im.alpha_blending_flag = alphablending_bak;
        return;
    }

    if overflow2(im.sy, im.sx) {
        return;
    }

    // sizeof(struct seg)
    if overflow2(16, (im.sy * im.sx) / 4) {
        return;
    }

    let Some(mut stack) = FillStack::new((im.sy * im.sx) / 4, wy2) else {
        return;
    };

    // required!
    stack.push(y, x, x, 1);
    // seed segment (popped 1st)
    stack.push(y + 1, x, x, -1);
    while let Some((py, x1, x2, dy)) = stack.pop() {
        y = py;
        x = x1;
        while x >= 0 && gd_image_get_pixel(im, x, y) == oc {
            gd_image_set_pixel(im, x, y, nc);
            x -= 1;
        }
        let mut skip = x >= x1;
        let mut l = 0;
        if !skip {
            l = x + 1;

            // leak on left?
            if l < x1 {
                stack.push(y, l, x1 - 1, -dy);
            }
            x = x1 + 1;
        }
        loop {
            if !skip {
                while x <= wx2 && gd_image_get_pixel(im, x, y) == oc {
                    gd_image_set_pixel(im, x, y, nc);
                    x += 1;
                }
                stack.push(y, l, x - 1, dy);
                // leak on right?
                if x > x2 + 1 {
                    stack.push(y, x2 + 1, x - 1, -dy);
                }
            }
            skip = false;
            // skip:
            x += 1;
            while x <= x2 && gd_image_get_pixel(im, x, y) != oc {
                x += 1;
            }

            l = x;
            if x > x2 {
                break;
            }
        }
    }

    im.alpha_blending_flag = alphablending_bak;
}

/// `_gdImageFillTiled`: the flood fill with the tile; `pts` marks the
/// pixels already painted, since a tile may repaint the old color.
fn gd_image_fill_tiled(im: &mut GdImage, mut x: i32, mut y: i32, nc: i32) {
    let Some(tile) = im.tile.take() else {
        return;
    };
    fill_tiled_with(im, &tile, &mut x, &mut y, nc);
    im.tile = Some(tile);
}

fn fill_tiled_with(im: &mut GdImage, tile: &GdImage, x: &mut i32, y: &mut i32, nc: i32) {
    let wx2 = im.sx;
    let wy2 = im.sy;
    let oc = gd_image_get_pixel(im, *x, *y);
    if oc == nc || *x < 0 || *x > wx2 || *y < 0 || *y > wy2 {
        return;
    }

    if overflow2(im.sy, im.sx) {
        return;
    }

    // sizeof(struct seg)
    if overflow2(16, (im.sy * im.sx) / 4) {
        return;
    }

    let Some(mut pts) = gd_calloc::<u8>((im.sy * im.sx) as usize) else {
        return;
    };

    let Some(mut stack) = FillStack::new((im.sy * im.sx) / 4, wy2) else {
        return;
    };

    let oc = gd_image_get_pixel(im, *x, *y);

    // pts[y + x * wy2]: out of range reads as unset (C reads past the
    // buffer when the seed is at x == sx).
    let idx = |x: i32, y: i32| usize::try_from(y.wrapping_add(x.wrapping_mul(wy2))).ok();
    let pt =
        |pts: &[u8], x: i32, y: i32| idx(x, y).and_then(|i| pts.get(i)).is_some_and(|&v| v != 0);
    let mark = |pts: &mut [u8], x: i32, y: i32| {
        if let Some(v) = idx(x, y).and_then(|i| pts.get_mut(i)) {
            *v = 1;
        }
    };

    // required!
    stack.push(*y, *x, *x, 1);
    // seed segment (popped 1st)
    stack.push(*y + 1, *x, *x, -1);
    while let Some((py, x1, x2, dy)) = stack.pop() {
        let y = py;
        let mut x = x1;
        while x >= 0 && (!pt(&pts, x, y) && gd_image_get_pixel(im, x, y) == oc) {
            let c = gd_image_tile_get(im, tile, x, y);
            mark(&mut pts, x, y);
            gd_image_set_pixel(im, x, y, c);
            x -= 1;
        }
        let mut skip = x >= x1;
        let mut l = 0;
        if !skip {
            l = x + 1;

            // leak on left?
            if l < x1 {
                stack.push(y, l, x1 - 1, -dy);
            }
            x = x1 + 1;
        }
        loop {
            if !skip {
                while x < wx2 && (!pt(&pts, x, y) && gd_image_get_pixel(im, x, y) == oc) {
                    let c = gd_image_tile_get(im, tile, x, y);
                    mark(&mut pts, x, y);
                    gd_image_set_pixel(im, x, y, c);
                    x += 1;
                }
                stack.push(y, l, x - 1, dy);
                // leak on right?
                if x > x2 + 1 {
                    stack.push(y, x2 + 1, x - 1, -dy);
                }
            }
            skip = false;
            // skip:
            x += 1;
            while x <= x2 && (pt(&pts, x, y) || gd_image_get_pixel(im, x, y) != oc) {
                x += 1;
            }
            l = x;
            if x > x2 {
                break;
            }
        }
    }
}

// ===========================================================================
// Rectangles
// ===========================================================================

/// `gdImageRectangle`: the outline of a rectangle, `thick` pixels wide.
pub(crate) fn gd_image_rectangle(
    im: &mut GdImage,
    mut x1: i32,
    mut y1: i32,
    mut x2: i32,
    mut y2: i32,
    color: i32,
) {
    let thick = im.thick;

    if x1 == x2 && y1 == y2 && thick == 1 {
        gd_image_set_pixel(im, x1, y1, color);
        return;
    }

    if y2 < y1 {
        std::mem::swap(&mut y1, &mut y2);
    }

    if x2 < x1 {
        std::mem::swap(&mut x1, &mut x2);
    }

    if thick > 1 {
        let half = thick >> 1;

        let x1ul = x1.wrapping_sub(half);
        let y1ul = y1.wrapping_sub(half);

        let x2lr = x2.wrapping_add(half);
        let y2lr = y2.wrapping_add(half);

        // cy = y1ul + thick; while (cy-- > y1ul): cy runs y1ul+thick-1 down
        // to y1ul; cx = x1ul - 1; while (cx++ < x2lr): cx runs x1ul to x2lr.
        let mut cy = y1ul.wrapping_add(thick);
        while cy > y1ul {
            cy -= 1;
            for cx in x1ul..=x2lr {
                gd_image_set_pixel(im, cx, cy, color);
            }
        }

        // cy = y2lr - thick; while (cy++ < y2lr)
        let mut cy = y2lr.wrapping_sub(thick);
        while cy < y2lr {
            cy += 1;
            for cx in x1ul..=x2lr {
                gd_image_set_pixel(im, cx, cy, color);
            }
        }

        // cy = y1ul + thick - 1; while (cy++ < y2lr - thick)
        let mut cy = y1ul.wrapping_add(thick).wrapping_sub(1);
        while cy < y2lr.wrapping_sub(thick) {
            cy += 1;
            // cx = x1ul - 1; while (cx++ < x1ul + thick)
            for cx in x1ul..=x1ul.wrapping_add(thick) {
                gd_image_set_pixel(im, cx, cy, color);
            }
        }

        let mut cy = y1ul.wrapping_add(thick).wrapping_sub(1);
        while cy < y2lr.wrapping_sub(thick) {
            cy += 1;
            // cx = x2lr - thick - 1; while (cx++ < x2lr)
            for cx in x2lr.wrapping_sub(thick)..=x2lr {
                gd_image_set_pixel(im, cx, cy, color);
            }
        }
    } else if x1 == x2 || y1 == y2 {
        gd_image_line(im, x1, y1, x2, y2, color);
    } else {
        gd_image_line(im, x1, y1, x2, y1, color);
        gd_image_line(im, x1, y2, x2, y2, color);
        gd_image_line(im, x1, y1 + 1, x1, y2 - 1, color);
        gd_image_line(im, x2, y1 + 1, x2, y2 - 1, color);
    }
}

/// Orders and clips the corners of a filled rectangle to the image.
fn filled_rect_bounds(
    im: &GdImage,
    mut x1: i32,
    mut y1: i32,
    mut x2: i32,
    mut y2: i32,
) -> (i32, i32, i32, i32) {
    if x1 > x2 {
        std::mem::swap(&mut x1, &mut x2);
    }

    if y1 > y2 {
        std::mem::swap(&mut y1, &mut y2);
    }

    if x1 < 0 {
        x1 = 0;
    }

    if x2 >= gd_image_sx(im) {
        x2 = gd_image_sx(im) - 1;
    }

    if y1 < 0 {
        y1 = 0;
    }

    if y2 >= gd_image_sy(im) {
        y2 = gd_image_sy(im) - 1;
    }
    (x1, y1, x2, y2)
}

/// `_gdImageFilledHRectangle`: column by column.
fn gd_image_filled_h_rectangle(im: &mut GdImage, x1: i32, y1: i32, x2: i32, y2: i32, color: i32) {
    if x1 == x2 && y1 == y2 {
        gd_image_set_pixel(im, x1, y1, color);
        return;
    }
    let (x1, y1, x2, y2) = filled_rect_bounds(im, x1, y1, x2, y2);
    for x in x1..=x2 {
        for y in y1..=y2 {
            gd_image_set_pixel(im, x, y, color);
        }
    }
}

/// `_gdImageFilledVRectangle`: row by row.
fn gd_image_filled_v_rectangle(im: &mut GdImage, x1: i32, y1: i32, x2: i32, y2: i32, color: i32) {
    if x1 == x2 && y1 == y2 {
        gd_image_set_pixel(im, x1, y1, color);
        return;
    }
    let (x1, y1, x2, y2) = filled_rect_bounds(im, x1, y1, x2, y2);
    for y in y1..=y2 {
        for x in x1..=x2 {
            gd_image_set_pixel(im, x, y, color);
        }
    }
}

/// `gdImageFilledRectangle`.
pub(crate) fn gd_image_filled_rectangle(
    im: &mut GdImage,
    x1: i32,
    y1: i32,
    x2: i32,
    y2: i32,
    color: i32,
) {
    gd_image_filled_v_rectangle(im, x1, y1, x2, y2, color);
}

// ===========================================================================
// Cloning and copying
// ===========================================================================

/// `gdImageClone`: a deep copy of `src`, brush and tile included.
pub(crate) fn gd_image_clone(src: &GdImage) -> Option<Box<GdImage>> {
    let mut dst = if src.true_color != 0 {
        gd_image_create_true_color(src.sx, src.sy)?
    } else {
        gd_image_create(src.sx, src.sy)?
    };

    if src.true_color == 0 {
        dst.colors_total = src.colors_total;
        dst.red = src.red;
        dst.green = src.green;
        dst.blue = src.blue;
        dst.alpha = src.alpha;
        dst.open = src.open;
        for (d, s) in dst.pixels.iter_mut().zip(&src.pixels) {
            let n = d.len().min(s.len());
            d[..n].copy_from_slice(&s[..n]);
        }
    } else {
        for (d, s) in dst.tpixels.iter_mut().zip(&src.tpixels) {
            let n = d.len().min(s.len());
            d[..n].copy_from_slice(&s[..n]);
        }
    }

    dst.interlace = src.interlace;

    dst.alpha_blending_flag = src.alpha_blending_flag;
    dst.save_alpha_flag = src.save_alpha_flag;
    dst.aa = src.aa;
    dst.aa_color = src.aa_color;
    dst.aa_dont_blend = src.aa_dont_blend;

    dst.cx1 = src.cx1;
    dst.cy1 = src.cy1;
    dst.cx2 = src.cx2;
    dst.cy2 = src.cy2;

    dst.res_x = src.res_x;
    dst.res_y = src.res_y;

    dst.palette_quantization_method = src.palette_quantization_method;
    dst.palette_quantization_speed = src.palette_quantization_speed;
    dst.palette_quantization_min_quality = src.palette_quantization_min_quality;
    dst.palette_quantization_max_quality = src.palette_quantization_max_quality;

    dst.interpolation_id = src.interpolation_id;
    dst.interpolation = src.interpolation;

    if let Some(brush) = &src.brush {
        dst.brush = gd_image_clone(brush);
    }

    if let Some(tile) = &src.tile {
        dst.tile = gd_image_clone(tile);
    }

    if !src.style.is_empty() {
        gd_image_set_style(&mut dst, &src.style, src.style_length);
        dst.style_pos = src.style_pos;
    }

    dst.brush_color_map = src.brush_color_map;
    dst.tile_color_map = src.tile_color_map;

    // sizeof(int)
    if src.poly_allocated > 0 && !overflow2(4, src.poly_allocated) {
        let n = src.poly_allocated as usize;
        let mut ints = src.poly_ints.clone();
        ints.resize(n, 0);
        dst.poly_ints = ints;
        dst.poly_allocated = src.poly_allocated;
    }

    Some(dst)
}

/// The image a copy reads from: `src`, or `dst` itself for a `*_self` copy.
#[inline]
fn src_of<'a>(dst: &'a GdImage, src: Option<&'a GdImage>) -> &'a GdImage {
    src.unwrap_or(dst)
}

/// `gdImageCopy`: copies the `w`×`h` rectangle at (src_x, src_y) of `src`
/// to (dst_x, dst_y) of `dst`, skipping `src`'s transparent color.
pub(crate) fn gd_image_copy(
    dst: &mut GdImage,
    src: &GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    w: i32,
    h: i32,
) {
    image_copy(dst, Some(src), dst_x, dst_y, src_x, src_y, w, h);
}

/// `gdImageCopy(im, im, …)`.
pub(crate) fn gd_image_copy_self(
    im: &mut GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    w: i32,
    h: i32,
) {
    image_copy(im, None, dst_x, dst_y, src_x, src_y, w, h);
}

fn image_copy(
    dst: &mut GdImage,
    src: Option<&GdImage>,
    mut dst_x: i32,
    mut dst_y: i32,
    mut src_x: i32,
    mut src_y: i32,
    mut w: i32,
    mut h: i32,
) {
    let mut color_map = [-1i32; GD_MAX_COLORS];
    if !gd_image_clip_copy(
        dst, &mut dst_x, &mut dst_y, &mut src_x, &mut src_y, &mut w, &mut h,
    ) {
        return;
    }
    let same = src.is_none();
    if dst.true_color != 0 {
        // 2.0: much easier when the destination is truecolor.
        // 2.0.10: needs a transparent-index check that is still valid if
        // the source is not truecolor. Thanks to Frank Warmerdam.
        if src_of(dst, src).true_color != 0 {
            for y in 0..h {
                for x in 0..w {
                    let s = src_of(dst, src);
                    let c = gd_image_get_true_color_pixel(
                        s,
                        src_x.wrapping_add(x),
                        src_y.wrapping_add(y),
                    );
                    if c != s.transparent {
                        gd_image_set_pixel(dst, dst_x + x, dst_y + y, c);
                    }
                }
            }
        } else {
            // source is palette based
            for y in 0..h {
                for x in 0..w {
                    let s = src_of(dst, src);
                    let c = gd_image_get_pixel(s, src_x.wrapping_add(x), src_y.wrapping_add(y));
                    if c != s.transparent {
                        let (r, g, b, a) = palette_rgba(s, c);
                        gd_image_set_pixel(
                            dst,
                            dst_x + x,
                            dst_y + y,
                            gd_true_color_alpha(r, g, b, a),
                        );
                    }
                }
            }
        }
        return;
    }

    // Palette based to palette based
    let mut toy = dst_y;
    let mut y = src_y;
    while y < src_y.wrapping_add(h) {
        let mut tox = dst_x;
        let mut x = src_x;
        while x < src_x.wrapping_add(w) {
            let s = src_of(dst, src);
            let c = gd_image_get_pixel(s, x, y);
            // Added 7/24/95: support transparent copies
            if gd_image_get_transparent(s) == c {
                tox += 1;
                x += 1;
                continue;
            }
            // Have we established a mapping for this color?
            let map_to;
            if s.true_color != 0 {
                // 2.05: remap to the palette available in the destination
                // image. This is slow and works badly, but it beats
                // crashing! Thanks to Padhrig McCarthy.
                map_to = gd_image_color_resolve_alpha(
                    dst,
                    gd_true_color_get_red(c),
                    gd_true_color_get_green(c),
                    gd_true_color_get_blue(c),
                    gd_true_color_get_alpha(c),
                );
            } else if color_map_entry(&color_map, c) == -1 {
                // If it's the same image, mapping is trivial
                let nc = if same {
                    c
                } else {
                    // Get best match possible. This function never returns
                    // error.
                    let (r, g, b, a) = palette_rgba(s, c);
                    gd_image_color_resolve_alpha(dst, r, g, b, a)
                };
                if let Some(m) = usize::try_from(c).ok().and_then(|i| color_map.get_mut(i)) {
                    *m = nc;
                }
                map_to = nc;
            } else {
                map_to = color_map_entry(&color_map, c);
            }
            gd_image_set_pixel(dst, tox, toy, map_to);
            tox += 1;
            x += 1;
        }
        toy += 1;
        y += 1;
    }
}

/// `gdImageCopyMerge`: copies with `pct` percent opacity, resolving each
/// merged color in `dst`'s palette (truecolor values pass through).
pub(crate) fn gd_image_copy_merge(
    dst: &mut GdImage,
    src: &GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    w: i32,
    h: i32,
    pct: i32,
) {
    image_copy_merge(dst, Some(src), dst_x, dst_y, src_x, src_y, w, h, pct);
}

/// `gdImageCopyMerge(im, im, …)`.
pub(crate) fn gd_image_copy_merge_self(
    im: &mut GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    w: i32,
    h: i32,
    pct: i32,
) {
    image_copy_merge(im, None, dst_x, dst_y, src_x, src_y, w, h, pct);
}

fn image_copy_merge(
    dst: &mut GdImage,
    src: Option<&GdImage>,
    mut dst_x: i32,
    mut dst_y: i32,
    mut src_x: i32,
    mut src_y: i32,
    mut w: i32,
    mut h: i32,
    pct: i32,
) {
    if !gd_image_clip_copy(
        dst, &mut dst_x, &mut dst_y, &mut src_x, &mut src_y, &mut w, &mut h,
    ) {
        return;
    }
    let same = src.is_none();
    let fs = f64::from(pct) / 100.0;
    let fd = f64::from(100i32.wrapping_sub(pct)) / 100.0;
    let mut toy = dst_y;
    let mut y = src_y;
    while y < src_y.wrapping_add(h) {
        let mut tox = dst_x;
        let mut x = src_x;
        while x < src_x.wrapping_add(w) {
            let s = src_of(dst, src);
            let c = gd_image_get_pixel(s, x, y);
            // Added 7/24/95: support transparent copies
            if gd_image_get_transparent(s) == c {
                tox += 1;
                x += 1;
                continue;
            }
            // If it's the same image, mapping is trivial
            let nc = if same {
                c
            } else {
                let dc = gd_image_get_pixel(dst, tox, toy);

                let nc_r = double_to_int(
                    f64::from(gd_image_red(s, c)) * fs + f64::from(gd_image_red(dst, dc)) * fd,
                );
                let nc_g = double_to_int(
                    f64::from(gd_image_green(s, c)) * fs + f64::from(gd_image_green(dst, dc)) * fd,
                );
                let nc_b = double_to_int(
                    f64::from(gd_image_blue(s, c)) * fs + f64::from(gd_image_blue(dst, dc)) * fd,
                );

                // Find a reasonable color
                gd_image_color_resolve(dst, nc_r, nc_g, nc_b)
            };
            gd_image_set_pixel(dst, tox, toy, nc);
            tox += 1;
            x += 1;
        }
        toy += 1;
        y += 1;
    }
}

/// `gdImageCopyMergeGray`: as [`gd_image_copy_merge`], but the destination
/// pixels are first turned to grey, preserving the source hue.
pub(crate) fn gd_image_copy_merge_gray(
    dst: &mut GdImage,
    src: &GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    w: i32,
    h: i32,
    pct: i32,
) {
    image_copy_merge_gray(dst, Some(src), dst_x, dst_y, src_x, src_y, w, h, pct);
}

/// `gdImageCopyMergeGray(im, im, …)`.
pub(crate) fn gd_image_copy_merge_gray_self(
    im: &mut GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    w: i32,
    h: i32,
    pct: i32,
) {
    image_copy_merge_gray(im, None, dst_x, dst_y, src_x, src_y, w, h, pct);
}

fn image_copy_merge_gray(
    dst: &mut GdImage,
    src: Option<&GdImage>,
    mut dst_x: i32,
    mut dst_y: i32,
    mut src_x: i32,
    mut src_y: i32,
    mut w: i32,
    mut h: i32,
    pct: i32,
) {
    if !gd_image_clip_copy(
        dst, &mut dst_x, &mut dst_y, &mut src_x, &mut src_y, &mut w, &mut h,
    ) {
        return;
    }
    let same = src.is_none();
    let fs = f64::from(pct) / 100.0;
    let fd = f64::from(100i32.wrapping_sub(pct)) / 100.0;

    let mut toy = dst_y;
    let mut y = src_y;
    while y < src_y.wrapping_add(h) {
        let mut tox = dst_x;
        let mut x = src_x;
        while x < src_x.wrapping_add(w) {
            let s = src_of(dst, src);
            let c = gd_image_get_pixel(s, x, y);
            // Added 7/24/95: support transparent copies
            if gd_image_get_transparent(s) == c {
                tox += 1;
                x += 1;
                continue;
            }
            // If it's the same image, mapping is NOT trivial since we merge
            // with greyscale target, but if pct is 100, the grey value is
            // not used, so it becomes trivial. pjw 2.0.12.
            let nc = if same && pct == 100 {
                c
            } else {
                let dc = gd_image_get_pixel(dst, tox, toy);
                let g: f32 = (0.29900 * f64::from(gd_image_red(dst, dc))
                    + 0.58700 * f64::from(gd_image_green(dst, dc))
                    + 0.11400 * f64::from(gd_image_blue(dst, dc)))
                    as f32;
                let g = f64::from(g);

                let s = src_of(dst, src);
                let nc_r = double_to_int(f64::from(gd_image_red(s, c)) * fs + g * fd);
                let nc_g = double_to_int(f64::from(gd_image_green(s, c)) * fs + g * fd);
                let nc_b = double_to_int(f64::from(gd_image_blue(s, c)) * fs + g * fd);

                // First look for an exact match
                let mut nc = gd_image_color_exact(dst, nc_r, nc_g, nc_b);
                if nc == -1 {
                    // No, so try to allocate it
                    nc = gd_image_color_allocate(dst, nc_r, nc_g, nc_b);
                    // If we're out of colors, go for the closest color
                    if nc == -1 {
                        nc = gd_image_color_closest(dst, nc_r, nc_g, nc_b);
                    }
                }
                nc
            };
            gd_image_set_pixel(dst, tox, toy, nc);
            tox += 1;
            x += 1;
        }
        toy += 1;
        y += 1;
    }
}

/// `gdImageCopyResized`: copies the `src_w`×`src_h` rectangle of `src`
/// stretched to `dst_w`×`dst_h` in `dst`, by pixel replication.
pub(crate) fn gd_image_copy_resized(
    dst: &mut GdImage,
    src: &GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    dst_w: i32,
    dst_h: i32,
    src_w: i32,
    src_h: i32,
) {
    image_copy_resized(
        dst,
        Some(src),
        dst_x,
        dst_y,
        src_x,
        src_y,
        dst_w,
        dst_h,
        src_w,
        src_h,
    );
}

/// `gdImageCopyResized(im, im, …)`.
pub(crate) fn gd_image_copy_resized_self(
    im: &mut GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    dst_w: i32,
    dst_h: i32,
    src_w: i32,
    src_h: i32,
) {
    image_copy_resized(
        im, None, dst_x, dst_y, src_x, src_y, dst_w, dst_h, src_w, src_h,
    );
}

fn image_copy_resized(
    dst: &mut GdImage,
    src: Option<&GdImage>,
    mut dst_x: i32,
    mut dst_y: i32,
    mut src_x: i32,
    mut src_y: i32,
    mut dst_w: i32,
    mut dst_h: i32,
    mut src_w: i32,
    mut src_h: i32,
) {
    let mut color_map = [-1i32; GD_MAX_COLORS];
    let same = src.is_none();
    // We only need to use floating point to determine the correct stretch
    // vector for one line's worth.
    if overflow2(4, src_w) {
        return;
    }
    if overflow2(4, src_h) {
        return;
    }
    if !gd_image_clip_copy_resized(
        dst, &mut dst_x, &mut dst_y, &mut dst_w, &mut dst_h, &mut src_x, &mut src_y, &mut src_w,
        &mut src_h,
    ) {
        return;
    }
    if src_w <= 0 || src_h <= 0 {
        // C's gdMalloc(0) vectors are never read: the loops below are empty.
        return;
    }
    // Stretch vectors. Fixed by Mao Morimoto 2.0.16
    let stx: Vec<i32> = (0..src_w)
        .map(|i| dst_w.wrapping_mul(i + 1) / src_w - dst_w.wrapping_mul(i) / src_w)
        .collect();
    let sty: Vec<i32> = (0..src_h)
        .map(|i| dst_h.wrapping_mul(i + 1) / src_h - dst_h.wrapping_mul(i) / src_h)
        .collect();
    let mut toy = dst_y;
    let mut y = src_y;
    while y < src_y.wrapping_add(src_h) {
        let sty_y = sty[y.wrapping_sub(src_y) as usize];
        for _ydest in 0..sty_y {
            let mut tox = dst_x;
            let mut x = src_x;
            while x < src_x.wrapping_add(src_w) {
                let stx_x = stx[x.wrapping_sub(src_x) as usize];
                if stx_x == 0 {
                    x += 1;
                    continue;
                }
                let map_to;
                let s = src_of(dst, src);
                if dst.true_color != 0 {
                    if s.true_color == 0 {
                        let tmp = gd_image_get_pixel(s, x, y);
                        map_to = gd_image_get_true_color_pixel(s, x, y);
                        if gd_image_get_transparent(s) == tmp {
                            // 2.0.21, TK: not tox++
                            tox = tox.wrapping_add(stx_x);
                            x += 1;
                            continue;
                        }
                    } else {
                        // TK: old code follows
                        map_to = gd_image_get_true_color_pixel(s, x, y);
                        // Added 7/24/95: support transparent copies
                        if gd_image_get_transparent(s) == map_to {
                            // 2.0.21, TK: not tox++
                            tox = tox.wrapping_add(stx_x);
                            x += 1;
                            continue;
                        }
                    }
                } else {
                    let c = gd_image_get_pixel(s, x, y);
                    // Added 7/24/95: support transparent copies
                    if gd_image_get_transparent(s) == c {
                        tox = tox.wrapping_add(stx_x);
                        x += 1;
                        continue;
                    }
                    if s.true_color != 0 {
                        // Remap to the palette available in the destination
                        // image. This is slow and works badly.
                        map_to = gd_image_color_resolve_alpha(
                            dst,
                            gd_true_color_get_red(c),
                            gd_true_color_get_green(c),
                            gd_true_color_get_blue(c),
                            gd_true_color_get_alpha(c),
                        );
                    } else {
                        // Have we established a mapping for this color?
                        if color_map_entry(&color_map, c) == -1 {
                            // If it's the same image, mapping is trivial
                            let nc = if same {
                                c
                            } else {
                                // Find or create the best match
                                let (r, g, b, a) = (
                                    gd_image_red(s, c),
                                    gd_image_green(s, c),
                                    gd_image_blue(s, c),
                                    gd_image_alpha(s, c),
                                );
                                gd_image_color_resolve_alpha(dst, r, g, b, a)
                            };
                            if let Some(m) =
                                usize::try_from(c).ok().and_then(|i| color_map.get_mut(i))
                            {
                                *m = nc;
                            }
                        }
                        map_to = color_map_entry(&color_map, c);
                    }
                }
                for _ in 0..stx_x {
                    gd_image_set_pixel(dst, tox, toy, map_to);
                    tox += 1;
                }
                x += 1;
            }
            toy += 1;
        }
        y += 1;
    }
}

/// `gdImageCopyRotated`: copies the `src_width`×`src_height` rectangle of
/// `src` rotated by `angle` degrees, centered on (dst_x, dst_y).
pub(crate) fn gd_image_copy_rotated(
    dst: &mut GdImage,
    src: &GdImage,
    dst_x: f64,
    dst_y: f64,
    src_x: i32,
    src_y: i32,
    src_width: i32,
    src_height: i32,
    angle: i32,
) {
    let radius = f64::from(
        src_width
            .wrapping_mul(src_width)
            .wrapping_add(src_height.wrapping_mul(src_height)),
    )
    .sqrt();
    let a_cos = (f64::from(angle) * 0.017_453_292_5).cos();
    let a_sin = (f64::from(angle) * 0.017_453_292_5).sin();
    let sc_x = f64::from(src_x) + f64::from(src_width) / 2.0;
    let sc_y = f64::from(src_y) + f64::from(src_height) / 2.0;
    let mut cmap = [-1i32; GD_MAX_COLORS];
    let safe_max = f64::from(i32::MAX) / 2.0;
    let safe_min = f64::from(i32::MIN) / 2.0;

    // 2.0.34: transparency preservation. The transparentness of the
    // transparent color is more important than its hue.
    if src.transparent != -1 && dst.transparent == -1 {
        dst.transparent = src.transparent;
    }

    let mut dy_min = dst_y - radius;
    let mut dy_max = dst_y + radius;
    let mut dx_min = dst_x - radius;
    let mut dx_max = dst_x + radius;

    // clamp loop bounds so sx/sy casts are always safe
    if dx_min < safe_min + radius + sc_x {
        dx_min = safe_min + radius + sc_x;
    }
    if dx_max > safe_max - radius - sc_x {
        dx_max = safe_max - radius - sc_x;
    }
    if dy_min < safe_min + radius + sc_y {
        dy_min = safe_min + radius + sc_y;
    }
    if dy_max > safe_max - radius - sc_y {
        dy_max = safe_max - radius - sc_y;
    }

    let mut dy = dy_min;
    while dy <= dy_max {
        let mut dx = dx_min;
        while dx <= dx_max {
            let sxd = (dx - dst_x) * a_cos - (dy - dst_y) * a_sin;
            let syd = (dy - dst_y) * a_cos + (dx - dst_x) * a_sin;
            let sx = double_to_int(sxd + sc_x);
            let sy = double_to_int(syd + sc_y);
            if sx >= src_x
                && sx < src_x.wrapping_add(src_width)
                && sy >= src_y
                && sy < src_y.wrapping_add(src_height)
            {
                let c = gd_image_get_pixel(src, sx, sy);
                let (ix, iy) = (double_to_int(dx), double_to_int(dy));
                // 2.0.34: transparency wins
                if c == src.transparent {
                    let t = dst.transparent;
                    gd_image_set_pixel(dst, ix, iy, t);
                } else if src.true_color == 0 {
                    // Use a table to avoid an expensive lookup on every
                    // single pixel
                    if color_map_entry(&cmap, c) == -1 {
                        let v = gd_image_color_resolve_alpha(
                            dst,
                            gd_image_red(src, c),
                            gd_image_green(src, c),
                            gd_image_blue(src, c),
                            gd_image_alpha(src, c),
                        );
                        if let Some(m) = usize::try_from(c).ok().and_then(|i| cmap.get_mut(i)) {
                            *m = v;
                        }
                    }
                    let v = color_map_entry(&cmap, c);
                    gd_image_set_pixel(dst, ix, iy, v);
                } else {
                    let v = gd_image_color_resolve_alpha(
                        dst,
                        gd_image_red(src, c),
                        gd_image_green(src, c),
                        gd_image_blue(src, c),
                        gd_image_alpha(src, c),
                    );
                    gd_image_set_pixel(dst, ix, iy, v);
                }
            }
            dx += 1.0;
        }
        dy += 1.0;
    }
}

/// `gdImageCopyResampled`: copies the `src_w`×`src_h` rectangle of `src` to
/// `dst_w`×`dst_h` in `dst`, averaging the source pixels each destination
/// pixel covers (alpha weighted). Palette destinations fall back to
/// gdImageCopyResized.
pub(crate) fn gd_image_copy_resampled(
    dst: &mut GdImage,
    src: &GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    dst_w: i32,
    dst_h: i32,
    src_w: i32,
    src_h: i32,
) {
    image_copy_resampled(
        dst,
        Some(src),
        dst_x,
        dst_y,
        src_x,
        src_y,
        dst_w,
        dst_h,
        src_w,
        src_h,
    );
}

/// `gdImageCopyResampled(im, im, …)`.
pub(crate) fn gd_image_copy_resampled_self(
    im: &mut GdImage,
    dst_x: i32,
    dst_y: i32,
    src_x: i32,
    src_y: i32,
    dst_w: i32,
    dst_h: i32,
    src_w: i32,
    src_h: i32,
) {
    image_copy_resampled(
        im, None, dst_x, dst_y, src_x, src_y, dst_w, dst_h, src_w, src_h,
    );
}

fn image_copy_resampled(
    dst: &mut GdImage,
    src: Option<&GdImage>,
    mut dst_x: i32,
    mut dst_y: i32,
    mut src_x: i32,
    mut src_y: i32,
    mut dst_w: i32,
    mut dst_h: i32,
    mut src_w: i32,
    mut src_h: i32,
) {
    if dst.true_color == 0 {
        image_copy_resized(
            dst, src, dst_x, dst_y, src_x, src_y, dst_w, dst_h, src_w, src_h,
        );
        return;
    }
    if !gd_image_clip_copy_resized(
        dst, &mut dst_x, &mut dst_y, &mut dst_w, &mut dst_h, &mut src_x, &mut src_y, &mut src_w,
        &mut src_h,
    ) {
        return;
    }
    for y in dst_y..dst_y.wrapping_add(dst_h) {
        for x in dst_x..dst_x.wrapping_add(dst_w) {
            let mut spixels: f32 = 0.0;
            let (mut red, mut green, mut blue, mut alpha): (f32, f32, f32, f32) =
                (0.0, 0.0, 0.0, 0.0);
            let mut alpha_sum: f32 = 0.0;
            let mut contrib_sum: f32 = 0.0;
            let sy1: f32 = ((y - dst_y) as f32) * src_h as f32 / dst_h as f32;
            let sy2: f32 = ((y + 1 - dst_y) as f32) * src_h as f32 / dst_h as f32;
            let mut sy: f32 = sy1;
            loop {
                let yportion: f32;
                if sy.floor() == sy1.floor() {
                    let mut yp = (1.0_f64 - f64::from(sy - sy.floor())) as f32;
                    if yp > sy2 - sy1 {
                        yp = sy2 - sy1;
                    }
                    yportion = yp;
                    sy = sy.floor();
                } else if sy == sy2.floor() {
                    yportion = sy2 - sy2.floor();
                } else {
                    yportion = 1.0;
                }
                let sx1: f32 = ((x - dst_x) as f32) * src_w as f32 / dst_w as f32;
                let sx2: f32 = ((x + 1 - dst_x) as f32) * src_w as f32 / dst_w as f32;
                let mut sx: f32 = sx1;
                loop {
                    let xportion: f32;
                    if sx.floor() == sx1.floor() {
                        let mut xp = (1.0_f64 - f64::from(sx - sx.floor())) as f32;
                        if xp > sx2 - sx1 {
                            xp = sx2 - sx1;
                        }
                        xportion = xp;
                        sx = sx.floor();
                    } else if sx == sx2.floor() {
                        xportion = sx2 - sx2.floor();
                    } else {
                        xportion = 1.0;
                    }
                    let pcontribution: f32 = xportion * yportion;
                    let p = gd_image_get_true_color_pixel(
                        src_of(dst, src),
                        float_to_int(sx).wrapping_add(src_x),
                        float_to_int(sy).wrapping_add(src_y),
                    );

                    let alpha_factor: f32 =
                        (GD_ALPHA_MAX - gd_true_color_get_alpha(p)) as f32 * pcontribution;
                    red += gd_true_color_get_red(p) as f32 * alpha_factor;
                    green += gd_true_color_get_green(p) as f32 * alpha_factor;
                    blue += gd_true_color_get_blue(p) as f32 * alpha_factor;
                    alpha += gd_true_color_get_alpha(p) as f32 * pcontribution;
                    alpha_sum += alpha_factor;
                    contrib_sum += pcontribution;
                    spixels += xportion * yportion;
                    sx = (f64::from(sx) + 1.0) as f32;
                    // } while (sx < sx2): NaN ends the loop
                    if !(sx < sx2) {
                        break;
                    }
                }
                sy += 1.0_f32;
                if !(sy < sy2) {
                    break;
                }
            }

            if spixels != 0.0 {
                red /= spixels;
                green /= spixels;
                blue /= spixels;
                alpha /= spixels;
            }
            if alpha_sum != 0.0 {
                if contrib_sum != 0.0 {
                    alpha_sum /= contrib_sum;
                }
                red /= alpha_sum;
                green /= alpha_sum;
                blue /= alpha_sum;
            }
            // Round up closest next channel value and clamp to max channel
            // value
            red = if f64::from(red) >= 255.5 {
                255.0
            } else {
                (f64::from(red) + 0.5) as f32
            };
            blue = if f64::from(blue) >= 255.5 {
                255.0
            } else {
                (f64::from(blue) + 0.5) as f32
            };
            green = if f64::from(green) >= 255.5 {
                255.0
            } else {
                (f64::from(green) + 0.5) as f32
            };
            alpha = if f64::from(alpha) >= f64::from(GD_ALPHA_MAX) + 0.5 {
                GD_ALPHA_MAX as f32
            } else {
                (f64::from(alpha) + 0.5) as f32
            };
            gd_image_set_pixel(
                dst,
                x,
                y,
                gd_true_color_alpha(
                    float_to_int(red),
                    float_to_int(green),
                    float_to_int(blue),
                    float_to_int(alpha),
                ),
            );
        }
    }
}

// ===========================================================================
// Polygons
// ===========================================================================

/// `gdImagePolygon`: the closed outline through the first `n` points.
pub(crate) fn gd_image_polygon(im: &mut GdImage, p: &[GdPoint], n: i32, c: i32) {
    let n = n.min(p.len() as i32);
    if n <= 0 {
        return;
    }
    let last = p[(n - 1) as usize];
    gd_image_line(im, p[0].x, p[0].y, last.x, last.y, c);
    gd_image_open_polygon(im, p, n, c);
}

/// `gdImageOpenPolygon`: the open polyline through the first `n` points.
pub(crate) fn gd_image_open_polygon(im: &mut GdImage, p: &[GdPoint], n: i32, c: i32) {
    let n = n.min(p.len() as i32);
    if n <= 0 {
        return;
    }
    let mut lx = p[0].x;
    let mut ly = p[0].y;
    for q in &p[1..n as usize] {
        gd_image_line(im, lx, ly, q.x, q.y, c);
        lx = q.x;
        ly = q.y;
    }
}

/// `gdImageFilledPolygon`: fills the polygon through the first `n` points
/// by scanlines (even-odd), clipped to the clipping rectangle.
pub(crate) fn gd_image_filled_polygon(im: &mut GdImage, p: &[GdPoint], n: i32, c: i32) {
    let n = n.min(p.len() as i32);
    if n <= 0 {
        return;
    }

    let fill_color = if c == GD_ANTI_ALIASED { im.aa_color } else { c };
    if im.poly_allocated == 0 {
        // sizeof(int)
        if overflow2(4, n) {
            return;
        }
        let Some(ints) = gd_calloc::<i32>(n as usize) else {
            return;
        };
        im.poly_ints = ints;
        im.poly_allocated = n;
    }
    if im.poly_allocated < n {
        while im.poly_allocated < n {
            im.poly_allocated = im.poly_allocated.wrapping_mul(2);
            if im.poly_allocated <= 0 {
                return;
            }
        }
        if overflow2(4, im.poly_allocated) {
            return;
        }
        let want = im.poly_allocated as usize;
        if im
            .poly_ints
            .try_reserve_exact(want.saturating_sub(im.poly_ints.len()))
            .is_err()
        {
            im.poly_ints = Vec::new();
            return;
        }
        im.poly_ints.resize(want, 0);
    }
    if im.poly_ints.len() < im.poly_allocated as usize {
        // C's buffer always holds polyAllocated ints.
        im.poly_ints.resize(im.poly_allocated as usize, 0);
    }
    let pts = &p[..n as usize];
    let mut miny = pts[0].y;
    let mut maxy = pts[0].y;
    for q in &pts[1..] {
        if q.y < miny {
            miny = q.y;
        }
        if q.y > maxy {
            maxy = q.y;
        }
    }
    // necessary special case: horizontal line
    if n > 1 && miny == maxy {
        let mut x1 = pts[0].x;
        let mut x2 = pts[0].x;
        for q in &pts[1..] {
            if q.x < x1 {
                x1 = q.x;
            } else if q.x > x2 {
                x2 = q.x;
            }
        }
        gd_image_line(im, x1, miny, x2, miny, c);
        return;
    }
    let pmaxy = maxy;
    // 2.0.16: Optimization by Ilia Chipitsine -- don't waste time offscreen
    // 2.0.26: clipping rectangle is even better
    if miny < im.cy1 {
        miny = im.cy1;
    }
    if maxy > im.cy2 {
        maxy = im.cy2;
    }
    // Fix in 1.3: count a vertex only once
    for y in miny..=maxy {
        let mut ints: usize = 0;
        for i in 0..n as usize {
            let (ind1, ind2) = if i == 0 {
                (n as usize - 1, 0)
            } else {
                (i - 1, i)
            };
            let mut y1 = pts[ind1].y;
            let mut y2 = pts[ind2].y;
            let (x1, x2);
            if y1 < y2 {
                x1 = pts[ind1].x;
                x2 = pts[ind2].x;
            } else if y1 > y2 {
                y2 = pts[ind1].y;
                y1 = pts[ind2].y;
                x2 = pts[ind1].x;
                x1 = pts[ind2].x;
            } else {
                continue;
            }

            // Do the following math as float intermediately, and round to
            // ensure that Polygon and FilledPolygon for the same set of
            // points have the same footprint.
            if y >= y1 && y < y2 {
                let v = f64::from(
                    y.wrapping_sub(y1).wrapping_mul(x2.wrapping_sub(x1)) as f32
                        / y2.wrapping_sub(y1) as f32,
                ) + 0.5
                    + f64::from(x1);
                if let Some(slot) = im.poly_ints.get_mut(ints) {
                    *slot = double_to_int(v);
                }
                ints += 1;
            } else if y == pmaxy && y == y2 {
                if let Some(slot) = im.poly_ints.get_mut(ints) {
                    *slot = x2;
                }
                ints += 1;
            }
        }
        // 2.0.26: polygons pretty much always have less than 100 points,
        // and most of the time they have considerably less. For such
        // trivial cases, insertion sort is a good choice.
        let ints = ints.min(im.poly_ints.len());
        for i in 1..ints {
            let index = im.poly_ints[i];
            let mut j = i;
            while j > 0 && im.poly_ints[j - 1] > index {
                im.poly_ints[j] = im.poly_ints[j - 1];
                j -= 1;
            }
            im.poly_ints[j] = index;
        }
        let mut i = 0;
        while i + 1 < ints {
            let (xa, xb) = (im.poly_ints[i], im.poly_ints[i + 1]);
            gd_image_line(im, xa, y, xb, y, fill_color);
            i += 2;
        }
    }
    // If we are drawing this AA, then redraw the border with AA lines.
    if c == GD_ANTI_ALIASED {
        gd_image_polygon(im, p, n, c);
    }
}

// ===========================================================================
// Styles, brushes, tiles, anti-aliasing, interlace
// ===========================================================================

/// `gdImageSetStyle`: the colors `gdStyled` and `gdStyledBrushed` cycle
/// through, one per pixel.
pub(crate) fn gd_image_set_style(im: &mut GdImage, style: &[i32], no_of_pixels: i32) {
    // sizeof(int)
    if overflow2(4, no_of_pixels) {
        return;
    }
    let n = no_of_pixels as usize;
    let mut v = Vec::new();
    if v.try_reserve_exact(n).is_err() {
        im.style = Vec::new();
        return;
    }
    v.extend_from_slice(&style[..n.min(style.len())]);
    v.resize(n, 0);
    im.style = v;
    im.style_length = no_of_pixels;
    im.style_pos = 0;
}

/// `gdImageSetThickness`.
pub(crate) fn gd_image_set_thickness(im: &mut GdImage, thickness: i32) {
    im.thick = thickness;
}

/// `gdImageSetBrush`: the image `gdBrushed` stamps. For a palette image and
/// palette brush, the brush colors are resolved into the image's palette
/// now. The image keeps a copy of the brush (C keeps a pointer).
pub(crate) fn gd_image_set_brush(im: &mut GdImage, brush: &GdImage) {
    im.brush = Some(Box::new(brush.clone()));
    if im.true_color == 0 && brush.true_color == 0 {
        for i in 0..gd_image_colors_total(brush).clamp(0, GD_MAX_COLORS as i32) {
            let index = gd_image_color_resolve_alpha(
                im,
                gd_image_red(brush, i),
                gd_image_green(brush, i),
                gd_image_blue(brush, i),
                gd_image_alpha(brush, i),
            );
            im.brush_color_map[i as usize] = index;
        }
    }
}

/// `gdImageSetTile`: the image `gdTiled` repeats. For a palette image and
/// palette tile, the tile colors are resolved into the image's palette now.
/// The image keeps a copy of the tile (C keeps a pointer).
pub(crate) fn gd_image_set_tile(im: &mut GdImage, tile: &GdImage) {
    im.tile = Some(Box::new(tile.clone()));
    if im.true_color == 0 && tile.true_color == 0 {
        for i in 0..gd_image_colors_total(tile).clamp(0, GD_MAX_COLORS as i32) {
            let index = gd_image_color_resolve_alpha(
                im,
                gd_image_red(tile, i),
                gd_image_green(tile, i),
                gd_image_blue(tile, i),
                gd_image_alpha(tile, i),
            );
            im.tile_color_map[i as usize] = index;
        }
    }
}

/// `gdImageSetAntiAliased`: the color `gdAntiAliased` draws with.
pub(crate) fn gd_image_set_anti_aliased(im: &mut GdImage, c: i32) {
    im.aa = 1;
    im.aa_color = c;
    im.aa_dont_blend = -1;
}

/// `gdImageSetAntiAliasedDontBlend`: as [`gd_image_set_anti_aliased`], not
/// blending over pixels of color `dont_blend`.
pub(crate) fn gd_image_set_anti_aliased_dont_blend(im: &mut GdImage, c: i32, dont_blend: i32) {
    im.aa = 1;
    im.aa_color = c;
    im.aa_dont_blend = dont_blend;
}

/// `gdImageInterlace`.
pub(crate) fn gd_image_interlace(im: &mut GdImage, interlace_arg: i32) {
    im.interlace = interlace_arg;
}

/// `gdImageCompare`: a bit set of the `GD_CMP_*` differences between the
/// two images (colors compared on the common area, alpha ignored).
pub(crate) fn gd_image_compare(im1: &GdImage, im2: &GdImage) -> i32 {
    let mut cmp_status = 0;

    if im1.interlace != im2.interlace {
        cmp_status |= GD_CMP_INTERLACE;
    }

    if im1.transparent != im2.transparent {
        cmp_status |= GD_CMP_TRANSPARENT;
    }

    if im1.true_color != im2.true_color {
        cmp_status |= GD_CMP_TRUECOLOR;
    }

    let mut sx = im1.sx;
    if im1.sx != im2.sx {
        cmp_status |= GD_CMP_SIZE_X + GD_CMP_IMAGE;
        if im2.sx < im1.sx {
            sx = im2.sx;
        }
    }

    let mut sy = im1.sy;
    if im1.sy != im2.sy {
        cmp_status |= GD_CMP_SIZE_Y + GD_CMP_IMAGE;
        if im2.sy < im1.sy {
            sy = im2.sy;
        }
    }

    if im1.colors_total != im2.colors_total {
        cmp_status |= GD_CMP_NUM_COLORS;
    }

    'rows: for y in 0..sy {
        for x in 0..sx {
            let p1 = raw_pixel(im1, x, y);
            let p2 = raw_pixel(im2, x, y);
            if gd_image_red(im1, p1) != gd_image_red(im2, p2)
                || gd_image_green(im1, p1) != gd_image_green(im2, p2)
                || gd_image_blue(im1, p1) != gd_image_blue(im2, p2)
            {
                cmp_status |= GD_CMP_COLOR + GD_CMP_IMAGE;
                break;
            }
        }
        if cmp_status & GD_CMP_COLOR != 0 {
            break 'rows;
        }
    }

    cmp_status
}

// ===========================================================================
// Alpha blending
// ===========================================================================

/// `gdAlphaBlend`: composites truecolor `src` over `dst` by `src`'s alpha
/// (the legacy, non-corrected compositing PHP's build uses).
#[must_use]
pub(crate) fn gd_alpha_blend(dst: i32, src: i32) -> i32 {
    let src_alpha = gd_true_color_get_alpha(src);

    // Simple cases we want to handle fast.
    if src_alpha == GD_ALPHA_OPAQUE {
        return src;
    }

    let dst_alpha = gd_true_color_get_alpha(dst);
    if src_alpha == GD_ALPHA_TRANSPARENT {
        return dst;
    }
    if dst_alpha == GD_ALPHA_TRANSPARENT {
        return src;
    }

    // What will the source and destination alphas be? Note that the
    // destination weighting is substantially reduced as the overlay becomes
    // quite opaque.
    let src_weight = GD_ALPHA_TRANSPARENT - src_alpha;
    let dst_weight = (GD_ALPHA_TRANSPARENT - dst_alpha) * src_alpha / GD_ALPHA_MAX;
    let tot_weight = src_weight + dst_weight;

    // What red, green and blue result values will we use?
    let alpha = src_alpha * dst_alpha / GD_ALPHA_MAX;

    let red = (gd_true_color_get_red(src) * src_weight + gd_true_color_get_red(dst) * dst_weight)
        / tot_weight;
    let green = (gd_true_color_get_green(src) * src_weight
        + gd_true_color_get_green(dst) * dst_weight)
        / tot_weight;
    let blue = (gd_true_color_get_blue(src) * src_weight
        + gd_true_color_get_blue(dst) * dst_weight)
        / tot_weight;

    // Return merged result.
    (alpha << 24) + (red << 16) + (green << 8) + blue
}

/// `gdLayerOverlay`.
#[must_use]
pub(crate) fn gd_layer_overlay(dst: i32, src: i32) -> i32 {
    let a1 = GD_ALPHA_MAX - gd_true_color_get_alpha(dst);
    let a2 = GD_ALPHA_MAX - gd_true_color_get_alpha(src);
    ((GD_ALPHA_MAX - a1 * a2 / GD_ALPHA_MAX) << 24)
        + (gd_alpha_overlay_color(
            gd_true_color_get_red(src),
            gd_true_color_get_red(dst),
            GD_RED_MAX,
        ) << 16)
        + (gd_alpha_overlay_color(
            gd_true_color_get_green(src),
            gd_true_color_get_green(dst),
            GD_GREEN_MAX,
        ) << 8)
        + gd_alpha_overlay_color(
            gd_true_color_get_blue(src),
            gd_true_color_get_blue(dst),
            GD_BLUE_MAX,
        )
}

/// `gdAlphaOverlayColor`.
fn gd_alpha_overlay_color(src: i32, dst: i32, max: i32) -> i32 {
    let dst = dst << 1;
    if dst > max {
        // in the "light" zone
        dst + (src << 1) - (dst * src / max) - max
    } else {
        // in the "dark" zone
        dst * src / max
    }
}

/// `gdLayerMultiply`.
#[must_use]
pub(crate) fn gd_layer_multiply(dst: i32, src: i32) -> i32 {
    let mut a1 = GD_ALPHA_MAX - gd_true_color_get_alpha(src);
    let mut a2 = GD_ALPHA_MAX - gd_true_color_get_alpha(dst);

    let r1 = GD_RED_MAX - (a1 * (GD_RED_MAX - gd_true_color_get_red(src))) / GD_ALPHA_MAX;
    let r2 = GD_RED_MAX - (a2 * (GD_RED_MAX - gd_true_color_get_red(dst))) / GD_ALPHA_MAX;
    let g1 = GD_GREEN_MAX - (a1 * (GD_GREEN_MAX - gd_true_color_get_green(src))) / GD_ALPHA_MAX;
    let g2 = GD_GREEN_MAX - (a2 * (GD_GREEN_MAX - gd_true_color_get_green(dst))) / GD_ALPHA_MAX;
    let b1 = GD_BLUE_MAX - (a1 * (GD_BLUE_MAX - gd_true_color_get_blue(src))) / GD_ALPHA_MAX;
    let b2 = GD_BLUE_MAX - (a2 * (GD_BLUE_MAX - gd_true_color_get_blue(dst))) / GD_ALPHA_MAX;

    a1 = GD_ALPHA_MAX - a1;
    a2 = GD_ALPHA_MAX - a2;
    ((a1 * a2 / GD_ALPHA_MAX) << 24)
        + ((r1 * r2 / GD_RED_MAX) << 16)
        + ((g1 * g2 / GD_GREEN_MAX) << 8)
        + (b1 * b2 / GD_BLUE_MAX)
}

/// `gdImageAlphaBlending`: sets the effect mode (`gdEffect*`).
pub(crate) fn gd_image_alpha_blending(im: &mut GdImage, alpha_blending_arg: i32) {
    im.alpha_blending_flag = alpha_blending_arg;
}

/// `gdImageSaveAlpha`.
pub(crate) fn gd_image_save_alpha(im: &mut GdImage, save_alpha_arg: i32) {
    im.save_alpha_flag = save_alpha_arg;
}

// ===========================================================================
// Clipping and resolution
// ===========================================================================

/// `gdImageSetClip`: the clipping rectangle, clamped to the image.
pub(crate) fn gd_image_set_clip(
    im: &mut GdImage,
    mut x1: i32,
    mut y1: i32,
    mut x2: i32,
    mut y2: i32,
) {
    if x1 < 0 {
        x1 = 0;
    }
    if x1 >= im.sx {
        x1 = im.sx - 1;
    }
    if x2 < 0 {
        x2 = 0;
    }
    if x2 >= im.sx {
        x2 = im.sx - 1;
    }
    if y1 < 0 {
        y1 = 0;
    }
    if y1 >= im.sy {
        y1 = im.sy - 1;
    }
    if y2 < 0 {
        y2 = 0;
    }
    if y2 >= im.sy {
        y2 = im.sy - 1;
    }
    im.cx1 = x1;
    im.cy1 = y1;
    im.cx2 = x2;
    im.cy2 = y2;
}

/// `gdImageGetClip`.
pub(crate) fn gd_image_get_clip(
    im: &GdImage,
    x1_p: &mut i32,
    y1_p: &mut i32,
    x2_p: &mut i32,
    y2_p: &mut i32,
) {
    *x1_p = im.cx1;
    *y1_p = im.cy1;
    *x2_p = im.cx2;
    *y2_p = im.cy2;
}

/// `gdImageSetResolution`: 0 keeps the current value.
pub(crate) fn gd_image_set_resolution(im: &mut GdImage, res_x: u32, res_y: u32) {
    if res_x > 0 {
        im.res_x = res_x;
    }
    if res_y > 0 {
        im.res_y = res_y;
    }
}

// ===========================================================================
// Anti-aliased lines
// ===========================================================================

/// `BLEND_COLOR(a, nc, c, cc)`: returns the new `nc`.
#[inline]
fn blend_color(a: i32, c: i32, cc: i32) -> i32 {
    let d = c.wrapping_sub(cc).wrapping_mul(a);
    cc.wrapping_add((d.wrapping_add(d >> 8).wrapping_add(0x80)) >> 8)
}

/// `gdImageSetAAPixelColor`: blends `color` into the truecolor pixel at
/// (x, y) with coverage `t` (0..=255).
fn gd_image_set_aa_pixel_color(im: &mut GdImage, x: i32, y: i32, color: i32, t: i32) {
    // 2.0.34: watch out for out of range calls
    if !gd_image_bounds_safe(im, x, y) {
        return;
    }
    let p = gd_image_get_pixel(im, x, y);
    // TBB: we have to implement the dont_blend stuff to provide the full
    // feature set of the old implementation
    if p == color || (p == im.aa_dont_blend && t != 0x00) {
        return;
    }
    let mut dr = gd_true_color_get_red(color);
    let mut dg = gd_true_color_get_green(color);
    let mut db = gd_true_color_get_blue(color);

    let r = gd_true_color_get_red(p);
    let g = gd_true_color_get_green(p);
    let b = gd_true_color_get_blue(p);

    dr = blend_color(t, r, dr);
    dg = blend_color(t, g, dg);
    db = blend_color(t, b, db);
    store_tpixel(im, x, y, |_| {
        gd_true_color_alpha(dr, dg, db, GD_ALPHA_OPAQUE)
    });
}

/// `gdImageAALine`: an anti-aliased line (Wu-style coverage blending),
/// `thick` pixels wide; palette images get a plain gdImageLine.
pub(crate) fn gd_image_aa_line(
    im: &mut GdImage,
    mut x1: i32,
    mut y1: i32,
    mut x2: i32,
    mut y2: i32,
    col: i32,
) {
    // keep them as 32bits
    let thick = im.thick;

    if im.true_color == 0 {
        // TBB: don't crash when the image is of the wrong type
        gd_image_line(im, x1, y1, x2, y2, col);
        return;
    }

    // TBB: use the clipping rectangle
    let (cx1, cx2, cy1, cy2) = (im.cx1, im.cx2, im.cy1, im.cy2);
    if !clip_1d(&mut x1, &mut y1, &mut x2, &mut y2, cx1, cx2) {
        return;
    }
    if !clip_1d(&mut y1, &mut x1, &mut y2, &mut x2, cy1, cy2) {
        return;
    }

    let mut dx: i64 = i64::from(x2) - i64::from(x1);
    let mut dy: i64 = i64::from(y2) - i64::from(y1);

    let mut wid: i32;
    if dx == 0 && dy == 0 {
        // TBB: allow setting points
        gd_image_set_pixel(im, x1, y1, col);
        return;
    }
    {
        // Cast the long to an int to avoid compiler warnings about
        // truncation.
        let (ady, adx) = ((dy as i32).wrapping_abs(), (dx as i32).wrapping_abs());
        let at = (dy as f64).atan2(dx as f64);
        let ag = (if ady < adx { at.cos() } else { at.sin() }).abs();
        if ag != 0.0 {
            wid = double_to_int(f64::from(thick) / ag);
        } else {
            wid = 1;
        }
        if wid == 0 {
            wid = 1;
        }
    }

    // Axis aligned lines
    if dx == 0 {
        gd_image_v_line(im, x1, y1, y2, col);
        return;
    } else if dy == 0 {
        gd_image_h_line(im, y1, x1, x2, col);
        return;
    }

    if (dx as i32).wrapping_abs() > (dy as i32).wrapping_abs() {
        if dx < 0 {
            std::mem::swap(&mut x1, &mut x2);
            std::mem::swap(&mut y1, &mut y2);
            dx = i64::from(x2) - i64::from(x1);
            dy = i64::from(y2) - i64::from(y1);
        }
        let mut y: i64 = i64::from(y1);
        let inc: i64 = (dy * 65536) / dx;
        let mut frac: i64 = 0;
        // TBB: set the last pixel for consistency (<=)
        let mut x: i64 = i64::from(x1);
        while x <= i64::from(x2) {
            let wstart = (y as i32).wrapping_sub(wid / 2);
            for w in wstart..wstart.wrapping_add(wid) {
                gd_image_set_aa_pixel_color(im, x as i32, w, col, ((frac >> 8) & 0xFF) as i32);
                gd_image_set_aa_pixel_color(
                    im,
                    x as i32,
                    w.wrapping_add(1),
                    col,
                    ((!frac >> 8) & 0xFF) as i32,
                );
            }
            frac += inc;
            if frac >= 65536 {
                frac -= 65536;
                y += 1;
            } else if frac < 0 {
                frac += 65536;
                y -= 1;
            }
            x += 1;
        }
    } else {
        if dy < 0 {
            std::mem::swap(&mut x1, &mut x2);
            std::mem::swap(&mut y1, &mut y2);
            dx = i64::from(x2) - i64::from(x1);
            dy = i64::from(y2) - i64::from(y1);
        }
        let mut x: i64 = i64::from(x1);
        let inc: i64 = (dx * 65536) / dy;
        let mut frac: i64 = 0;
        // TBB: set the last pixel for consistency (<=)
        let mut y: i64 = i64::from(y1);
        while y <= i64::from(y2) {
            let wstart = (x as i32).wrapping_sub(wid / 2);
            for w in wstart..wstart.wrapping_add(wid) {
                gd_image_set_aa_pixel_color(im, w, y as i32, col, ((frac >> 8) & 0xFF) as i32);
                gd_image_set_aa_pixel_color(
                    im,
                    w.wrapping_add(1),
                    y as i32,
                    col,
                    ((!frac >> 8) & 0xFF) as i32,
                );
            }
            frac += inc;
            if frac >= 65536 {
                frac -= 65536;
                x += 1;
            } else if frac < 0 {
                frac += 65536;
                x -= 1;
            }
            y += 1;
        }
    }
}

// ===========================================================================
// Palette to truecolor
// ===========================================================================

/// `gdImagePaletteToTrueColor`: converts a palette image to truecolor in
/// place (the transparent index becomes transparent black, alpha saving is
/// turned on and blending off). Returns 1 on success, 0 on failure.
pub(crate) fn gd_image_palette_to_true_color(src: &mut GdImage) -> i32 {
    if src.true_color == 1 {
        return 1;
    }
    let sy = gd_image_sy(src).max(0) as usize;
    let sx = gd_image_sx(src).max(0) as usize;

    let mut tpixels: Vec<Vec<i32>> = Vec::new();
    // gdMalloc(sizeof(int *) * sy)
    if !gd_alloc_fits(sy.saturating_mul(8)) || tpixels.try_reserve_exact(sy).is_err() {
        return 0;
    }
    for y in 0..sy {
        let mut dst_row: Vec<i32> = Vec::new();
        // gdMalloc(sx * sizeof(int))
        if !gd_alloc_fits(sx.saturating_mul(4)) || dst_row.try_reserve_exact(sx).is_err() {
            return 0;
        }
        let src_row = src.pixels.get(y).map_or(&[][..], Vec::as_slice);
        for x in 0..sx {
            let c = src_row.get(x).copied().unwrap_or(0);
            let ci = usize::from(c);
            if i32::from(c) == src.transparent {
                dst_row.push(gd_true_color_alpha(0, 0, 0, 127));
            } else {
                dst_row.push(gd_true_color_alpha(
                    src.red[ci],
                    src.green[ci],
                    src.blue[ci],
                    src.alpha[ci],
                ));
            }
        }
        tpixels.push(dst_row);
    }

    // free old palette buffer
    src.tpixels = tpixels;
    src.true_color = 1;
    src.pixels = Vec::new();
    src.alpha_blending_flag = 0;
    src.save_alpha_flag = 1;

    if src.transparent >= 0 {
        // const unsigned char c = src->transparent
        let c = usize::from(src.transparent as u8);
        src.transparent = gd_true_color_alpha(src.red[c], src.green[c], src.blue[c], src.alpha[c]);
    }

    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette(sx: i32, sy: i32) -> Box<GdImage> {
        gd_image_create(sx, sy).unwrap_or_default()
    }

    fn truecolor(sx: i32, sy: i32) -> Box<GdImage> {
        gd_image_create_true_color(sx, sy).unwrap_or_default()
    }

    #[test]
    fn create_defaults() {
        let im = palette(3, 2);
        assert_eq!(
            (im.sx, im.sy, im.colors_total, im.transparent),
            (3, 2, 0, -1)
        );
        assert_eq!((im.cx2, im.cy2, im.thick, im.res_x), (2, 1, 1, 96));
        assert_eq!(im.open[0], 1);
        assert_eq!(im.pixels.len(), 2);
        assert_eq!(im.alpha_blending_flag, 0);
        let tc = truecolor(3, 2);
        assert_eq!(
            (tc.true_color, tc.alpha_blending_flag, tc.save_alpha_flag),
            (1, 1, 0)
        );
        assert_eq!(tc.open[0], 0);
        assert_eq!(tc.interpolation_id, GD_BILINEAR_FIXED);
    }

    #[test]
    fn create_rejects_bad_sizes() {
        let _ = gd_take_errors();
        assert!(gd_image_create(0, 5).is_none());
        assert!(gd_image_create_true_color(5, -1).is_none());
        let errs = gd_take_errors();
        assert_eq!(errs.len(), 2);
        assert_eq!(errs[0].0, GD_WARNING);
        assert!(errs[0]
            .1
            .starts_with("one parameter to a memory allocation multiplication"));
        assert!(gd_image_create(70000, 70000).is_none());
        let errs = gd_take_errors();
        assert!(errs[0]
            .1
            .starts_with("Product of memory allocation multiplication"));
    }

    #[test]
    fn allocate_and_resolve() {
        let mut im = palette(1, 1);
        assert_eq!(gd_image_color_allocate(&mut im, 255, 0, 0), 0);
        assert_eq!(gd_image_color_allocate(&mut im, 0, 255, 0), 1);
        assert_eq!(gd_image_color_exact(&im, 0, 255, 0), 1);
        assert_eq!(gd_image_color_exact(&im, 0, 254, 0), -1);
        assert_eq!(gd_image_color_closest(&im, 250, 10, 0), 0);
        // resolve: exact, else allocate
        assert_eq!(gd_image_color_resolve(&mut im, 255, 0, 0), 0);
        assert_eq!(gd_image_color_resolve(&mut im, 0, 0, 255), 2);
        gd_image_color_deallocate(&mut im, 1);
        assert_eq!(gd_image_color_allocate(&mut im, 9, 9, 9), 1);
        for i in 3..256 {
            assert_eq!(gd_image_color_allocate(&mut im, i, 0, 0), i);
        }
        assert_eq!(gd_image_color_allocate(&mut im, 1, 2, 3), -1);
        // full palette: resolve returns the closest
        assert_eq!(gd_image_color_resolve(&mut im, 254, 1, 1), 254);
        let tc = truecolor(1, 1);
        assert_eq!(gd_image_color_closest_alpha(&tc, 1, 2, 3, 4), 0x0401_0203);
    }

    #[test]
    fn resolve_skips_transparent() {
        let mut im = palette(1, 1);
        assert_eq!(gd_image_color_allocate(&mut im, 10, 10, 10), 0);
        gd_image_color_transparent(&mut im, 0);
        assert_eq!(im.alpha[0], GD_ALPHA_TRANSPARENT);
        // index 0 has alpha 127 now; an exact (10,10,10,127) request must
        // not resolve to it.
        assert_eq!(gd_image_color_resolve_alpha(&mut im, 10, 10, 10, 127), 1);
    }

    #[test]
    fn hwb_closest() {
        let mut im = palette(1, 1);
        gd_image_color_allocate(&mut im, 255, 0, 0);
        gd_image_color_allocate(&mut im, 0, 0, 255);
        assert_eq!(gd_image_color_closest_hwb(&im, 200, 20, 20), 0);
        assert_eq!(gd_image_color_closest_hwb(&im, 20, 20, 200), 1);
    }

    #[test]
    fn alpha_blend_values() {
        // opaque source wins
        assert_eq!(gd_alpha_blend(0x00ff_ffff, 0x0012_3456), 0x0012_3456);
        // transparent source keeps the destination
        assert_eq!(gd_alpha_blend(0x00ab_cdef, 0x7f12_3456), 0x00ab_cdef);
        // half transparent red over opaque blue:
        // src_alpha 63: src_weight 64, dst_weight 127*63/127 = 63, tot 127
        // red = 255*64/127 = 128, blue = 255*63/127 = 126, alpha 0
        assert_eq!(gd_alpha_blend(0x0000_00ff, 0x3fff_0000), 0x0080_007e);
    }

    #[test]
    fn layer_functions() {
        // overlay, dark zone: dst 0x40 -> 0x80 <= 255 -> 0x80*src/255
        assert_eq!(gd_alpha_overlay_color(0x80, 0x40, 255), 0x80 * 0x80 / 255);
        // multiply of opaque white and opaque grey keeps grey
        assert_eq!(gd_layer_multiply(0x0080_8080, 0x00ff_ffff), 0x0080_8080);
    }

    #[test]
    fn set_pixel_blending_modes() {
        use super::super::gd_h::GD_EFFECT_REPLACE;
        let mut im = truecolor(2, 1);
        gd_image_set_pixel(&mut im, 0, 0, 0x7f00_00ff);
        // blending a fully transparent color over black keeps black
        assert_eq!(gd_image_get_pixel(&im, 0, 0), 0);
        gd_image_alpha_blending(&mut im, GD_EFFECT_REPLACE);
        gd_image_set_pixel(&mut im, 0, 0, 0x7f00_00ff);
        assert_eq!(gd_image_get_pixel(&im, 0, 0), 0x7f00_00ff);
        // out of bounds is ignored
        gd_image_set_pixel(&mut im, 5, 0, 1);
        assert_eq!(gd_image_get_pixel(&im, 5, 0), 0);
    }

    #[test]
    fn styled_pixels_cycle() {
        let mut im = palette(4, 1);
        gd_image_set_style(&mut im, &[1, GD_TRANSPARENT, 2], 3);
        for x in 0..4 {
            gd_image_set_pixel(&mut im, x, 0, GD_STYLED);
        }
        assert_eq!(im.pixels[0], vec![1, 0, 2, 1]);
        assert_eq!(im.style_pos, 1);
    }

    #[test]
    fn line_and_rectangle() {
        let mut im = palette(5, 5);
        gd_image_line(&mut im, 0, 0, 4, 4, 1);
        for i in 0..5 {
            assert_eq!(im.pixels[i][i], 1);
        }
        let mut im = palette(5, 5);
        gd_image_rectangle(&mut im, 1, 1, 3, 3, 2);
        assert_eq!(im.pixels[1], vec![0, 2, 2, 2, 0]);
        assert_eq!(im.pixels[2], vec![0, 2, 0, 2, 0]);
        let mut im = palette(5, 5);
        gd_image_filled_rectangle(&mut im, 3, 3, 1, 1, 2);
        assert_eq!(im.pixels[2], vec![0, 2, 2, 2, 0]);
        // clipped line
        let mut im = palette(5, 5);
        gd_image_line(&mut im, -10, 2, 10, 2, 3);
        assert_eq!(im.pixels[2], vec![3; 5]);
    }

    #[test]
    fn thick_rectangle() {
        let mut im = palette(7, 7);
        gd_image_set_thickness(&mut im, 2);
        gd_image_rectangle(&mut im, 2, 2, 4, 4, 1);
        // half = 1: outer box 1..=5; top rows 1..=2, bottom rows 4..=5;
        // side columns 1..=3 and 3..=5 on rows 3.
        assert_eq!(im.pixels[1], vec![0, 1, 1, 1, 1, 1, 0]);
        assert_eq!(im.pixels[3], vec![0, 1, 1, 1, 1, 1, 0]);
        assert_eq!(im.pixels[6], vec![0; 7]);
    }

    #[test]
    fn dashed_line_pattern() {
        let mut im = palette(10, 1);
        gd_image_dashed_line(&mut im, 0, 0, 9, 0, 1);
        // dashStep starts at 0 and is incremented before the test: pixels
        // 0..=2 on, 3..=6 off, 7..=9 on.
        assert_eq!(im.pixels[0], vec![1, 1, 1, 0, 0, 0, 0, 1, 1, 1]);
    }

    #[test]
    fn fill_and_fill_to_border() {
        let mut im = palette(6, 6);
        // nc must be an allocated index
        gd_image_fill(&mut im, 2, 2, 2);
        assert_eq!(im.pixels[2], vec![0; 6]);
        for v in 0..3 {
            gd_image_color_allocate(&mut im, v, v, v);
        }
        gd_image_rectangle(&mut im, 1, 1, 4, 4, 1);
        gd_image_fill(&mut im, 2, 2, 2);
        assert_eq!(im.pixels[2], vec![0, 1, 2, 2, 1, 0]);
        assert_eq!(im.pixels[3], vec![0, 1, 2, 2, 1, 0]);
        assert_eq!(im.pixels[0], vec![0; 6]);
        let mut im = palette(6, 6);
        gd_image_color_allocate(&mut im, 0, 0, 0);
        gd_image_color_allocate(&mut im, 1, 1, 1);
        gd_image_color_allocate(&mut im, 2, 2, 2);
        gd_image_rectangle(&mut im, 1, 1, 4, 4, 1);
        gd_image_fill_to_border(&mut im, 2, 2, 1, 2);
        assert_eq!(im.pixels[3], vec![0, 1, 2, 2, 1, 0]);
        assert_eq!(im.pixels[5], vec![0; 6]);
        // small image path (sx < 4)
        let mut im = palette(3, 2);
        gd_image_color_allocate(&mut im, 0, 0, 0);
        gd_image_color_allocate(&mut im, 1, 1, 1);
        gd_image_fill(&mut im, 0, 0, 1);
        assert_eq!(im.pixels, vec![vec![1; 3]; 2]);
        // the outer region of a ring
        let mut im = palette(6, 6);
        for v in 0..3 {
            gd_image_color_allocate(&mut im, v, v, v);
        }
        gd_image_rectangle(&mut im, 1, 1, 4, 4, 1);
        gd_image_fill(&mut im, 0, 0, 2);
        assert_eq!(im.pixels[0], vec![2; 6]);
        assert_eq!(im.pixels[2], vec![2, 1, 0, 0, 1, 2]);
    }

    #[test]
    fn filled_polygon_triangle() {
        let mut im = palette(5, 5);
        let pts = [
            GdPoint { x: 0, y: 0 },
            GdPoint { x: 4, y: 0 },
            GdPoint { x: 0, y: 4 },
        ];
        gd_image_filled_polygon(&mut im, &pts, 3, 1);
        assert_eq!(im.pixels[0], vec![1, 1, 1, 1, 1]);
        assert_eq!(im.pixels[2], vec![1, 1, 1, 0, 0]);
        assert_eq!(im.pixels[4], vec![1, 0, 0, 0, 0]);
    }

    #[test]
    fn copy_palette_maps_colors() {
        let mut src = palette(2, 1);
        gd_image_color_allocate(&mut src, 10, 20, 30);
        gd_image_color_allocate(&mut src, 40, 50, 60);
        src.pixels[0] = vec![1, 0];
        let mut dst = palette(2, 1);
        gd_image_color_allocate(&mut dst, 40, 50, 60);
        gd_image_copy(&mut dst, &src, 0, 0, 0, 0, 2, 1);
        // src 1 is dst 0; src 0 is allocated as dst 1
        assert_eq!(dst.pixels[0], vec![0, 1]);
        assert_eq!((dst.red[1], dst.green[1], dst.blue[1]), (10, 20, 30));
    }

    #[test]
    fn copy_self_overlapping() {
        let mut im = palette(4, 1);
        gd_image_color_allocate(&mut im, 1, 1, 1);
        gd_image_color_allocate(&mut im, 2, 2, 2);
        im.pixels[0] = vec![1, 0, 0, 0];
        // Reading after writing: the copied pixel propagates.
        gd_image_copy_self(&mut im, 1, 0, 0, 0, 3, 1);
        assert_eq!(im.pixels[0], vec![1, 1, 1, 1]);
    }

    #[test]
    fn copy_resized_doubles() {
        let mut src = truecolor(2, 1);
        src.tpixels[0] = vec![0x0011_2233, 0x0044_5566];
        let mut dst = truecolor(4, 2);
        gd_image_copy_resized(&mut dst, &src, 0, 0, 0, 0, 4, 2, 2, 1);
        assert_eq!(
            dst.tpixels[0],
            vec![0x0011_2233, 0x0011_2233, 0x0044_5566, 0x0044_5566]
        );
        assert_eq!(dst.tpixels[1], dst.tpixels[0]);
    }

    #[test]
    fn copy_resampled_averages() {
        let mut src = truecolor(2, 1);
        src.tpixels[0] = vec![0x0000_0000, 0x00ff_ffff];
        let mut dst = truecolor(1, 1);
        gd_image_copy_resampled(&mut dst, &src, 0, 0, 0, 0, 1, 1, 2, 1);
        // (0 + 255) / 2 = 127.5, rounded up to 128
        assert_eq!(dst.tpixels[0][0], 0x0080_8080);
    }

    #[test]
    fn palette_to_true_color() {
        let mut im = palette(2, 1);
        gd_image_color_allocate(&mut im, 1, 2, 3);
        gd_image_color_allocate(&mut im, 4, 5, 6);
        im.pixels[0] = vec![0, 1];
        gd_image_color_transparent(&mut im, 1);
        assert_eq!(gd_image_palette_to_true_color(&mut im), 1);
        assert_eq!(im.tpixels[0], vec![0x0001_0203, 0x7f00_0000]);
        assert_eq!(im.transparent, 0x7f04_0506);
        assert!(im.pixels.is_empty());
        assert_eq!((im.alpha_blending_flag, im.save_alpha_flag), (0, 1));
    }

    #[test]
    fn clip_rect() {
        let mut im = palette(10, 10);
        gd_image_set_clip(&mut im, -5, 3, 20, 4);
        let (mut a, mut b, mut c, mut d) = (0, 0, 0, 0);
        gd_image_get_clip(&im, &mut a, &mut b, &mut c, &mut d);
        assert_eq!((a, b, c, d), (0, 3, 9, 4));
        gd_image_set_pixel(&mut im, 1, 1, 5);
        assert_eq!(im.pixels[1][1], 0);
        gd_image_set_pixel(&mut im, 1, 3, 5);
        assert_eq!(im.pixels[3][1], 5);
    }

    #[test]
    fn clip_1d_cases() {
        let (mut x0, mut y0, mut x1, mut y1) = (-10, 0, 10, 20);
        assert!(clip_1d(&mut x0, &mut y0, &mut x1, &mut y1, 0, 5));
        // m = 1: y0 -= (int)(1 * -10) -> 10; y1 += (int)(1 * (5 - 10)) -> 15
        assert_eq!((x0, y0, x1, y1), (0, 10, 5, 15));
        let (mut x0, mut y0, mut x1, mut y1) = (-10, 0, -1, 20);
        assert!(!clip_1d(&mut x0, &mut y0, &mut x1, &mut y1, 0, 5));
    }

    #[test]
    fn compare_images() {
        let a = palette(2, 2);
        let mut b = palette(2, 3);
        assert_eq!(gd_image_compare(&a, &b), GD_CMP_SIZE_Y + GD_CMP_IMAGE);
        b.red[1] = 9;
        b.pixels[0][0] = 1;
        let r = gd_image_compare(&a, &b);
        assert_ne!(r & GD_CMP_COLOR, 0);
    }

    #[test]
    fn ellipse_points() {
        let mut im = palette(9, 9);
        gd_image_ellipse(&mut im, 4, 4, 8, 4, 1);
        assert_eq!(im.pixels[4][0], 1);
        assert_eq!(im.pixels[4][8], 1);
        let mut im = palette(9, 9);
        gd_image_filled_ellipse(&mut im, 4, 4, 4, 4, 1);
        assert_eq!(im.pixels[4][2..7], [1, 1, 1, 1, 1]);
    }

    #[test]
    fn aa_line_blends() {
        let mut im = truecolor(4, 4);
        gd_image_aa_line(&mut im, 0, 0, 3, 1, 0x00ff_ffff);
        // the first pixel is fully covered (frac 0 -> t 0 keeps color,
        // w + 1 gets t = 255)
        assert_eq!(im.tpixels[0][0], 0x00ff_ffff);
    }

    #[test]
    fn string_draws_until_nul() {
        static DATA: [u8; 4] = [1, 0, 0, 1];
        let font = GdFont {
            nchars: 1,
            offset: b'A' as i32,
            w: 2,
            h: 2,
            data: std::borrow::Cow::Borrowed(&DATA),
        };
        let mut im = palette(6, 2);
        gd_image_string(&mut im, &font, 0, 0, b"AA\0A", 1);
        assert_eq!(im.pixels[0], vec![1, 0, 1, 0, 0, 0]);
        assert_eq!(im.pixels[1], vec![0, 1, 0, 1, 0, 0]);
    }

    #[test]
    fn error_queue_and_methods() {
        let _ = gd_take_errors();
        gd_error("x");
        gd_error_ex(GD_NOTICE, "y");
        assert_eq!(
            gd_take_errors(),
            vec![(GD_WARNING, "x".to_owned()), (GD_NOTICE, "y".to_owned())]
        );
        gd_set_error_method(None);
        gd_error("dropped");
        gd_clear_error_method();
        assert!(gd_take_errors().is_empty());
    }

    #[test]
    fn lsqrt_truncates() {
        assert_eq!(lsqrt(15), 3);
        assert_eq!(lsqrt(16), 4);
    }
}
