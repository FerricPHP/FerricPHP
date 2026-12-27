// gd_jpeg.c: Read and write JPEG (JFIF) format image files using the
// gd graphics library (https://libgd.github.io).
//
// This software is based in part on the work of the Independent JPEG
// Group.  For more information on the IJG JPEG software (and JPEG
// documentation, etc.), see ftp://ftp.uu.net/graphics/jpeg/.
//
// NOTE: IJG 12-bit JSAMPLE (BITS_IN_JSAMPLE == 12) mode is not
// supported at all on read in gd 2.0, and is not supported on write
// except for palette images, which is sort of pointless (TBB). Even that
// has never been tested according to DB.
//
// Copyright 2000 Doug Becker, mailto:thebeckers@home.com
//
// Modification 4/18/00 TBB: JPEG_DEBUG rather than just DEBUG,
// so VC++ builds don't spew to standard output, causing
// major CGI brain damage
//
// 2.0.10: more efficient gdImageCreateFromJpegCtx, thanks to
// Christian Aberger
//
// Derived from php-src ext/gd/libgd/gd_jpeg.c (the libgd copy PHP bundles), with DPCM2DPI from
// ext/gd/libgd/gdhelpers.h.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! JPEG IO: `gdImageCreateFromJpeg*` and `gdImageJpeg*` over libjpeg (see `ffi_jpeg.rs` for how
//! libjpeg's fatal errors are handled without `setjmp`).
//!
//! The installed libjpeg-turbo has 8-bit samples (`BITS_IN_JSAMPLE == 8`), so the 12-bit
//! branches of the C file are not compiled. The metadata functions (`*WithMetadata`,
//! `gdImageJpegPtrWithMetadataNoSubsampling`) are not ported: PHP's ext/gd never passes
//! metadata, and with NULL metadata C's collector and writer do nothing.
//
// C's integer conversions are kept as `as` casts.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::fmt::Write as _;

use super::ffi_jpeg::{
    JpegCompress, JpegDecompress, JpegError, JCS_CMYK, JCS_RGB, JCS_YCCK, JPEG_APP0, JPEG_COM,
    JPEG_HEADER_OK, JPEG_LIB_VERSION,
};
use super::gd::{gd_error, gd_image_create_true_color};
use super::gd_h::{
    gd_true_color, gd_true_color_get_blue, gd_true_color_get_green, gd_true_color_get_red, GdImage,
};
use super::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx};
use super::gd_io_h::GdIoCtx;

const GD_JPEG_VERSION: &str = "1.0";

/// gdhelpers.h `DPCM2DPI`: `(unsigned int)((dpcm) * 2.54 + 0.5)`.
fn dpcm2dpi(dpcm: u16) -> u32 {
    (f64::from(dpcm) * 2.54 + 0.5) as u32
}

/// gdJpegGetVersionString: the name of `JPEG_LIB_VERSION`.
pub(crate) fn gd_jpeg_get_version_string() -> &'static str {
    match JPEG_LIB_VERSION {
        62 => "6b",
        70 => "7",
        80 => "8",
        90 => "9 compatible",
        100 => "10 compatible",
        _ => "unknown",
    }
}

/// gdImageJpegPtr: the JPEG file in memory, or `None` on error.
pub(crate) fn gd_image_jpeg_ptr(im: &GdImage, quality: i32) -> Option<Vec<u8>> {
    let mut out = gd_new_dynamic_ctx(2048, None);
    if gd_image_jpeg_ctx_internal(im, &mut out, quality, false) == 0 {
        Some(gd_dp_extract_data(&mut out))
    } else {
        None
    }
}

/// gdImageJpegCtx: writes `im` as a JFIF JPEG of quality `quality` (0-100; negative is
/// libjpeg's default). An interlaced image is written as a progressive JPEG.
pub(crate) fn gd_image_jpeg_ctx(im: &GdImage, outfile: &mut dyn GdIoCtx, quality: i32) {
    let _ = gd_image_jpeg_ctx_internal(im, outfile, quality, false);
}

/// The COM marker gd writes: `CREATOR: gd-jpeg v1.0 (using IJG JPEG v80), quality = N\n` or
/// `..., default quality\n`.
fn jpeg_comment(quality: i32) -> String {
    let mut comment =
        format!("CREATOR: gd-jpeg v{GD_JPEG_VERSION} (using IJG JPEG v{JPEG_LIB_VERSION}),");
    if quality >= 0 {
        let _ = writeln!(comment, " quality = {quality}");
    } else {
        comment.push_str(" default quality\n");
    }
    comment
}

