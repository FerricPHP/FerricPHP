// gd_qoi.h:
//
// Copyright (c) 2021, Dominic Szablewski - https://phoboslab.org
// SPDX-License-Identifier: MIT
//
// This copy is vendored for libgd's QOI codec. The upstream MIT license is
// also included in docs/QOI-LICENSE.
//
// Derived from php-src ext/gd/libgd/gd_qoi.c and gd_qoi.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD AND MIT

//! QOI ("Quite OK Image") read and write: the vendored QOI codec
//! (`gdQoiEncode`/`gdQoiDecode`, the MIT part) and libgd's glue (the GD
//! part). PHP's binding does not call these, but the format is part of the
//! libgd it bundles.

use std::io::{Read, Seek, Write};

use super::gd::{gd_error, gd_image_create_true_color};
use super::gd_h::{
    gd_true_color_alpha, gd_true_color_get_alpha, gd_true_color_get_blue, gd_true_color_get_green,
    gd_true_color_get_red, GdImage, GD_ALPHA_MAX, GD_ALPHA_TRANSPARENT,
};
use super::gd_io::{gd_get_buf, gd_put_buf};
use super::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx};
use super::gd_io_file::gd_new_file_ctx;
use super::gd_io_h::GdIoCtx;
use super::gd_io_ss::{gd_new_ss_ctx, GdSink, GdSource};
use super::gd_security::overflow2;
use super::gdhelpers::{gd_alloc_fits, gd_malloc_filled};

/// gd.h's QOI colorspaces.
pub(crate) const GD_QOI_SRGB: i32 = 0;
pub(crate) const GD_QOI_LINEAR: i32 = 1;

// ---------------------------------------------------------------------------
// The QOI codec (gd_qoi.h).

pub(crate) const QOI_SRGB: u8 = 0;
pub(crate) const QOI_LINEAR: u8 = 1;

/// `qoi_desc`
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct QoiDesc {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) channels: u8,
    pub(crate) colorspace: u8,
}

const QOI_OP_INDEX: u8 = 0x00; // 00xxxxxx
const QOI_OP_DIFF: u8 = 0x40; // 01xxxxxx
const QOI_OP_LUMA: u8 = 0x80; // 10xxxxxx
const QOI_OP_RUN: u8 = 0xc0; // 11xxxxxx
const QOI_OP_RGB: u8 = 0xfe; // 11111110
const QOI_OP_RGBA: u8 = 0xff; // 11111111

const QOI_MASK_2: u8 = 0xc0; // 11000000

const QOI_MAGIC: u32 = u32::from_be_bytes(*b"qoif");
const QOI_HEADER_SIZE: usize = 14;

/// 2GB is the max file size that this implementation can safely handle. We
/// guard against anything larger than that, assuming the worst case with 5
/// bytes per pixel, rounded down to a nice clean value. 400 million pixels
/// ought to be enough for anybody.
const QOI_PIXELS_MAX: u32 = 400_000_000;

const QOI_PADDING: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 1];

/// `qoi_rgba_t`: r, g, b, a.
type Rgba = [u8; 4];

/// `QOI_COLOR_HASH(C) & (64 - 1)`
fn qoi_color_hash(c: Rgba) -> usize {
    (usize::from(c[0]) * 3 + usize::from(c[1]) * 5 + usize::from(c[2]) * 7 + usize::from(c[3]) * 11)
        & 63
}

fn qoi_write_32(bytes: &mut Vec<u8>, v: u32) {
    bytes.extend_from_slice(&v.to_be_bytes());
}

fn qoi_read_32(bytes: &[u8], p: &mut usize) -> u32 {
    let v = u32::from_be_bytes([bytes[*p], bytes[*p + 1], bytes[*p + 2], bytes[*p + 3]]);
    *p += 4;
    v
}

