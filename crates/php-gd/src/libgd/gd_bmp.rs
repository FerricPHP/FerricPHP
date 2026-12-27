// gd_bmp.c
//
// Bitmap format support for libgd
//
// * Written 2007, Scott MacVicar
//
// Derived from php-src ext/gd/libgd/gd_bmp.c and ext/gd/libgd/bmp.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! BMP input and output: `gdImageCreateFromBmpCtx` / `gdImageCreateFromBmpPtr`
//! (Windows v2-v5 and OS/2 v1/v2 headers; 1, 2, 4, 8, 16, 24 and 32 bit;
//! RLE4, RLE8, bitfields) and `gdImageBmpCtx` / `gdImageBmpPtr` with their
//! `Ex` variants (1, 4, 8, 16, 24 and 32 bit, RLE4/RLE8, v3/v4 headers).
//!
//! RLE output needs to seek back to patch the sizes. C writes straight to
//! a seekable ctx, and through a temporary file when the ctx cannot seek
//! (PHP's output ctxs have no seek). Here RLE output always goes through an
//! in-memory dynamic ctx that is then copied to `out`, which writes the
//! same bytes in both cases.
//!
//! `gdImageCreateFromBmp(FILE *)` and `gdImageBmp(FILE *)`/`gdImageBmpEx`
//! are the ctx functions over a file ctx and are not ported separately.

// The casts mirror C's implicit int/short/unsigned conversions.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::too_many_lines
)]

use super::gd::{
    gd_error, gd_image_clone, gd_image_create, gd_image_create_true_color, gd_image_get_pixel,
    gd_image_set_pixel,
};
use super::gd_h::{
    gd_image_blue, gd_image_green, gd_image_red, gd_true_color_alpha, gd_true_color_get_alpha,
    gd_true_color_get_blue, gd_true_color_get_green, gd_true_color_get_red, GdImage, GD_ALPHA_MAX,
    GD_ALPHA_OPAQUE, GD_ALPHA_TRANSPARENT, GD_BMP_COMPRESS_NONE, GD_BMP_COMPRESS_RLE4,
    GD_BMP_COMPRESS_RLE8, GD_BMP_FLAG_FORCE_V4HDR, GD_BMP_FLAG_NONE, GD_BMP_FLAG_QUANTIZE,
    GD_BMP_FLAG_RGB555, GD_MAX_COLORS,
};
use super::gd_io::{
    gd_get_buf, gd_get_byte, gd_get_int_lsb, gd_get_word_lsb, gd_put_buf, gd_put_c, gd_seek,
    gd_tell,
};
use super::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx};
use super::gd_io_h::GdIoCtx;
use super::gd_security::overflow2;
use super::gd_topal::gd_image_true_color_to_palette;

// bmp.h
pub(crate) const BMP_PALETTE_3: i16 = 1;
pub(crate) const BMP_PALETTE_4: i16 = 2;

pub(crate) const BMP_WINDOWS_V3: i32 = 40;
pub(crate) const BMP_WINDOWS_V2: i32 = 52;
pub(crate) const BMP_WINDOWS_V3_ALPHA: i32 = 56;
pub(crate) const BMP_OS2_V1: i32 = 12;
pub(crate) const BMP_OS2_V2_SHORT: i32 = 16;
pub(crate) const BMP_OS2_V2: i32 = 64;
pub(crate) const BMP_WINDOWS_V4: i32 = 108;
pub(crate) const BMP_WINDOWS_V5: i32 = 124;

pub(crate) const BMP_BI_RGB: i32 = 0;
pub(crate) const BMP_BI_RLE8: i32 = 1;
pub(crate) const BMP_BI_RLE4: i32 = 2;
pub(crate) const BMP_BI_BITFIELDS: i32 = 3;
// bmp.h's JPEG and PNG compressions: the reader rejects them through its
// default arm, so nothing names them.
#[allow(dead_code)]
pub(crate) const BMP_BI_JPEG: i32 = 4;
#[allow(dead_code)]
pub(crate) const BMP_BI_PNG: i32 = 5;
pub(crate) const BMP_BI_ALPHABITFIELDS: i32 = 6;

pub(crate) const BMP_RLE_COMMAND: i32 = 0;
pub(crate) const BMP_RLE_ENDOFLINE: i32 = 0;
pub(crate) const BMP_RLE_ENDOFBITMAP: i32 = 1;
pub(crate) const BMP_RLE_DELTA: i32 = 2;

pub(crate) const BMP_RLE_TYPE_RAW: i32 = 0;
pub(crate) const BMP_RLE_TYPE_RLE: i32 = 1;

/// `bmp_hdr_t`: the BITMAPFILEHEADER.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct BmpHdr {
    pub(crate) magic: i16,
    pub(crate) size: i32,
    // Read as C reads them; nothing looks at them.
    #[allow(dead_code)]
    pub(crate) reserved1: i16,
    #[allow(dead_code)]
    pub(crate) reserved2: i16,
    pub(crate) off: i32,
}

/// `bmp_info_t`: the info header, whatever its version.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct BmpInfo {
    /// `BMP_PALETTE_3` (RGB palette entries) or `BMP_PALETTE_4` (RGBX).
    pub(crate) type_: i16,
    pub(crate) len: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) topdown: i8,
    pub(crate) numplanes: i16,
    pub(crate) depth: i16,
    pub(crate) enctype: i32,
    pub(crate) size: i32,
    pub(crate) hres: i32,
    pub(crate) vres: i32,
    pub(crate) numcolors: i32,
    /// The number of colour indices important for displaying the bitmap.
    pub(crate) mincolors: i32,
    pub(crate) red_mask: u32,
    pub(crate) green_mask: u32,
    pub(crate) blue_mask: u32,
    pub(crate) alpha_mask: u32,
}

/// `bmp_write_ctx_t`
#[derive(Debug, Default, Clone, Copy)]
struct BmpWriteCtx {
    bpp: i32,
    compression: i32,
    header_ver: i32,
    row_stride: i32,
    bitmap_size: i32,
    info_size: i32,
    palette_size: i32,
    mask_size: i32,
    red_mask: u32,
    green_mask: u32,
    blue_mask: u32,
    alpha_mask: u32,
}

/// `gdBMPPutWord`: little-endian 16-bit word.
fn gd_bmp_put_word(out: &mut dyn GdIoCtx, w: i32) {
    gd_put_c((w & 0xFF) as u8, out);
    gd_put_c(((w >> 8) & 0xFF) as u8, out);
}

/// `gdBMPPutInt`: little-endian 32-bit int.
fn gd_bmp_put_int(out: &mut dyn GdIoCtx, w: i32) {
    gd_put_c((w & 0xFF) as u8, out);
    gd_put_c(((w >> 8) & 0xFF) as u8, out);
    gd_put_c(((w >> 16) & 0xFF) as u8, out);
    gd_put_c(((w >> 24) & 0xFF) as u8, out);
}

/// `gdImageBmpPtr`: the legacy memory API. A nonzero `compression` asks for
/// RLE when the automatically selected depth supports it.
pub(crate) fn gd_image_bmp_ptr(im: &GdImage, compression: i32) -> Option<Vec<u8>> {
    gd_image_bmp_ptr_ex(
        im,
        0,
        if compression != 0 {
            -1
        } else {
            GD_BMP_COMPRESS_NONE
        },
        GD_BMP_FLAG_NONE,
    )
}

/// `gdImageBmpPtrEx`: the BMP bytes of `im`, or None on error.
pub(crate) fn gd_image_bmp_ptr_ex(
    im: &GdImage,
    bpp: i32,
    compression: i32,
    flags: i32,
) -> Option<Vec<u8>> {
    let mut out = gd_new_dynamic_ctx(2048, None);
    if gd_image_bmp_ctx_inner(im, &mut out, bpp, compression, flags) == 0 {
        Some(gd_dp_extract_data(&mut out))
    } else {
        None
    }
}

/// `gdImageBmpCtx`: the legacy ctx API (PHP's imagebmp).
pub(crate) fn gd_image_bmp_ctx(im: &GdImage, out: &mut dyn GdIoCtx, compression: i32) {
    gd_image_bmp_ctx_ex(
        im,
        out,
        0,
        if compression != 0 {
            -1
        } else {
            GD_BMP_COMPRESS_NONE
        },
        GD_BMP_FLAG_NONE,
    );
}