/// _gdImageJpegCtx (with NULL metadata): 0 on success, 1 on failure.
fn gd_image_jpeg_ctx_internal(
    im: &GdImage,
    outfile: &mut dyn GdIoCtx,
    quality: i32,
    force_no_subsampling: bool,
) -> i32 {
    let Ok(mut cinfo) = JpegCompress::create() else {
        return 1; // we're here courtesy of longjmp
    };
    match write_jpeg(im, &mut cinfo, outfile, quality, force_no_subsampling) {
        Ok(()) => 0,
        Err(JpegError) => 1, // we're here courtesy of longjmp
    }
    // `cinfo` is dropped here: jpeg_destroy_compress(&cinfo).
}

/// The body of _gdImageJpegCtx after `jpeg_create_compress`.
fn write_jpeg<'a>(
    im: &GdImage,
    cinfo: &mut JpegCompress<'a>,
    outfile: &'a mut dyn GdIoCtx,
    quality: i32,
    force_no_subsampling: bool,
) -> Result<(), JpegError> {
    // # of color components per pixel, colorspace of input image
    cinfo.set_image(im.sx as u32, im.sy as u32, 3, JCS_RGB);

    cinfo.set_defaults()?;

    cinfo.set_density(1, im.res_x as u16, im.res_y as u16);

    if quality >= 0 {
        cinfo.set_quality(quality, true)?;
    }
    if force_no_subsampling || quality >= 90 {
        cinfo.disable_subsampling();
    }

    // If user requests interlace, translate that to progressive JPEG
    if im.interlace != 0 {
        cinfo.simple_progression()?;
    }

    cinfo.set_destination(outfile);

    let mut row = vec![0u8; cinfo.image_width() as usize * cinfo.input_components() as usize];

    cinfo.start_compress(true)?;

    let comment = jpeg_comment(quality);
    cinfo.write_marker(JPEG_COM, comment.as_bytes())?;

    let width = im.sx.max(0) as usize;
    for i in 0..im.sy.max(0) as usize {
        if im.true_color != 0 {
            for (out, &val) in std::iter::zip(row.as_chunks_mut::<3>().0, &im.tpixels[i][..width]) {
                out[0] = gd_true_color_get_red(val) as u8;
                out[1] = gd_true_color_get_green(val) as u8;
                out[2] = gd_true_color_get_blue(val) as u8;
            }
        } else {
            for (out, &idx) in std::iter::zip(row.as_chunks_mut::<3>().0, &im.pixels[i][..width]) {
                // NB: Although gd RGB values are ints, their max value is 255 -- perfect for
                // 8-bit JPEG encoding (which is the norm)
                let idx = usize::from(idx);
                out[0] = im.red[idx] as u8;
                out[1] = im.green[idx] as u8;
                out[2] = im.blue[idx] as u8;
            }
        }

        let nlines = cinfo.write_scanline(&row)?;
        if nlines != 1 {
            gd_error(&format!(
                "gd_jpeg: warning: jpeg_write_scanlines returns {nlines} -- expected 1\n"
            ));
        }
    }

    cinfo.finish_compress()?;
    Ok(())
}

/// gdImageCreateFromJpegPtr: [`gd_image_create_from_jpeg_ptr_ex`] ignoring warnings.
pub(crate) fn gd_image_create_from_jpeg_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    gd_image_create_from_jpeg_ptr_ex(data, 1)
}

/// gdImageCreateFromJpegPtrEx: reads a JPEG held in memory.
pub(crate) fn gd_image_create_from_jpeg_ptr_ex(
    data: &[u8],
    ignore_warning: i32,
) -> Option<Box<GdImage>> {
    let size = i32::try_from(data.len()).ok()?;
    let mut input = gd_new_dynamic_ctx(size, Some(data.to_vec()));
    gd_image_create_from_jpeg_ctx_ex(&mut input, ignore_warning)
}

/// gdImageCreateFromJpegCtx: [`gd_image_create_from_jpeg_ctx_ex`] ignoring warnings.
pub(crate) fn gd_image_create_from_jpeg_ctx(infile: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    gd_image_create_from_jpeg_ctx_ex(infile, 1)
}

