// gd_gd2.c
//
// Implements the I/O and support for the GD2 format.
//
// Changing the definition of GD2_DBG (below) will cause copious messages
// to be displayed while it processes requests.
//
// Designed, Written & Copyright 1999, Philip Warner.
//
// Derived from php-src ext/gd/libgd/gd_gd2.c, and zlib's compress.c and
// uncompr.c for the two one-shot calls it makes (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! GD2 IO: read and write GD2 images.
//!
//! The GD2 format is libgd's own, obsolete, chunked format. All numbers are
//! big-endian. File header: "gd2\0", version word, width, height, chunk
//! size, format, x and y chunk counts (words). Compressed formats then hold
//! one (offset, size) dword pair per chunk; then the color header (as in
//! .gd); then the chunks, chunk-row-major, each `chunk_size` square, 1 byte
//! (palette) or 4 bytes ARGB (truecolor) per pixel, zlib-compressed in
//! formats 2 and 4.

use std::io::{Read, Seek, Write};

use php_zlib::zlib::ZStream;

use super::gd::{gd_error, gd_error_ex, gd_image_create, gd_image_create_true_color};
use super::gd_gd::{gd_get_colors, gd_put_colors};
use super::gd_h::{
    gd_true_color_get_alpha, gd_true_color_get_blue, gd_true_color_get_green,
    gd_true_color_get_red, GdImage,
};
use super::gd_io::{
    gd_get_buf, gd_get_byte, gd_get_c, gd_get_int, gd_get_word, gd_put_buf, gd_put_c, gd_put_int,
    gd_put_word, gd_seek, gd_tell,
};
use super::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx, gd_new_dynamic_ctx_ex};
use super::gd_io_file::gd_new_file_ctx;
use super::gd_io_h::{GdIoCtx, EOF};
use super::gd_security::overflow2;
use super::gdhelpers::{gd_alloc_fits, gd_calloc};

/// gd.h's GD2 constants.
const GD2_CHUNKSIZE: i32 = 128;
const GD2_CHUNKSIZE_MIN: i32 = 64;
const GD2_CHUNKSIZE_MAX: i32 = 4096;
const GD2_VERS: i32 = 2;
const GD2_ID: &[u8; 4] = b"gd2\0";
const GD2_FMT_RAW: i32 = 1;
const GD2_FMT_COMPRESSED: i32 = 2;

// 2.11: not part of the API, as the save routine can figure it out
// from im->trueColor, and the load routine doesn't need to tell
// the end user the saved format. NOTE: adding 2 is assumed
// to result in the correct format value for truecolor!
const GD2_FMT_TRUECOLOR_RAW: i32 = 3;
const GD2_FMT_TRUECOLOR_COMPRESSED: i32 = 4;

/// The `E_WARNING` this file passes to `gd_error_ex` is PHP's (1 << 1), which
/// as a syslog priority is `LOG_CRIT`, so PHP's error method reports it as
/// `E_ERROR`.
const E_WARNING: i32 = 1 << 1;

/// `sizeof(t_chunk_info)`
const CHUNK_INFO_SIZE: i32 = 8;

fn gd2_compressed(fmt: i32) -> bool {
    fmt == GD2_FMT_COMPRESSED || fmt == GD2_FMT_TRUECOLOR_COMPRESSED
}

fn gd2_truecolor(fmt: i32) -> bool {
    fmt == GD2_FMT_TRUECOLOR_RAW || fmt == GD2_FMT_TRUECOLOR_COMPRESSED
}

/// `t_chunk_info`
#[derive(Debug, Clone, Copy, Default)]
struct ChunkInfo {
    offset: i32,
    size: i32,
}

/// The extra info in the gd2 header.
#[derive(Debug, Default)]
struct Gd2Header {
    sx: i32,
    sy: i32,
    cs: i32,
    vers: i32,
    fmt: i32,
    ncx: i32,
    ncy: i32,
    chunk_idx: Vec<ChunkInfo>,
}