/// `gdImageBmpCtxEx`: `bpp` 0 selects the depth automatically.
pub(crate) fn gd_image_bmp_ctx_ex(
    im: &GdImage,
    out: &mut dyn GdIoCtx,
    bpp: i32,
    compression: i32,
    flags: i32,
) {
    gd_image_bmp_ctx_inner(im, out, bpp, compression, flags);
}

/// _gdImageBmpCtx: returns 0 on success, 1 on error.
fn gd_image_bmp_ctx_inner(
    im: &GdImage,
    out: &mut dyn GdIoCtx,
    bpp: i32,
    compression: i32,
    flags: i32,
) -> i32 {
    if im.sx <= 0 || im.sy <= 0 {
        gd_error("image dimensions must be greater than 0");
        return 1;
    }

    if overflow2(im.sx, im.sy) {
        gd_error("image dimensions are too large");
        return 1;
    }

    let Ok(clone) = bmp_prepare_write_image(im, bpp, flags) else {
        return 1;
    };
    let write_im: &GdImage = clone.as_deref().unwrap_or(im);

    let Some(mut ctx) = bmp_resolve_write_ctx(write_im, bpp, compression, flags) else {
        return 1;
    };

    if ctx.compression == BMP_BI_RLE8 || ctx.compression == BMP_BI_RLE4 {
        // The sizes are patched after the pixels, so write to a buffer that
        // can seek, then copy it over.
        let mut tmp = gd_new_dynamic_ctx(2048, None);
        let mut error = bmp_write_all(&mut tmp, write_im, &mut ctx);
        if error == 0 {
            gd_put_c(BMP_RLE_COMMAND as u8, &mut tmp);
            gd_put_c(BMP_RLE_ENDOFBITMAP as u8, &mut tmp);
            ctx.bitmap_size += 2;

            gd_seek(&mut tmp, 2);
            gd_bmp_put_int(&mut tmp, 14 + ctx.info_size + ctx.bitmap_size);

            gd_seek(&mut tmp, 34);
            gd_bmp_put_int(&mut tmp, ctx.bitmap_size);

            if bmp_write_tmpfile_to_ctx(&mut tmp, out) != 0 {
                error = 1;
            }
        }
        return error;
    }

    bmp_write_all(out, write_im, &mut ctx)
}

/// The headers, palette and pixels, in C's order.
fn bmp_write_all(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &mut BmpWriteCtx) -> i32 {
    bmp_write_file_header(out, ctx);
    bmp_write_info_header(out, im, ctx);
    if ctx.palette_size != 0 {
        bmp_write_palette(out, im, ctx);
    }
    bmp_write_pixels(out, im, ctx)
}

/// `bmp_prepare_write_image`: a quantized clone when an indexed depth is
/// asked of a truecolor image with `GD_BMP_FLAG_QUANTIZE`; Err(()) on
/// failure, Ok(None) when `im` is written as it is.
fn bmp_prepare_write_image(im: &GdImage, bpp: i32, flags: i32) -> Result<Option<Box<GdImage>>, ()> {
    if (bpp == 1 || bpp == 4 || bpp == 8) && im.true_color != 0 {
        if flags & GD_BMP_FLAG_QUANTIZE == 0 {
            return Err(());
        }
        let Some(mut clone) = gd_image_clone(im) else {
            return Err(());
        };
        if gd_image_true_color_to_palette(&mut clone, 0, 1 << bpp) == 0 {
            return Err(());
        }
        return Ok(Some(clone));
    }
    Ok(None)
}

/// `bmp_auto_bpp`
fn bmp_auto_bpp(im: &GdImage) -> i32 {
    if im.true_color != 0 {
        return if bmp_has_alpha(im) { 32 } else { 24 };
    }
    if im.colors_total <= 2 {
        return 1;
    }
    if im.colors_total <= 16 {
        return 4;
    }
    8
}

/// `bmp_has_alpha`
fn bmp_has_alpha(im: &GdImage) -> bool {
    for y in 0..im.sy {
        for x in 0..im.sx {
            if gd_true_color_get_alpha(gd_image_get_pixel(im, x, y)) != GD_ALPHA_OPAQUE {
                return true;
            }
        }
    }
    false
}

/// `bmp_resolve_write_ctx`: the depth, compression, header version and
/// sizes; None when the combination is not supported.
fn bmp_resolve_write_ctx(
    im: &GdImage,
    bpp_hint: i32,
    compression: i32,
    flags: i32,
) -> Option<BmpWriteCtx> {
    let mut ctx = BmpWriteCtx {
        bpp: if bpp_hint > 0 {
            bpp_hint
        } else {
            bmp_auto_bpp(im)
        },
        ..BmpWriteCtx::default()
    };
    match ctx.bpp {
        1 | 4 | 8 | 16 | 24 | 32 => {}
        _ => return None,
    }

    if (ctx.bpp == 1 || ctx.bpp == 4 || ctx.bpp == 8) && im.true_color != 0 {
        return None;
    }
    if (ctx.bpp == 1 || ctx.bpp == 4 || ctx.bpp == 8) && im.colors_total > (1 << ctx.bpp) {
        return None;
    }

    if compression == -1 {
        ctx.compression = match ctx.bpp {
            8 => BMP_BI_RLE8,
            4 => BMP_BI_RLE4,
            _ => BMP_BI_RGB,
        };
    } else {
        match compression {
            GD_BMP_COMPRESS_NONE => ctx.compression = BMP_BI_RGB,
            GD_BMP_COMPRESS_RLE8 => {
                if ctx.bpp != 8 {
                    return None;
                }
                ctx.compression = BMP_BI_RLE8;
            }
            GD_BMP_COMPRESS_RLE4 => {
                if ctx.bpp != 4 {
                    return None;
                }
                ctx.compression = BMP_BI_RLE4;
            }
            _ => return None,
        }
    }

    if ctx.bpp == 16 {
        if flags & GD_BMP_FLAG_RGB555 != 0 {
            ctx.red_mask = 0x7C00;
            ctx.green_mask = 0x03E0;
            ctx.blue_mask = 0x001F;
        } else {
            ctx.red_mask = 0xF800;
            ctx.green_mask = 0x07E0;
            ctx.blue_mask = 0x001F;
        }
        ctx.compression = BMP_BI_BITFIELDS;
    } else if ctx.bpp == 32 {
        ctx.red_mask = 0x00FF_0000;
        ctx.green_mask = 0x0000_FF00;
        ctx.blue_mask = 0x0000_00FF;
        ctx.alpha_mask = 0xFF00_0000;
        ctx.compression = BMP_BI_BITFIELDS;
    }

    ctx.header_ver =
        if (ctx.bpp == 32 && ctx.alpha_mask != 0) || (flags & GD_BMP_FLAG_FORCE_V4HDR != 0) {
            BMP_WINDOWS_V4
        } else {
            BMP_WINDOWS_V3
        };
    ctx.palette_size = if ctx.bpp <= 8 { (1 << ctx.bpp) * 4 } else { 0 };
    ctx.mask_size = if ctx.header_ver == BMP_WINDOWS_V3 && ctx.compression == BMP_BI_BITFIELDS {
        12
    } else {
        0
    };
    ctx.info_size = ctx.header_ver + ctx.mask_size + ctx.palette_size;
    ctx.row_stride = (((ctx.bpp * im.sx) + 31) / 32) * 4;
    if ctx.compression != BMP_BI_RLE8 && ctx.compression != BMP_BI_RLE4 {
        ctx.bitmap_size = ctx.row_stride * im.sy;
    }
    Some(ctx)
}

/// `bmp_write_file_header`
fn bmp_write_file_header(out: &mut dyn GdIoCtx, ctx: &BmpWriteCtx) {
    gd_put_buf(b"BM", out);
    gd_bmp_put_int(out, 14 + ctx.info_size + ctx.bitmap_size);
    gd_bmp_put_word(out, 0);
    gd_bmp_put_word(out, 0);
    gd_bmp_put_int(out, 14 + ctx.info_size);
}

