// File: WebP IO
//
// Read and write WebP images.
//
// Derived from php-src ext/gd/libgd/gd_webp.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! WebP IO: `gdImageCreateFromWebp*` and `gdImageWebp*` over libwebp.
//!
//! The animation API of the C file (`gdWebpIsAnimated*`, `gdWebpRead*`, `gdWebpWrite*` and
//! their helpers) is not ported: neither PHP's ext/gd nor another libgd file calls it.
//
// C's integer conversions are kept as `as` casts.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use super::ffi_webp::{
    webp_anim_decode_first_rgba, webp_decode_argb, webp_encode_lossless_rgba, webp_encode_rgba,
    webp_get_info,
};
use super::gd::{
    gd_error, gd_image_alpha_blending, gd_image_create_true_color, gd_image_save_alpha,
};
use super::gd_h::{
    gd_true_color_alpha, gd_true_color_get_alpha, gd_true_color_get_blue, gd_true_color_get_green,
    gd_true_color_get_red, GdImage, GD_ALPHA_MAX, GD_WEBP_LOSSLESS,
};
use super::gd_io::{gd_get_buf, gd_put_buf};
use super::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx};
use super::gd_io_h::{GdIoCtx, EOF};
use super::gd_security::overflow2;
use super::gdhelpers::gd_alloc_fits;

const GD_WEBP_ALLOC_STEP: usize = 4 * 1024;

/// `WebpReadCtxData`: the whole input, read in 4 KiB steps; `None` when it is empty.
fn webp_read_ctx_data(infile: &mut dyn GdIoCtx) -> Option<Vec<u8>> {
    let mut filedata: Vec<u8> = Vec::new();
    let mut size = 0usize;
    loop {
        // gdRealloc
        if !gd_alloc_fits(size + GD_WEBP_ALLOC_STEP) {
            return None;
        }
        filedata.resize(size + GD_WEBP_ALLOC_STEP, 0);
        let n = gd_get_buf(&mut filedata[size..], &mut *infile);
        if n > 0 && n != EOF {
            size += n as usize;
        } else {
            break;
        }
    }
    if size == 0 {
        return None;
    }
    filedata.truncate(size);
    Some(filedata)
}

/// `WebpWebpAlphaToGd`: 8-bit WebP alpha (255 opaque) to gd's 7 bits (0 opaque).
fn webp_webp_alpha_to_gd(alpha: u8) -> i32 {
    GD_ALPHA_MAX - i32::from(alpha >> 1)
}

/// `WebpImageFromRGBA` / `WebpImageFromARGB`: a truecolor image (alpha blending off, alpha saved)
/// from 4-byte pixels whose (red, green, blue, alpha) are at `order` within each pixel.
fn webp_image_from_pixels(
    pixels: &[u8],
    width: i32,
    height: i32,
    order: [usize; 4],
) -> Option<Box<GdImage>> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut im = gd_image_create_true_color(width, height)?;
    gd_image_alpha_blending(&mut im, 0);
    gd_image_save_alpha(&mut im, 1);
    let w = width as usize;
    let [r, g, b, a] = order;
    for (row, src) in im.tpixels.iter_mut().zip(pixels.chunks_exact(w * 4)) {
        for (pixel, p) in row.iter_mut().zip(src.as_chunks::<4>().0) {
            *pixel = gd_true_color_alpha(
                i32::from(p[r]),
                i32::from(p[g]),
                i32::from(p[b]),
                webp_webp_alpha_to_gd(p[a]),
            );
        }
    }
    Some(im)
}

/// `WebpDecodeFirstImage`: the first frame of a (possibly animated) WebP, through the animation
/// decoder.
fn webp_decode_first_image(filedata: &[u8]) -> Option<Box<GdImage>> {
    let (rgba, width, height) = webp_anim_decode_first_rgba(filedata)?;
    webp_image_from_pixels(&rgba, width as i32, height as i32, [0, 1, 2, 3])
}

/// gdImageCreateFromWebpPtr: reads a WebP held in memory.
pub(crate) fn gd_image_create_from_webp_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    let size = i32::try_from(data.len()).ok()?;
    let mut input = gd_new_dynamic_ctx(size, Some(data.to_vec()));
    gd_image_create_from_webp_ctx(&mut input)
}

/// gdImageCreateFromWebpCtx: reads a WebP into a new truecolor image.
pub(crate) fn gd_image_create_from_webp_ctx(infile: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    let Some(filedata) = webp_read_ctx_data(infile) else {
        gd_error("gd-webp cannot get webp info");
        return None;
    };
    if webp_get_info(&filedata).is_none() {
        let im = webp_decode_first_image(&filedata);
        if im.is_none() {
            gd_error("gd-webp cannot get webp info");
        }
        return im;
    }
    let Some((argb, width, height)) = webp_decode_argb(&filedata) else {
        let im = webp_decode_first_image(&filedata);
        if im.is_none() {
            gd_error("gd-webp cannot allocate temporary buffer");
        }
        return im;
    };
    webp_image_from_pixels(&argb, width, height, [1, 2, 3, 0])
}