/// zlib's `errno`-reading messages: the thread's last OS error code, as C's
/// `errno` reads it.
fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// zlib `compress()` (`compress2` at `Z_DEFAULT_COMPRESSION`): deflates `source`
/// into `dest`; the zlib status and the compressed length.
fn zlib_compress(dest: &mut [u8], source: &[u8]) -> (i32, usize) {
    const Z_OK: i32 = 0;
    const Z_STREAM_END: i32 = 1;
    const Z_BUF_ERROR: i32 = -5;
    const Z_FINISH: i32 = 4;
    let Ok(mut strm) = ZStream::deflate_init(-1, 15, 8, 0) else {
        return (-4, 0);
    };
    let (mut ip, mut op) = (0, 0);
    let status = loop {
        let step = strm.deflate(&source[ip..], &mut dest[op..], Z_FINISH);
        ip += step.consumed;
        op += step.produced;
        if step.status != Z_OK {
            break step.status;
        }
        if step.consumed == 0 && step.produced == 0 {
            // No progress possible (no room left): zlib reports Z_BUF_ERROR.
            break Z_BUF_ERROR;
        }
    };
    strm.end();
    (if status == Z_STREAM_END { Z_OK } else { status }, op)
}

/// zlib `uncompress()`: inflates `source` into `dest`; true for `Z_OK`.
fn zlib_uncompress(dest: &mut [u8], source: &[u8]) -> bool {
    const Z_OK: i32 = 0;
    const Z_STREAM_END: i32 = 1;
    const Z_NO_FLUSH: i32 = 0;
    let Ok(mut strm) = ZStream::inflate_init(15) else {
        return false;
    };
    let (mut ip, mut op) = (0, 0);
    let status = loop {
        let step = strm.inflate(&source[ip..], &mut dest[op..], Z_NO_FLUSH);
        ip += step.consumed;
        op += step.produced;
        if step.status != Z_OK {
            break step.status;
        }
        if step.consumed == 0 && step.produced == 0 {
            // No progress possible: zlib's next call reports Z_BUF_ERROR.
            break -5;
        }
    };
    strm.end();
    status == Z_STREAM_END
}

/// _gd2GetHeader: reads the extra info in the gd2 header.
fn gd2_get_header(input: &mut dyn GdIoCtx) -> Option<Gd2Header> {
    let mut id = [0u8; 4];
    for b in &mut id {
        let ch = gd_get_c(input);
        if ch == EOF {
            return None;
        }
        *b = ch as u8;
    }
    // Equiv. of 'magick': strcmp(id, "gd2") over the NUL-terminated id.
    if &id != GD2_ID {
        return None;
    }

    let mut h = Gd2Header {
        // Version
        vers: gd_get_word(input)?,
        ..Gd2Header::default()
    };
    if h.vers != 1 && h.vers != 2 {
        return None;
    }

    // Image Size
    h.sx = gd_get_word(input)?;
    h.sy = gd_get_word(input)?;

    // Chunk Size (pixels, not bytes!)
    h.cs = gd_get_word(input)?;
    if h.cs < GD2_CHUNKSIZE_MIN || h.cs > GD2_CHUNKSIZE_MAX {
        return None;
    }

    // Data Format
    h.fmt = gd_get_word(input)?;
    if h.fmt != GD2_FMT_RAW
        && h.fmt != GD2_FMT_COMPRESSED
        && h.fmt != GD2_FMT_TRUECOLOR_RAW
        && h.fmt != GD2_FMT_TRUECOLOR_COMPRESSED
    {
        return None;
    }

    // # of chunks wide, high
    h.ncx = gd_get_word(input)?;
    h.ncy = gd_get_word(input)?;

    if gd2_compressed(h.fmt) {
        if overflow2(h.ncx, h.ncy) {
            return None;
        }
        let nc = h.ncx * h.ncy;
        if overflow2(CHUNK_INFO_SIZE, nc) {
            return None;
        }
        let sidx = CHUNK_INFO_SIZE * nc;
        if sidx <= 0 {
            return None;
        }

        // gdCalloc(sidx, 1)
        if !gd_alloc_fits(usize::try_from(sidx).ok()?) {
            return None;
        }
        let mut cidx = Vec::with_capacity(usize::try_from(nc).ok()?);
        for _ in 0..nc {
            let offset = gd_get_int(input)?;
            let size = gd_get_int(input)?;
            if offset < 0 || size < 0 || size == i32::MAX {
                return None;
            }
            cidx.push(ChunkInfo { offset, size });
        }
        h.chunk_idx = cidx;
    }
    Some(h)
}