/// `bmp_write_info_header`
fn bmp_write_info_header(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &BmpWriteCtx) {
    gd_bmp_put_int(out, ctx.header_ver);
    gd_bmp_put_int(out, im.sx);
    gd_bmp_put_int(out, im.sy);
    gd_bmp_put_word(out, 1);
    gd_bmp_put_word(out, ctx.bpp);
    gd_bmp_put_int(out, ctx.compression);
    gd_bmp_put_int(out, ctx.bitmap_size);
    gd_bmp_put_int(out, 0);
    gd_bmp_put_int(out, 0);
    gd_bmp_put_int(
        out,
        if ctx.palette_size != 0 {
            ctx.palette_size / 4
        } else {
            0
        },
    );
    gd_bmp_put_int(out, 0);

    if ctx.header_ver == BMP_WINDOWS_V4 {
        gd_bmp_put_int(out, ctx.red_mask as i32);
        gd_bmp_put_int(out, ctx.green_mask as i32);
        gd_bmp_put_int(out, ctx.blue_mask as i32);
        gd_bmp_put_int(out, ctx.alpha_mask as i32);
        // LCS_sRGB ("sRGB")
        gd_bmp_put_int(out, 0x7352_4742);
        // CIEXYZTRIPLE endpoints
        for _ in 0..9 {
            gd_bmp_put_int(out, 0);
        }
        // Gamma red, green, blue
        gd_bmp_put_int(out, 0);
        gd_bmp_put_int(out, 0);
        gd_bmp_put_int(out, 0);
    } else if ctx.mask_size != 0 {
        gd_bmp_put_int(out, ctx.red_mask as i32);
        gd_bmp_put_int(out, ctx.green_mask as i32);
        gd_bmp_put_int(out, ctx.blue_mask as i32);
    }
}

/// `bmp_write_palette`: BGRX entries, zero past colorsTotal.
fn bmp_write_palette(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &BmpWriteCtx) {
    let count = 1 << ctx.bpp;
    for i in 0..count {
        if i < im.colors_total {
            gd_put_c(gd_image_blue(im, i) as u8, out);
            gd_put_c(gd_image_green(im, i) as u8, out);
            gd_put_c(gd_image_red(im, i) as u8, out);
        } else {
            gd_put_c(0, out);
            gd_put_c(0, out);
            gd_put_c(0, out);
        }
        gd_put_c(0, out);
    }
}

/// `bmp_write_pixels`
fn bmp_write_pixels(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &mut BmpWriteCtx) -> i32 {
    match ctx.bpp {
        1 => bmp_write_pixels_1bit(out, im, ctx),
        4 => bmp_write_pixels_4bit(out, im, ctx),
        8 => bmp_write_pixels_8bit(out, im, ctx),
        16 => bmp_write_pixels_16bit(out, im, ctx),
        24 => bmp_write_pixels_24bit(out, im, ctx),
        32 => bmp_write_pixels_32bit(out, im, ctx),
        _ => 1,
    }
}

/// `bmp_write_padding`
fn bmp_write_padding(out: &mut dyn GdIoCtx, count: i32) {
    for _ in 0..count.max(0) {
        gd_put_c(0, out);
    }
}

/// `bmp_write_pixels_1bit`
fn bmp_write_pixels_1bit(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &BmpWriteCtx) -> i32 {
    for row in (0..im.sy).rev() {
        let mut bytes_written = 0;
        let mut xpos = 0;
        while xpos < im.sx {
            let mut byte = 0;
            let mut bit = 0;
            while bit < 8 && xpos + bit < im.sx {
                let index = gd_image_get_pixel(im, xpos + bit, row);
                if !(0..=1).contains(&index) {
                    return 1;
                }
                byte |= (index & 0x01) << (7 - bit);
                bit += 1;
            }
            gd_put_c(byte as u8, out);
            bytes_written += 1;
            xpos += 8;
        }
        bmp_write_padding(out, ctx.row_stride - bytes_written);
    }
    0
}

/// `bmp_write_pixels_4bit`
fn bmp_write_pixels_4bit(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &mut BmpWriteCtx) -> i32 {
    if ctx.compression == BMP_BI_RLE4 {
        for row in (0..im.sy).rev() {
            // A bad index makes bmp_write_rle4_row return 1, which C counts
            // as one byte of output and carries on.
            let compressed_size = bmp_write_rle4_row(out, im, row);
            if compressed_size < 0 {
                return 1;
            }
            ctx.bitmap_size += compressed_size;
            ctx.bitmap_size += 2;
            gd_put_c(BMP_RLE_COMMAND as u8, out);
            gd_put_c(BMP_RLE_ENDOFLINE as u8, out);
        }
        return 0;
    }

    for row in (0..im.sy).rev() {
        let mut bytes_written = 0;
        let mut xpos = 0;
        while xpos < im.sx {
            let high = gd_image_get_pixel(im, xpos, row);
            if !(0..=15).contains(&high) {
                return 1;
            }
            let low = if xpos + 1 < im.sx {
                let low = gd_image_get_pixel(im, xpos + 1, row);
                if !(0..=15).contains(&low) {
                    return 1;
                }
                low
            } else {
                0
            };
            gd_put_c((((high & 0x0f) << 4) | (low & 0x0f)) as u8, out);
            bytes_written += 1;
            xpos += 2;
        }
        bmp_write_padding(out, ctx.row_stride - bytes_written);
    }
    0
}

/// `bmp_write_rle4_row`: one RLE4 row; returns its byte count (or 1 on a bad
/// index, as C does).
fn bmp_write_rle4_row(out: &mut dyn GdIoCtx, im: &GdImage, row: i32) -> i32 {
    let mut total = 0;
    let mut xpos = 0;

    while xpos < im.sx {
        let chunk = (im.sx - xpos).min(255);
        if chunk < 3 {
            let value = gd_image_get_pixel(im, xpos, row);
            if !(0..=15).contains(&value) {
                return 1;
            }
            let mut next = value;
            if chunk == 2 {
                next = gd_image_get_pixel(im, xpos + 1, row);
                if !(0..=15).contains(&next) {
                    return 1;
                }
            }
            gd_put_c(chunk as u8, out);
            gd_put_c((((value & 0x0f) << 4) | (next & 0x0f)) as u8, out);
            total += 2;
            xpos += chunk;
            continue;
        }
        gd_put_c(BMP_RLE_COMMAND as u8, out);
        gd_put_c(chunk as u8, out);
        total += 2;
        let bytes = (chunk + 1) / 2;
        let mut i = 0;
        while i < chunk {
            let value = gd_image_get_pixel(im, xpos + i, row);
            if !(0..=15).contains(&value) {
                return 1;
            }
            let next = if i + 1 < chunk {
                let next = gd_image_get_pixel(im, xpos + i + 1, row);
                if !(0..=15).contains(&next) {
                    return 1;
                }
                next
            } else {
                0
            };
            gd_put_c((((value & 0x0f) << 4) | (next & 0x0f)) as u8, out);
            total += 1;
            i += 2;
        }
        if bytes & 1 != 0 {
            gd_put_c(0, out);
            total += 1;
        }
        xpos += chunk;
    }
    total
}

/// `bmp_write_pixels_8bit`
fn bmp_write_pixels_8bit(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &mut BmpWriteCtx) -> i32 {
    if ctx.compression == BMP_BI_RLE8 {
        let mut uncompressed_row = vec![0u8; im.sx as usize];
        for row in (0..im.sy).rev() {
            for xpos in 0..im.sx {
                uncompressed_row[xpos as usize] = gd_image_get_pixel(im, xpos, row) as u8;
            }
            let compressed = compress_row(&uncompressed_row);
            let compressed_size = compressed.len() as i32;
            ctx.bitmap_size += compressed_size;
            if gd_put_buf(&compressed, out) != compressed_size {
                gd_error("gd-bmp write error\n");
                return 1;
            }
            gd_put_c(BMP_RLE_COMMAND as u8, out);
            gd_put_c(BMP_RLE_ENDOFLINE as u8, out);
            ctx.bitmap_size += 2;
        }
        return 0;
    }

    for row in (0..im.sy).rev() {
        for xpos in 0..im.sx {
            gd_put_c(gd_image_get_pixel(im, xpos, row) as u8, out);
        }
        bmp_write_padding(out, ctx.row_stride - im.sx);
    }
    0
}

