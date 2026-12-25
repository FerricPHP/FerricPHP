// Derived from php-src ext/gd/libgd/gd_filter.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! Image filters: scatter, pixelate, negate, grayscale, brightness,
//! contrast, colorize, 3x3 convolutions (edge detect, Gaussian blur, emboss,
//! mean removal, smooth) and selective blur. They change the image in place
//! and return true on success, as C returns 1.

// The ports keep C's variable names (x, y, r, g, b, a, new_r, new_g, ...).
#![allow(clippy::many_single_char_names, clippy::similar_names)]

use super::gd::{
    gd_image_alpha_blending, gd_image_color_allocate_alpha, gd_image_color_closest_alpha,
    gd_image_color_resolve_alpha, gd_image_copy, gd_image_create_true_color, gd_image_fill,
    gd_image_filled_rectangle, gd_image_get_pixel, gd_image_get_true_color_pixel,
    gd_image_save_alpha, gd_image_set_pixel,
};
use super::gd_h::{
    gd_image_alpha, gd_image_blue, gd_image_green, gd_image_red, GdImage, GdPixelateMode,
    GdScatter, GD_EFFECT_REPLACE, GD_PIXELATE_AVERAGE, GD_PIXELATE_UPPERLEFT,
};

/// C's `FuncPtr`: `gdImageGetPixel` or `gdImageGetTrueColorPixel`.
type FuncPtr = fn(&GdImage, i32, i32) -> i32;

/// `GET_PIXEL_FUNCTION(src)`
fn get_pixel_function(src: &GdImage) -> FuncPtr {
    if src.true_color != 0 {
        gd_image_get_true_color_pixel
    } else {
        gd_image_get_pixel
    }
}

/// gd.h's `gdImageBoundsSafe` macro: inside the clipping rectangle.
fn bounds_safe(im: &GdImage, x: i32, y: i32) -> bool {
    !((y < im.cy1 || y > im.cy2) || (x < im.cx1 || x > im.cx2))
}

/// `gdImageColorAllocateAlpha`, falling back to `gdImageColorClosestAlpha` when
/// the palette is full: the pattern every filter uses.
fn allocate_or_closest(im: &mut GdImage, r: i32, g: i32, b: i32, a: i32) -> i32 {
    let c = gd_image_color_allocate_alpha(im, r, g, b, a);
    if c == -1 {
        gd_image_color_closest_alpha(im, r, g, b, a)
    } else {
        c
    }
}

/// `(float)` of a channel value or pixel: exact for the values gd channels
/// take (0..=255, or small palette indices).
#[allow(clippy::cast_precision_loss)]
fn as_f32(v: i32) -> f32 {
    v as f32
}

/// `gdClampFloatToByte`
#[allow(clippy::cast_possible_truncation)]
fn gd_clamp_float_to_byte(value: f32) -> i32 {
    if !value.is_finite() {
        return if value > 0.0 { 255 } else { 0 };
    }
    if value > 255.0 {
        return 255;
    }
    if value < 0.0 {
        return 0;
    }
    // Truncates toward zero, as C's (int) cast; value is in [0, 255].
    value as i32
}

/// glibc's srand()/rand(): the `TYPE_3` additive feedback generator
/// (`random_r` with a 31-word state, separation 3) that `gdImageScatterEx`
/// seeds with srand and draws from with rand.
struct GlibcRand {
    state: [i32; 31],
    fptr: usize,
    rptr: usize,
}

impl GlibcRand {
    /// srand(seed) (glibc `__srandom_r`).
    #[allow(clippy::cast_possible_wrap, clippy::cast_possible_truncation)]
    fn srand(seed: u32) -> Self {
        // We must make sure the seed is not 0. Take arbitrarily 1 in this case.
        let seed = if seed == 0 { 1 } else { seed };
        let mut state = [0i32; 31];
        state[0] = seed as i32;
        let mut word = seed as i32;
        for slot in state.iter_mut().skip(1) {
            // state[i] = (16807 * state[i - 1]) % 2147483647 without
            // overflowing 31 bits.
            let hi = i64::from(word) / 127_773;
            let lo = i64::from(word) % 127_773;
            word = (16807 * lo - 2836 * hi) as i32;
            if word < 0 {
                word += 2_147_483_647;
            }
            *slot = word;
        }
        let mut rng = GlibcRand {
            state,
            fptr: 3,
            rptr: 0,
        };
        for _ in 0..310 {
            rng.rand();
        }
        rng
    }

