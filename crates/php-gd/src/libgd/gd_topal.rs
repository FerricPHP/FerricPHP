// gd_topal, adapted from jquant2.c
//
// Copyright (C) 1991-1996, Thomas G. Lane.
// This file is part of the Independent JPEG Group's software.
// For conditions of distribution and use, see the accompanying README file.
//
// THOMAS BOUTELL & BAREND GEHRELS, february 2003
// adapted the code to work within gd rather than within libjpeg.
// If it is not working, it's not Thomas G. Lane's fault.
//
// Derived from php-src ext/gd/libgd/gd_topal.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! Truecolor to palette conversion: libjpeg's two-pass median-cut colour
//! quantizer (jquant2) with optional Floyd-Steinberg dithering, plus the
//! `NeuQuant` dispatch. PHP's copy of libgd is built without libimagequant,
//! so `GD_QUANT_LIQ` is refused by the method setter and never runs.

// The casts mirror C's implicit int/short/unsigned char conversions, and
// the short names are jquant2's.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines
)]

use super::gd::{gd_image_copy, gd_image_create};
use super::gd_h::{
    gd_true_color_get_blue, gd_true_color_get_green, gd_true_color_get_red, GdImage,
    GD_ALPHA_TRANSPARENT, GD_MAX_COLORS, GD_QUANT_DEFAULT, GD_QUANT_LIQ, GD_QUANT_NEUQUANT,
};
use super::gd_nnquant::gd_image_neu_quant;
use super::gd_security::overflow2;
use super::gdhelpers::{gd_alloc_fits, gd_calloc};

const TRUE: i32 = 1;
const FALSE: i32 = 0;

const BITS_IN_JSAMPLE: i32 = 8;
/// `MAXJSAMPLE` is `gdMaxColors - 1`.
const MAXJSAMPLE: i32 = 255;
const MAXNUMCOLORS: usize = (MAXJSAMPLE + 1) as usize;

// Distance scale factors, R/G/B order (RGB_RED == 0).
const C0_SCALE: i32 = 2;
const C1_SCALE: i32 = 3;
const C2_SCALE: i32 = 1;

const HIST_C0_BITS: i32 = 5;
const HIST_C1_BITS: i32 = 6;
const HIST_C2_BITS: i32 = 5;

const HIST_C0_ELEMS: usize = 1 << HIST_C0_BITS;
const HIST_C1_ELEMS: usize = 1 << HIST_C1_BITS;
const HIST_C2_ELEMS: usize = 1 << HIST_C2_BITS;

const C0_SHIFT: i32 = BITS_IN_JSAMPLE - HIST_C0_BITS;
const C1_SHIFT: i32 = BITS_IN_JSAMPLE - HIST_C1_BITS;
const C2_SHIFT: i32 = BITS_IN_JSAMPLE - HIST_C2_BITS;

const BOX_C0_LOG: i32 = HIST_C0_BITS - 3;
const BOX_C1_LOG: i32 = HIST_C1_BITS - 3;
const BOX_C2_LOG: i32 = HIST_C2_BITS - 3;

const BOX_C0_ELEMS: usize = 1 << BOX_C0_LOG;
const BOX_C1_ELEMS: usize = 1 << BOX_C1_LOG;
const BOX_C2_ELEMS: usize = 1 << BOX_C2_LOG;
const BOX_CELLS: usize = BOX_C0_ELEMS * BOX_C1_ELEMS * BOX_C2_ELEMS;

const BOX_C0_SHIFT: i32 = C0_SHIFT + BOX_C0_LOG;
const BOX_C1_SHIFT: i32 = C1_SHIFT + BOX_C1_LOG;
const BOX_C2_SHIFT: i32 = C2_SHIFT + BOX_C2_LOG;

const STEP_C0: i32 = (1 << C0_SHIFT) * C0_SCALE;
const STEP_C1: i32 = (1 << C1_SHIFT) * C1_SCALE;
const STEP_C2: i32 = (1 << C2_SHIFT) * C2_SCALE;

/// `sizeof(box)` on LP64: seven ints and a long, padded to 8.
const SIZEOF_BOX: i32 = 32;

/// The histogram (`hist3d`): `histogram[c0][c1][c2]` flattened, one
/// unsigned 16-bit cell each. It doubles as the inverse colour map cache.
struct Histogram {
    cells: Vec<u16>,
}

impl Histogram {
    fn new() -> Self {
        Histogram {
            cells: vec![0; HIST_C0_ELEMS * HIST_C1_ELEMS * HIST_C2_ELEMS],
        }
    }

    #[inline]
    fn idx(c0: i32, c1: i32, c2: i32) -> usize {
        (c0 as usize * HIST_C1_ELEMS + c1 as usize) * HIST_C2_ELEMS + c2 as usize
    }

    #[inline]
    fn get(&self, c0: i32, c1: i32, c2: i32) -> u16 {
        self.cells[Self::idx(c0, c1, c2)]
    }

    /// zeroHistogram
    fn zero(&mut self) {
        self.cells.fill(0);
    }
}

/// `my_cquantizer`: the histogram and the Floyd-Steinberg state.
struct Cquantizer {
    histogram: Histogram,
    /// Accumulated errors (`FSERROR` is a 16-bit short), `(sx + 2) * 3` entries.
    fserrors: Vec<i16>,
    /// `error_limiter` indexes -MAXJSAMPLE..=MAXJSAMPLE; stored with an
    /// offset of MAXJSAMPLE.
    error_limiter: Vec<i32>,
}