/// The red, green and blue of a pixel value, whatever the image type.
fn pixel_rgb(im: &GdImage, pixel: i32) -> (i32, i32, i32) {
    if im.true_color != 0 {
        (
            gd_true_color_get_red(pixel),
            gd_true_color_get_green(pixel),
            gd_true_color_get_blue(pixel),
        )
    } else {
        (
            gd_image_red(im, pixel),
            gd_image_green(im, pixel),
            gd_image_blue(im, pixel),
        )
    }
}

/// `bmp_write_pixels_16bit`
fn bmp_write_pixels_16bit(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &BmpWriteCtx) -> i32 {
    for row in (0..im.sy).rev() {
        for xpos in 0..im.sx {
            let pixel = gd_image_get_pixel(im, xpos, row);
            let (red, green, blue) = pixel_rgb(im, pixel);
            let packed = bmp_pack_mask(red, ctx.red_mask)
                | bmp_pack_mask(green, ctx.green_mask)
                | bmp_pack_mask(blue, ctx.blue_mask);
            gd_bmp_put_word(out, packed as i32);
        }
        bmp_write_padding(out, ctx.row_stride - im.sx * 2);
    }
    0
}

/// `bmp_write_pixels_24bit`
fn bmp_write_pixels_24bit(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &BmpWriteCtx) -> i32 {
    for row in (0..im.sy).rev() {
        for xpos in 0..im.sx {
            let pixel = gd_image_get_pixel(im, xpos, row);
            let (red, green, blue) = pixel_rgb(im, pixel);
            gd_put_c(blue as u8, out);
            gd_put_c(green as u8, out);
            gd_put_c(red as u8, out);
        }
        bmp_write_padding(out, ctx.row_stride - im.sx * 3);
    }
    0
}

/// `bmp_write_pixels_32bit`: packed through the masks; no row padding.
fn bmp_write_pixels_32bit(out: &mut dyn GdIoCtx, im: &GdImage, ctx: &BmpWriteCtx) -> i32 {
    for row in (0..im.sy).rev() {
        for xpos in 0..im.sx {
            let pixel = gd_image_get_pixel(im, xpos, row);
            let (red, green, blue) = pixel_rgb(im, pixel);
            let alpha = if im.true_color != 0 {
                bmp_gd_to_alpha(gd_true_color_get_alpha(pixel))
            } else {
                bmp_gd_to_alpha(im.alpha[pixel as usize])
            };
            let packed = bmp_pack_mask(red, ctx.red_mask)
                | bmp_pack_mask(green, ctx.green_mask)
                | bmp_pack_mask(blue, ctx.blue_mask)
                | bmp_pack_mask(alpha, ctx.alpha_mask);
            gd_bmp_put_int(out, packed as i32);
        }
    }
    0
}

/// `bmp_write_tmpfile_to_ctx`: copy the buffered stream to the real output,
/// 1024 bytes at a time.
fn bmp_write_tmpfile_to_ctx(out: &mut dyn GdIoCtx, out_original: &mut dyn GdIoCtx) -> i32 {
    let mut copy_buffer = [0u8; 1024];

    gd_seek(out, 0);

    loop {
        let buffer_size = gd_get_buf(&mut copy_buffer, out);
        if buffer_size == -1 || buffer_size == 0 {
            break;
        }
        let chunk = &copy_buffer[..buffer_size.clamp(0, 1024) as usize];
        if gd_put_buf(chunk, out_original) != buffer_size {
            gd_error("gd-bmp write error\n");
            return 1;
        }
    }
    0
}

/// `compress_row`: RLE8-encode one row of palette indexes; returns the
/// encoded bytes (C writes them over the row buffer).
fn compress_row(row: &[u8]) -> Vec<u8> {
    let length = row.len();
    let src = row;
    let mut out = Vec::with_capacity(length * 2);
    let mut rle_type = BMP_RLE_TYPE_RAW;
    let mut compressed_run: usize = 0;
    // Start of the current run, and the current position, in `src`.
    let mut run_start: usize = 0;
    let mut p: usize = 0;

    let mut pixel = 0;
    while pixel < length {
        if compressed_run == 0 {
            run_start = p;
            compressed_run += 1;
            p += 1;
            rle_type = BMP_RLE_TYPE_RAW;
            pixel += 1;
            continue;
        }

        // Compare the next byte.
        if compressed_run == 1 && src[p] == src[p - 1] {
            rle_type = BMP_RLE_TYPE_RLE;
        }

        if rle_type == BMP_RLE_TYPE_RLE {
            if compressed_run >= 128 || src[p] != src[p - 1] {
                // More than a single run can store, or the run is over due
                // to a non-match: force a write and look at this pixel
                // again.
                build_rle_packet(&mut out, rle_type, compressed_run, &src[run_start..]);
                compressed_run = 0;
                continue;
            }
            compressed_run += 1;
            p += 1;
        } else {
            if compressed_run >= 128 || src[p] == src[p - 1] {
                // More than a single run can store, or the run is over due
                // to a match: force a write and look at this pixel again.
                build_rle_packet(&mut out, rle_type, compressed_run, &src[run_start..]);
                compressed_run = 0;
                continue;
            }
            // Add this pixel to the row.
            compressed_run += 1;
            p += 1;
        }
        pixel += 1;
    }

    if compressed_run != 0 {
        build_rle_packet(&mut out, rle_type, compressed_run, &src[run_start..]);
    }

    out
}

/// `build_rle_packet`: append one RLE8 packet of `length` pixels from
/// `data`; returns its size.
fn build_rle_packet(row: &mut Vec<u8>, packet_type: i32, length: usize, data: &[u8]) -> i32 {
    if !(1..=128).contains(&length) {
        return 0;
    }

    // Bitmap specific case: there can't be uncompressed runs of length 1
    // or 2.
    if packet_type == BMP_RLE_TYPE_RAW && length < 3 {
        for &d in &data[..length] {
            row.push(1);
            row.push(d);
        }
        (length * 2) as i32
    } else if packet_type == BMP_RLE_TYPE_RLE {
        row.push(length as u8);
        row.push(data[0]);
        2
    } else {
        row.push(BMP_RLE_COMMAND as u8);
        row.push(length as u8);
        row.extend_from_slice(&data[..length]);
        // An uncompressed run must be an even number of bytes.
        if length % 2 != 0 {
            row.push(0);
            (2 + length + 1) as i32
        } else {
            (2 + length) as i32
        }
    }
}

/// `gdImageCreateFromBmpPtr`
pub(crate) fn gd_image_create_from_bmp_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    let mut input = gd_new_dynamic_ctx(data.len() as i32, Some(data.to_vec()));
    gd_image_create_from_bmp_ctx(&mut input)
}

/// `gdImageCreateFromBmpCtx`: the image of a BMP stream, or None.
pub(crate) fn gd_image_create_from_bmp_ctx(infile: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    let hdr = bmp_read_header(infile)?;

    if i32::from(hdr.magic) != 0x4d42 {
        return None;
    }

    let mut info = bmp_read_info(infile)?;

    if bmp_validate_info(&info, &hdr) {
        return None;
    }

    let mut im = if info.depth >= 16 {
        gd_image_create_true_color(info.width, info.height)?
    } else {
        gd_image_create(info.width, info.height)?
    };

    let error = match info.depth {
        1 => bmp_read_1bit(&mut im, infile, &mut info, &hdr),
        2 => bmp_read_2bit(&mut im, infile, &mut info, &hdr),
        4 => bmp_read_4bit(&mut im, infile, &mut info, &hdr),
        8 => bmp_read_8bit(&mut im, infile, &mut info, &hdr),
        16 | 24 | 32 => bmp_read_direct(&mut im, infile, &mut info, &hdr),
        _ => true,
    };

    if error {
        return None;
    }

    Some(im)
}

/// `bmp_read_header`: None on a short read.
fn bmp_read_header(infile: &mut dyn GdIoCtx) -> Option<BmpHdr> {
    Some(BmpHdr {
        magic: gd_get_word_lsb(infile)?,
        size: gd_get_int_lsb(infile)?,
        reserved1: gd_get_word_lsb(infile)?,
        reserved2: gd_get_word_lsb(infile)?,
        off: gd_get_int_lsb(infile)?,
    })
}