    /// rand() (glibc `__random_r`, `TYPE_3`).
    #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
    fn rand(&mut self) -> i32 {
        let val = self.state[self.fptr].wrapping_add(self.state[self.rptr]);
        self.state[self.fptr] = val;
        // Chucking least random bit.
        let result = ((val as u32) >> 1) as i32;
        self.fptr += 1;
        if self.fptr >= self.state.len() {
            self.fptr = 0;
            self.rptr += 1;
        } else {
            self.rptr += 1;
            if self.rptr >= self.state.len() {
                self.rptr = 0;
            }
        }
        result
    }
}

/// `GD_SCATTER_SEED()`: `(unsigned int)(time(0) * getpid())`.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn gd_scatter_seed() -> u32 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    // Truncation to unsigned int, as C's cast.
    now.wrapping_mul(i64::from(std::process::id())) as u32
}

/// `gdImageScatter`: moves every pixel to a random offset in `[sub, plus)`.
pub(crate) fn gd_image_scatter(im: &mut GdImage, sub: i32, plus: i32) -> bool {
    scatter_ex(im, sub, plus, None, gd_scatter_seed())
}

/// `gdImageScatterColor`: like `gdImageScatter`, but only pixels of the given
/// colours move (`colors.len()` is C's `num_colors`; none moves every pixel,
/// as C's `num_colors == 0` does).
pub(crate) fn gd_image_scatter_color(
    im: &mut GdImage,
    sub: i32,
    plus: i32,
    colors: &[i32],
) -> bool {
    let colors = if colors.is_empty() {
        None
    } else {
        Some(colors)
    };
    scatter_ex(im, sub, plus, colors, gd_scatter_seed())
}

/// `gdImageScatterEx`: scatter with the given parameters and seed. Only the
/// first `num_colors` entries of `colors` count, as in C.
pub(crate) fn gd_image_scatter_ex(im: &mut GdImage, scatter: &GdScatter) -> bool {
    let colors = if scatter.num_colors == 0 {
        None
    } else {
        let n = usize::try_from(scatter.num_colors).unwrap_or(usize::MAX);
        Some(scatter.colors.get(..n).unwrap_or(&scatter.colors))
    };
    scatter_ex(im, scatter.sub, scatter.plus, colors, scatter.seed)
}

/// The body of `gdImageScatterEx`, with `gdScatter`'s fields as arguments
/// (`colors` None is `num_colors == 0`).
fn scatter_ex(im: &mut GdImage, sub: i32, plus: i32, colors: Option<&[i32]>, seed: u32) -> bool {
    if plus == 0 && sub == 0 {
        return true;
    } else if sub >= plus {
        return false;
    }

    let mut rng = GlibcRand::srand(seed);
    let range = plus.wrapping_sub(sub);

    for y in 0..im.sy {
        for x in 0..im.sx {
            let dest_x = x.wrapping_add((rng.rand() % range).wrapping_add(sub));
            let dest_y = y.wrapping_add((rng.rand() % range).wrapping_add(sub));

            if !bounds_safe(im, dest_x, dest_y) {
                continue;
            }

            let pxl = gd_image_get_pixel(im, x, y);
            let new_pxl = gd_image_get_pixel(im, dest_x, dest_y);

            match colors {
                None => {
                    gd_image_set_pixel(im, dest_x, dest_y, pxl);
                    gd_image_set_pixel(im, x, y, new_pxl);
                }
                Some(colors) => {
                    for &c in colors {
                        if pxl == c {
                            gd_image_set_pixel(im, dest_x, dest_y, pxl);
                            gd_image_set_pixel(im, x, y, new_pxl);
                        }
                    }
                }
            }
        }
    }

    true
}

