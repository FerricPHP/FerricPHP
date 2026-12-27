// Derived from php-src ext/gd/libgd/gd_tga.c and gd_tga.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! TGA Input: read TGA images (indexed, RGB and greyscale, raw or RLE).

use std::io::{Read, Seek, Write};

use super::gd::{
    gd_error, gd_error_ex, gd_image_alpha_blending, gd_image_create_true_color,
    gd_image_save_alpha, GD_WARNING,
};
use super::gd_h::{
    gd_true_color, gd_true_color_alpha, gd_true_color_get_blue, gd_true_color_get_green,
    gd_true_color_get_red, GdImage, GD_ALPHA_MAX, GD_ALPHA_OPAQUE, GD_ALPHA_TRANSPARENT,
};
use super::gd_io::{gd_get_buf, gd_get_c, gd_seek, gd_tell};
use super::gd_io_dp::gd_new_dynamic_ctx_ex;
use super::gd_io_file::gd_new_file_ctx;
use super::gd_io_h::{GdIoCtx, EOF};
use super::gd_security::overflow2;
use super::gd_transform::{gd_image_flip_both, gd_image_flip_horizontal, gd_image_flip_vertical};
use super::gdhelpers::gd_malloc_filled;

pub(crate) const TGA_TYPE_NO_IMAGE: u8 = 0;
pub(crate) const TGA_TYPE_INDEXED: u8 = 1;
pub(crate) const TGA_TYPE_RGB: u8 = 2;
pub(crate) const TGA_TYPE_GREYSCALE: u8 = 3;
pub(crate) const TGA_TYPE_INDEXED_RLE: u8 = 9;
pub(crate) const TGA_TYPE_RGB_RLE: u8 = 10;
pub(crate) const TGA_TYPE_GREYSCALE_RLE: u8 = 11;
pub(crate) const TGA_TYPE_INDEXED_HUFFMAN_DELTA_RLE: u8 = 32;
pub(crate) const TGA_TYPE_RGB_HUFFMAN_DELTA_QUADTREE_RLE: u8 = 33;

pub(crate) const TGA_BPP_8: u8 = 8;
pub(crate) const TGA_BPP_16: u8 = 16;
pub(crate) const TGA_BPP_24: u8 = 24;
pub(crate) const TGA_BPP_32: u8 = 32;

pub(crate) const TGA_RLE_FLAG: i32 = 128;

/// oTga
#[derive(Debug, Default)]
pub(crate) struct Tga {
    /// size of ID field that follows 18 `uint8_t` header (0 usually)
    pub(crate) identsize: u8,
    /// type of colour map 0=none, 1=has palette
    pub(crate) colormaptype: u8,
    /// type of image 0=none,1=indexed,2=rgb,3=grey,+8=rle packed
    pub(crate) imagetype: u8,
    /// first colour map entry in palette
    pub(crate) colormapstart: i32,
    /// number of colours in palette
    pub(crate) colormaplength: i32,
    /// number of bits per palette entry 15,16,24,32
    pub(crate) colormapbits: u8,
    /// image x origin
    pub(crate) xstart: i32,
    /// image y origin
    pub(crate) ystart: i32,
    /// image width in pixels
    pub(crate) width: i32,
    /// image height in pixels
    pub(crate) height: i32,
    /// image bits per pixel 8,16,24,32
    pub(crate) bits: u8,
    /// alpha bits (low 4bits of header 17)
    pub(crate) alphabits: u8,
    /// horizontal or vertical
    pub(crate) fliph: u8,
    /// flip
    pub(crate) flipv: u8,
    /// decoded image contains alpha
    pub(crate) has_alpha: u8,
    /// identification tag string
    pub(crate) ident: Vec<u8>,
    /// bitmap data
    pub(crate) bitmap: Vec<i32>,
    /// decoded color map; None when the file has none
    pub(crate) colormap: Option<Vec<i32>>,
}

/// gdImageCreateFromTga
pub(crate) fn gd_image_create_from_tga<F: Read + Write + Seek>(fp: F) -> Option<Box<GdImage>> {
    let mut input = gd_new_file_ctx(fp);
    gd_image_create_from_tga_ctx(&mut input)
}