/// `qoi_encode` (gdQoiEncode): encodes `data` (`channels` bytes per pixel) as
/// a QOI image; None where C returns NULL.
pub(crate) fn gd_qoi_encode(data: &[u8], desc: &QoiDesc) -> Option<Vec<u8>> {
    if desc.width == 0
        || desc.height == 0
        || desc.channels < 3
        || desc.channels > 4
        || desc.colorspace > 1
        || desc.height >= QOI_PIXELS_MAX / desc.width
    {
        return None;
    }

    let channels = usize::from(desc.channels);
    let px_len = desc.width as usize * desc.height as usize * channels;
    if data.len() < px_len {
        return None;
    }
    let max_size = desc.width as usize * desc.height as usize * (channels + 1)
        + QOI_HEADER_SIZE
        + QOI_PADDING.len();
    let mut bytes = Vec::with_capacity(max_size);

    qoi_write_32(&mut bytes, QOI_MAGIC);
    qoi_write_32(&mut bytes, desc.width);
    qoi_write_32(&mut bytes, desc.height);
    bytes.push(desc.channels);
    bytes.push(desc.colorspace);

    let mut index: [Rgba; 64] = [[0; 4]; 64];
    let mut run: u8 = 0;
    let mut px_prev: Rgba = [0, 0, 0, 255];
    let mut px = px_prev;

    let px_end = px_len - channels;
    let mut px_pos = 0;
    while px_pos < px_len {
        px[0] = data[px_pos];
        px[1] = data[px_pos + 1];
        px[2] = data[px_pos + 2];
        if channels == 4 {
            px[3] = data[px_pos + 3];
        }

        if px == px_prev {
            run += 1;
            if run == 62 || px_pos == px_end {
                bytes.push(QOI_OP_RUN | (run - 1));
                run = 0;
            }
        } else {
            if run > 0 {
                bytes.push(QOI_OP_RUN | (run - 1));
                run = 0;
            }

            let index_pos = qoi_color_hash(px);
            if index[index_pos] == px {
                bytes.push(QOI_OP_INDEX | index_pos as u8);
            } else {
                index[index_pos] = px;

                if px[3] == px_prev[3] {
                    // The differences are stored into signed chars.
                    let vr = px[0].wrapping_sub(px_prev[0]) as i8;
                    let vg = px[1].wrapping_sub(px_prev[1]) as i8;
                    let vb = px[2].wrapping_sub(px_prev[2]) as i8;
                    let vg_r = vr.wrapping_sub(vg);
                    let vg_b = vb.wrapping_sub(vg);

                    if vr > -3 && vr < 2 && vg > -3 && vg < 2 && vb > -3 && vb < 2 {
                        bytes.push(
                            QOI_OP_DIFF
                                | ((vr + 2) as u8) << 4
                                | ((vg + 2) as u8) << 2
                                | (vb + 2) as u8,
                        );
                    } else if vg_r > -9 && vg_r < 8 && vg > -33 && vg < 32 && vg_b > -9 && vg_b < 8
                    {
                        bytes.push(QOI_OP_LUMA | (vg + 32) as u8);
                        bytes.push(((vg_r + 8) as u8) << 4 | (vg_b + 8) as u8);
                    } else {
                        bytes.extend_from_slice(&[QOI_OP_RGB, px[0], px[1], px[2]]);
                    }
                } else {
                    bytes.extend_from_slice(&[QOI_OP_RGBA, px[0], px[1], px[2], px[3]]);
                }
            }
        }
        px_prev = px;
        px_pos += channels;
    }

    bytes.extend_from_slice(&QOI_PADDING);
    Some(bytes)
}