/// `gdImagePixelate`: fills each `block_size` square with its upper-left pixel
/// or with the average of its pixels.
pub(crate) fn gd_image_pixelate(im: &mut GdImage, block_size: i32, mode: GdPixelateMode) -> bool {
    if block_size <= 0 {
        return false;
    } else if block_size == 1 {
        return true;
    }
    match mode {
        GD_PIXELATE_UPPERLEFT => {
            let mut y = 0;
            while y < im.sy {
                let mut x = 0;
                while x < im.sx {
                    if bounds_safe(im, x, y) {
                        let c = gd_image_get_pixel(im, x, y);
                        gd_image_filled_rectangle(
                            im,
                            x,
                            y,
                            x.wrapping_add(block_size).wrapping_sub(1),
                            y.wrapping_add(block_size).wrapping_sub(1),
                            c,
                        );
                    }
                    x = x.wrapping_add(block_size);
                }
                y = y.wrapping_add(block_size);
            }
        }
        GD_PIXELATE_AVERAGE => {
            let mut y = 0;
            while y < im.sy {
                let mut x = 0;
                while x < im.sx {
                    let mut a = 0i32;
                    let mut r = 0i32;
                    let mut g = 0i32;
                    let mut b = 0i32;
                    let mut total = 0i32;
                    // sampling
                    for cy in 0..block_size {
                        for cx in 0..block_size {
                            let px = x.wrapping_add(cx);
                            let py = y.wrapping_add(cy);
                            if !bounds_safe(im, px, py) {
                                continue;
                            }
                            let c = gd_image_get_pixel(im, px, py);
                            a = a.wrapping_add(gd_image_alpha(im, c));
                            r = r.wrapping_add(gd_image_red(im, c));
                            g = g.wrapping_add(gd_image_green(im, c));
                            b = b.wrapping_add(gd_image_blue(im, c));
                            total = total.wrapping_add(1);
                        }
                    }
                    // drawing
                    if total > 0 {
                        let c = gd_image_color_resolve_alpha(
                            im,
                            r / total,
                            g / total,
                            b / total,
                            a / total,
                        );
                        gd_image_filled_rectangle(
                            im,
                            x,
                            y,
                            x.wrapping_add(block_size).wrapping_sub(1),
                            y.wrapping_add(block_size).wrapping_sub(1),
                            c,
                        );
                    }
                    x = x.wrapping_add(block_size);
                }
                y = y.wrapping_add(block_size);
            }
        }
        _ => return false,
    }
    true
}

/// `gdImageNegate`: inverts the red, green and blue channels.
pub(crate) fn gd_image_negate(src: &mut GdImage) -> bool {
    let f = get_pixel_function(src);

    for y in 0..src.sy {
        for x in 0..src.sx {
            let pxl = f(src, x, y);
            let r = gd_image_red(src, pxl);
            let g = gd_image_green(src, pxl);
            let b = gd_image_blue(src, pxl);
            let a = gd_image_alpha(src, pxl);

            let new_pxl = allocate_or_closest(src, 255 - r, 255 - g, 255 - b, a);
            gd_image_set_pixel(src, x, y, new_pxl);
        }
    }
    true
}

/// `gdImageGrayScale`: replaces red, green and blue with their REC.601 luma.
pub(crate) fn gd_image_gray_scale(src: &mut GdImage) -> bool {
    let alpha_blending = src.alpha_blending_flag;
    gd_image_alpha_blending(src, GD_EFFECT_REPLACE);

    let f = get_pixel_function(src);

    for y in 0..src.sy {
        for x in 0..src.sx {
            let pxl = f(src, x, y);
            let r = gd_image_red(src, pxl);
            let g = gd_image_green(src, pxl);
            let b = gd_image_blue(src, pxl);
            let a = gd_image_alpha(src, pxl);
            #[allow(clippy::cast_possible_truncation)]
            let v = (0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)) as i32;

            let new_pxl = allocate_or_closest(src, v, v, v, a);
            gd_image_set_pixel(src, x, y, new_pxl);
        }
    }
    gd_image_alpha_blending(src, alpha_blending);

    true
}

/// `gdImageBrightness`: adds `brightness` (-255..=255) to every channel.
pub(crate) fn gd_image_brightness(src: &mut GdImage, brightness: i32) -> bool {
    if !(-255..=255).contains(&brightness) {
        return false;
    }

    if brightness == 0 {
        return true;
    }

    let f = get_pixel_function(src);

    for y in 0..src.sy {
        for x in 0..src.sx {
            let pxl = f(src, x, y);

            let r = (gd_image_red(src, pxl) + brightness).clamp(0, 255);
            let g = (gd_image_green(src, pxl) + brightness).clamp(0, 255);
            let b = (gd_image_blue(src, pxl) + brightness).clamp(0, 255);
            let a = gd_image_alpha(src, pxl);

            let new_pxl = allocate_or_closest(src, r, g, b, a);
            gd_image_set_pixel(src, x, y, new_pxl);
        }
    }
    true
}