/// gdImageCreateFromJpegCtxEx: reads a JPEG into a new truecolor image; with
/// `ignore_warning` 0, libjpeg's recoverable errors are reported as gd errors.
pub(crate) fn gd_image_create_from_jpeg_ctx_ex(
    infile: &mut dyn GdIoCtx,
    ignore_warning: i32,
) -> Option<Box<GdImage>> {
    let Ok(mut cinfo) = JpegDecompress::create(ignore_warning) else {
        return None; // we're here courtesy of longjmp
    };
    cinfo.set_source(infile);
    // Err: we're here courtesy of longjmp; the image, if any, is destroyed.
    read_jpeg(&mut cinfo).unwrap_or_default()
    // `cinfo` is dropped here: jpeg_destroy_decompress(&cinfo).
}

/// `CMYKToRGB`: a very basic conversion approach, TBB.
fn cmyk_to_rgb(c: i32, m: i32, y: i32, k: i32, inverted: bool) -> i32 {
    let (c, m, y, k) = if inverted {
        (255 - c, 255 - m, 255 - y, 255 - k)
    } else {
        (c, m, y, k)
    };
    gd_true_color(
        (255 - c) * (255 - k) / 255,
        (255 - m) * (255 - k) / 255,
        (255 - y) * (255 - k) / 255,
    )
}

/// The body of gdImageCreateFromJpegCtxExWithMetadata after `jpeg_gdIOCtx_src`; `Ok(None)` is
/// C's `goto error`.
fn read_jpeg(cinfo: &mut JpegDecompress<'_>) -> Result<Option<Box<GdImage>>, JpegError> {
    // 2.0.22: save the APP14 marker to check for Adobe Photoshop CMYK files with inverted
    // components.
    cinfo.save_markers(JPEG_APP0 + 14, 256)?;

    let retval = cinfo.read_header(true)?;
    if retval != JPEG_HEADER_OK {
        gd_error(&format!(
            "gd-jpeg: warning: jpeg_read_header returns {retval}, expected {JPEG_HEADER_OK}\n"
        ));
    }

    if cinfo.image_height() > i32::MAX as u32 {
        gd_error(&format!(
            "gd-jpeg: warning: JPEG image height ({}) is greater than INT_MAX ({}) (and thus \
             greater than gd can handle)",
            cinfo.image_height(),
            i32::MAX
        ));
    }

    if cinfo.image_width() > i32::MAX as u32 {
        gd_error(&format!(
            "gd-jpeg: warning: JPEG image width ({}) is greater than INT_MAX ({}) (and thus \
             greater than gd can handle)\n",
            cinfo.image_width(),
            i32::MAX
        ));
    }

    let Some(mut im) =
        gd_image_create_true_color(cinfo.image_width() as i32, cinfo.image_height() as i32)
    else {
        gd_error("gd-jpeg error: cannot allocate gdImage struct\n");
        return Ok(None);
    };

    // check if the resolution is specified
    match cinfo.density_unit() {
        1 => {
            im.res_x = u32::from(cinfo.x_density());
            im.res_y = u32::from(cinfo.y_density());
        }
        2 => {
            im.res_x = dpcm2dpi(cinfo.x_density());
            im.res_y = dpcm2dpi(cinfo.y_density());
        }
        _ => {}
    }

    // 2.0.22: very basic support for reading CMYK colorspace files.
    if cinfo.jpeg_color_space() == JCS_CMYK || cinfo.jpeg_color_space() == JCS_YCCK {
        cinfo.set_out_color_space(JCS_CMYK);
    } else {
        cinfo.set_out_color_space(JCS_RGB);
    }

    if !cinfo.start_decompress()? {
        gd_error("gd-jpeg: warning: jpeg_start_decompress reports suspended data source\n");
    }

    let channels: usize;
    let mut inverted = false;
    if cinfo.out_color_space() == JCS_RGB {
        if cinfo.output_components() != 3 {
            gd_error(&format!(
                "gd-jpeg: error: JPEG color quantization request resulted in output_components \
                 == {} (expected 3 for RGB)\n",
                cinfo.output_components()
            ));
            return Ok(None);
        }
        channels = 3;
    } else if cinfo.out_color_space() == JCS_CMYK {
        if cinfo.output_components() != 4 {
            gd_error(&format!(
                "gd-jpeg: error: JPEG color quantization request resulted in output_components \
                 == {} (expected 4 for CMYK)\n",
                cinfo.output_components()
            ));
            return Ok(None);
        }
        channels = 4;
        inverted = cinfo.has_adobe_marker();
    } else {
        gd_error("gd-jpeg: error: unexpected colorspace\n");
        return Ok(None);
    }

    let output_width = cinfo.output_width() as usize;
    let mut row = vec![0u8; output_width * channels];
    let cmyk = cinfo.out_color_space() == JCS_CMYK;
    for tpixels in im.tpixels.iter_mut().take(cinfo.output_height() as usize) {
        let nrows = cinfo.read_scanline(&mut row)?;
        if nrows != 1 {
            gd_error(&format!(
                "gd-jpeg: error: jpeg_read_scanlines returns {nrows}, expected 1\n"
            ));
            return Ok(None);
        }
        let tpix = &mut tpixels[..output_width];
        if cmyk {
            for (pixel, currow) in tpix.iter_mut().zip(row.as_chunks::<4>().0) {
                *pixel = cmyk_to_rgb(
                    i32::from(currow[0]),
                    i32::from(currow[1]),
                    i32::from(currow[2]),
                    i32::from(currow[3]),
                    inverted,
                );
            }
        } else {
            for (pixel, currow) in tpix.iter_mut().zip(row.as_chunks::<3>().0) {
                *pixel = gd_true_color(
                    i32::from(currow[0]),
                    i32::from(currow[1]),
                    i32::from(currow[2]),
                );
            }
        }
    }

    if !cinfo.finish_decompress()? {
        gd_error("gd-jpeg: warning: jpeg_finish_decompress reports suspended data source\n");
    }
    // TBB 2.0.29: we should do our best to read whatever we can read, and a warning is a
    // warning. A fatal error on warnings doesn't make sense.

    Ok(Some(im))
}