/// `bmp_read_info`: the info header, by its length; None on failure.
fn bmp_read_info(infile: &mut dyn GdIoCtx) -> Option<BmpInfo> {
    let mut info = BmpInfo {
        // Read the BMP length so the version can be worked out.
        len: gd_get_int_lsb(infile)?,
        ..BmpInfo::default()
    };

    let failed = match info.len {
        // For now treat Windows v4 + v5 as v3.
        BMP_WINDOWS_V3 | BMP_WINDOWS_V2 | BMP_WINDOWS_V3_ALPHA | BMP_WINDOWS_V4
        | BMP_WINDOWS_V5 => bmp_read_windows_v3_info(infile, &mut info),
        BMP_OS2_V1 => bmp_read_os2_v1_info(infile, &mut info),
        BMP_OS2_V2_SHORT | BMP_OS2_V2 => bmp_read_os2_v2_info(infile, &mut info),
        // Unhandled bitmap
        _ => true,
    };
    if failed {
        None
    } else {
        Some(info)
    }
}

/// `bmp_skip_bytes`: true on a short read.
fn bmp_skip_bytes(infile: &mut dyn GdIoCtx, count: i32) -> bool {
    for _ in 0..count {
        if gd_get_byte(infile).is_none() {
            return true;
        }
    }
    false
}

/// `bmp_read_bitfield_masks`: true on a short read.
fn bmp_read_bitfield_masks(infile: &mut dyn GdIoCtx, info: &mut BmpInfo, read_alpha: bool) -> bool {
    let Some(red) = gd_get_int_lsb(infile) else {
        return true;
    };
    let Some(green) = gd_get_int_lsb(infile) else {
        return true;
    };
    let Some(blue) = gd_get_int_lsb(infile) else {
        return true;
    };

    info.red_mask = red as u32;
    info.green_mask = green as u32;
    info.blue_mask = blue as u32;

    if read_alpha {
        let Some(alpha) = gd_get_int_lsb(infile) else {
            return true;
        };
        info.alpha_mask = alpha as u32;
    }

    false
}

/// `bmp_validate_info`: true when the headers are not acceptable.
fn bmp_validate_info(info: &BmpInfo, hdr: &BmpHdr) -> bool {
    if hdr.off < 14 + info.len || hdr.size < 0 || hdr.off < 0 {
        return true;
    }

    if info.numplanes != 1 {
        return true;
    }

    if !matches!(info.depth, 1 | 2 | 4 | 8 | 16 | 24 | 32) {
        return true;
    }

    if info.topdown != 0 && (info.enctype == BMP_BI_RLE4 || info.enctype == BMP_BI_RLE8) {
        return true;
    }

    if overflow2(info.width, info.height) {
        return true;
    }

    if info.hres < 0 || info.vres < 0 {
        return true;
    }
    if info.hres > 0
        && info.vres > 0
        && (info.hres / info.vres > 1000 || info.vres / info.hres > 1000)
    {
        return true;
    }

    if info.enctype == BMP_BI_RGB
        || info.enctype == BMP_BI_BITFIELDS
        || info.enctype == BMP_BI_ALPHABITFIELDS
    {
        let Some(image_size) = bmp_image_size(info.width, info.height, i32::from(info.depth))
        else {
            return true;
        };
        if info.size != 0 && info.size != image_size {
            return true;
        }
        if hdr.size != 0 {
            // C checks `off + image_size < off` for a wrapped sum.
            let Some(min_size) = hdr.off.checked_add(image_size) else {
                return true;
            };
            if hdr.size < min_size && hdr.size != 14 + info.len {
                return true;
            }
            if hdr.size > min_size && hdr.size - min_size > 1024 * 1024 {
                return true;
            }
        }
    }

    false
}

/// Height sign handling shared by the Windows and OS/2 v2 readers: a
/// negative height means top-down rows. True when the height is unusable.
fn bmp_set_topdown(info: &mut BmpInfo) -> bool {
    // Unlikely, but possible -- the largest signed value won't fit in
    // unsigned.
    if info.height == 0 || info.height == i32::MIN {
        return true;
    }
    if info.height < 0 {
        info.topdown = 1;
        info.height = -info.height;
    } else {
        info.topdown = 0;
    }
    false
}

/// Width, height (32-bit), planes and depth; None on a short read, with
/// the fields read so far stored, as C's chain of `||` leaves them.
fn read_size_fields(infile: &mut dyn GdIoCtx, info: &mut BmpInfo) -> Option<()> {
    info.width = gd_get_int_lsb(infile)?;
    info.height = gd_get_int_lsb(infile)?;
    info.numplanes = gd_get_word_lsb(infile)?;
    info.depth = gd_get_word_lsb(infile)?;
    Some(())
}

/// Compression, image size, resolution and colour counts; None on a short
/// read.
fn read_v3_tail_fields(infile: &mut dyn GdIoCtx, info: &mut BmpInfo) -> Option<()> {
    info.enctype = gd_get_int_lsb(infile)?;
    info.size = gd_get_int_lsb(infile)?;
    info.hres = gd_get_int_lsb(infile)?;
    info.vres = gd_get_int_lsb(infile)?;
    info.numcolors = gd_get_int_lsb(infile)?;
    info.mincolors = gd_get_int_lsb(infile)?;
    Some(())
}

/// The OS/2 v1 fields. C reads the 16-bit width and height into the low
/// half of the zeroed int fields, so they are unsigned.
fn read_os2_v1_fields(infile: &mut dyn GdIoCtx, info: &mut BmpInfo) -> Option<()> {
    info.width = i32::from(gd_get_word_lsb(infile)? as u16);
    info.height = i32::from(gd_get_word_lsb(infile)? as u16);
    info.numplanes = gd_get_word_lsb(infile)?;
    info.depth = gd_get_word_lsb(infile)?;
    Some(())
}

/// `bmp_read_windows_v3_info`: true on failure.
fn bmp_read_windows_v3_info(infile: &mut dyn GdIoCtx, info: &mut BmpInfo) -> bool {
    let mut extra = info.len - BMP_WINDOWS_V3;

    if read_size_fields(infile, info).is_none() || read_v3_tail_fields(infile, info).is_none() {
        return true;
    }

    if bmp_set_topdown(info) {
        return true;
    }

    info.type_ = BMP_PALETTE_4;

    if extra > 0 {
        if extra < 12 || bmp_read_bitfield_masks(infile, info, extra >= 16) {
            return true;
        }
        extra -= if extra >= 16 { 16 } else { 12 };
        if bmp_skip_bytes(infile, extra) {
            return true;
        }
    }

    // Height was checked above.
    info.width <= 0
        || info.numplanes <= 0
        || info.depth <= 0
        || info.numcolors < 0
        || info.mincolors < 0
}

/// `bmp_read_os2_v1_info`: true on failure.
fn bmp_read_os2_v1_info(infile: &mut dyn GdIoCtx, info: &mut BmpInfo) -> bool {
    if read_os2_v1_fields(infile, info).is_none() {
        return true;
    }

    // OS2 v1 doesn't support topdown.
    info.topdown = 0;

    // The spec says the depth can only be a few values.
    if !matches!(info.depth, 1 | 4 | 8 | 16 | 24) {
        return true;
    }

    info.numcolors = if info.depth <= 8 { 1 << info.depth } else { 0 };
    info.type_ = BMP_PALETTE_3;

    info.width <= 0 || info.height <= 0 || info.numplanes <= 0
}

/// `bmp_read_os2_v2_info`: true on failure.
fn bmp_read_os2_v2_info(infile: &mut dyn GdIoCtx, info: &mut BmpInfo) -> bool {
    if read_size_fields(infile, info).is_none() {
        return true;
    }

    if info.len == BMP_OS2_V2_SHORT {
        info.enctype = BMP_BI_RGB;
        info.size = 0;
        info.hres = 0;
        info.vres = 0;
        info.numcolors = if info.depth <= 8 { 1 << info.depth } else { 0 };
        info.mincolors = 0;
    } else {
        if read_v3_tail_fields(infile, info).is_none() {
            return true;
        }

        // Skip the next 24 pointless bytes; only a read of nothing fails.
        let mut useless_bytes = [0u8; 24];
        if gd_get_buf(&mut useless_bytes, infile) == 0 {
            return true;
        }
    }

    // done:
    if bmp_set_topdown(info) {
        return true;
    }

    info.type_ = BMP_PALETTE_4;

    // Height was checked above.
    info.width <= 0
        || info.numplanes <= 0
        || info.depth <= 0
        || info.numcolors < 0
        || info.mincolors < 0
}