/// gdImageCreateFromTgaPtr
pub(crate) fn gd_image_create_from_tga_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    let size = i32::try_from(data.len()).ok()?;
    let mut input = gd_new_dynamic_ctx_ex(size, Some(data.to_vec()), false);
    gd_image_create_from_tga_ctx(&mut input)
}

/// gdImageCreateFromTgaCtx
pub(crate) fn gd_image_create_from_tga_ctx(ctx: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    let mut tga = Tga::default();

    if read_header_tga(ctx, &mut tga) < 0 {
        return None;
    }
    if read_image_tga(ctx, &mut tga) < 0 {
        return None;
    }

    let mut image = gd_image_create_true_color(tga.width, tga.height)?;

    // Populate GD image object: copy the pixel data from our tga bitmap
    // buffer into the GD image. Disable blending and save the alpha channel
    // per default.
    if tga.has_alpha != 0 {
        gd_image_alpha_blending(&mut image, 0);
        gd_image_save_alpha(&mut image, 1);
    }

    let w = usize::try_from(tga.width).ok()?;
    let h = usize::try_from(tga.height).ok()?;
    for (row, src) in image
        .tpixels
        .iter_mut()
        .take(h)
        .zip(tga.bitmap.chunks(w.max(1)))
    {
        for (dst, &px) in row.iter_mut().take(w).zip(src) {
            *dst = px;
        }
    }

    if tga.flipv != 0 && tga.fliph != 0 {
        gd_image_flip_both(&mut image);
    } else if tga.flipv != 0 {
        gd_image_flip_vertical(&mut image);
    } else if tga.fliph != 0 {
        gd_image_flip_horizontal(&mut image);
    }

    Some(image)
}

/// `read_header_tga`: reads the 18-byte header (and the ident); 1 on success,
/// -1 on failure.
pub(crate) fn read_header_tga(ctx: &mut dyn GdIoCtx, tga: &mut Tga) -> i32 {
    let mut header = [0u8; 18];

    if gd_get_buf(&mut header, ctx) < 18 {
        gd_error("fail to read header");
        return -1;
    }

    let word = |lo: u8, hi: u8| i32::from(lo) + (i32::from(hi) << 8);
    tga.identsize = header[0];
    tga.colormaptype = header[1];
    tga.imagetype = header[2];
    tga.colormapstart = word(header[3], header[4]);
    tga.colormaplength = word(header[5], header[6]);
    tga.colormapbits = header[7];
    tga.xstart = word(header[8], header[9]);
    tga.ystart = word(header[10], header[11]);
    tga.width = word(header[12], header[13]);
    tga.height = word(header[14], header[15]);
    tga.bits = header[16];
    tga.alphabits = header[17] & 0x0f;
    tga.fliph = u8::from(header[17] & 0x10 != 0);
    tga.flipv = u8::from(header[17] & 0x20 == 0);
    tga.has_alpha = 0;

    if tga.width <= 0 || tga.height <= 0 {
        gd_error("gd-tga: invalid image dimensions\n");
        return -1;
    }

    if tga.colormaptype > 1 {
        gd_error_ex(
            GD_WARNING,
            &format!("gd-tga: unsupported color map type {}\n", tga.colormaptype),
        );
        return -1;
    }

    match tga.imagetype {
        TGA_TYPE_INDEXED | TGA_TYPE_INDEXED_RLE => {
            if tga.colormaptype != 1
                || tga.bits != TGA_BPP_8
                || !matches!(tga.colormapbits, 15 | 16 | 24 | 32)
            {
                gd_error_ex(GD_WARNING, "gd-tga: unsupported color mapped image\n");
                return -1;
            }
        }
        TGA_TYPE_RGB | TGA_TYPE_RGB_RLE => {
            if !(tga.bits == TGA_BPP_16
                || tga.bits == TGA_BPP_24
                || (tga.bits == TGA_BPP_32 && tga.alphabits == 8))
            {
                gd_error_ex(
                    GD_WARNING,
                    &format!("gd-tga: unsupported truecolor depth {}\n", tga.bits),
                );
                return -1;
            }
        }
        TGA_TYPE_GREYSCALE | TGA_TYPE_GREYSCALE_RLE => {
            if tga.bits != TGA_BPP_8 {
                gd_error_ex(
                    GD_WARNING,
                    &format!("gd-tga: unsupported grayscale depth {}\n", tga.bits),
                );
                return -1;
            }
        }
        _ => {
            gd_error_ex(
                GD_WARNING,
                &format!("gd-tga: unsupported image type {}\n", tga.imagetype),
            );
            return -1;
        }
    }

    tga.ident = Vec::new();
    if tga.identsize > 0 {
        let mut ident = vec![0u8; usize::from(tga.identsize)];
        if gd_get_buf(&mut ident, ctx) != i32::from(tga.identsize) {
            gd_error("fail to read header ident");
            return -1;
        }
        tga.ident = ident;
    }
    1
}