#[cfg(test)]
mod tests {
    use super::super::gd::{gd_image_color_allocate, gd_image_create};
    use super::*;

    #[test]
    fn version_string() {
        assert_eq!(gd_jpeg_get_version_string(), "8");
    }

    #[test]
    fn comment_text() {
        assert_eq!(
            jpeg_comment(75),
            "CREATOR: gd-jpeg v1.0 (using IJG JPEG v80), quality = 75\n"
        );
        assert_eq!(
            jpeg_comment(-1),
            "CREATOR: gd-jpeg v1.0 (using IJG JPEG v80), default quality\n"
        );
    }

    #[test]
    fn cmyk_conversion() {
        assert_eq!(cmyk_to_rgb(0, 0, 0, 0, false), gd_true_color(255, 255, 255));
        assert_eq!(
            cmyk_to_rgb(255, 255, 255, 255, true),
            gd_true_color(255, 255, 255)
        );
        assert_eq!(cmyk_to_rgb(0, 0, 0, 255, false), 0);
        // (255 - 100) * (255 - 50) / 255 = 124 (integer division)
        assert_eq!(
            cmyk_to_rgb(100, 0, 255, 50, false),
            gd_true_color(124, 205, 0)
        );
    }

    #[test]
    fn resolution_conversion() {
        assert_eq!(dpcm2dpi(38), 97); // 96.52 + 0.5
        assert_eq!(dpcm2dpi(0), 0);
    }

    #[test]
    fn round_trip_keeps_size_and_resolution() {
        let mut im = gd_image_create(8, 8).expect("image");
        let _white = gd_image_color_allocate(&mut im, 255, 255, 255);
        im.res_x = 300;
        im.res_y = 150;
        let jpeg = gd_image_jpeg_ptr(&im, 90).expect("jpeg");
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        let back = gd_image_create_from_jpeg_ptr(&jpeg).expect("decoded");
        assert_eq!((back.sx, back.sy, back.true_color), (8, 8, 1));
        assert_eq!((back.res_x, back.res_y), (300, 150));
        let p = back.tpixels[3][3];
        // A flat white block survives quantisation within a step or two.
        assert!(gd_true_color_get_red(p) >= 250 && gd_true_color_get_green(p) >= 250);
        assert!(gd_true_color_get_blue(p) >= 250);
    }

    #[test]
    fn empty_and_truncated_input_fail() {
        assert!(gd_image_create_from_jpeg_ptr(b"").is_none());
        assert!(gd_image_create_from_jpeg_ptr(b"not a jpeg").is_none());
    }
}