/// gd's 7-bit alpha as WebP's 8 bits, as `_gdImageWebpCtx` computes it (in a `char`).
fn webp_alpha_from_gd(alpha: i32) -> u8 {
    if alpha == 127 {
        0
    } else {
        (255 - ((alpha << 1) + (alpha >> 6))) as u8
    }
}

/// _gdImageWebpCtx: 0 on success, 1 on failure. `quality` -1 is 80; `GD_WEBP_LOSSLESS` (101)
/// and above write lossless WebP.
fn gd_image_webp_ctx_internal(im: &GdImage, outfile: &mut dyn GdIoCtx, quality: i32) -> i32 {
    if im.true_color == 0 {
        gd_error("Palette image not supported by webp");
        return 1;
    }
    let quality = if quality == -1 { 80 } else { quality };
    let (sx, sy) = (im.sx, im.sy);
    if overflow2(sx, 4) {
        return 1;
    }
    if overflow2(sx * 4, sy) {
        return 1;
    }
    // gdMalloc(gdImageSX(im) * 4 * gdImageSY(im))
    if !gd_alloc_fits((sx * 4 * sy) as usize) {
        return 1;
    }
    let mut argb = Vec::with_capacity((sx * 4 * sy) as usize);
    for row in &im.tpixels[..sy as usize] {
        for &c in &row[..sx as usize] {
            let a = gd_true_color_get_alpha(c);
            argb.push(gd_true_color_get_red(c) as u8);
            argb.push(gd_true_color_get_green(c) as u8);
            argb.push(gd_true_color_get_blue(c) as u8);
            argb.push(webp_alpha_from_gd(a));
        }
    }

    let out = if quality >= GD_WEBP_LOSSLESS {
        webp_encode_lossless_rgba(&argb, sx, sy, sx * 4)
    } else {
        webp_encode_rgba(&argb, sx, sy, sx * 4, quality as f32)
    };
    let Some(out) = out else {
        gd_error("gd-webp encoding failed");
        return 1;
    };
    let res = gd_put_buf(&out, outfile);
    if res < 0 || res as usize != out.len() {
        gd_error("gd-webp write error\n");
        return 1;
    }
    0
}

/// gdImageWebpCtx: writes `im` as WebP of quality `quality` (0-100, -1 for 80, 101 lossless).
pub(crate) fn gd_image_webp_ctx(im: &GdImage, outfile: &mut dyn GdIoCtx, quality: i32) {
    let _ = gd_image_webp_ctx_internal(im, outfile, quality);
}

/// gdImageWebpPtr: [`gd_image_webp_ptr_ex`] with quality -1.
pub(crate) fn gd_image_webp_ptr(im: &GdImage) -> Option<Vec<u8>> {
    gd_image_webp_ptr_ex(im, -1)
}

/// gdImageWebpPtrEx: the WebP file in memory, or `None` on error.
pub(crate) fn gd_image_webp_ptr_ex(im: &GdImage, quality: i32) -> Option<Vec<u8>> {
    let mut out = gd_new_dynamic_ctx(2048, None);
    if gd_image_webp_ctx_internal(im, &mut out, quality) != 0 {
        None
    } else {
        Some(gd_dp_extract_data(&mut out))
    }
}

#[cfg(test)]
mod tests {
    use super::super::gd::gd_image_create;
    use super::super::gd_h::gd_true_color;
    use super::*;

    #[test]
    fn alpha_conversions() {
        assert_eq!(webp_alpha_from_gd(127), 0);
        assert_eq!(webp_alpha_from_gd(0), 255);
        assert_eq!(webp_alpha_from_gd(126), 255 - (252 + 1));
        assert_eq!(webp_webp_alpha_to_gd(255), 0);
        assert_eq!(webp_webp_alpha_to_gd(0), 127);
    }

    #[test]
    fn lossless_round_trip() {
        let mut im = gd_image_create_true_color(3, 2).expect("image");
        im.tpixels[0][0] = gd_true_color_alpha(1, 2, 3, 0);
        im.tpixels[1][2] = gd_true_color_alpha(200, 100, 50, 127);
        im.tpixels[0][1] = gd_true_color(9, 8, 7);
        let webp = gd_image_webp_ptr_ex(&im, GD_WEBP_LOSSLESS).expect("webp");
        let back = gd_image_create_from_webp_ptr(&webp).expect("decoded");
        assert_eq!((back.sx, back.sy, back.save_alpha_flag), (3, 2, 1));
        assert_eq!(back.tpixels[0][0], gd_true_color_alpha(1, 2, 3, 0));
        assert_eq!(back.tpixels[0][1], gd_true_color(9, 8, 7));
        assert_eq!(gd_true_color_get_alpha(back.tpixels[1][2]), 127);
    }

    #[test]
    fn palette_images_are_refused() {
        let im = gd_image_create(2, 2).expect("image");
        assert!(gd_image_webp_ptr(&im).is_none());
    }

    #[test]
    fn garbage_is_refused() {
        assert!(gd_image_create_from_webp_ptr(b"not webp").is_none());
    }
}