/// _gd2CreateFromFile
fn gd2_create_from_file(input: &mut dyn GdIoCtx) -> Option<(Box<GdImage>, Gd2Header)> {
    let h = gd2_get_header(input)?;
    let mut im = if gd2_truecolor(h.fmt) {
        gd_image_create_true_color(h.sx, h.sy)
    } else {
        gd_image_create(h.sx, h.sy)
    }?;
    if !gd_get_colors(input, &mut im, h.vers == 2) {
        return None;
    }
    Some((im, h))
}

/// _gd2ReadChunk: positions at `offset`, reads `comp_size` bytes into
/// `comp_buf` and inflates them into `chunk_buf`.
fn gd2_read_chunk(
    offset: i32,
    comp_buf: &mut [u8],
    comp_size: i32,
    chunk_buf: &mut [u8],
    input: &mut dyn GdIoCtx,
) -> bool {
    if gd_tell(input) != i64::from(offset) {
        gd_seek(input, offset);
    }

    // Read and uncompress an entire chunk.
    let Ok(n) = usize::try_from(comp_size) else {
        return false;
    };
    let Some(buf) = comp_buf.get_mut(..n) else {
        return false;
    };
    if gd_get_buf(buf, input) != comp_size {
        return false;
    }
    zlib_uncompress(chunk_buf, buf)
}

/// gdImageCreateFromGd2
pub(crate) fn gd_image_create_from_gd2<F: Read + Write + Seek>(in_file: F) -> Option<Box<GdImage>> {
    let mut input = gd_new_file_ctx(in_file);
    gd_image_create_from_gd2_ctx(&mut input)
}

/// gdImageCreateFromGd2Ptr
pub(crate) fn gd_image_create_from_gd2_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    let size = i32::try_from(data.len()).ok()?;
    let mut input = gd_new_dynamic_ctx_ex(size, Some(data.to_vec()), false);
    gd_image_create_from_gd2_ctx(&mut input)
}