impl Cquantizer {
    #[inline]
    fn error_limit(&self, v: i32) -> i32 {
        self.error_limiter[(v + MAXJSAMPLE) as usize]
    }
}

/// The source of a quantization: the truecolor rows and the transparent
/// colour of the original image.
struct Source<'a> {
    tpixels: &'a [Vec<i32>],
    sx: i32,
    sy: i32,
    transparent: i32,
}

/// `prescan_quantize`
fn prescan_quantize(src: &Source<'_>, cq: &mut Cquantizer) {
    for row in 0..src.sy as usize {
        let line = &src.tpixels[row];
        for &p in line.iter().take(src.sx as usize) {
            let r = gd_true_color_get_red(p) >> C0_SHIFT;
            let g = gd_true_color_get_green(p) >> C1_SHIFT;
            let b = gd_true_color_get_blue(p) >> C2_SHIFT;
            // 2.0.12: Steven Brown: support a single totally transparent
            // color in the original.
            if src.transparent >= 0 && p == src.transparent {
                continue;
            }
            let cell = &mut cq.histogram.cells[Histogram::idx(r, g, b)];
            // Increment, check for overflow and undo the increment if so.
            *cell = cell.wrapping_add(1);
            if *cell == 0 {
                *cell = cell.wrapping_sub(1);
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct QBox {
    c0min: i32,
    c0max: i32,
    c1min: i32,
    c1max: i32,
    c2min: i32,
    c2max: i32,
    /// The volume (actually 2-norm) of the box.
    volume: i32,
    /// The number of nonzero histogram cells within this box (`long`).
    colorcount: i64,
}

/// `find_biggest_color_pop`
fn find_biggest_color_pop(boxlist: &[QBox], numboxes: usize) -> Option<usize> {
    let mut maxc: i64 = 0;
    let mut which = None;
    for (i, b) in boxlist.iter().enumerate().take(numboxes) {
        if b.colorcount > maxc && b.volume > 0 {
            which = Some(i);
            maxc = b.colorcount;
        }
    }
    which
}

/// `find_biggest_volume`
fn find_biggest_volume(boxlist: &[QBox], numboxes: usize) -> Option<usize> {
    let mut maxv: i32 = 0;
    let mut which = None;
    for (i, b) in boxlist.iter().enumerate().take(numboxes) {
        if b.volume > maxv {
            which = Some(i);
            maxv = b.volume;
        }
    }
    which
}

/// `update_box`: shrink the box to the minimum bounding box of its nonzero
/// cells, then recompute its volume and population.
fn update_box(h: &Histogram, boxp: &mut QBox) {
    let mut c0min = boxp.c0min;
    let mut c0max = boxp.c0max;
    let mut c1min = boxp.c1min;
    let mut c1max = boxp.c1max;
    let mut c2min = boxp.c2min;
    let mut c2max = boxp.c2max;

    if c0max > c0min {
        'have_c0min: for c0 in c0min..=c0max {
            for c1 in c1min..=c1max {
                for c2 in c2min..=c2max {
                    if h.get(c0, c1, c2) != 0 {
                        c0min = c0;
                        boxp.c0min = c0;
                        break 'have_c0min;
                    }
                }
            }
        }
    }
    if c0max > c0min {
        'have_c0max: for c0 in (c0min..=c0max).rev() {
            for c1 in c1min..=c1max {
                for c2 in c2min..=c2max {
                    if h.get(c0, c1, c2) != 0 {
                        c0max = c0;
                        boxp.c0max = c0;
                        break 'have_c0max;
                    }
                }
            }
        }
    }
    if c1max > c1min {
        'have_c1min: for c1 in c1min..=c1max {
            for c0 in c0min..=c0max {
                for c2 in c2min..=c2max {
                    if h.get(c0, c1, c2) != 0 {
                        c1min = c1;
                        boxp.c1min = c1;
                        break 'have_c1min;
                    }
                }
            }
        }
    }
    if c1max > c1min {
        'have_c1max: for c1 in (c1min..=c1max).rev() {
            for c0 in c0min..=c0max {
                for c2 in c2min..=c2max {
                    if h.get(c0, c1, c2) != 0 {
                        c1max = c1;
                        boxp.c1max = c1;
                        break 'have_c1max;
                    }
                }
            }
        }
    }
    if c2max > c2min {
        'have_c2min: for c2 in c2min..=c2max {
            for c0 in c0min..=c0max {
                for c1 in c1min..=c1max {
                    if h.get(c0, c1, c2) != 0 {
                        c2min = c2;
                        boxp.c2min = c2;
                        break 'have_c2min;
                    }
                }
            }
        }
    }
    if c2max > c2min {
        'have_c2max: for c2 in (c2min..=c2max).rev() {
            for c0 in c0min..=c0max {
                for c1 in c1min..=c1max {
                    if h.get(c0, c1, c2) != 0 {
                        c2max = c2;
                        boxp.c2max = c2;
                        break 'have_c2max;
                    }
                }
            }
        }
    }

    // Update box volume: the 2-norm, in JSAMPLE units, scaled.
    let dist0 = ((c0max - c0min) << C0_SHIFT) * C0_SCALE;
    let dist1 = ((c1max - c1min) << C1_SHIFT) * C1_SCALE;
    let dist2 = ((c2max - c2min) << C2_SHIFT) * C2_SCALE;
    boxp.volume = dist0 * dist0 + dist1 * dist1 + dist2 * dist2;

    // Now scan the remaining volume of the box and compute its population.
    let mut ccount: i64 = 0;
    for c0 in c0min..=c0max {
        for c1 in c1min..=c1max {
            for c2 in c2min..=c2max {
                if h.get(c0, c1, c2) != 0 {
                    ccount += 1;
                }
            }
        }
    }
    boxp.colorcount = ccount;
}