/// `qoi_decode` (gdQoiDecode): decodes a QOI image into `channels` bytes per
/// pixel (0: the file's own count), filling `desc` from the header.
pub(crate) fn gd_qoi_decode(data: &[u8], desc: &mut QoiDesc, channels: i32) -> Option<Vec<u8>> {
    if (channels != 0 && channels != 3 && channels != 4)
        || data.len() < QOI_HEADER_SIZE + QOI_PADDING.len()
    {
        return None;
    }
    // C's size is an int.
    let size = data.len().min(i32::MAX as usize);
    let bytes = data;

    let mut p = 0usize;
    let header_magic = qoi_read_32(bytes, &mut p);
    desc.width = qoi_read_32(bytes, &mut p);
    desc.height = qoi_read_32(bytes, &mut p);
    desc.channels = bytes[p];
    desc.colorspace = bytes[p + 1];
    p += 2;

    if desc.width == 0
        || desc.height == 0
        || desc.channels < 3
        || desc.channels > 4
        || desc.colorspace > 1
        || header_magic != QOI_MAGIC
        || desc.height >= QOI_PIXELS_MAX / desc.width
    {
        return None;
    }

    let channels = if channels == 0 {
        usize::from(desc.channels)
    } else {
        usize::try_from(channels).ok()?
    };

    let px_len = desc.width as usize * desc.height as usize * channels;
    let mut pixels = gd_malloc_filled(px_len, 0u8)?;

    let mut index: [Rgba; 64] = [[0; 4]; 64];
    let mut px: Rgba = [0, 0, 0, 255];
    let mut run = 0;

    let chunks_len = size - QOI_PADDING.len();
    let mut px_pos = 0;
    while px_pos < px_len {
        if run > 0 {
            run -= 1;
        } else if p < chunks_len {
            // At most 5 bytes are read from p, and p < size - 8.
            let b1 = bytes[p];
            p += 1;

            if b1 == QOI_OP_RGB {
                px[..3].copy_from_slice(&bytes[p..p + 3]);
                p += 3;
            } else if b1 == QOI_OP_RGBA {
                px.copy_from_slice(&bytes[p..p + 4]);
                p += 4;
            } else if b1 & QOI_MASK_2 == QOI_OP_INDEX {
                px = index[usize::from(b1)];
            } else if b1 & QOI_MASK_2 == QOI_OP_DIFF {
                px[0] = px[0].wrapping_add(((b1 >> 4) & 0x03).wrapping_sub(2));
                px[1] = px[1].wrapping_add(((b1 >> 2) & 0x03).wrapping_sub(2));
                px[2] = px[2].wrapping_add((b1 & 0x03).wrapping_sub(2));
            } else if b1 & QOI_MASK_2 == QOI_OP_LUMA {
                let b2 = i32::from(bytes[p]);
                p += 1;
                let vg = i32::from(b1 & 0x3f) - 32;
                px[0] = px[0].wrapping_add((vg - 8 + ((b2 >> 4) & 0x0f)) as u8);
                px[1] = px[1].wrapping_add(vg as u8);
                px[2] = px[2].wrapping_add((vg - 8 + (b2 & 0x0f)) as u8);
            } else if b1 & QOI_MASK_2 == QOI_OP_RUN {
                run = b1 & 0x3f;
            }

            index[qoi_color_hash(px)] = px;
        }

        pixels[px_pos] = px[0];
        pixels[px_pos + 1] = px[1];
        pixels[px_pos + 2] = px[2];
        if channels == 4 {
            pixels[px_pos + 3] = px[3];
        }
        px_pos += channels;
    }

    Some(pixels)
}

// ---------------------------------------------------------------------------
// libgd's glue (gd_qoi.c).

const GD_QOI_ALLOC_STEP: usize = 8192;

fn alpha7_bit_to8_bit(alpha7_bit: i32) -> u8 {
    if alpha7_bit == GD_ALPHA_TRANSPARENT {
        0
    } else {
        (255 - ((alpha7_bit << 1) + (alpha7_bit >> 6))) as u8
    }
}

fn alpha8_bit_to7_bit(alpha8_bit: u8) -> i32 {
    GD_ALPHA_MAX - i32::from(alpha8_bit >> 1)
}

/// gdQoiReadCtxToMemory: the rest of the context, read in 8 KiB steps.
fn gd_qoi_read_ctx_to_memory(infile: &mut dyn GdIoCtx) -> Option<Vec<u8>> {
    let mut data: Vec<u8> = Vec::new();
    loop {
        if data.len() > i32::MAX as usize - GD_QOI_ALLOC_STEP {
            return None;
        }
        let logical = data.len();
        // gdRealloc
        if !gd_alloc_fits(logical + GD_QOI_ALLOC_STEP) {
            return None;
        }
        data.resize(logical + GD_QOI_ALLOC_STEP, 0);
        let n = gd_get_buf(&mut data[logical..], infile);
        if n <= 0 {
            data.truncate(logical);
            break;
        }
        data.truncate(logical + usize::try_from(n).unwrap_or(0).min(GD_QOI_ALLOC_STEP));
    }
    Some(data)
}