/// gdImageCreateFromGd2Ctx
pub(crate) fn gd_image_create_from_gd2_ctx(input: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    // Get the header
    let (mut im, h) = gd2_create_from_file(input)?;
    let (ncx, ncy, cs, fmt) = (h.ncx, h.ncy, h.cs, h.fmt);

    let bytes_per_pixel: i32 = if im.true_color != 0 { 4 } else { 1 };
    if overflow2(ncx, ncy) {
        return None;
    }
    if overflow2(ncy, cs) || overflow2(ncx, cs) || overflow2(bytes_per_pixel, cs) {
        return None;
    }

    let mut chunk_buf: Vec<u8> = Vec::new();
    let mut comp_buf: Vec<u8> = Vec::new();
    if gd2_compressed(fmt) {
        // Find the maximum compressed chunk size.
        let comp_max = h.chunk_idx.iter().map(|c| c.size).fold(0, i32::max) + 1;
        // Allocate buffers
        let chunk_max = cs * bytes_per_pixel * cs;
        chunk_buf = gd_calloc::<u8>(usize::try_from(chunk_max).ok()?)?;
        comp_buf = gd_calloc::<u8>(usize::try_from(comp_max).ok()?)?;
    }

    // Read the data...
    let mut chunk_num = 0usize;
    for cy in 0..ncy {
        for cx in 0..ncx {
            let ylo = cy * cs;
            let yhi = (ylo + cs).min(im.sy);

            let mut chunk_pos = 0usize;
            if gd2_compressed(fmt) {
                let info = *h.chunk_idx.get(chunk_num)?;
                if !gd2_read_chunk(info.offset, &mut comp_buf, info.size, &mut chunk_buf, input) {
                    return None;
                }
            }

            for y in ylo..yhi {
                let xlo = cx * cs;
                let xhi = (xlo + cs).min(im.sx);
                let yu = y as usize;

                if gd2_compressed(fmt) {
                    for x in xlo..xhi {
                        let xu = x as usize;
                        if im.true_color != 0 {
                            // 2.0.1: work around a gcc bug by being verbose. TBB
                            let bytes = chunk_buf.get(chunk_pos..chunk_pos + 4)?;
                            chunk_pos += 4;
                            im.tpixels[yu][xu] =
                                u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as i32;
                        } else {
                            im.pixels[yu][xu] = *chunk_buf.get(chunk_pos)?;
                            chunk_pos += 1;
                        }
                    }
                } else {
                    for x in xlo..xhi {
                        let xu = x as usize;
                        if im.true_color != 0 {
                            let Some(v) = gd_get_int(input) else {
                                gd_error("gd2: EOF while reading\n");
                                return None;
                            };
                            im.tpixels[yu][xu] = v;
                        } else {
                            let Some(ch) = gd_get_byte(input) else {
                                gd_error("gd2: EOF while reading\n");
                                return None;
                            };
                            im.pixels[yu][xu] = ch as u8;
                        }
                    }
                }
            }
            chunk_num += 1;
        }
    }
    Some(im)
}

/// gdImageCreateFromGd2Part
pub(crate) fn gd_image_create_from_gd2_part<F: Read + Write + Seek>(
    in_file: F,
    srcx: i32,
    srcy: i32,
    w: i32,
    h: i32,
) -> Option<Box<GdImage>> {
    let mut input = gd_new_file_ctx(in_file);
    gd_image_create_from_gd2_part_ctx(&mut input, srcx, srcy, w, h)
}

/// gdImageCreateFromGd2PartPtr
pub(crate) fn gd_image_create_from_gd2_part_ptr(
    data: &[u8],
    srcx: i32,
    srcy: i32,
    w: i32,
    h: i32,
) -> Option<Box<GdImage>> {
    let size = i32::try_from(data.len()).ok()?;
    let mut input = gd_new_dynamic_ctx_ex(size, Some(data.to_vec()), false);
    gd_image_create_from_gd2_part_ctx(&mut input, srcx, srcy, w, h)
}