/// `median_cut`: repeatedly select and split the largest box until there
/// are enough boxes.
fn median_cut(
    h: &Histogram,
    boxlist: &mut [QBox],
    mut numboxes: usize,
    desired_colors: i32,
) -> usize {
    while (numboxes as i32) < desired_colors {
        // Select the box to split: by population for the first half, then
        // by volume.
        let b1 = if numboxes as i32 * 2 <= desired_colors {
            find_biggest_color_pop(boxlist, numboxes)
        } else {
            find_biggest_volume(boxlist, numboxes)
        };
        let Some(b1) = b1 else {
            // No splittable boxes left.
            break;
        };
        let mut a = boxlist[b1];
        // Copy the colour bounds to the new box.
        let mut b = QBox {
            c0min: a.c0min,
            c0max: a.c0max,
            c1min: a.c1min,
            c1max: a.c1max,
            c2min: a.c2min,
            c2max: a.c2max,
            ..boxlist[numboxes]
        };
        // Choose the axis to split on: the longest scaled axis, ties going
        // to green, then red, blue last.
        let c0 = ((a.c0max - a.c0min) << C0_SHIFT) * C0_SCALE;
        let c1 = ((a.c1max - a.c1min) << C1_SHIFT) * C1_SCALE;
        let c2 = ((a.c2max - a.c2min) << C2_SHIFT) * C2_SCALE;
        let mut cmax = c1;
        let mut n = 1;
        if c0 > cmax {
            cmax = c0;
            n = 0;
        }
        if c2 > cmax {
            n = 2;
        }
        // Split at the halfway point.
        match n {
            0 => {
                let lb = (a.c0max + a.c0min) / 2;
                a.c0max = lb;
                b.c0min = lb + 1;
            }
            1 => {
                let lb = (a.c1max + a.c1min) / 2;
                a.c1max = lb;
                b.c1min = lb + 1;
            }
            _ => {
                let lb = (a.c2max + a.c2min) / 2;
                a.c2max = lb;
                b.c2min = lb + 1;
            }
        }
        // Update stats for the boxes.
        update_box(h, &mut a);
        update_box(h, &mut b);
        boxlist[b1] = a;
        boxlist[numboxes] = b;
        numboxes += 1;
    }
    numboxes
}

/// `compute_color`: the representative colour of a box is the mean of its
/// cells' centres, weighted by population.
fn compute_color(h: &Histogram, nim: &mut GdImage, boxp: &QBox, icolor: usize) {
    let mut total: i64 = 0;
    let mut c0total: i64 = 0;
    let mut c1total: i64 = 0;
    let mut c2total: i64 = 0;

    for c0 in boxp.c0min..=boxp.c0max {
        for c1 in boxp.c1min..=boxp.c1max {
            for c2 in boxp.c2min..=boxp.c2max {
                let count = i64::from(h.get(c0, c1, c2));
                if count != 0 {
                    total += count;
                    c0total += i64::from((c0 << C0_SHIFT) + ((1 << C0_SHIFT) >> 1)) * count;
                    c1total += i64::from((c1 << C1_SHIFT) + ((1 << C1_SHIFT) >> 1)) * count;
                    c2total += i64::from((c2 << C2_SHIFT) + ((1 << C2_SHIFT) >> 1)) * count;
                }
            }
        }
    }

    // 2.0.16: Paul den Dulk found an occasion where total can be 0.
    if total != 0 {
        nim.red[icolor] = ((c0total + (total >> 1)) / total) as i32;
        nim.green[icolor] = ((c1total + (total >> 1)) / total) as i32;
        nim.blue[icolor] = ((c2total + (total >> 1)) / total) as i32;
    } else {
        nim.red[icolor] = 255;
        nim.green[icolor] = 255;
        nim.blue[icolor] = 255;
    }
    nim.open[icolor] = 0;
}

/// `select_colors`: master routine for colour selection.
fn select_colors(src: &Source<'_>, nim: &mut GdImage, cq: &Cquantizer, desired_colors: i32) {
    // This can't happen because desired_colors is clamped at gdMaxColors,
    // but anyway.
    if overflow2(desired_colors, SIZEOF_BOX) {
        return;
    }
    let mut boxlist = vec![QBox::default(); desired_colors as usize];
    // Initialize one box containing the whole space.
    let mut numboxes = 1;
    boxlist[0].c0min = 0;
    boxlist[0].c0max = MAXJSAMPLE >> C0_SHIFT;
    boxlist[0].c1min = 0;
    boxlist[0].c1max = MAXJSAMPLE >> C1_SHIFT;
    boxlist[0].c2min = 0;
    boxlist[0].c2max = MAXJSAMPLE >> C2_SHIFT;
    // Shrink it to the actually used volume and set its statistics.
    update_box(&cq.histogram, &mut boxlist[0]);
    // Perform median-cut to produce the final box list.
    numboxes = median_cut(&cq.histogram, &mut boxlist, numboxes, desired_colors);
    // Compute the representative colour for each box, fill the colormap.
    for (i, b) in boxlist.iter().enumerate().take(numboxes) {
        compute_color(&cq.histogram, nim, b, i);
    }
    nim.colors_total = numboxes as i32;

    // If there is a pure transparency colour, add it as the last palette
    // entry, without counting it yet, so that the matching phase does not
    // use it for pixels that were not transparent.
    if src.transparent >= 0 {
        let t = nim.colors_total as usize;
        nim.red[t] = gd_true_color_get_red(src.transparent);
        nim.green[t] = gd_true_color_get_green(src.transparent);
        nim.blue[t] = gd_true_color_get_blue(src.transparent);
        nim.alpha[t] = GD_ALPHA_TRANSPARENT;
        nim.open[t] = 0;
    }
}