/// Seek to the pixel data if it does not follow directly; true on failure.
fn bmp_seek_to_data(infile: &mut dyn GdIoCtx, header: &BmpHdr) -> bool {
    // There is a chance the data isn't until later; weird but possible.
    if gd_tell(infile) != i64::from(header.off) {
        // Should make sure we don't seek past the file size.
        if gd_seek(infile, header.off) == 0 {
            return true;
        }
    }
    false
}

/// The output row of input row `ypos`.
#[inline]
fn bmp_row(info: &BmpInfo, ypos: i32) -> i32 {
    if info.topdown != 0 {
        ypos
    } else {
        info.height - ypos - 1
    }
}

/// Skip `padding` bytes of row padding; true on a short read.
fn bmp_skip_padding(infile: &mut dyn GdIoCtx, padding: i32) -> bool {
    let mut xpos = padding;
    while xpos > 0 {
        if gd_get_byte(infile).is_none() {
            return true;
        }
        xpos -= 1;
    }
    false
}

/// `bmp_read_direct`: 16, 24 and 32 bit images; true on failure.
fn bmp_read_direct(
    im: &mut GdImage,
    infile: &mut dyn GdIoCtx,
    info: &mut BmpInfo,
    header: &BmpHdr,
) -> bool {
    if info.depth == 16 && info.enctype == BMP_BI_RGB {
        info.red_mask = 0x7C00;
        info.green_mask = 0x03E0;
        info.blue_mask = 0x001F;
    } else if info.depth == 32 && info.enctype == BMP_BI_RGB {
        info.red_mask = 0x00FF_0000;
        info.green_mask = 0x0000_FF00;
        info.blue_mask = 0x0000_00FF;
    }

    match info.enctype {
        BMP_BI_RGB => {}
        BMP_BI_BITFIELDS => {
            // Bitfield compression isn't supported for 24-bit.
            if info.depth == 24 {
                return true;
            }
            if info.len == BMP_WINDOWS_V3 && bmp_read_bitfield_masks(infile, info, false) {
                return true;
            }
        }
        BMP_BI_ALPHABITFIELDS => {
            if info.depth != 16 && info.depth != 32 {
                return true;
            }
            if info.len == BMP_WINDOWS_V3 && bmp_read_bitfield_masks(infile, info, true) {
                return true;
            }
        }
        BMP_BI_RLE8 => {
            // RLE is only valid for 8-bit images.
            if info.depth != 8 {
                return true;
            }
        }
        BMP_BI_RLE4 => {
            // RLE is only valid for 4-bit images.
            if info.depth != 4 {
                return true;
            }
        }
        // BMP_BI_JPEG, BMP_BI_PNG and anything else: unsupported.
        _ => return true,
    }

    if info.depth == 16 || info.depth == 32 {
        let mask = info.red_mask | info.green_mask | info.blue_mask;
        if info.red_mask == 0 || info.green_mask == 0 || info.blue_mask == 0 {
            return true;
        }
        if (info.red_mask & info.green_mask) != 0
            || (info.red_mask & info.blue_mask) != 0
            || (info.green_mask & info.blue_mask) != 0
        {
            return true;
        }
        if info.depth == 16 && (mask & 0xFFFF_0000) != 0 {
            return true;
        }
    }

    if bmp_seek_to_data(infile, header) {
        return true;
    }

    // The line must be divisible by 4, else it is padded with NULs.
    let Some(padding) = bmp_row_padding(info.width, i32::from(info.depth)) else {
        return true;
    };

    for ypos in 0..info.height {
        let row = bmp_row(info, ypos);

        for xpos in 0..info.width {
            let (red, green, blue, alpha);
            if info.depth == 16 {
                let Some(data16) = gd_get_word_lsb(infile) else {
                    return true;
                };
                let px = u32::from(data16 as u16);
                red = bmp_extract_mask(px, info.red_mask);
                green = bmp_extract_mask(px, info.green_mask);
                blue = bmp_extract_mask(px, info.blue_mask);
                alpha = if info.alpha_mask != 0 {
                    bmp_alpha_to_gd(bmp_extract_mask(px, info.alpha_mask))
                } else {
                    GD_ALPHA_OPAQUE
                };
            } else if info.depth == 24 {
                let Some(b) = gd_get_byte(infile) else {
                    return true;
                };
                let Some(g) = gd_get_byte(infile) else {
                    return true;
                };
                let Some(r) = gd_get_byte(infile) else {
                    return true;
                };
                blue = b;
                green = g;
                red = r;
                alpha = GD_ALPHA_OPAQUE;
            } else {
                let Some(data32) = gd_get_int_lsb(infile) else {
                    return true;
                };
                let px = data32 as u32;
                red = bmp_extract_mask(px, info.red_mask);
                green = bmp_extract_mask(px, info.green_mask);
                blue = bmp_extract_mask(px, info.blue_mask);
                alpha = if info.alpha_mask != 0 {
                    bmp_alpha_to_gd(bmp_extract_mask(px, info.alpha_mask))
                } else {
                    GD_ALPHA_OPAQUE
                };
            }
            gd_image_set_pixel(im, xpos, row, gd_true_color_alpha(red, green, blue, alpha));
        }
        if bmp_skip_padding(infile, padding) {
            return true;
        }
    }

    false
}

/// `bmp_read_palette`: `count` BGR(X) entries; true on a short read.
fn bmp_read_palette(
    im: &mut GdImage,
    infile: &mut dyn GdIoCtx,
    count: i32,
    read_four: bool,
) -> bool {
    for i in 0..count.max(0) as usize {
        let Some(b) = gd_get_byte(infile) else {
            return true;
        };
        let Some(g) = gd_get_byte(infile) else {
            return true;
        };
        let Some(r) = gd_get_byte(infile) else {
            return true;
        };
        if read_four && gd_get_byte(infile).is_none() {
            return true;
        }
        im.red[i] = r;
        im.green[i] = g;
        im.blue[i] = b;
        im.open[i] = 1;
    }
    false
}

/// `bmp_check_palette_index`
#[inline]
fn bmp_check_palette_index(im: &GdImage, index: i32) -> bool {
    index >= 0 && index < im.colors_total
}

/// Mark a palette index used and set the pixel.
#[inline]
fn bmp_put_index(im: &mut GdImage, x: i32, y: i32, index: i32) {
    if im.open[index as usize] != 0 {
        im.open[index as usize] = 0;
    }
    gd_image_set_pixel(im, x, y, index);
}

/// `bmp_row_padding`: the zero bytes after each row; None on overflow.
fn bmp_row_padding(width: i32, depth: i32) -> Option<i32> {
    if overflow2(width, depth) {
        return None;
    }
    let bits_per_row = width * depth;
    if bits_per_row > i32::MAX - 31 {
        return None;
    }
    let bytes_per_row = ((bits_per_row + 31) / 32) * 4;
    Some(bytes_per_row - ((bits_per_row + 7) / 8))
}

/// `bmp_image_size`: the size of the pixel data; None on overflow.
fn bmp_image_size(width: i32, height: i32, depth: i32) -> Option<i32> {
    if overflow2(width, depth) {
        return None;
    }
    let bits_per_row = width * depth;
    if bits_per_row > i32::MAX - 31 {
        return None;
    }
    let bytes_per_row = ((bits_per_row + 31) / 32) * 4;
    if overflow2(bytes_per_row, height) {
        return None;
    }
    Some(bytes_per_row * height)
}

/// `bmp_get_mask_shift`: the position of the lowest set bit.
fn bmp_get_mask_shift(mut mask: u32) -> i32 {
    let mut shift = 0;

    if mask == 0 {
        return 0;
    }
    while (mask & 1) == 0 {
        mask >>= 1;
        shift += 1;
    }
    shift
}

/// `bmp_get_mask_bits`: the length of the lowest run of set bits.
fn bmp_get_mask_bits(mut mask: u32) -> i32 {
    let mut bits = 0;

    if mask == 0 {
        return 0;
    }
    mask >>= bmp_get_mask_shift(mask);
    while mask & 1 != 0 {
        bits += 1;
        mask >>= 1;
    }
    bits
}