/// gdImageCreateFromGd2PartCtx
#[allow(clippy::too_many_lines)]
pub(crate) fn gd_image_create_from_gd2_part_ctx(
    input: &mut dyn GdIoCtx,
    srcx: i32,
    srcy: i32,
    w: i32,
    h: i32,
) -> Option<Box<GdImage>> {
    if w < 1 || h < 1 {
        return None;
    }

    // The next few lines are basically copied from gd2CreateFromFile
    // we change the file size, so don't want to use the code directly.
    // but we do need to know the file size.
    let hdr = gd2_get_header(input)?;
    let (fsx, fsy, cs, fmt, ncx, ncy) = (hdr.sx, hdr.sy, hdr.cs, hdr.fmt, hdr.ncx, hdr.ncy);

    // This is the difference - make a file based on size of chunks.
    let mut im = if gd2_truecolor(fmt) {
        gd_image_create_true_color(w, h)
    } else {
        gd_image_create(w, h)
    }?;

    if !gd_get_colors(input, &mut im, hdr.vers == 2) {
        return None;
    }

    // Process the header info
    let mut chunk_buf: Vec<u8> = Vec::new();
    let mut comp_buf: Vec<u8> = Vec::new();
    if gd2_compressed(fmt) {
        // Find the maximum compressed chunk size.
        let comp_max = hdr.chunk_idx.iter().map(|c| c.size).fold(0, i32::max) + 1;
        let chunk_max = if im.true_color != 0 {
            cs * cs * 4
        } else {
            cs * cs
        };
        if chunk_max <= 0 {
            return None;
        }
        chunk_buf = gd_calloc::<u8>(usize::try_from(chunk_max).ok()?)?;
        comp_buf = gd_calloc::<u8>(usize::try_from(comp_max).ok()?)?;
    }

    // Work out start/end chunks
    let scx = (srcx / cs).max(0);
    let scy = (srcy / cs).max(0);
    let ecx = (srcx.wrapping_add(w) / cs).min(ncx - 1);
    let ecy = (srcy.wrapping_add(h) / cs).min(ncy - 1);

    // Remember file position of image data.
    let dstart = gd_tell(input) as i32;

    let x_end = srcx.wrapping_add(w);
    let y_end = srcy.wrapping_add(h);

    // Loop through the chunks.
    for cy in scy..=ecy {
        let ylo = cy.wrapping_mul(cs);
        let yhi = ylo.wrapping_add(cs).min(fsy);

        for cx in scx..=ecx {
            let xlo = cx.wrapping_mul(cs);
            let xhi = xlo.wrapping_add(cs).min(fsx);

            let mut chunk_pos = 0usize;
            if gd2_compressed(fmt) {
                let chunk_num = cx.wrapping_add(cy.wrapping_mul(ncx));
                let info = *hdr.chunk_idx.get(usize::try_from(chunk_num).ok()?)?;
                if !gd2_read_chunk(info.offset, &mut comp_buf, info.size, &mut chunk_buf, input) {
                    gd_error("Error reading comproessed chunk");
                    return None;
                }
            } else {
                let rows = yhi.wrapping_sub(ylo);
                let dpos = if im.true_color != 0 {
                    cy.wrapping_mul(cs.wrapping_mul(fsx))
                        .wrapping_mul(4)
                        .wrapping_add(cx.wrapping_mul(cs).wrapping_mul(rows).wrapping_mul(4))
                        .wrapping_add(dstart)
                } else {
                    cy.wrapping_mul(cs.wrapping_mul(fsx))
                        .wrapping_add(cx.wrapping_mul(cs).wrapping_mul(rows))
                        .wrapping_add(dstart)
                };
                // gd 2.0.11: gdSeek returns TRUE on success, not 0.
                if gd_seek(input, dpos) == 0 {
                    gd_error_ex(E_WARNING, &format!("Error from seek: {}", errno()));
                    return None;
                }
            }

            for y in ylo..yhi {
                for x in xlo..xhi {
                    // 2.0.12: unsigned is correct; fixes problems with color munging.
                    let ch: u32 = if gd2_compressed(fmt) {
                        if im.true_color != 0 {
                            let bytes = chunk_buf.get(chunk_pos..chunk_pos + 4)?;
                            chunk_pos += 4;
                            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
                        } else {
                            let b = *chunk_buf.get(chunk_pos)?;
                            chunk_pos += 1;
                            u32::from(b)
                        }
                    } else if im.true_color != 0 {
                        gd_get_int(input).map_or(0, |v| v as u32)
                    } else {
                        let c = gd_get_c(input);
                        if c == EOF {
                            0
                        } else {
                            c as u32
                        }
                    };

                    // Only use a point that is in the image.
                    if x >= srcx
                        && x < x_end
                        && x < fsx
                        && x >= 0
                        && y >= srcy
                        && y < y_end
                        && y < fsy
                        && y >= 0
                    {
                        let dy = y.wrapping_sub(srcy) as usize;
                        let dx = x.wrapping_sub(srcx) as usize;
                        if im.true_color != 0 {
                            im.tpixels[dy][dx] = ch as i32;
                        } else {
                            im.pixels[dy][dx] = ch as u8;
                        }
                    }
                }
            }
        }
    }
    Some(im)
}