/// `find_nearby_colors`: the colormap entries close enough to an update box
/// to be candidates for the nearest entry of some cell in it (Heckbert's
/// locally sorted search). Returns the number of candidates placed in
/// `colorlist`.
fn find_nearby_colors(
    nim: &GdImage,
    minc0: i32,
    minc1: i32,
    minc2: i32,
    colorlist: &mut [u8; MAXNUMCOLORS],
) -> usize {
    let numcolors = nim.colors_total.max(0) as usize;
    let mut mindist = [0i32; MAXNUMCOLORS];

    let maxc0 = minc0 + ((1 << BOX_C0_SHIFT) - (1 << C0_SHIFT));
    let centerc0 = (minc0 + maxc0) >> 1;
    let maxc1 = minc1 + ((1 << BOX_C1_SHIFT) - (1 << C1_SHIFT));
    let centerc1 = (minc1 + maxc1) >> 1;
    let maxc2 = minc2 + ((1 << BOX_C2_SHIFT) - (1 << C2_SHIFT));
    let centerc2 = (minc2 + maxc2) >> 1;

    let mut minmaxdist: i32 = 0x7FFF_FFFF;

    for (i, md) in mindist.iter_mut().enumerate().take(numcolors) {
        let mut min_dist;
        let mut max_dist;
        let mut tdist;

        let x = nim.red[i];
        if x < minc0 {
            tdist = (x - minc0) * C0_SCALE;
            min_dist = tdist * tdist;
            tdist = (x - maxc0) * C0_SCALE;
            max_dist = tdist * tdist;
        } else if x > maxc0 {
            tdist = (x - maxc0) * C0_SCALE;
            min_dist = tdist * tdist;
            tdist = (x - minc0) * C0_SCALE;
            max_dist = tdist * tdist;
        } else {
            // Within the cell range, so no contribution to min_dist.
            min_dist = 0;
            if x <= centerc0 {
                tdist = (x - maxc0) * C0_SCALE;
            } else {
                tdist = (x - minc0) * C0_SCALE;
            }
            max_dist = tdist * tdist;
        }

        let x = nim.green[i];
        if x < minc1 {
            tdist = (x - minc1) * C1_SCALE;
            min_dist += tdist * tdist;
            tdist = (x - maxc1) * C1_SCALE;
            max_dist += tdist * tdist;
        } else if x > maxc1 {
            tdist = (x - maxc1) * C1_SCALE;
            min_dist += tdist * tdist;
            tdist = (x - minc1) * C1_SCALE;
            max_dist += tdist * tdist;
        } else {
            if x <= centerc1 {
                tdist = (x - maxc1) * C1_SCALE;
            } else {
                tdist = (x - minc1) * C1_SCALE;
            }
            max_dist += tdist * tdist;
        }

        let x = nim.blue[i];
        if x < minc2 {
            tdist = (x - minc2) * C2_SCALE;
            min_dist += tdist * tdist;
            tdist = (x - maxc2) * C2_SCALE;
            max_dist += tdist * tdist;
        } else if x > maxc2 {
            tdist = (x - maxc2) * C2_SCALE;
            min_dist += tdist * tdist;
            tdist = (x - minc2) * C2_SCALE;
            max_dist += tdist * tdist;
        } else {
            if x <= centerc2 {
                tdist = (x - maxc2) * C2_SCALE;
            } else {
                tdist = (x - minc2) * C2_SCALE;
            }
            max_dist += tdist * tdist;
        }

        *md = min_dist;
        if max_dist < minmaxdist {
            minmaxdist = max_dist;
        }
    }

    // Only colours within minmaxdist of some part of the box need be
    // considered.
    let mut ncolors = 0;
    for (i, &d) in mindist.iter().enumerate().take(numcolors) {
        if d <= minmaxdist {
            colorlist[ncolors] = i as u8;
            ncolors += 1;
        }
    }
    ncolors
}