/// `bmp_extract_mask`: a masked channel scaled to 0..255 (unsigned 32-bit
/// arithmetic, wrapping as C's does).
fn bmp_extract_mask(pixel: u32, mask: u32) -> i32 {
    if mask == 0 {
        return 0;
    }
    let value = (pixel & mask) >> bmp_get_mask_shift(mask);
    let bits = bmp_get_mask_bits(mask);
    if bits <= 0 {
        return 0;
    }
    if bits >= 32 {
        return (value >> 24) as i32;
    }
    let max = (1u32 << bits) - 1;
    if bits >= 8 {
        return (value.wrapping_mul(255) / max) as i32;
    }
    (value.wrapping_mul(255).wrapping_add(max / 2) / max) as i32
}

/// `bmp_pack_mask`: an 8-bit channel scaled into a mask.
fn bmp_pack_mask(channel_8bit: i32, mask: u32) -> u32 {
    if mask == 0 {
        return 0;
    }
    let bits = bmp_get_mask_bits(mask);
    let shift = bmp_get_mask_shift(mask);
    if bits <= 0 {
        return 0;
    }
    let value = if bits >= 32 {
        (channel_8bit as u32).wrapping_shl(24)
    } else {
        let max_val = (1u32 << bits) - 1;
        (channel_8bit as u32)
            .wrapping_mul(max_val)
            .wrapping_add(127)
            / 255
    };
    value.wrapping_shl(shift as u32) & mask
}

/// `bmp_alpha_to_gd`: 8-bit BMP alpha (255 opaque) to gd's 7-bit alpha
/// (0 opaque).
fn bmp_alpha_to_gd(alpha: i32) -> i32 {
    if alpha <= 0 {
        return GD_ALPHA_TRANSPARENT;
    }
    if alpha >= 255 {
        return GD_ALPHA_OPAQUE;
    }
    GD_ALPHA_MAX - (alpha * GD_ALPHA_MAX + 127) / 255
}

/// `bmp_gd_to_alpha`: gd's 7-bit alpha to 8-bit BMP alpha.
fn bmp_gd_to_alpha(gd_alpha: i32) -> i32 {
    if gd_alpha <= GD_ALPHA_OPAQUE {
        return 255;
    }
    if gd_alpha >= GD_ALPHA_TRANSPARENT {
        return 0;
    }
    (GD_ALPHA_MAX - gd_alpha) * 255 / GD_ALPHA_MAX
}

/// Common start of the palette readers: default and check the colour
/// count, read the palette, seek to the data and work out the padding.
/// None on failure.
fn bmp_read_indexed_setup(
    im: &mut GdImage,
    infile: &mut dyn GdIoCtx,
    info: &mut BmpInfo,
    header: &BmpHdr,
    max_colors: i32,
) -> Option<i32> {
    if info.numcolors == 0 {
        info.numcolors = max_colors;
    } else if info.numcolors < 0 || info.numcolors > max_colors {
        return None;
    }

    if bmp_read_palette(im, infile, info.numcolors, info.type_ == BMP_PALETTE_4) {
        return None;
    }

    im.colors_total = info.numcolors;

    if bmp_seek_to_data(infile, header) {
        return None;
    }

    bmp_row_padding(info.width, i32::from(info.depth))
}

/// `bmp_read_1bit`: true on failure.
fn bmp_read_1bit(
    im: &mut GdImage,
    infile: &mut dyn GdIoCtx,
    info: &mut BmpInfo,
    header: &BmpHdr,
) -> bool {
    if info.enctype != BMP_BI_RGB {
        return true;
    }

    let Some(padding) = bmp_read_indexed_setup(im, infile, info, header, 2) else {
        return true;
    };

    for ypos in 0..info.height {
        let row = bmp_row(info, ypos);

        let mut xpos = 0;
        while xpos < info.width {
            // Bitmaps are always aligned in bytes so this never overflows.
            let Some(current_byte) = gd_get_byte(infile) else {
                return true;
            };

            for bit in 0..8 {
                let index = i32::from((current_byte & (0x80 >> bit)) != 0);
                // No need to read anything extra.
                if (xpos + bit) >= info.width {
                    break;
                }
                if !bmp_check_palette_index(im, index) {
                    return true;
                }
                bmp_put_index(im, xpos + bit, row, index);
            }
            xpos += 8;
        }

        if bmp_skip_padding(infile, padding) {
            return true;
        }
    }
    false
}

/// `bmp_read_2bit`: true on failure.
fn bmp_read_2bit(
    im: &mut GdImage,
    infile: &mut dyn GdIoCtx,
    info: &mut BmpInfo,
    header: &BmpHdr,
) -> bool {
    if info.enctype != BMP_BI_RGB {
        return true;
    }

    let Some(padding) = bmp_read_indexed_setup(im, infile, info, header, 4) else {
        return true;
    };

    for ypos in 0..info.height {
        let row = bmp_row(info, ypos);

        let mut xpos = 0;
        while xpos < info.width {
            let Some(current_byte) = gd_get_byte(infile) else {
                return true;
            };

            let mut shift = 6;
            while shift >= 0 {
                if xpos + ((6 - shift) / 2) >= info.width {
                    break;
                }
                let index = (current_byte >> shift) & 0x03;
                if !bmp_check_palette_index(im, index) {
                    return true;
                }
                bmp_put_index(im, xpos + ((6 - shift) / 2), row, index);
                shift -= 2;
            }
            xpos += 4;
        }

        if bmp_skip_padding(infile, padding) {
            return true;
        }
    }
    false
}

/// `bmp_read_4bit`: true on failure.
fn bmp_read_4bit(
    im: &mut GdImage,
    infile: &mut dyn GdIoCtx,
    info: &mut BmpInfo,
    header: &BmpHdr,
) -> bool {
    if info.enctype != BMP_BI_RGB && info.enctype != BMP_BI_RLE4 {
        return true;
    }

    let Some(padding) = bmp_read_indexed_setup(im, infile, info, header, 16) else {
        return true;
    };

    match info.enctype {
        BMP_BI_RGB => {
            for ypos in 0..info.height {
                let row = bmp_row(info, ypos);

                let mut xpos = 0;
                while xpos < info.width {
                    let Some(current_byte) = gd_get_byte(infile) else {
                        return true;
                    };

                    let index = (current_byte >> 4) & 0x0f;
                    if !bmp_check_palette_index(im, index) {
                        return true;
                    }
                    bmp_put_index(im, xpos, row, index);

                    if xpos + 1 >= info.width {
                        break;
                    }

                    let index = current_byte & 0x0f;
                    if !bmp_check_palette_index(im, index) {
                        return true;
                    }
                    bmp_put_index(im, xpos + 1, row, index);
                    xpos += 2;
                }

                if bmp_skip_padding(infile, padding) {
                    return true;
                }
            }
            false
        }
        BMP_BI_RLE4 => bmp_read_rle(im, infile, info),
        _ => true,
    }
}

/// `bmp_read_8bit`: true on failure.
fn bmp_read_8bit(
    im: &mut GdImage,
    infile: &mut dyn GdIoCtx,
    info: &mut BmpInfo,
    header: &BmpHdr,
) -> bool {
    let palette_entry_size = if info.type_ == BMP_PALETTE_4 { 4 } else { 3 };

    if info.enctype != BMP_BI_RGB && info.enctype != BMP_BI_RLE8 {
        return true;
    }

    if info.numcolors == 0 {
        info.numcolors = 256;
    } else if info.numcolors < 0 || info.numcolors > 1024 {
        return true;
    }

    let palette_entries = (header.off - (14 + info.len)) / palette_entry_size;
    if palette_entries <= 0 {
        return true;
    }
    if info.numcolors > palette_entries {
        info.numcolors = palette_entries;
    }
    if info.numcolors > GD_MAX_COLORS as i32 {
        info.numcolors = GD_MAX_COLORS as i32;
    }

    if bmp_read_palette(im, infile, info.numcolors, info.type_ == BMP_PALETTE_4) {
        return true;
    }

    im.colors_total = info.numcolors;

    if bmp_seek_to_data(infile, header) {
        return true;
    }

    let Some(padding) = bmp_row_padding(info.width, i32::from(info.depth)) else {
        return true;
    };

    match info.enctype {
        BMP_BI_RGB => {
            for ypos in 0..info.height {
                let row = bmp_row(info, ypos);

                for xpos in 0..info.width {
                    let Some(index) = gd_get_byte(infile) else {
                        return true;
                    };

                    if !bmp_check_palette_index(im, index) {
                        return true;
                    }
                    bmp_put_index(im, xpos, row, index);
                }
                if bmp_skip_padding(infile, padding) {
                    return true;
                }
            }
            false
        }
        BMP_BI_RLE8 => bmp_read_rle(im, infile, info),
        _ => true,
    }
}