/// _gd2PutHeader
fn gd2_put_header(im: &GdImage, out: &mut dyn GdIoCtx, cs: i32, fmt: i32, cx: i32, cy: i32) {
    // Send the gd2 id, to verify file format.
    for &b in &GD2_ID[..4] {
        gd_put_c(b, out);
    }
    // We put the version info first, so future versions can easily change header info.
    gd_put_word(GD2_VERS, out);
    gd_put_word(im.sx, out);
    gd_put_word(im.sy, out);
    gd_put_word(cs, out);
    gd_put_word(fmt, out);
    gd_put_word(cx, out);
    gd_put_word(cy, out);
}

/// _gdImageGd2: returns 0 on success, 1 on failure.
fn gd_image_gd2_ctx(im: &GdImage, out: &mut dyn GdIoCtx, cs: i32, fmt: i32) -> i32 {
    let bytes_per_pixel: i32 = if im.true_color != 0 { 4 } else { 1 };

    // Force fmt to a valid value since we don't return anything.
    let mut fmt = if fmt != GD2_FMT_RAW && fmt != GD2_FMT_COMPRESSED {
        GD2_FMT_COMPRESSED
    } else {
        fmt
    };
    if im.true_color != 0 {
        fmt += 2;
    }
    // Make sure chunk size is valid. These are arbitrary values; 64 because it seems
    // a little silly to expect performance improvements on a 64x64 bit scale, and
    // 4096 because we buffer one chunk, and a 16MB buffer seems a little large - it may be
    // OK for one user, but for another to read it, they require the buffer.
    let cs = if cs == 0 {
        GD2_CHUNKSIZE
    } else {
        cs.clamp(GD2_CHUNKSIZE_MIN, GD2_CHUNKSIZE_MAX)
    };

    // Work out number of chunks.
    let ncx = (im.sx + cs - 1) / cs;
    let ncy = (im.sy + cs - 1) / cs;

    // Write the standard header.
    gd2_put_header(im, out, cs, fmt, ncx, ncy);

    let mut chunk_data: Vec<u8> = Vec::new();
    let mut comp_data: Vec<u8> = Vec::new();
    let mut chunk_idx: Vec<ChunkInfo> = Vec::new();
    let mut idx_pos = 0i32;
    if gd2_compressed(fmt) {
        // Work out size of buffer for compressed data, If CHUNKSIZE is large,
        // then these will be large!
        // The zlib notes say output buffer size should be (input size) * 1.01 * 12
        // - we'll use 1.02 to be paranoid.
        let raw = cs * bytes_per_pixel * cs;
        let comp_max = (raw as f32 * 1.02f32) as i32 + 12;
        chunk_data = vec![0; usize::try_from(raw).unwrap_or(0)];
        comp_data = vec![0; usize::try_from(comp_max).unwrap_or(0)];

        // Save the file position of chunk index, and allocate enough space for
        // each chunk_info block .
        idx_pos = gd_tell(out) as i32;
        let idx_size = ncx.wrapping_mul(ncy).wrapping_mul(CHUNK_INFO_SIZE);
        gd_seek(out, idx_pos.wrapping_add(idx_size));

        chunk_idx = Vec::with_capacity(usize::try_from(ncx.wrapping_mul(ncy)).unwrap_or(0));
    }

    gd_put_colors(im, out);

    for cy in 0..ncy {
        for cx in 0..ncx {
            let ylo = cy * cs;
            let yhi = (ylo + cs).min(im.sy);

            let mut chunk_len = 0usize;
            for y in ylo..yhi {
                let xlo = cx * cs;
                let xhi = (xlo + cs).min(im.sx);
                let yu = y as usize;

                if gd2_compressed(fmt) {
                    for x in xlo..xhi {
                        let xu = x as usize;
                        if im.true_color != 0 {
                            let p = im.tpixels[yu][xu];
                            chunk_data[chunk_len] = gd_true_color_get_alpha(p) as u8;
                            chunk_data[chunk_len + 1] = gd_true_color_get_red(p) as u8;
                            chunk_data[chunk_len + 2] = gd_true_color_get_green(p) as u8;
                            chunk_data[chunk_len + 3] = gd_true_color_get_blue(p) as u8;
                            chunk_len += 4;
                        } else {
                            chunk_data[chunk_len] = im.pixels[yu][xu];
                            chunk_len += 1;
                        }
                    }
                } else {
                    for x in xlo..xhi {
                        let xu = x as usize;
                        if im.true_color != 0 {
                            gd_put_int(im.tpixels[yu][xu], out);
                        } else {
                            gd_put_c(im.pixels[yu][xu], out);
                        }
                    }
                }
            }
            if gd2_compressed(fmt) {
                let (status, comp_len) = zlib_compress(&mut comp_data, &chunk_data[..chunk_len]);
                if status == 0 {
                    let comp_len_i = i32::try_from(comp_len).unwrap_or(i32::MAX);
                    chunk_idx.push(ChunkInfo {
                        offset: gd_tell(out) as i32,
                        size: comp_len_i,
                    });
                    if gd_put_buf(&comp_data[..comp_len], out) <= 0 {
                        // Any alternate suggestions for handling this?
                        gd_error_ex(E_WARNING, &format!("Error {} on write", errno()));
                    }
                } else {
                    gd_error("Error from compressing");
                }
            }
        }
    }
    if gd2_compressed(fmt) {
        // Save the position, write the index, restore position (paranoia).
        let pos_save = gd_tell(out) as i32;
        gd_seek(out, idx_pos);
        for c in &chunk_idx {
            gd_put_int(c.offset, out);
            gd_put_int(c.size, out);
        }
        gd_seek(out, pos_save);
    }
    0
}