/// `find_best_colors`: the closest colormap entry for each cell of the
/// update box, among the candidates, by Thomas' incremental distances.
fn find_best_colors(
    nim: &GdImage,
    minc0: i32,
    minc1: i32,
    minc2: i32,
    colorlist: &[u8],
    bestcolor: &mut [u8; BOX_CELLS],
) {
    // The distance to the nearest-so-far colour of each cell.
    let mut bestdist = [0x7FFF_FFFFi32; BOX_CELLS];

    for &icolor in colorlist {
        let ic = usize::from(icolor);
        let r = nim.red[ic];
        let g = nim.green[ic];
        let b = nim.blue[ic];

        // Squared distance from minc0/c1/c2 to this colour.
        let mut inc0 = (minc0 - r) * C0_SCALE;
        let mut dist0 = inc0 * inc0;
        let mut inc1 = (minc1 - g) * C1_SCALE;
        dist0 += inc1 * inc1;
        let mut inc2 = (minc2 - b) * C2_SCALE;
        dist0 += inc2 * inc2;
        // The initial difference increments.
        inc0 = inc0 * (2 * STEP_C0) + STEP_C0 * STEP_C0;
        inc1 = inc1 * (2 * STEP_C1) + STEP_C1 * STEP_C1;
        inc2 = inc2 * (2 * STEP_C2) + STEP_C2 * STEP_C2;
        // Loop over all cells in the box, updating distances.
        let mut cell = 0usize;
        let mut xx0 = inc0;
        for _ in 0..BOX_C0_ELEMS {
            let mut dist1 = dist0;
            let mut xx1 = inc1;
            for _ in 0..BOX_C1_ELEMS {
                let mut dist2 = dist1;
                let mut xx2 = inc2;
                for _ in 0..BOX_C2_ELEMS {
                    if dist2 < bestdist[cell] {
                        bestdist[cell] = dist2;
                        bestcolor[cell] = icolor;
                    }
                    dist2 += xx2;
                    xx2 += 2 * STEP_C2 * STEP_C2;
                    cell += 1;
                }
                dist1 += xx1;
                xx1 += 2 * STEP_C1 * STEP_C1;
            }
            dist0 += xx0;
            xx0 += 2 * STEP_C0 * STEP_C0;
        }
    }
}

/// `fill_inverse_cmap`: fill the inverse-colormap entries of the update box
/// that contains histogram cell c0/c1/c2.
fn fill_inverse_cmap(nim: &GdImage, cq: &mut Cquantizer, c0: i32, c1: i32, c2: i32) {
    let mut colorlist = [0u8; MAXNUMCOLORS];
    let mut bestcolor = [0u8; BOX_CELLS];

    // Convert cell coordinates to an update box ID.
    let c0 = c0 >> BOX_C0_LOG;
    let c1 = c1 >> BOX_C1_LOG;
    let c2 = c2 >> BOX_C2_LOG;

    // True coordinates of the centre of the box's origin cell.
    let minc0 = (c0 << BOX_C0_SHIFT) + ((1 << C0_SHIFT) >> 1);
    let minc1 = (c1 << BOX_C1_SHIFT) + ((1 << C1_SHIFT) >> 1);
    let minc2 = (c2 << BOX_C2_SHIFT) + ((1 << C2_SHIFT) >> 1);

    let numcolors = find_nearby_colors(nim, minc0, minc1, minc2, &mut colorlist);
    find_best_colors(
        nim,
        minc0,
        minc1,
        minc2,
        &colorlist[..numcolors],
        &mut bestcolor,
    );

    // Save the best colour numbers (plus 1) in the main cache array.
    let c0 = c0 << BOX_C0_LOG;
    let c1 = c1 << BOX_C1_LOG;
    let c2 = c2 << BOX_C2_LOG;
    let mut cptr = 0usize;
    for ic0 in 0..BOX_C0_ELEMS as i32 {
        for ic1 in 0..BOX_C1_ELEMS as i32 {
            let base = Histogram::idx(c0 + ic0, c1 + ic1, c2);
            for ic2 in 0..BOX_C2_ELEMS {
                cq.histogram.cells[base + ic2] = u16::from(bestcolor[cptr]) + 1;
                cptr += 1;
            }
        }
    }
}

/// `pass2_no_dither`: map each pixel to its nearest colormap entry.
fn pass2_no_dither(src: &Source<'_>, nim: &mut GdImage, cq: &mut Cquantizer) {
    let width = src.sx as usize;
    for row in 0..src.sy as usize {
        for col in 0..width {
            let p = src.tpixels[row][col];
            let r = gd_true_color_get_red(p);
            let g = gd_true_color_get_green(p);
            let b = gd_true_color_get_blue(p);

            // A transparent pixel gets the index that is later added at the
            // end of the palette as the transparent index.
            if src.transparent >= 0 && src.transparent == p {
                nim.pixels[row][col] = nim.colors_total as u8;
                continue;
            }
            let c0 = r >> C0_SHIFT;
            let c1 = g >> C1_SHIFT;
            let c2 = b >> C2_SHIFT;
            // If this colour has not been seen before, find the nearest
            // colormap entry and update the cache.
            if cq.histogram.get(c0, c1, c2) == 0 {
                fill_inverse_cmap(nim, cq, c0, c1, c2);
            }
            nim.pixels[row][col] = cq.histogram.get(c0, c1, c2).wrapping_sub(1) as u8;
        }
    }
}

/// `range_limit`
#[inline]
fn range_limit(x: i32) -> i32 {
    x.clamp(0, 255)
}