/// `bmp_read_rle`: RLE4 / RLE8 pixel data; true on failure.
fn bmp_read_rle(im: &mut GdImage, infile: &mut dyn GdIoCtx, info: &BmpInfo) -> bool {
    let depth = i32::from(info.depth);
    let pixels_per_byte = 8 / depth;
    let mut ypos = 0;
    let mut xpos = 0;

    if info.topdown != 0 {
        return true;
    }

    while ypos < info.height && xpos <= info.width {
        let Some(rle_length) = gd_get_byte(infile) else {
            return true;
        };
        let Some(rle_data) = gd_get_byte(infile) else {
            return true;
        };
        let row = info.height - ypos - 1;
        if row < 0 || row >= info.height {
            return true;
        }

        if rle_length != BMP_RLE_COMMAND {
            let mut i = 0;
            while i < rle_length {
                let mut j = 1;
                while j <= pixels_per_byte && i < rle_length {
                    let shift = 8 - (j * depth);
                    let index = (rle_data & (((1 << depth) - 1) << shift)) >> shift;
                    if xpos >= info.width {
                        return true;
                    }
                    if !bmp_check_palette_index(im, index) {
                        return true;
                    }
                    bmp_put_index(im, xpos, row, index);
                    j += 1;
                    xpos += 1;
                    i += 1;
                }
            }
        } else if rle_data > 2 {
            // An uncompressed run needs to be even.
            let mut padding = 0;
            let mut i = 0;
            while i < rle_data {
                let mut max_pixels = pixels_per_byte;

                let Some(index) = gd_get_byte(infile) else {
                    return true;
                };
                padding += 1;

                if rle_data - i < max_pixels {
                    max_pixels = rle_data - i;
                }

                for j in 1..=max_pixels {
                    let temp = (index >> (8 - (j * depth))) & ((1 << depth) - 1);
                    if xpos >= info.width {
                        return true;
                    }
                    if !bmp_check_palette_index(im, temp) {
                        return true;
                    }
                    bmp_put_index(im, xpos, row, temp);
                    xpos += 1;
                }
                i += pixels_per_byte;
            }

            // Make sure the bytes read are even.
            if padding % 2 != 0 && gd_get_byte(infile).is_none() {
                return true;
            }
        } else if rle_data == BMP_RLE_ENDOFLINE {
            // Next line.
            xpos = 0;
            ypos += 1;
        } else if rle_data == BMP_RLE_DELTA {
            // Delta record, used for bmp files that contain other data.
            let Some(dx) = gd_get_byte(infile) else {
                return true;
            };
            let Some(dy) = gd_get_byte(infile) else {
                return true;
            };
            if xpos + dx > info.width || ypos + dy >= info.height {
                return true;
            }
            xpos += dx;
            ypos += dy;
        } else if rle_data == BMP_RLE_ENDOFBITMAP {
            // End of bitmap.
            break;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_shift_and_bits() {
        assert_eq!(bmp_get_mask_shift(0), 0);
        assert_eq!(bmp_get_mask_shift(0x7C00), 10);
        assert_eq!(bmp_get_mask_bits(0x7C00), 5);
        assert_eq!(bmp_get_mask_shift(0x07E0), 5);
        assert_eq!(bmp_get_mask_bits(0x07E0), 6);
        assert_eq!(bmp_get_mask_bits(0xFF00_0000), 8);
        assert_eq!(bmp_get_mask_bits(0xFFFF_FFFF), 32);
    }

    #[test]
    fn extract_mask_scales_like_c() {
        // 5 bits: (31 * 255 + 15) / 31 = 255; (16 * 255 + 15) / 31 = 132.
        assert_eq!(bmp_extract_mask(0x7C00, 0x7C00), 255);
        assert_eq!(bmp_extract_mask(16 << 10, 0x7C00), 132);
        // 8 bits: plain value.
        assert_eq!(bmp_extract_mask(0x0012_3456, 0x00FF_0000), 0x12);
        // 32 bits: the top byte.
        assert_eq!(bmp_extract_mask(0xABCD_EF01, 0xFFFF_FFFF), 0xAB);
        assert_eq!(bmp_extract_mask(0x1234, 0), 0);
    }

    #[test]
    fn pack_mask_scales_like_c() {
        // 565: red 255 -> 31 << 11.
        assert_eq!(bmp_pack_mask(255, 0xF800), 0xF800);
        // (128 * 63 + 127) / 255 = 32 -> << 5.
        assert_eq!(bmp_pack_mask(128, 0x07E0), 32 << 5);
        assert_eq!(bmp_pack_mask(0x12, 0x00FF_0000), 0x0012_0000);
        assert_eq!(bmp_pack_mask(7, 0), 0);
    }

    #[test]
    fn alpha_conversions() {
        assert_eq!(bmp_alpha_to_gd(0), GD_ALPHA_TRANSPARENT);
        assert_eq!(bmp_alpha_to_gd(255), GD_ALPHA_OPAQUE);
        // 127 - (128 * 127 + 127) / 255 = 127 - 64 = 63.
        assert_eq!(bmp_alpha_to_gd(128), 63);
        assert_eq!(bmp_gd_to_alpha(0), 255);
        assert_eq!(bmp_gd_to_alpha(127), 0);
        // (127 - 63) * 255 / 127 = 128.
        assert_eq!(bmp_gd_to_alpha(63), 128);
    }

    #[test]
    fn row_padding_and_size() {
        assert_eq!(bmp_row_padding(1, 1), Some(3));
        assert_eq!(bmp_row_padding(3, 24), Some(3));
        assert_eq!(bmp_row_padding(4, 8), Some(0));
        assert_eq!(bmp_image_size(3, 2, 24), Some(24));
        assert_eq!(bmp_image_size(5, 3, 4), Some(12));
    }

    #[test]
    fn rle8_compress_row() {
        // A run of four 7s: one RLE packet.
        assert_eq!(compress_row(&[7, 7, 7, 7]), vec![4, 7]);
        // Two distinct pixels: raw runs below 3 become 1-pixel packets.
        assert_eq!(compress_row(&[1, 2]), vec![1, 1, 1, 2]);
        // A raw run of three, padded to even.
        assert_eq!(compress_row(&[1, 2, 3]), vec![0, 3, 1, 2, 3, 0]);
        // A raw run then a repeat: the raw run keeps the first of the
        // repeated pixels.
        assert_eq!(compress_row(&[1, 2, 3, 3, 3]), vec![0, 3, 1, 2, 3, 0, 2, 3]);
        // A single pixel.
        assert_eq!(compress_row(&[9]), vec![1, 9]);
        // Repeats and raw runs mixed; bytes taken from the C `compress_row`.
        assert_eq!(
            compress_row(&[1, 1, 2, 3, 4, 4, 4, 5, 6, 6]),
            vec![2, 1, 0, 3, 2, 3, 4, 0, 2, 4, 1, 5, 1, 6, 1, 6]
        );
    }

    #[test]
    fn mask_arithmetic_wraps_like_c() {
        // 31-bit mask: the C unsigned products wrap to 0.
        assert_eq!(bmp_extract_mask(0x7FFF_FFFF, 0x7FFF_FFFF), 0);
        // 30-bit mask at shift 1: value from the C `bmp_pack_mask`.
        assert_eq!(bmp_pack_mask(200, 0x7FFF_FFFE), 33_686_016);
    }

    #[test]
    fn rle8_long_run_splits_at_128() {
        let row = vec![5u8; 130];
        assert_eq!(compress_row(&row), vec![128, 5, 2, 5]);
    }

    #[test]
    fn resolve_ctx_constants() {
        assert_eq!(BMP_BI_JPEG, 4);
        assert_eq!(BMP_BI_PNG, 5);
        assert_eq!(BMP_PALETTE_3, 1);
    }
}