/// `read_image_tga`: reads the image data into `tga.bitmap`; 1 on success,
/// -1 on failure.
pub(crate) fn read_image_tga(ctx: &mut dyn GdIoCtx, tga: &mut Tga) -> i32 {
    if overflow2(tga.width, tga.height) {
        return -1;
    }
    let pixel_count = tga.width * tga.height;
    if overflow2(pixel_count, 4) {
        return -1;
    }

    if tga_read_color_map(ctx, tga) < 0 {
        return -1;
    }

    // Allocate memory for the image block.
    let count = usize::try_from(pixel_count).unwrap_or(0);
    let Some(bitmap) = gd_malloc_filled(count, 0) else {
        return -1;
    };
    tga.bitmap = bitmap;
    let mut bitmap_caret = 0usize;

    if tga_is_rle(tga.imagetype) {
        while bitmap_caret < count {
            let packet = gd_get_c(ctx);
            if packet == EOF {
                gd_error("gd-tga: premature end of image data\n");
                return -1;
            }

            let encoded_pixels = (packet & !TGA_RLE_FLAG) + 1;
            let encoded = usize::try_from(encoded_pixels).unwrap_or(usize::MAX);
            if encoded > count - bitmap_caret {
                return -1;
            }

            if packet & TGA_RLE_FLAG == TGA_RLE_FLAG {
                let Some(pixel) = tga_read_pixel(ctx, tga) else {
                    return -1;
                };
                tga.bitmap[bitmap_caret..bitmap_caret + encoded].fill(pixel);
                bitmap_caret += encoded;
            } else {
                for _ in 0..encoded {
                    let Some(pixel) = tga_read_pixel(ctx, tga) else {
                        return -1;
                    };
                    tga.bitmap[bitmap_caret] = pixel;
                    bitmap_caret += 1;
                }
            }
        }
    } else {
        while bitmap_caret < count {
            let Some(pixel) = tga_read_pixel(ctx, tga) else {
                return -1;
            };
            tga.bitmap[bitmap_caret] = pixel;
            bitmap_caret += 1;
        }
    }

    tga_apply_attribute_type(ctx, tga, count);
    1
}

fn tga_is_rle(imagetype: u8) -> bool {
    imagetype == TGA_TYPE_INDEXED_RLE
        || imagetype == TGA_TYPE_RGB_RLE
        || imagetype == TGA_TYPE_GREYSCALE_RLE
}

fn tga_pixel_size(bits: u8) -> usize {
    usize::from(bits).div_ceil(8)
}

fn tga_read_color_map(ctx: &mut dyn GdIoCtx, tga: &mut Tga) -> i32 {
    let mut has_alpha = false;

    if tga.colormaptype == 0 {
        return 1;
    }
    if tga.colormaplength <= 0 {
        return -1;
    }
    if overflow2(tga.colormaplength, 4) {
        return -1;
    }

    let entry_size = tga_pixel_size(tga.colormapbits);
    let alpha_bits = if tga.colormapbits == 32 { 8 } else { 0 };
    let mut colormap = Vec::with_capacity(usize::try_from(tga.colormaplength).unwrap_or(0));
    for _ in 0..tga.colormaplength {
        let mut buf = [0u8; 4];
        if gd_get_buf(&mut buf[..entry_size], ctx) != entry_size as i32 {
            gd_error("gd-tga: premature end of color map data\n");
            return -1;
        }
        colormap.push(tga_decode_color(
            buf,
            i32::from(tga.colormapbits),
            alpha_bits,
            &mut has_alpha,
        ));
    }
    tga.colormap = Some(colormap);

    if has_alpha {
        tga.has_alpha = 1;
    }
    1
}