/// `pass2_fs_dither`: map pixels with Floyd-Steinberg dithering.
///
/// gd sets `on_odd_row` to FALSE and never toggles it, so every row runs
/// left to right and jquant2's right-to-left branch (which in gd would
/// also step through one-int-per-pixel rows three ints at a time) is dead;
/// it is left out.
fn pass2_fs_dither(src: &Source<'_>, nim: &mut GdImage, cq: &mut Cquantizer) {
    let width = src.sx;
    for row in 0..src.sy as usize {
        // Work left to right in this row; errorptr starts at the entry
        // before the first real column.
        let mut col: usize = 0;
        let mut errorptr: usize = 0;
        // No error propagated to the first pixel from the left.
        let mut cur0: i32 = 0;
        let mut cur1: i32 = 0;
        let mut cur2: i32 = 0;
        // And no error propagated to the row below yet.
        let mut belowerr0: i32 = 0;
        let mut belowerr1: i32 = 0;
        let mut belowerr2: i32 = 0;
        let mut bpreverr0: i32 = 0;
        let mut bpreverr1: i32 = 0;
        let mut bpreverr2: i32 = 0;

        for _ in 0..width {
            let p = src.tpixels[row][col];
            let ep = errorptr;

            // A transparent pixel gets the special transparency index past
            // the end of the palette, without matching or dithering.
            if src.transparent >= 0 && p == src.transparent {
                nim.pixels[row][col] = nim.colors_total as u8;
                cq.fserrors[ep] = 0;
                cq.fserrors[ep + 1] = 0;
                cq.fserrors[ep + 2] = 0;
                cq.fserrors[ep + 3] = 0;
                col += 1;
                errorptr += 3;
                continue;
            }
            // Add the error propagated from the previous line and round the
            // term (expressed * 16); errorptr points to the previous
            // column's entry.
            let e = errorptr + 3;
            cur0 = (cur0 + i32::from(cq.fserrors[e]) + 8) >> 4;
            cur1 = (cur1 + i32::from(cq.fserrors[e + 1]) + 8) >> 4;
            cur2 = (cur2 + i32::from(cq.fserrors[e + 2]) + 8) >> 4;
            // Limit the error using the transfer function.
            cur0 = cq.error_limit(cur0);
            cur1 = cq.error_limit(cur1);
            cur2 = cq.error_limit(cur2);
            // Form pixel value + error, and range-limit to 0..MAXJSAMPLE.
            cur0 = range_limit(cur0 + gd_true_color_get_red(p));
            cur1 = range_limit(cur1 + gd_true_color_get_green(p));
            cur2 = range_limit(cur2 + gd_true_color_get_blue(p));

            // Index into the cache with the adjusted pixel value.
            let (h0, h1, h2) = (cur0 >> C0_SHIFT, cur1 >> C1_SHIFT, cur2 >> C2_SHIFT);
            if cq.histogram.get(h0, h1, h2) == 0 {
                fill_inverse_cmap(nim, cq, h0, h1, h2);
            }
            // Emit the colormap index for this cell.
            {
                let pixcode = i32::from(cq.histogram.get(h0, h1, h2)) - 1;
                nim.pixels[row][col] = pixcode as u8;
                // Compute the representation error for this pixel.
                let pc = pixcode as usize;
                cur0 -= nim.red[pc];
                cur1 -= nim.green[pc];
                cur2 -= nim.blue[pc];
            }
            // Compute the error fractions to propagate to adjacent pixels,
            // and shift the next-line error sums left by one column.
            {
                let mut bnexterr = cur0;
                let mut delta = cur0 * 2;
                cur0 += delta; // error * 3
                cq.fserrors[ep] = (bpreverr0 + cur0) as i16;
                cur0 += delta; // error * 5
                bpreverr0 = belowerr0 + cur0;
                belowerr0 = bnexterr;
                cur0 += delta; // error * 7
                bnexterr = cur1;
                delta = cur1 * 2;
                cur1 += delta;
                cq.fserrors[ep + 1] = (bpreverr1 + cur1) as i16;
                cur1 += delta;
                bpreverr1 = belowerr1 + cur1;
                belowerr1 = bnexterr;
                cur1 += delta;
                bnexterr = cur2;
                delta = cur2 * 2;
                cur2 += delta;
                cq.fserrors[ep + 2] = (bpreverr2 + cur2) as i16;
                cur2 += delta;
                bpreverr2 = belowerr2 + cur2;
                belowerr2 = bnexterr;
                cur2 += delta;
            }
            col += 1;
            errorptr += 3;
        }
        // Unload the final error values into the final fserrors[] entry.
        let ep = errorptr;
        cq.fserrors[ep] = bpreverr0 as i16;
        cq.fserrors[ep + 1] = bpreverr1 as i16;
        cq.fserrors[ep + 2] = bpreverr2 as i16;
    }
}

/// `init_error_limit`: the error-limiting transfer function table.
fn init_error_limit() -> Vec<i32> {
    let mut table = vec![0i32; (MAXJSAMPLE * 2 + 1) as usize];
    let off = MAXJSAMPLE;
    let mut set = |i: i32, v: i32| {
        table[(off + i) as usize] = v;
        table[(off - i) as usize] = -v;
    };
    let stepsize = (MAXJSAMPLE + 1) / 16;
    // Map errors 1:1 up to +- MAXJSAMPLE/16.
    let mut out = 0;
    let mut inp = 0;
    while inp < stepsize {
        set(inp, out);
        inp += 1;
        out += 1;
    }
    // Map errors 1:2 up to +- 3*MAXJSAMPLE/16.
    while inp < stepsize * 3 {
        set(inp, out);
        inp += 1;
        out += i32::from(inp & 1 == 0);
    }
    // Clamp the rest to the final out value ((MAXJSAMPLE+1)/8).
    while inp <= MAXJSAMPLE {
        set(inp, out);
        inp += 1;
    }
    table
}

/// `gdImageTrueColorToPaletteSetMethod`: select the quantization method for
/// later conversions. Returns zero when the method is not available.
pub(crate) fn gd_image_true_color_to_palette_set_method(
    im: &mut GdImage,
    method: i32,
    mut speed: i32,
) -> i32 {
    // libimagequant is not built into PHP's copy.
    if method == GD_QUANT_LIQ {
        return FALSE;
    }
    if (GD_QUANT_DEFAULT..=GD_QUANT_LIQ).contains(&method) {
        im.palette_quantization_method = method;
        if !(0..=10).contains(&speed) {
            speed = 0;
        }
        im.palette_quantization_speed = speed;
    }
    TRUE
}