/// gdImageCreateFromQoiBytes
fn gd_image_create_from_qoi_bytes(data: &[u8]) -> Option<Box<GdImage>> {
    if data.is_empty() {
        return None;
    }

    let mut desc = QoiDesc::default();
    let pixels = gd_qoi_decode(data, &mut desc, 4)?;

    if desc.width == 0
        || desc.height == 0
        || desc.width > i32::MAX as u32
        || desc.height > i32::MAX as u32
    {
        return None;
    }

    let mut im = gd_image_create_true_color(desc.width as i32, desc.height as i32)?;
    im.save_alpha_flag = 1;
    im.alpha_blending_flag = 0;

    let w = desc.width as usize;
    for (row, src) in im.tpixels.iter_mut().zip(pixels.chunks_exact(w * 4)) {
        for (dst, p) in row.iter_mut().zip(src.as_chunks::<4>().0) {
            *dst = gd_true_color_alpha(
                i32::from(p[0]),
                i32::from(p[1]),
                i32::from(p[2]),
                alpha8_bit_to7_bit(p[3]),
            );
        }
    }
    Some(im)
}

/// gdImageToQoiPixels: the image as RGBA bytes.
fn gd_image_to_qoi_pixels(im: &GdImage) -> Option<Vec<u8>> {
    if im.sx <= 0 || im.sy <= 0 {
        return None;
    }
    if overflow2(im.sx, im.sy) || overflow2(im.sx * im.sy, 4) {
        return None;
    }

    let (w, h) = (im.sx as usize, im.sy as usize);
    let mut pixels = Vec::with_capacity(w * h * 4);
    if im.true_color != 0 {
        for row in im.tpixels.iter().take(h) {
            for &c in row.iter().take(w) {
                pixels.extend_from_slice(&[
                    gd_true_color_get_red(c) as u8,
                    gd_true_color_get_green(c) as u8,
                    gd_true_color_get_blue(c) as u8,
                    alpha7_bit_to8_bit(gd_true_color_get_alpha(c)),
                ]);
            }
        }
    } else {
        for row in im.pixels.iter().take(h) {
            for &c in row.iter().take(w) {
                let c = usize::from(c);
                pixels.extend_from_slice(&[
                    im.red[c] as u8,
                    im.green[c] as u8,
                    im.blue[c] as u8,
                    alpha7_bit_to8_bit(im.alpha[c]),
                ]);
            }
        }
    }
    Some(pixels)
}

fn gd_qoi_normalize_colorspace(colorspace: i32) -> u8 {
    if colorspace == GD_QOI_LINEAR {
        QOI_LINEAR
    } else {
        QOI_SRGB
    }
}

/// _gdImageQoiCtx: 1 on success, 0 on failure.
fn gd_image_qoi_ctx_inner(im: &GdImage, outfile: &mut dyn GdIoCtx, colorspace: i32) -> i32 {
    let Some(pixels) = gd_image_to_qoi_pixels(im) else {
        return 0;
    };
    let desc = QoiDesc {
        width: im.sx as u32,
        height: im.sy as u32,
        channels: 4,
        colorspace: gd_qoi_normalize_colorspace(colorspace),
    };
    let Some(encoded) = gd_qoi_encode(&pixels, &desc) else {
        return 0;
    };
    let Ok(encoded_size) = i32::try_from(encoded.len()) else {
        return 0;
    };
    if encoded_size <= 0 {
        return 0;
    }
    if gd_put_buf(&encoded, outfile) == encoded_size {
        1
    } else {
        gd_error("gd-qoi write error\n");
        0
    }
}

/// gdImageCreateFromQoi
pub(crate) fn gd_image_create_from_qoi<F: Read + Write + Seek>(in_file: F) -> Option<Box<GdImage>> {
    let mut input = gd_new_file_ctx(in_file);
    gd_image_create_from_qoi_ctx(&mut input)
}

/// gdImageCreateFromQoiPtr
pub(crate) fn gd_image_create_from_qoi_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    gd_image_create_from_qoi_bytes(data)
}

/// gdImageCreateFromQoiCtx
pub(crate) fn gd_image_create_from_qoi_ctx(infile: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    let data = gd_qoi_read_ctx_to_memory(infile)?;
    gd_image_create_from_qoi_bytes(&data)
}

/// gdImageCreateFromQoiSource
pub(crate) fn gd_image_create_from_qoi_source<'a>(
    in_source: &'a mut GdSource<'a>,
) -> Option<Box<GdImage>> {
    let mut input = gd_new_ss_ctx(Some(in_source), None);
    gd_image_create_from_qoi_ctx(&mut input)
}