/// `tga_read_pixel`: one pixel, or None where C returns -1.
fn tga_read_pixel(ctx: &mut dyn GdIoCtx, tga: &mut Tga) -> Option<i32> {
    let mut buf = [0u8; 4];
    let size = tga_pixel_size(tga.bits);
    let mut has_alpha = false;

    if gd_get_buf(&mut buf[..size], ctx) != size as i32 {
        gd_error("gd-tga: premature end of image data\n");
        return None;
    }

    match tga.imagetype {
        TGA_TYPE_INDEXED | TGA_TYPE_INDEXED_RLE => {
            let index = i32::from(buf[0]) - tga.colormapstart;
            let colormap = tga.colormap.as_ref()?;
            if index < 0 || index >= tga.colormaplength {
                return None;
            }
            colormap.get(usize::try_from(index).ok()?).copied()
        }
        TGA_TYPE_RGB | TGA_TYPE_RGB_RLE => {
            let pixel = tga_decode_color(
                buf,
                i32::from(tga.bits),
                i32::from(tga.alphabits),
                &mut has_alpha,
            );
            if has_alpha {
                tga.has_alpha = 1;
            }
            Some(pixel)
        }
        TGA_TYPE_GREYSCALE | TGA_TYPE_GREYSCALE_RLE => {
            let g = i32::from(buf[0]);
            Some(gd_true_color(g, g, g))
        }
        _ => None,
    }
}

/// `tga_apply_attribute_type`: a TGA 2.0 footer's extension area can declare
/// (attribute type other than 3 or 4) that the alpha bits are not alpha;
/// the alpha is then dropped.
fn tga_apply_attribute_type(ctx: &mut dyn GdIoCtx, tga: &mut Tga, pixel_count: usize) {
    const SIGNATURE: [u8; 18] = *b"TRUEVISION-XFILE.\0";
    const FOOTER_SIZE: usize = 26;

    if tga.has_alpha == 0 {
        return;
    }

    // C also returns when the context has no tell/seek; such a context
    // here reports a negative position.
    let start = gd_tell(ctx);
    if start < 0 || start > i64::from(i32::MAX) {
        return;
    }

    let mut footer_ring = [0u8; FOOTER_SIZE];
    let mut trailing_size: usize = 0;
    loop {
        let c = gd_get_c(ctx);
        if c == EOF {
            break;
        }
        footer_ring[trailing_size % FOOTER_SIZE] = c as u8;
        if trailing_size == usize::MAX {
            return;
        }
        trailing_size += 1;
    }

    if trailing_size < FOOTER_SIZE {
        return;
    }

    let mut footer = [0u8; FOOTER_SIZE];
    for (i, f) in footer.iter_mut().enumerate() {
        *f = footer_ring[(trailing_size + i) % FOOTER_SIZE];
    }
    if footer[8..] != SIGNATURE {
        return;
    }

    let extension_offset = u32::from_le_bytes([footer[0], footer[1], footer[2], footer[3]]);
    let start_u = start as u32;
    if extension_offset == 0
        || extension_offset < start_u
        || extension_offset > i32::MAX as u32 - 494
    {
        return;
    }

    let attr_type_offset = extension_offset + 494;
    if trailing_size as u64 > i32::MAX as u64 - start as u64
        || u64::from(attr_type_offset)
            >= u64::from(start_u.wrapping_add(trailing_size as u32))
                .wrapping_sub(FOOTER_SIZE as u64)
    {
        return;
    }
    let end_offset = start_u.wrapping_add(trailing_size as u32);

    if gd_seek(ctx, attr_type_offset as i32) == 0 {
        return;
    }
    let attr_type = gd_get_c(ctx);
    gd_seek(ctx, end_offset as i32);
    if attr_type == EOF {
        return;
    }
    if attr_type != 3 && attr_type != 4 {
        tga_strip_alpha(tga, pixel_count);
    }
}