/// `gdImageTrueColorToPaletteSetQuality`: the quality range used by
/// `GD_QUANT_LIQ`.
pub(crate) fn gd_image_true_color_to_palette_set_quality(
    im: &mut GdImage,
    min_quality: i32,
    max_quality: i32,
) {
    if (0..=100).contains(&min_quality)
        && (0..=100).contains(&max_quality)
        && min_quality <= max_quality
    {
        im.palette_quantization_min_quality = min_quality;
        im.palette_quantization_max_quality = max_quality;
    }
}

/// `gdImageCreatePaletteFromTrueColor`: a new palette image from a truecolor
/// one; None on failure.
pub(crate) fn gd_image_create_palette_from_true_color(
    im: &GdImage,
    dither: i32,
    colors_wanted: i32,
) -> Option<Box<GdImage>> {
    let mut nim = gd_image_create(im.sx, im.sy)?;

    if im.true_color == 0 {
        // (Almost) nothing to do!
        gd_image_copy(&mut nim, im, 0, 0, 0, 0, im.sx, im.sy);
        return Some(nim);
    }

    let transparent_color = im.transparent;
    let colors_wanted = clamp_colors_wanted(transparent_color, colors_wanted);

    if im.palette_quantization_method == GD_QUANT_NEUQUANT {
        // NeuQuant always creates a copy, so the new blank image can't be
        // used.
        drop(nim);
        let mut nim = neu_quant(im, colors_wanted)?;
        if transparent_color >= 0 {
            let transparent = ensure_transparent_palette_entry(&mut nim, transparent_color);
            if transparent < 0 {
                return None;
            }
            remap_transparent_pixels(im, &mut nim, transparent_color, transparent);
        }
        return Some(nim);
    }

    let src = Source {
        tpixels: &im.tpixels,
        sx: im.sx,
        sy: im.sy,
        transparent: im.transparent,
    };
    jquant(&src, &mut nim, dither, colors_wanted);
    Some(nim)
}

/// `gdImageTrueColorToPalette`: convert a truecolor image to a palette image
/// in place. Returns non-zero on success.
pub(crate) fn gd_image_true_color_to_palette(
    im: &mut GdImage,
    dither: i32,
    colors_wanted: i32,
) -> i32 {
    if im.true_color == 0 {
        // (Almost) nothing to do!
        return TRUE;
    }

    let transparent_color = im.transparent;
    let colors_wanted = clamp_colors_wanted(transparent_color, colors_wanted);

    // The palette rows, zero-filled (gdCalloc); "No can do" without them.
    let (sx, sy) = (im.sx.max(0) as usize, im.sy.max(0) as usize);
    if !gd_alloc_fits(sy.saturating_mul(8)) {
        return FALSE;
    }
    let mut rows = Vec::with_capacity(sy);
    for _ in 0..sy {
        let Some(row) = gd_calloc::<u8>(sx) else {
            return FALSE;
        };
        rows.push(row);
    }
    im.pixels = rows;

    if im.palette_quantization_method == GD_QUANT_NEUQUANT {
        let Some(mut nim) = neu_quant(im, colors_wanted) else {
            im.pixels = Vec::new();
            return FALSE;
        };
        if transparent_color >= 0 {
            let transparent = ensure_transparent_palette_entry(&mut nim, transparent_color);
            if transparent < 0 {
                im.pixels = Vec::new();
                return FALSE;
            }
            remap_transparent_pixels(im, &mut nim, transparent_color, transparent);
        }
        free_truecolor_image_data(im);
        copy_palette_image_data(im, &nim);
        return TRUE;
    }

    // The truecolor rows are read while the palette rows of the same image
    // are written, so move them out for the duration.
    let tpixels = std::mem::take(&mut im.tpixels);
    let src = Source {
        tpixels: &tpixels,
        sx: im.sx,
        sy: im.sy,
        transparent: im.transparent,
    };
    jquant(&src, im, dither, colors_wanted);
    drop(tpixels);

    // Success! Get rid of the truecolor image data.
    free_truecolor_image_data(im);
    TRUE
}

/// The colour budget: one entry is reserved for the transparent colour, if
/// there is one.
fn clamp_colors_wanted(transparent_color: i32, colors_wanted: i32) -> i32 {
    let mut max_colors = GD_MAX_COLORS as i32;
    if transparent_color >= 0 {
        max_colors -= 1;
    }
    colors_wanted.min(max_colors)
}

/// `gdImageNeuQuant` with PHP's default speed of 2.
fn neu_quant(im: &GdImage, colors_wanted: i32) -> Option<Box<GdImage>> {
    let speed = if im.palette_quantization_speed != 0 {
        im.palette_quantization_speed
    } else {
        2
    };
    gd_image_neu_quant(im, colors_wanted, speed)
}