/// One channel of `gdImageContrast`, in C's operation order.
fn contrast_channel(c: i32, contrast: f64) -> f64 {
    let mut v = f64::from(c) / 255.0;
    v -= 0.5;
    v *= contrast;
    v += 0.5;
    v *= 255.0;
    if v > 255.0 {
        255.0
    } else if v < 0.0 {
        0.0
    } else {
        v
    }
}

/// `gdImageContrast`: negative values increase the contrast, positive values
/// decrease it.
pub(crate) fn gd_image_contrast(src: &mut GdImage, contrast: f64) -> bool {
    let f = get_pixel_function(src);

    let mut contrast = (100.0 - contrast) / 100.0;
    contrast *= contrast;

    for y in 0..src.sy {
        for x in 0..src.sx {
            let pxl = f(src, x, y);

            let r = gd_image_red(src, pxl);
            let g = gd_image_green(src, pxl);
            let b = gd_image_blue(src, pxl);
            let a = gd_image_alpha(src, pxl);

            let rf = contrast_channel(r, contrast);
            let bf = contrast_channel(b, contrast);
            let gf = contrast_channel(g, contrast);

            // (int) casts of values clamped to [0, 255].
            #[allow(clippy::cast_possible_truncation)]
            let (ri, gi, bi) = (rf as i32, gf as i32, bf as i32);
            let new_pxl = allocate_or_closest(src, ri, gi, bi, a);
            gd_image_set_pixel(src, x, y, new_pxl);
        }
    }
    true
}

/// `gdImageColor`: adds the given values to the channels, clamping each.
pub(crate) fn gd_image_color(
    src: &mut GdImage,
    red: i32,
    green: i32,
    blue: i32,
    alpha: i32,
) -> bool {
    let f = get_pixel_function(src);

    for y in 0..src.sy {
        for x in 0..src.sx {
            let pxl = f(src, x, y);
            let r = gd_image_red(src, pxl).wrapping_add(red).clamp(0, 255);
            let g = gd_image_green(src, pxl).wrapping_add(green).clamp(0, 255);
            let b = gd_image_blue(src, pxl).wrapping_add(blue).clamp(0, 255);
            let a = gd_image_alpha(src, pxl).wrapping_add(alpha).clamp(0, 127);

            let new_pxl = allocate_or_closest(src, r, g, b, a);
            gd_image_set_pixel(src, x, y, new_pxl);
        }
    }
    true
}

/// `gdImageConvolution`: applies a 3x3 convolution matrix, dividing by
/// `filter_div` and adding `offset`; edge pixels repeat outward.
pub(crate) fn gd_image_convolution(
    src: &mut GdImage,
    filter: &[[f32; 3]; 3],
    filter_div: f32,
    offset: f32,
) -> bool {
    // We need the original image with each safe neighbour pixel
    let Some(mut srcback) = gd_image_create_true_color(src.sx, src.sy) else {
        return false;
    };

    gd_image_save_alpha(&mut srcback, 1);
    let transparent = gd_image_color_allocate_alpha(&mut srcback, 0, 0, 0, 127);
    gd_image_fill(&mut srcback, 0, 0, transparent);

    gd_image_copy(&mut srcback, src, 0, 0, 0, 0, src.sx, src.sy);

    // C picks the getter for src and applies it to srcback, which is
    // truecolor; both getters read a truecolor image alike.
    let f = get_pixel_function(src);

    for y in 0..src.sy {
        for x in 0..src.sx {
            let mut new_r = 0.0f32;
            let mut new_g = 0.0f32;
            let mut new_b = 0.0f32;
            let pxl = f(&srcback, x, y);
            let new_a = gd_image_alpha(&srcback, pxl);

            for (j, row) in (0i32..).zip(filter.iter()) {
                let yv = (y - 1 + j).max(0).min(src.sy - 1);
                for (i, &k) in (0i32..).zip(row.iter()) {
                    let pxl = f(&srcback, (x - 1 + i).max(0).min(src.sx - 1), yv);
                    new_r += as_f32(gd_image_red(&srcback, pxl)) * k;
                    new_g += as_f32(gd_image_green(&srcback, pxl)) * k;
                    new_b += as_f32(gd_image_blue(&srcback, pxl)) * k;
                }
            }

            new_r = (new_r / filter_div) + offset;
            new_g = (new_g / filter_div) + offset;
            new_b = (new_b / filter_div) + offset;

            let new_ri = gd_clamp_float_to_byte(new_r);
            let new_gi = gd_clamp_float_to_byte(new_g);
            let new_bi = gd_clamp_float_to_byte(new_b);

            let new_pxl = allocate_or_closest(src, new_ri, new_gi, new_bi, new_a);
            gd_image_set_pixel(src, x, y, new_pxl);
        }
    }
    true
}