fn tga_decode_color(buf: [u8; 4], bits: i32, alpha_bits: i32, has_alpha: &mut bool) -> i32 {
    match bits {
        15 | 16 => tga_decode_16(
            u32::from(buf[0]) | (u32::from(buf[1]) << 8),
            alpha_bits,
            has_alpha,
        ),
        24 => gd_true_color(i32::from(buf[2]), i32::from(buf[1]), i32::from(buf[0])),
        32 => {
            *has_alpha = true;
            gd_true_color_alpha(
                i32::from(buf[2]),
                i32::from(buf[1]),
                i32::from(buf[0]),
                tga_alpha_8_to_gd(i32::from(buf[3])),
            )
        }
        _ => 0,
    }
}

fn tga_decode_16(value: u32, alpha_bits: i32, has_alpha: &mut bool) -> i32 {
    let b = tga_scale_5_to_8((value & 0x1f) as i32);
    let g = tga_scale_5_to_8(((value >> 5) & 0x1f) as i32);
    let r = tga_scale_5_to_8(((value >> 10) & 0x1f) as i32);

    if alpha_bits > 0 {
        let a = if value & 0x8000 != 0 {
            GD_ALPHA_OPAQUE
        } else {
            GD_ALPHA_TRANSPARENT
        };
        *has_alpha = true;
        return gd_true_color_alpha(r, g, b, a);
    }
    gd_true_color(r, g, b)
}

fn tga_scale_5_to_8(c: i32) -> i32 {
    (c * 255) / 31
}

fn tga_alpha_8_to_gd(a: i32) -> i32 {
    GD_ALPHA_MAX - (a >> 1)
}

fn tga_strip_alpha(tga: &mut Tga, pixel_count: usize) {
    for pixel in tga.bitmap.iter_mut().take(pixel_count) {
        let p = *pixel;
        *pixel = gd_true_color(
            gd_true_color_get_red(p),
            gd_true_color_get_green(p),
            gd_true_color_get_blue(p),
        );
    }
    tga.has_alpha = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_and_alpha() {
        assert_eq!(tga_scale_5_to_8(0), 0);
        assert_eq!(tga_scale_5_to_8(31), 255);
        assert_eq!(tga_scale_5_to_8(16), 131);
        assert_eq!(tga_alpha_8_to_gd(255), 0);
        assert_eq!(tga_alpha_8_to_gd(0), 127);
    }

    #[test]
    fn decode_colors() {
        let mut has_alpha = false;
        assert_eq!(
            tga_decode_color([1, 2, 3, 0], 24, 0, &mut has_alpha),
            0x0003_0201
        );
        assert!(!has_alpha);
        assert_eq!(
            tga_decode_color([1, 2, 3, 255], 32, 8, &mut has_alpha),
            0x0003_0201
        );
        assert!(has_alpha);
        let mut has_alpha = false;
        // 0x7c00: red only, top bit clear: transparent with alpha bits.
        assert_eq!(
            tga_decode_color([0x00, 0x7c, 0, 0], 16, 1, &mut has_alpha),
            (127 << 24) | (255 << 16)
        );
        assert!(has_alpha);
        let mut has_alpha = false;
        assert_eq!(
            tga_decode_color([0x1f, 0x80, 0, 0], 15, 0, &mut has_alpha),
            0x0000_00ff
        );
        assert!(!has_alpha);
    }

    #[test]
    fn pixel_size_and_rle() {
        assert_eq!(tga_pixel_size(15), 2);
        assert_eq!(tga_pixel_size(24), 3);
        assert!(tga_is_rle(TGA_TYPE_RGB_RLE));
        assert!(!tga_is_rle(TGA_TYPE_RGB));
        assert_eq!(TGA_TYPE_NO_IMAGE, 0);
    }
}