/// gdImageQoiEx
pub(crate) fn gd_image_qoi_ex<F: Read + Write + Seek>(im: &GdImage, out_file: F, colorspace: i32) {
    let mut out = gd_new_file_ctx(out_file);
    gd_image_qoi_ctx_ex(im, &mut out, colorspace);
}

/// gdImageQoi
pub(crate) fn gd_image_qoi<F: Read + Write + Seek>(im: &GdImage, out_file: F) {
    gd_image_qoi_ex(im, out_file, GD_QOI_SRGB);
}

/// gdImageQoiPtr
pub(crate) fn gd_image_qoi_ptr(im: &GdImage) -> Option<Vec<u8>> {
    gd_image_qoi_ptr_ex(im, GD_QOI_SRGB)
}

/// gdImageQoiPtrEx
pub(crate) fn gd_image_qoi_ptr_ex(im: &GdImage, colorspace: i32) -> Option<Vec<u8>> {
    let mut out = gd_new_dynamic_ctx(2048, None);
    if gd_image_qoi_ctx_inner(im, &mut out, colorspace) != 0 {
        Some(gd_dp_extract_data(&mut out))
    } else {
        None
    }
}

/// gdImageQoiCtx
pub(crate) fn gd_image_qoi_ctx(im: &GdImage, outfile: &mut dyn GdIoCtx) {
    gd_image_qoi_ctx_ex(im, outfile, GD_QOI_SRGB);
}

/// gdImageQoiCtxEx
pub(crate) fn gd_image_qoi_ctx_ex(im: &GdImage, outfile: &mut dyn GdIoCtx, colorspace: i32) {
    gd_image_qoi_ctx_inner(im, outfile, colorspace);
}

/// gdImageQoiToSink
pub(crate) fn gd_image_qoi_to_sink<'a>(im: &GdImage, out_sink: &'a mut GdSink<'a>) {
    let mut out = gd_new_ss_ctx(None, Some(out_sink));
    gd_image_qoi_ctx(im, &mut out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_conversions() {
        assert_eq!(alpha7_bit_to8_bit(127), 0);
        assert_eq!(alpha7_bit_to8_bit(0), 255);
        assert_eq!(alpha7_bit_to8_bit(64), 126);
        assert_eq!(alpha8_bit_to7_bit(255), 0);
        assert_eq!(alpha8_bit_to7_bit(0), 127);
    }

    #[test]
    fn encode_known_bytes() {
        // Two pixels equal to the start pixel (a run), then one too far from
        // it for DIFF or LUMA (RGB), then one 1 below it in red: r - 1 wraps
        // to 255, a DIFF of -1.
        let data = [0, 0, 0, 255, 0, 0, 0, 255, 100, 0, 0, 255, 99, 0, 0, 255];
        let desc = QoiDesc {
            width: 4,
            height: 1,
            channels: 4,
            colorspace: QOI_SRGB,
        };
        let enc = gd_qoi_encode(&data, &desc).unwrap_or_default();
        let mut want = b"qoif".to_vec();
        want.extend_from_slice(&[0, 0, 0, 4, 0, 0, 0, 1, 4, 0]);
        want.push(QOI_OP_RUN | 1);
        want.extend_from_slice(&[QOI_OP_RGB, 100, 0, 0]);
        want.push(QOI_OP_DIFF | 1 << 4 | 2 << 2 | 2);
        want.extend_from_slice(&QOI_PADDING);
        assert_eq!(enc, want);
    }

    #[test]
    fn round_trip() {
        let mut data = Vec::new();
        for i in 0..64u32 {
            data.extend_from_slice(&[
                (i * 3) as u8,
                (i * 5 + 1) as u8,
                (i * 7) as u8,
                if i % 5 == 0 { 128 } else { 255 },
            ]);
        }
        let head = data[..16].to_vec();
        data.extend_from_slice(&head);
        let desc = QoiDesc {
            width: 17,
            height: 4,
            channels: 4,
            colorspace: QOI_LINEAR,
        };
        let enc = gd_qoi_encode(&data, &desc).unwrap_or_default();
        let mut got = QoiDesc::default();
        let dec = gd_qoi_decode(&enc, &mut got, 0).unwrap_or_default();
        assert_eq!(got, desc);
        assert_eq!(dec, data);
        assert!(gd_qoi_decode(&enc[..10], &mut got, 4).is_none());
    }
}