/// One channel of `gdImageSelectiveBlur`'s weights: 1/|centre - neighbour|,
/// or 1 when they are equal.
fn selective_weight(center: i32, neighbour: i32) -> f32 {
    let mut d = as_f32(center) - as_f32(neighbour);
    if d < 0.0 {
        d = -d;
    }
    if d == 0.0 {
        1.0
    } else {
        1.0 / d
    }
}

/// Divides every weight by `sum` unless it is zero (`gdImageSelectiveBlur`
/// does this per element for the three kernels; the elements are
/// independent, so per kernel is the same).
fn normalize_kernel(m: &mut [[f32; 3]; 3], sum: f32) {
    if sum != 0.0 {
        for v in m.iter_mut().flatten() {
            *v /= sum;
        }
    }
}

/// `gdImageSelectiveBlur`
///
/// As in C, neighbours are read from `src` while it is being rewritten, and
/// their channels are decoded as if they were truecolor (srcback's kind),
/// even for a palette image.
pub(crate) fn gd_image_selective_blur(src: &mut GdImage) -> bool {
    // We need the original image with each safe neighbour pixel
    let Some(mut srcback) = gd_image_create_true_color(src.sx, src.sy) else {
        return false;
    };
    gd_image_copy(&mut srcback, src, 0, 0, 0, 0, src.sx, src.sy);

    let f = get_pixel_function(src);
    let mut flt_r = [[0.0f32; 3]; 3];
    let mut flt_g = [[0.0f32; 3]; 3];
    let mut flt_b = [[0.0f32; 3]; 3];
    let mut new_a = 0;

    for y in 0..src.sy {
        for x in 0..src.sx {
            let mut flt_r_sum = 0.0f32;
            let mut flt_g_sum = 0.0f32;
            let mut flt_b_sum = 0.0f32;
            let cpxl = f(src, x, y);

            // j and i index the 3x3 kernel; dj and di are their offsets,
            // C's `- (3 >> 1) + j`.
            for (j, dj) in (0..3usize).zip(-1i32..) {
                for (i, di) in (0..3usize).zip(-1i32..) {
                    if j == 1 && i == 1 {
                        flt_r[1][1] = 0.5;
                        flt_g[1][1] = 0.5;
                        flt_b[1][1] = 0.5;
                    } else {
                        let pxl = f(src, x + di, y + dj);
                        new_a = gd_image_alpha(&srcback, pxl);

                        flt_r[j][i] = selective_weight(
                            gd_image_red(&srcback, cpxl),
                            gd_image_red(&srcback, pxl),
                        );
                        flt_g[j][i] = selective_weight(
                            gd_image_green(&srcback, cpxl),
                            gd_image_green(&srcback, pxl),
                        );
                        flt_b[j][i] = selective_weight(
                            gd_image_blue(&srcback, cpxl),
                            gd_image_blue(&srcback, pxl),
                        );
                    }

                    flt_r_sum += flt_r[j][i];
                    flt_g_sum += flt_g[j][i];
                    flt_b_sum += flt_b[j][i];
                }
            }

            normalize_kernel(&mut flt_r, flt_r_sum);
            normalize_kernel(&mut flt_g, flt_g_sum);
            normalize_kernel(&mut flt_b, flt_b_sum);

            let mut new_r = 0.0f32;
            let mut new_g = 0.0f32;
            let mut new_b = 0.0f32;

            for (j, dj) in (0..3usize).zip(-1i32..) {
                for (i, di) in (0..3usize).zip(-1i32..) {
                    let pxl = f(src, x + di, y + dj);
                    new_r += as_f32(gd_image_red(&srcback, pxl)) * flt_r[j][i];
                    new_g += as_f32(gd_image_green(&srcback, pxl)) * flt_g[j][i];
                    new_b += as_f32(gd_image_blue(&srcback, pxl)) * flt_b[j][i];
                }
            }

            let clamp = |v: f32| {
                if v > 255.0 {
                    255.0
                } else if v < 0.0 {
                    0.0
                } else {
                    v
                }
            };
            new_r = clamp(new_r);
            new_g = clamp(new_g);
            new_b = clamp(new_b);
            #[allow(clippy::cast_possible_truncation)]
            let (ri, gi, bi) = (new_r as i32, new_g as i32, new_b as i32);
            let new_pxl = allocate_or_closest(src, ri, gi, bi, new_a);
            gd_image_set_pixel(src, x, y, new_pxl);
        }
    }
    true
}

