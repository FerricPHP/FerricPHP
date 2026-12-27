// Derived from php-src ext/gd/libgd/gd_gd.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! GD IO: read and write GD images.
//!
//! The GD image format is libgd's own, obsolete, format. All numbers are
//! big-endian. Output is always the GD 2.x layout (signature word 0xFFFE for
//! truecolor, 0xFFFF for palette, then width and height words, then the
//! color header, then the pixels row-major); input may also be GD 1.x
//! (width and height words, a count byte, a transparent word with 257 for
//! none, and 256 RGB triplets).

use std::io::{Read, Seek, Write};

use super::gd::{gd_image_create, gd_image_create_true_color};
use super::gd_h::{GdImage, GD_MAX_COLORS};
use super::gd_io::{
    gd_get_byte, gd_get_c, gd_get_int, gd_get_word, gd_put_c, gd_put_int, gd_put_word,
};
use super::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx, gd_new_dynamic_ctx_ex};
use super::gd_io_file::gd_new_file_ctx;
use super::gd_io_h::{GdIoCtx, EOF};

/// _gdGetColors: reads the color table into `im` (shared with gd2).
pub(crate) fn gd_get_colors(input: &mut dyn GdIoCtx, im: &mut GdImage, gd2x_flag: bool) -> bool {
    if gd2x_flag {
        let Some(true_color_flag) = gd_get_byte(input) else {
            return false;
        };
        // 2.0.12: detect bad truecolor .gd files created by pre-2.0.12.
        // Beginning in 2.0.12 truecolor is indicated by the initial 2-byte
        // signature.
        if true_color_flag != im.true_color {
            return false;
        }
        // This should have been a word all along
        if im.true_color == 0 {
            let Some(total) = gd_get_word(input) else {
                return false;
            };
            im.colors_total = total;
            if im.colors_total > GD_MAX_COLORS as i32 {
                return false;
            }
        }
        // Int to accommodate truecolor single-color transparency
        let Some(transparent) = gd_get_int(input) else {
            return false;
        };
        im.transparent = transparent;
    } else {
        let Some(total) = gd_get_byte(input) else {
            return false;
        };
        im.colors_total = total;
        let Some(transparent) = gd_get_word(input) else {
            return false;
        };
        im.transparent = transparent;
    }
    // Make sure transparent index is within bounds of the palette.
    if im.true_color == 0 && (im.transparent >= im.colors_total || im.transparent < 0) {
        im.transparent = -1;
    }
    if im.true_color != 0 {
        return true;
    }
    for i in 0..GD_MAX_COLORS {
        let Some(r) = gd_get_byte(input) else {
            return false;
        };
        im.red[i] = r;
        let Some(g) = gd_get_byte(input) else {
            return false;
        };
        im.green[i] = g;
        let Some(b) = gd_get_byte(input) else {
            return false;
        };
        im.blue[i] = b;
        if gd2x_flag {
            let Some(a) = gd_get_byte(input) else {
                return false;
            };
            im.alpha[i] = a;
        }
    }

    let total = usize::try_from(im.colors_total).unwrap_or(0);
    for open in im.open.iter_mut().take(total) {
        *open = 0;
    }
    true
}

/// _gdCreateFromFile: reads the header and makes the image object; also
/// returns the size read.
fn gd_create_from_file(input: &mut dyn GdIoCtx) -> Option<(Box<GdImage>, i32, i32)> {
    let mut gd2x_flag = false;
    let mut true_color_flag = false;

    let mut sx = gd_get_word(input)?;
    if sx == 65535 || sx == 65534 {
        // This is a gd 2.0 .gd file
        gd2x_flag = true;
        // 2.0.12: 65534 signals a truecolor .gd file.
        if sx == 65534 {
            true_color_flag = true;
        }
        sx = gd_get_word(input)?;
    }
    let sy = gd_get_word(input)?;

    let mut im = if true_color_flag {
        gd_image_create_true_color(sx, sy)
    } else {
        gd_image_create(sx, sy)
    }?;
    if !gd_get_colors(input, &mut im, gd2x_flag) {
        return None;
    }
    Some((im, sx, sy))
}