/// The jquant2 passes: histogram, median cut, then mapping (dithered or
/// not) into `nim`'s palette rows.
fn jquant(src: &Source<'_>, nim: &mut GdImage, dither: i32, colors_wanted: i32) {
    let arraysize = ((nim.sx + 2) * 3).max(0) as usize;
    let mut cq = Cquantizer {
        histogram: Histogram::new(),
        fserrors: vec![0; arraysize],
        error_limiter: init_error_limit(),
    };

    // Do the work!
    cq.histogram.zero();
    prescan_quantize(src, &mut cq);
    // TBB 2.0.5: pass colorsWanted, not 256!
    select_colors(src, nim, &cq, colors_wanted);
    cq.histogram.zero();
    if dither != 0 {
        pass2_fs_dither(src, nim, &mut cq);
    } else {
        pass2_no_dither(src, nim, &mut cq);
    }

    // A 'transparent' colour is now counted in the palette, and the
    // transparent variable becomes an index (its data already exists and
    // its pixels are already mapped to it).
    if src.transparent >= 0 {
        nim.transparent = nim.colors_total;
        nim.colors_total += 1;
    }
}

/// `ensure_transparent_palette_entry`
fn ensure_transparent_palette_entry(im: &mut GdImage, transparent_color: i32) -> i32 {
    if transparent_color < 0 {
        return -1;
    }

    let transparent = im.transparent;
    if transparent >= 0 && transparent < im.colors_total {
        im.alpha[transparent as usize] = GD_ALPHA_TRANSPARENT;
        return transparent;
    }

    if im.colors_total >= GD_MAX_COLORS as i32 {
        return -1;
    }

    let transparent = im.colors_total;
    let t = transparent as usize;
    im.red[t] = gd_true_color_get_red(transparent_color);
    im.green[t] = gd_true_color_get_green(transparent_color);
    im.blue[t] = gd_true_color_get_blue(transparent_color);
    im.alpha[t] = GD_ALPHA_TRANSPARENT;
    im.open[t] = 0;
    im.transparent = transparent;
    im.colors_total += 1;

    transparent
}

/// `remap_transparent_pixels`
fn remap_transparent_pixels(
    src: &GdImage,
    dst: &mut GdImage,
    transparent_color: i32,
    transparent_index: i32,
) {
    if transparent_color < 0 || transparent_index < 0 {
        return;
    }
    for y in 0..src.sy as usize {
        for x in 0..src.sx as usize {
            if src.tpixels[y][x] == transparent_color {
                dst.pixels[y][x] = transparent_index as u8;
            }
        }
    }
}

/// `copy_palette_image_data`
fn copy_palette_image_data(dst: &mut GdImage, src: &GdImage) {
    let sx = src.sx.max(0) as usize;
    for y in 0..src.sy.max(0) as usize {
        dst.pixels[y][..sx].copy_from_slice(&src.pixels[y][..sx]);
    }

    dst.true_color = 0;
    dst.colors_total = src.colors_total;
    dst.transparent = src.transparent;
    dst.red = src.red;
    dst.green = src.green;
    dst.blue = src.blue;
    dst.alpha = src.alpha;
    dst.open = src.open;
}

/// `free_truecolor_image_data`
fn free_truecolor_image_data(oim: &mut GdImage) {
    oim.true_color = 0;
    // Junk the truecolor pixels.
    oim.tpixels = Vec::new();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_limit_table_matches_jquant2() {
        let t = init_error_limit();
        let at = |i: i32| t[(i + MAXJSAMPLE) as usize];
        // 1:1 up to 15.
        assert_eq!(at(0), 0);
        assert_eq!(at(15), 15);
        assert_eq!(at(-15), -15);
        // 1:2 from 16 to 47: out increments when the next `in` is even.
        // (C's loop steps `in` first: in 17 keeps 16, in 18 gets 17.)
        assert_eq!(at(16), 16);
        assert_eq!(at(17), 16);
        assert_eq!(at(18), 17);
        assert_eq!(at(19), 17);
        assert_eq!(at(47), 31);
        // Clamped at (MAXJSAMPLE+1)/8 = 32 beyond.
        assert_eq!(at(48), 32);
        assert_eq!(at(255), 32);
        assert_eq!(at(-255), -32);
    }

    #[test]
    fn histogram_index_is_c_layout() {
        assert_eq!(Histogram::idx(0, 0, 0), 0);
        assert_eq!(Histogram::idx(0, 0, 1), 1);
        assert_eq!(Histogram::idx(0, 1, 0), 32);
        assert_eq!(Histogram::idx(1, 0, 0), 64 * 32);
        assert_eq!(Histogram::idx(31, 63, 31), 32 * 64 * 32 - 1);
    }

    #[test]
    fn update_box_shrinks_to_used_cells() {
        let mut h = Histogram::new();
        h.cells[Histogram::idx(3, 10, 7)] = 5;
        h.cells[Histogram::idx(20, 40, 9)] = 1;
        let mut b = QBox {
            c0max: MAXJSAMPLE >> C0_SHIFT,
            c1max: MAXJSAMPLE >> C1_SHIFT,
            c2max: MAXJSAMPLE >> C2_SHIFT,
            ..QBox::default()
        };
        update_box(&h, &mut b);
        assert_eq!((b.c0min, b.c0max), (3, 20));
        assert_eq!((b.c1min, b.c1max), (10, 40));
        assert_eq!((b.c2min, b.c2max), (7, 9));
        let d0 = (17 << 3) * 2;
        let d1 = (30 << 2) * 3;
        let d2 = 2 << 3;
        assert_eq!(b.volume, d0 * d0 + d1 * d1 + d2 * d2);
        assert_eq!(b.colorcount, 2);
    }

    #[test]
    fn colors_wanted_reserves_transparent_entry() {
        assert_eq!(clamp_colors_wanted(-1, 300), 256);
        assert_eq!(clamp_colors_wanted(0x00ff_0000, 300), 255);
        assert_eq!(clamp_colors_wanted(0x00ff_0000, 16), 16);
    }
}