/// `gdImageEdgeDetectQuick`
pub(crate) fn gd_image_edge_detect_quick(src: &mut GdImage) -> bool {
    let filter = [[-1.0, 0.0, -1.0], [0.0, 4.0, 0.0], [-1.0, 0.0, -1.0]];
    gd_image_convolution(src, &filter, 1.0, 127.0)
}

/// `gdImageGaussianBlur`: a Gaussian blur of radius 1, in place.
pub(crate) fn gd_image_gaussian_blur(im: &mut GdImage) -> bool {
    let filter = [[1.0, 2.0, 1.0], [2.0, 4.0, 2.0], [1.0, 2.0, 1.0]];
    gd_image_convolution(im, &filter, 16.0, 0.0)
}

/// `gdImageEmboss`
pub(crate) fn gd_image_emboss(im: &mut GdImage) -> bool {
    let filter = [[1.5, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, -1.5]];
    gd_image_convolution(im, &filter, 1.0, 127.0)
}

/// `gdImageMeanRemoval`
pub(crate) fn gd_image_mean_removal(im: &mut GdImage) -> bool {
    let filter = [[-1.0, -1.0, -1.0], [-1.0, 9.0, -1.0], [-1.0, -1.0, -1.0]];
    gd_image_convolution(im, &filter, 1.0, 0.0)
}