/// gdImageCreateFromGd
pub(crate) fn gd_image_create_from_gd<F: Read + Write + Seek>(in_file: F) -> Option<Box<GdImage>> {
    let mut input = gd_new_file_ctx(in_file);
    gd_image_create_from_gd_ctx(&mut input)
}

/// gdImageCreateFromGdPtr
pub(crate) fn gd_image_create_from_gd_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    let size = i32::try_from(data.len()).ok()?;
    let mut input = gd_new_dynamic_ctx_ex(size, Some(data.to_vec()), false);
    gd_image_create_from_gd_ctx(&mut input)
}

/// gdImageCreateFromGdCtx
pub(crate) fn gd_image_create_from_gd_ctx(input: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    // Read the header
    let (mut im, sx, sy) = gd_create_from_file(input)?;
    let (w, h) = (usize::try_from(sx).ok()?, usize::try_from(sy).ok()?);

    // Then the data...
    // 2.0.12: support truecolor properly in .gd as well as in .gd2.
    if im.true_color != 0 {
        for row in im.tpixels.iter_mut().take(h) {
            for px in row.iter_mut().take(w) {
                *px = gd_get_int(input)?;
            }
        }
    } else {
        for row in im.pixels.iter_mut().take(h) {
            for px in row.iter_mut().take(w) {
                let ch = gd_get_c(input);
                if ch == EOF {
                    return None;
                }
                // ROW-MAJOR IN GD 1.3
                *px = ch as u8;
            }
        }
    }
    Some(im)
}

/// _gdPutColors (shared with gd2)
pub(crate) fn gd_put_colors(im: &GdImage, out: &mut dyn GdIoCtx) {
    gd_put_c(im.true_color as u8, out);
    if im.true_color == 0 {
        gd_put_word(im.colors_total, out);
    }
    gd_put_int(im.transparent, out);
    if im.true_color == 0 {
        for i in 0..GD_MAX_COLORS {
            gd_put_c(im.red[i] as u8, out);
            gd_put_c(im.green[i] as u8, out);
            gd_put_c(im.blue[i] as u8, out);
            gd_put_c(im.alpha[i] as u8, out);
        }
    }
}

/// _gdPutHeader
fn gd_put_header(im: &GdImage, out: &mut dyn GdIoCtx) {
    // 65535 indicates this is a gd 2.x .gd file.
    // 2.0.12: 65534 indicates truecolor.
    if im.true_color != 0 {
        gd_put_word(65534, out);
    } else {
        gd_put_word(65535, out);
    }
    gd_put_word(im.sx, out);
    gd_put_word(im.sy, out);
    gd_put_colors(im, out);
}

/// _gdImageGd
fn gd_image_gd_ctx(im: &GdImage, out: &mut dyn GdIoCtx) {
    gd_put_header(im, out);
    let w = usize::try_from(im.sx).unwrap_or(0);
    let h = usize::try_from(im.sy).unwrap_or(0);
    for y in 0..h {
        for x in 0..w {
            // ROW-MAJOR IN GD 1.3
            if im.true_color != 0 {
                gd_put_int(im.tpixels[y][x], out);
            } else {
                gd_put_c(im.pixels[y][x], out);
            }
        }
    }
}

/// gdImageGd
pub(crate) fn gd_image_gd<F: Read + Write + Seek>(im: &GdImage, out_file: F) {
    let mut out = gd_new_file_ctx(out_file);
    gd_image_gd_ctx(im, &mut out);
}

/// gdImageGd through any context (the PHP binding writes to its own).
pub(crate) fn gd_image_gd_to_ctx(im: &GdImage, out: &mut dyn GdIoCtx) {
    gd_image_gd_ctx(im, out);
}

/// gdImageGdPtr
pub(crate) fn gd_image_gd_ptr(im: &GdImage) -> Vec<u8> {
    let mut out = gd_new_dynamic_ctx(2048, None);
    gd_image_gd_ctx(im, &mut out);
    gd_dp_extract_data(&mut out)
}