/// gdImageGd2
pub(crate) fn gd_image_gd2<F: Read + Write + Seek>(im: &GdImage, out_file: F, cs: i32, fmt: i32) {
    let mut out = gd_new_file_ctx(out_file);
    gd_image_gd2_ctx(im, &mut out, cs, fmt);
}

/// _gdImageGd2 through any (seekable) context.
pub(crate) fn gd_image_gd2_to_ctx(im: &GdImage, out: &mut dyn GdIoCtx, cs: i32, fmt: i32) -> i32 {
    gd_image_gd2_ctx(im, out, cs, fmt)
}

/// gdImageGd2Ptr
pub(crate) fn gd_image_gd2_ptr(im: &GdImage, cs: i32, fmt: i32) -> Option<Vec<u8>> {
    let mut out = gd_new_dynamic_ctx(2048, None);
    if gd_image_gd2_ctx(im, &mut out, cs, fmt) != 0 {
        return None;
    }
    Some(gd_dp_extract_data(&mut out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compress_round_trip() {
        let src: Vec<u8> = (0..5000u32).map(|i| (i % 7) as u8).collect();
        let mut comp = vec![0u8; (src.len() as f32 * 1.02f32) as usize + 12];
        let (status, n) = zlib_compress(&mut comp, &src);
        assert_eq!(status, 0);
        // zlib header for the default level and a 32K window.
        assert_eq!(&comp[..2], &[0x78, 0x9c]);
        let mut back = vec![0u8; src.len()];
        assert!(zlib_uncompress(&mut back, &comp[..n]));
        assert_eq!(back, src);
        // Truncated input fails.
        assert!(!zlib_uncompress(&mut back, &comp[..n - 3]));
    }

    #[test]
    fn format_predicates() {
        assert!(gd2_compressed(2) && gd2_compressed(4));
        assert!(!gd2_compressed(1) && !gd2_compressed(3));
        assert!(gd2_truecolor(3) && gd2_truecolor(4) && !gd2_truecolor(2));
    }
}