/// `gdImageSmooth`: `weight` is the centre weight.
pub(crate) fn gd_image_smooth(im: &mut GdImage, weight: f32) -> bool {
    let mut filter = [[1.0, 1.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0]];
    filter[1][1] = weight;
    gd_image_convolution(im, &filter, weight + 8.0, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glibc_rand_sequence() {
        // glibc: srand(1); rand(), rand(), rand(), ...
        let mut r = GlibcRand::srand(1);
        assert_eq!(r.rand(), 1_804_289_383);
        assert_eq!(r.rand(), 846_930_886);
        assert_eq!(r.rand(), 1_681_692_777);
        assert_eq!(r.rand(), 1_714_636_915);
        assert_eq!(r.rand(), 1_957_747_793);
        // srand(0) is srand(1).
        let mut z = GlibcRand::srand(0);
        assert_eq!(z.rand(), 1_804_289_383);
        // A seed that is negative as int32_t (values from glibc).
        let mut n = GlibcRand::srand(0x8000_0001);
        assert_eq!(n.rand(), 1_081_815_585);
        assert_eq!(n.rand(), 5_219_348);
        let mut m = GlibcRand::srand(123_456_789);
        assert_eq!(m.rand(), 1_965_102_536);
        assert_eq!(m.rand(), 1_639_725_855);
    }

    #[test]
    fn clamp_float_to_byte() {
        assert_eq!(gd_clamp_float_to_byte(f32::NAN), 0);
        assert_eq!(gd_clamp_float_to_byte(f32::INFINITY), 255);
        assert_eq!(gd_clamp_float_to_byte(f32::NEG_INFINITY), 0);
        assert_eq!(gd_clamp_float_to_byte(300.0), 255);
        assert_eq!(gd_clamp_float_to_byte(-3.0), 0);
        assert_eq!(gd_clamp_float_to_byte(127.9), 127);
    }

    #[test]
    fn contrast_channel_order() {
        // contrast 50 -> ((100 - 50) / 100)^2 = 0.25
        let c = 0.25;
        let expect = ((((200.0f64 / 255.0) - 0.5) * c) + 0.5) * 255.0;
        assert_eq!(contrast_channel(200, c), expect);
        assert_eq!(contrast_channel(255, 4.0), 255.0);
        assert_eq!(contrast_channel(0, 4.0), 0.0);
    }

    #[test]
    fn selective_weights() {
        assert_eq!(selective_weight(10, 10), 1.0);
        assert_eq!(selective_weight(10, 14), 0.25);
        assert_eq!(selective_weight(14, 10), 0.25);
    }

    #[test]
    fn negate_and_brightness() {
        // Opaque colours only: a truecolor image blends on gdImageSetPixel.
        let mut im = gd_image_create_true_color(2, 1).expect("image");
        gd_image_set_pixel(&mut im, 0, 0, 0x0010_2030);
        gd_image_set_pixel(&mut im, 1, 0, 0x0000_00ff);
        assert!(gd_image_negate(&mut im));
        assert_eq!(gd_image_get_pixel(&im, 0, 0), 0x00ef_dfcf);
        assert_eq!(gd_image_get_pixel(&im, 1, 0), 0x00ff_ff00);
        assert!(gd_image_brightness(&mut im, 20));
        assert_eq!(gd_image_get_pixel(&im, 0, 0), 0x00ff_f3e3);
        assert!(!gd_image_brightness(&mut im, 256));
    }

    #[test]
    fn grayscale() {
        let mut im = gd_image_create_true_color(1, 1).expect("image");
        gd_image_set_pixel(&mut im, 0, 0, 0x00ff_0000);
        assert!(gd_image_gray_scale(&mut im));
        // (int)(.299 * 255) = 76
        assert_eq!(gd_image_get_pixel(&im, 0, 0), 0x004c_4c4c);
    }

    #[test]
    fn scatter_rejects_and_accepts() {
        let mut im = gd_image_create_true_color(4, 4).expect("image");
        assert!(gd_image_scatter(&mut im, 0, 0));
        assert!(!gd_image_scatter(&mut im, 3, 3));
        assert!(scatter_ex(&mut im, -1, 2, None, 1));
        let s = GdScatter {
            sub: 2,
            plus: 1,
            num_colors: 0,
            colors: Vec::new(),
            seed: 1,
        };
        assert!(!gd_image_scatter_ex(&mut im, &s));
    }

    fn numbered(w: i32, h: i32) -> Box<GdImage> {
        let mut im = gd_image_create_true_color(w, h).expect("image");
        for y in 0..h {
            for x in 0..w {
                gd_image_set_pixel(&mut im, x, y, (y * w + x + 1) * 0x10);
            }
        }
        im
    }

    fn pixels(im: &GdImage) -> Vec<i32> {
        let mut v = Vec::new();
        for y in 0..im.sy {
            for x in 0..im.sx {
                v.push(gd_image_get_pixel(im, x, y));
            }
        }
        v
    }

    /// Expected pixels from `gdImageScatterEx`'s loop compiled in C against
    /// glibc's srand/rand.
    #[test]
    fn scatter_matches_c() {
        let mut im = numbered(5, 4);
        assert!(scatter_ex(&mut im, -1, 2, None, 1));
        assert_eq!(
            pixels(&im),
            [
                0x20, 0x10, 0x60, 0x50, 0x30, 0xc0, 0x80, 0x90, 0x40, 0xa0, 0xb0, 0x100, 0x130,
                0x120, 0xe0, 0x70, 0x110, 0xf0, 0xd0, 0x140,
            ]
        );

        let mut im = numbered(5, 4);
        let s = GdScatter {
            sub: -1,
            plus: 2,
            num_colors: 2,
            colors: vec![0x10, 0x70],
            seed: 7,
        };
        assert!(gd_image_scatter_ex(&mut im, &s));
        assert_eq!(
            pixels(&im),
            [
                0x10, 0x70, 0x30, 0x40, 0x50, 0x60, 0x20, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0,
                0xf0, 0x100, 0x110, 0x120, 0x130, 0x140,
            ]
        );
    }

    #[test]
    fn pixelate_modes() {
        let mut im = gd_image_create_true_color(4, 4).expect("image");
        gd_image_set_pixel(&mut im, 0, 0, 0x0000_0064);
        assert!(!gd_image_pixelate(&mut im, 0, GD_PIXELATE_UPPERLEFT));
        assert!(gd_image_pixelate(&mut im, 1, 7));
        assert!(!gd_image_pixelate(&mut im, 2, 7));
        assert!(gd_image_pixelate(&mut im, 2, GD_PIXELATE_AVERAGE));
        // (100 + 0 + 0 + 0) / 4 = 25
        assert_eq!(gd_image_get_pixel(&im, 1, 1), 0x0000_0019);
    }
}
