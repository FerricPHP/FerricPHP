// gd_png.c                 Copyright 1999 Greg Roelofs and Thomas Boutell
// Derived from php-src ext/gd/libgd/gd_png.c (the libgd copy PHP bundles), with DPM2DPI and
// DPI2DPM from ext/gd/libgd/gdhelpers.h.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! PNG IO: `gdImageCreateFromPng*` and `gdImagePng*` over libpng (see `ffi_png.rs` for how
//! libpng's `longjmp` error handling is done without `setjmp`).
//!
//! The PNG metadata functions (`*WithMetadata`, `gdImageMetadataInjectPng`,
//! `gdImagePngPtrWithOptions`) are not ported: PHP's ext/gd never passes metadata, so
//! `gdImagePngCtxWithOptions` always takes its `options->metadata == NULL` branch.
//
// C's integer conversions (int to png_byte, png_uint_32 to int, ...) are kept as `as` casts.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_lossless
)]

use super::ffi_png::{
    sig_cmp, PngColor, PngColor16, PngCreateError, PngError, PngIhdr, PngRead, PngWrite,
    PNG_COLOR_TYPE_GRAY, PNG_COLOR_TYPE_GRAY_ALPHA, PNG_COLOR_TYPE_PALETTE, PNG_COLOR_TYPE_RGB,
    PNG_COLOR_TYPE_RGB_ALPHA, PNG_COMPRESSION_TYPE_DEFAULT, PNG_FILTER_AVG, PNG_FILTER_NONE,
    PNG_FILTER_PAETH, PNG_FILTER_SUB, PNG_FILTER_TYPE_BASE, PNG_FILTER_TYPE_DEFAULT, PNG_FILTER_UP,
    PNG_INFO_PHYS, PNG_INFO_TRNS, PNG_INTERLACE_ADAM7, PNG_INTERLACE_NONE, PNG_LIBPNG_VER_STRING,
    PNG_RESOLUTION_METER, Z_DEFAULT_STRATEGY, Z_FILTERED, Z_FIXED, Z_HUFFMAN_ONLY, Z_RLE,
};
use super::gd::{gd_error, gd_image_create, gd_image_create_true_color};
use super::gd_h::{
    gd_true_color, gd_true_color_alpha, gd_true_color_get_alpha, gd_true_color_get_blue,
    gd_true_color_get_green, gd_true_color_get_red, GdImage, GdPngWriteOptions, GD_ALPHA_MAX,
    GD_ALPHA_OPAQUE, GD_MAX_COLORS, GD_PNG_COMPRESSION_STRATEGY_DEFAULT,
    GD_PNG_COMPRESSION_STRATEGY_FILTERED, GD_PNG_COMPRESSION_STRATEGY_FIXED,
    GD_PNG_COMPRESSION_STRATEGY_HUFFMAN_ONLY, GD_PNG_COMPRESSION_STRATEGY_RLE, GD_PNG_FILTER_ALL,
    GD_PNG_FILTER_AUTO, GD_PNG_FILTER_AVERAGE, GD_PNG_FILTER_NONE, GD_PNG_FILTER_PAETH,
    GD_PNG_FILTER_SUB, GD_PNG_FILTER_UP,
};
use super::gd_io::gd_get_buf;
use super::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx};
use super::gd_io_h::GdIoCtx;
use super::gd_security::overflow2;
use super::gdhelpers::gd_malloc_filled;

/// gdhelpers.h `DPM2DPI`: `(unsigned int)((dpm) * 0.0254 + 0.5)`.
fn dpm2dpi(dpm: u32) -> u32 {
    (f64::from(dpm) * 0.0254 + 0.5) as u32
}

/// gdhelpers.h `DPI2DPM`: `(unsigned int)((dpi) / 0.0254 + 0.5)`.
fn dpi2dpm(dpi: u32) -> u32 {
    (f64::from(dpi) / 0.0254 + 0.5) as u32
}

/// gdPngGetVersionString: libpng's `PNG_LIBPNG_VER_STRING`.
pub(crate) fn gd_png_get_version_string() -> &'static str {
    PNG_LIBPNG_VER_STRING
}

/// gdImageCreateFromPngPtr: reads a PNG held in memory.
pub(crate) fn gd_image_create_from_png_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    let size = i32::try_from(data.len()).ok()?;
    let mut input = gd_new_dynamic_ctx(size, Some(data.to_vec()));
    gd_image_create_from_png_ctx(&mut input)
}

/// What failed in the decoder after the image was allocated; its message is already out.
struct Fail;

/// C's `setjmp` returning in its second region (pHYs, palette, transforms, allocations).
fn condition_2(_: PngError) -> Fail {
    gd_error("gd-png error: setjmp returns error condition 2\n");
    Fail
}

/// C's `setjmp` returning in its third region (`png_read_image`, `png_read_end`).
fn condition_3(_: PngError) -> Fail {
    gd_error("gd-png error: setjmp returns error condition 3\n");
    Fail
}

/// gdImageCreateFromPngCtx.
pub(crate) fn gd_image_create_from_png_ctx(infile: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    let mut sig = [0u8; 8];

    // first do a quick check that the file really is a PNG image
    if gd_get_buf(&mut sig, &mut *infile) < 8 {
        return None;
    }
    if sig_cmp(&sig) != 0 {
        return None; // bad signature
    }

    let mut png = match PngRead::create() {
        Ok(png) => png,
        Err(PngCreateError::MainStruct) => {
            gd_error("gd-png error: cannot allocate libpng main struct\n");
            return None;
        }
        Err(PngCreateError::InfoStruct) => {
            gd_error("gd-png error: cannot allocate libpng info struct\n");
            return None;
        }
    };

    // setjmp region 1.
    // (`infile` is handed over outside the closure, which could only
    // reborrow it for less than the read struct's lifetime.)
    let mut header = png.set_sig_bytes(8); // we already read the 8 signature bytes
    if header.is_ok() {
        header = png.set_read_fn(infile);
    }
    let header = header.and_then(|()| -> Result<PngIhdr, PngError> {
        png.set_user_limits(0x7fff_ffff, 0x7fff_ffff)?;
        png.read_info()?; // read all PNG info up to image data
        png.get_ihdr()
    });
    let Ok(ihdr) = header else {
        gd_error("gd-png error: setjmp returns error condition 1\n");
        return None;
    };
    let PngIhdr {
        width,
        height,
        bit_depth,
        color_type,
        interlace_type: _,
    } = ihdr;

    let im = if color_type == PNG_COLOR_TYPE_RGB
        || color_type == PNG_COLOR_TYPE_RGB_ALPHA
        || color_type == PNG_COLOR_TYPE_GRAY_ALPHA
    {
        gd_image_create_true_color(width as i32, height as i32)
    } else {
        gd_image_create(width as i32, height as i32)
    };
    let Some(mut im) = im else {
        gd_error("gd-png error: cannot allocate gdImage struct\n");
        return None;
    };

    let strip = if bit_depth == 16 {
        png.set_strip_16()
    } else if bit_depth < 8 {
        png.set_packing() // expand to 1 byte per pixel
    } else {
        Ok(())
    };
    if strip.is_err() {
        gd_error("gd-png error: setjmp returns error condition 1\n");
        return None;
    }

    let Ok(decoded) = read_image_data(&mut png, &mut im, &ihdr) else {
        return None; // C's `error:` label: the png struct and the image are destroyed
    };

    // can't nuke structs until done with palette
    drop(png);

    let w = width as usize;
    let h = height as usize;
    let rowbytes = decoded.rowbytes;
    let image_data = &decoded.image_data;
    match color_type {
        PNG_COLOR_TYPE_RGB => {
            for y in 0..h {
                let row = &image_data[y * rowbytes..];
                let mut boffset = 0;
                for pixel in &mut im.tpixels[y][..w] {
                    let r = row[boffset];
                    let g = row[boffset + 1];
                    let b = row[boffset + 2];
                    boffset += 3;
                    *pixel = gd_true_color(r as i32, g as i32, b as i32);
                }
            }
        }
        PNG_COLOR_TYPE_GRAY_ALPHA | PNG_COLOR_TYPE_RGB_ALPHA => {
            for y in 0..h {
                let row = &image_data[y * rowbytes..];
                let mut boffset = 0;
                for pixel in &mut im.tpixels[y][..w] {
                    let r = row[boffset];
                    let g = row[boffset + 1];
                    let b = row[boffset + 2];
                    // gd has only 7 bits of alpha channel resolution, and 127 is transparent,
                    // 0 opaque.
                    let a = (GD_ALPHA_MAX - (row[boffset + 3] >> 1) as i32) as u8;
                    boffset += 4;
                    *pixel = gd_true_color_alpha(r as i32, g as i32, b as i32, a as i32);
                }
            }
        }
        _ => {
            if im.true_color == 0 {
                // Palette image, or something coerced to be one
                for y in 0..h {
                    let row = &image_data[y * rowbytes..];
                    for x in 0..w {
                        let idx = row[x];
                        im.pixels[y][x] = idx;
                        im.open[usize::from(idx)] = 0;
                    }
                }
            }
        }
    }

    Some(im)
}

/// The decoded rows `read_image_data` hands back.
struct Decoded {
    image_data: Vec<u8>,
    rowbytes: usize,
}

/// The part of gdImageCreateFromPngCtx between the second `setjmp` and
/// `png_destroy_read_struct`: palette, transparency, transforms, `png_read_image`.
fn read_image_data(
    png: &mut PngRead<'_>,
    im: &mut GdImage,
    ihdr: &PngIhdr,
) -> Result<Decoded, Fail> {
    let PngIhdr {
        width: _,
        height,
        bit_depth,
        color_type,
        interlace_type,
    } = *ihdr;
    let mut transparent: i32 = -1;
    let mut palette: Vec<PngColor> = Vec::new();
    let mut num_palette: i32 = 0;

    // check if the resolution is specified
    if png.get_valid(PNG_INFO_PHYS).map_err(condition_2)? != 0 {
        if let Some((res_x, res_y, unit_type)) = png.get_phys().map_err(condition_2)? {
            if unit_type == PNG_RESOLUTION_METER {
                im.res_x = dpm2dpi(res_x);
                im.res_y = dpm2dpi(res_y);
            }
        }
    }

    match color_type {
        PNG_COLOR_TYPE_PALETTE => {
            palette = png.get_plte().map_err(condition_2)?;
            num_palette = palette.len() as i32;
            if png.get_valid(PNG_INFO_TRNS).map_err(condition_2)? != 0 {
                // gd 2.0: grab the first fully transparent entry, if any, as the value of the
                // simple-transparency index. The alpha channel is where it's really at.
                let mut first_zero = true;
                let trans = png.get_trns_alpha().map_err(condition_2)?;
                for (i, &t) in trans.iter().enumerate() {
                    im.alpha[i] = GD_ALPHA_MAX - (t >> 1) as i32;
                    if t == 0 && first_zero {
                        transparent = i as i32;
                        first_zero = false;
                    }
                }
            }
        }
        PNG_COLOR_TYPE_GRAY => {
            // create a fake palette and check for single-shade transparency
            palette = vec![PngColor::default(); 256];
            if bit_depth < 8 {
                num_palette = 1 << bit_depth;
                for (i, entry) in palette.iter_mut().enumerate() {
                    let j = (255 * i as i32) / (num_palette - 1);
                    let shade = j as u8;
                    *entry = PngColor {
                        red: shade,
                        green: shade,
                        blue: shade,
                    };
                }
            } else {
                num_palette = 256;
                for (i, entry) in palette.iter_mut().enumerate() {
                    let shade = i as u8;
                    *entry = PngColor {
                        red: shade,
                        green: shade,
                        blue: shade,
                    };
                }
            }
            if png.get_valid(PNG_INFO_TRNS).map_err(condition_2)? != 0 {
                let trans_gray_rgb = png.get_trns_color().map_err(condition_2)?;
                transparent = if bit_depth == 16 {
                    // png_set_strip_16() not yet in effect
                    i32::from(trans_gray_rgb.gray >> 8)
                } else {
                    i32::from(trans_gray_rgb.gray)
                };
            }
        }
        PNG_COLOR_TYPE_GRAY_ALPHA | PNG_COLOR_TYPE_RGB | PNG_COLOR_TYPE_RGB_ALPHA => {
            if color_type == PNG_COLOR_TYPE_GRAY_ALPHA {
                png.set_gray_to_rgb().map_err(condition_2)?;
            }
            if png.get_valid(PNG_INFO_TRNS).map_err(condition_2)? != 0 {
                let c: PngColor16 = png.get_trns_color().map_err(condition_2)?;
                transparent = if bit_depth == 16 {
                    // png_set_strip_16() not yet in effect
                    gd_true_color(
                        i32::from(c.red >> 8),
                        i32::from(c.green >> 8),
                        i32::from(c.blue >> 8),
                    )
                } else {
                    gd_true_color(i32::from(c.red), i32::from(c.green), i32::from(c.blue))
                };
            }
        }
        _ => {
            gd_error(&format!("gd-png color_type is unknown: {color_type}\n"));
            return Err(Fail);
        }
    }

    // enable the interlace transform if supported
    let _ = png.set_interlace_handling().map_err(condition_2)?;

    png.read_update_info().map_err(condition_2)?;

    // allocate space for the PNG image data
    let rowbytes = png.get_rowbytes().map_err(condition_2)? as u32;
    if overflow2(rowbytes as i32, height as i32) {
        return Err(Fail);
    }
    let Some(mut image_data) = gd_malloc_filled(rowbytes as usize * height as usize, 0u8) else {
        gd_error("gd-png error: cannot allocate image data\n");
        return Err(Fail);
    };
    if overflow2(height as i32, std::mem::size_of::<*mut u8>() as i32) {
        return Err(Fail);
    }

    // set the individual row_pointers to point at the correct offsets
    {
        let mut row_pointers: Vec<&mut [u8]> = if rowbytes == 0 {
            Vec::new()
        } else {
            image_data.chunks_mut(rowbytes as usize).collect()
        };
        png.read_image(&mut row_pointers).map_err(condition_3)?; // read whole image...
    }
    png.read_end().map_err(condition_3)?; // ...done!

    if im.true_color == 0 {
        im.colors_total = num_palette;
        // load the palette and mark all entries "open" (unused) for now
        for (i, entry) in palette.iter().take(num_palette as usize).enumerate() {
            im.red[i] = i32::from(entry.red);
            im.green[i] = i32::from(entry.green);
            im.blue[i] = i32::from(entry.blue);
            im.open[i] = 1;
        }
        for is_open in &mut im.open[num_palette as usize..] {
            *is_open = 1;
        }
    }
    // 2.0.12: Slaven Rezic: palette images are not the only images with a simple transparent
    // color setting
    im.transparent = transparent;
    im.interlace = i32::from(interlace_type == PNG_INTERLACE_ADAM7);

    Ok(Decoded {
        image_data,
        rowbytes: rowbytes as usize,
    })
}

/// gdPngWriteOptionsInit: the defaults (level -1, automatic filters, default strategy, no
/// metadata).
pub(crate) fn gd_png_write_options_init(options: &mut GdPngWriteOptions<'_>) {
    *options = GdPngWriteOptions {
        struct_size: std::mem::size_of::<GdPngWriteOptions<'_>>(),
        compression_level: -1,
        filters: GD_PNG_FILTER_AUTO,
        compression_strategy: GD_PNG_COMPRESSION_STRATEGY_DEFAULT,
        metadata: None,
    };
}

/// gdPngWriteOptionsValid.
fn gd_png_write_options_valid(options: &GdPngWriteOptions<'_>) -> bool {
    if options.struct_size < std::mem::size_of::<GdPngWriteOptions<'_>>() {
        gd_error("gd-png error: invalid options structure size\n");
        return false;
    }
    if options.compression_level < -1 || options.compression_level > 9 {
        gd_error("gd-png error: compression level must be -1 through 9\n");
        return false;
    }
    if (options.filters & !GD_PNG_FILTER_ALL) != 0 {
        gd_error("gd-png error: invalid filter mask\n");
        return false;
    }
    if options.compression_strategy < GD_PNG_COMPRESSION_STRATEGY_DEFAULT
        || options.compression_strategy > GD_PNG_COMPRESSION_STRATEGY_FIXED
    {
        gd_error("gd-png error: invalid compression strategy\n");
        return false;
    }
    true
}

/// gdImagePngPtr: equivalent to [`gd_image_png_ptr_ex`] with compression -1.
pub(crate) fn gd_image_png_ptr(im: &GdImage) -> Option<Vec<u8>> {
    gd_image_png_ptr_ex(im, -1)
}

/// gdImagePngPtrEx: the PNG file in memory, or `None` on error.
pub(crate) fn gd_image_png_ptr_ex(im: &GdImage, level: i32) -> Option<Vec<u8>> {
    let mut out = gd_new_dynamic_ctx(2048, None);
    let mut options = default_options();
    gd_png_write_options_init(&mut options);
    options.compression_level = level;
    if gd_image_png_ctx_with_options_internal(im, &mut out, &options) == 0 {
        Some(gd_dp_extract_data(&mut out))
    } else {
        None
    }
}

/// gdImagePngCtx: equivalent to [`gd_image_png_ctx_ex`] with compression -1.
pub(crate) fn gd_image_png_ctx(im: &GdImage, outfile: &mut dyn GdIoCtx) {
    // 2.0.13: 'return' here was an error, thanks to Kevin Smith
    gd_image_png_ctx_ex(im, outfile, -1);
}

/// gdImagePngCtxEx: level 0 is no compression, 1-9 a zlib level, -1 zlib's default.
pub(crate) fn gd_image_png_ctx_ex(im: &GdImage, outfile: &mut dyn GdIoCtx, level: i32) {
    let mut options = default_options();
    gd_png_write_options_init(&mut options);
    options.compression_level = level;
    let _ = gd_image_png_ctx_with_options_internal(im, outfile, &options);
}

/// gdImagePngCtxWithOptions: 0 on success, 1 on failure. `None` options are the defaults.
pub(crate) fn gd_image_png_ctx_with_options(
    im: &GdImage,
    outfile: &mut dyn GdIoCtx,
    options: Option<&GdPngWriteOptions<'_>>,
) -> i32 {
    let defaults;
    let options = if let Some(options) = options {
        options
    } else {
        let mut d = default_options();
        gd_png_write_options_init(&mut d);
        defaults = d;
        &defaults
    };
    if !gd_png_write_options_valid(options) {
        return 1;
    }
    // options->metadata is always NULL from PHP (see the module documentation).
    gd_image_png_ctx_with_options_internal(im, outfile, options)
}

/// A `GdPngWriteOptions` for `gd_png_write_options_init` to fill (C's stack struct, which the
/// init function clears).
fn default_options() -> GdPngWriteOptions<'static> {
    GdPngWriteOptions {
        struct_size: 0,
        compression_level: 0,
        filters: 0,
        compression_strategy: 0,
        metadata: None,
    }
}

/// The libpng filter mask for libgd's `GD_PNG_FILTER_*` mask.
fn png_filters_from_gd(gd_filters: u32) -> i32 {
    let mut filters = 0;
    if gd_filters & GD_PNG_FILTER_NONE != 0 {
        filters |= PNG_FILTER_NONE;
    }
    if gd_filters & GD_PNG_FILTER_SUB != 0 {
        filters |= PNG_FILTER_SUB;
    }
    if gd_filters & GD_PNG_FILTER_UP != 0 {
        filters |= PNG_FILTER_UP;
    }
    if gd_filters & GD_PNG_FILTER_AVERAGE != 0 {
        filters |= PNG_FILTER_AVG;
    }
    if gd_filters & GD_PNG_FILTER_PAETH != 0 {
        filters |= PNG_FILTER_PAETH;
    }
    filters
}

/// The zlib strategy for a `GD_PNG_COMPRESSION_STRATEGY_*` value.
fn zlib_strategy(compression_strategy: i32) -> i32 {
    match compression_strategy {
        GD_PNG_COMPRESSION_STRATEGY_FILTERED => Z_FILTERED,
        GD_PNG_COMPRESSION_STRATEGY_HUFFMAN_ONLY => Z_HUFFMAN_ONLY,
        GD_PNG_COMPRESSION_STRATEGY_RLE => Z_RLE,
        GD_PNG_COMPRESSION_STRATEGY_FIXED => Z_FIXED,
        _ => Z_DEFAULT_STRATEGY,
    }
}

/// gd's 7-bit alpha (0 opaque, 127 transparent) as PNG's 8-bit alpha (255 opaque): the MSB is
/// repeated as the LSB so 0 maps to 255 and 127 to 0. ("Andrew Hull: >> 6, not >> 7!")
fn png_alpha_from_gd(alpha: i32) -> u8 {
    255i32.wrapping_sub((alpha << 1).wrapping_add(alpha >> 6)) as u8
}

/// _gdImagePngCtxWithOptions: 0 on success, 1 on failure.
fn gd_image_png_ctx_with_options_internal(
    im: &GdImage,
    outfile: &mut dyn GdIoCtx,
    options: &GdPngWriteOptions<'_>,
) -> i32 {
    // width or height of value 0 is invalid in IHDR
    if im.sx == 0 || im.sy == 0 {
        return 1;
    }

    let mut png = match PngWrite::create() {
        Ok(png) => png,
        Err(PngCreateError::MainStruct) => {
            gd_error("gd-png error: cannot allocate libpng main struct\n");
            return 1;
        }
        Err(PngCreateError::InfoStruct) => {
            gd_error("gd-png error: cannot allocate libpng info struct\n");
            return 1;
        }
    };

    if let Ok(ret) = write_png(im, &mut png, outfile, options) {
        ret
    } else {
        gd_error("gd-png error: setjmp returns error condition\n");
        1
    }
    // `png` is dropped here: png_destroy_write_struct(&png_ptr, &info_ptr).
}

/// The body of _gdImagePngCtxWithOptions after its `setjmp`; `Ok(1)` is C's `ret = 1; goto bail`.
#[allow(clippy::too_many_lines)]
fn write_png<'a>(
    im: &GdImage,
    png: &mut PngWrite<'a>,
    outfile: &'a mut dyn GdIoCtx,
    options: &GdPngWriteOptions<'_>,
) -> Result<i32, PngError> {
    let width = im.sx;
    let height = im.sy;
    let open = &im.open;
    let mut mapping = [-1i32; GD_MAX_COLORS]; // mapping[gd_index] == png_index
    let mut trans_values = [0u8; 256];
    let mut palette = [PngColor::default(); GD_MAX_COLORS];
    let mut transparent = im.transparent;
    let mut remap = false;

    png.set_write_fn(outfile)?;
    png.set_user_limits(0x7fff_ffff, 0x7fff_ffff)?;

    // 2.0.12: this is finally a parameter
    png.set_compression_level(options.compression_level)?;
    if options.filters != GD_PNG_FILTER_AUTO {
        png.set_filter(PNG_FILTER_TYPE_BASE, png_filters_from_gd(options.filters))?;
    }
    if options.compression_strategy != GD_PNG_COMPRESSION_STRATEGY_DEFAULT {
        png.set_compression_strategy(zlib_strategy(options.compression_strategy))?;
    }

    // 2.1.0: specify the resolution
    png.set_phys(dpi2dpm(im.res_x), dpi2dpm(im.res_y), PNG_RESOLUTION_METER)?;

    if im.true_color == 0
        && (transparent >= im.colors_total || (transparent >= 0 && open[transparent as usize] != 0))
    {
        transparent = -1;
    }
    let (colors, bit_depth) = if im.true_color == 0 {
        // count actual number of colors used (colorsTotal == high-water mark)
        let mut colors = 0;
        for (slot, &is_open) in mapping
            .iter_mut()
            .zip(open)
            .take(im.colors_total.max(0) as usize)
        {
            if is_open == 0 {
                *slot = colors;
                colors += 1;
            }
        }
        if colors == 0 {
            gd_error("gd-png error: no colors in palette\n");
            return Ok(1);
        }
        if colors < im.colors_total {
            remap = true;
        }
        let bit_depth = if colors <= 2 {
            1
        } else if colors <= 4 {
            2
        } else if colors <= 16 {
            4
        } else {
            8
        };
        (colors, bit_depth)
    } else {
        (im.colors_total, 0)
    };
    let interlace_type = if im.interlace != 0 {
        PNG_INTERLACE_ADAM7
    } else {
        PNG_INTERLACE_NONE
    };

    if im.true_color != 0 {
        let color_type = if im.save_alpha_flag != 0 {
            PNG_COLOR_TYPE_RGB_ALPHA
        } else {
            PNG_COLOR_TYPE_RGB
        };
        png.set_ihdr(
            width as u32,
            height as u32,
            8,
            color_type,
            interlace_type,
            PNG_COMPRESSION_TYPE_DEFAULT,
            PNG_FILTER_TYPE_DEFAULT,
        )?;
    } else {
        png.set_ihdr(
            width as u32,
            height as u32,
            bit_depth,
            PNG_COLOR_TYPE_PALETTE,
            interlace_type,
            PNG_COMPRESSION_TYPE_DEFAULT,
            PNG_FILTER_TYPE_DEFAULT,
        )?;
    }
    if im.true_color != 0 && im.save_alpha_flag == 0 && transparent >= 0 {
        // 2.0.9: fixed by Thomas Winzig
        let trans_rgb_value = PngColor16 {
            index: 0,
            red: gd_true_color_get_red(im.transparent) as u16,
            green: gd_true_color_get_green(im.transparent) as u16,
            blue: gd_true_color_get_blue(im.transparent) as u16,
            gray: 0,
        };
        png.set_trns_color(&trans_rgb_value)?;
    }
    if im.true_color == 0 {
        // Remap the PNG palette to put the entries with interesting alpha channel values
        // first. This minimizes the size of the tRNS chunk and thus the size of the PNG file.
        let total = im.colors_total.max(0) as usize;
        let mut tc = 0usize;
        for i in 0..total {
            if im.open[i] == 0 && im.alpha[i] != GD_ALPHA_OPAQUE {
                tc += 1;
            }
        }
        if tc != 0 {
            remap = true;
            // (Semi-)transparent indexes come up from the bottom of the list of real colors;
            // opaque indexes come down from the top
            let mut j = 0i32;
            let mut k = colors - 1;
            for i in 0..total {
                if im.open[i] == 0 {
                    if im.alpha[i] == GD_ALPHA_OPAQUE {
                        mapping[i] = k;
                        k -= 1;
                    } else {
                        trans_values[j as usize] = png_alpha_from_gd(im.alpha[i]);
                        mapping[i] = j;
                        j += 1;
                    }
                }
            }
            png.set_trns_alpha(&trans_values[..tc])?;
        }
    }

    // convert palette to libpng layout
    if im.true_color == 0 {
        if remap {
            for i in 0..im.colors_total.max(0) as usize {
                if mapping[i] < 0 {
                    continue;
                }
                let m = mapping[i] as usize;
                palette[m] = PngColor {
                    red: im.red[i] as u8,
                    green: im.green[i] as u8,
                    blue: im.blue[i] as u8,
                };
            }
        } else {
            for (i, entry) in palette.iter_mut().enumerate().take(colors as usize) {
                *entry = PngColor {
                    red: im.red[i] as u8,
                    green: im.green[i] as u8,
                    blue: im.blue[i] as u8,
                };
            }
        }
        png.set_plte(&palette[..colors as usize])?;
    }

    // write out the PNG header info (everything up to first IDAT)
    png.write_info()?;

    // make sure < 8-bit images are packed into pixels as tightly as possible
    png.set_packing()?;

    if im.true_color != 0 {
        let save_alpha_flag = im.save_alpha_flag != 0;
        let channels: i32 = if save_alpha_flag { 4 } else { 3 };
        if overflow2(std::mem::size_of::<*mut u8>() as i32, height) {
            return Ok(1);
        }
        let mut row_pointers: Vec<Vec<u8>> = Vec::with_capacity(height as usize);
        for tpixels in &im.tpixels[..height as usize] {
            if overflow2(width, channels) {
                gd_error("gd-png error: unable to allocate rows\n");
                return Ok(1);
            }
            let mut output_row = Vec::with_capacity((width * channels) as usize);
            for &this_pixel in &tpixels[..width as usize] {
                output_row.push(gd_true_color_get_red(this_pixel) as u8);
                output_row.push(gd_true_color_get_green(this_pixel) as u8);
                output_row.push(gd_true_color_get_blue(this_pixel) as u8);
                if save_alpha_flag {
                    // convert the 7-bit alpha channel to an 8-bit alpha channel, inverted to
                    // match PNG's convention in which 255 is opaque.
                    let a = gd_true_color_get_alpha(this_pixel) as u8;
                    output_row.push(png_alpha_from_gd(i32::from(a)));
                }
            }
            row_pointers.push(output_row);
        }

        png.write_image(&row_pointers)?;
        png.write_end()?;
    } else if remap {
        if overflow2(std::mem::size_of::<*mut u8>() as i32, height) {
            return Ok(1);
        }
        let row_pointers: Vec<Vec<u8>> = im.pixels[..height as usize]
            .iter()
            .map(|row| {
                row[..width as usize]
                    .iter()
                    .map(|&p| mapping[usize::from(p)] as u8)
                    .collect()
            })
            .collect();

        png.write_image(&row_pointers)?;
        png.write_end()?;
    } else {
        png.write_image(&im.pixels)?;
        png.write_end()?;
    }
    // 1.6.3: maybe we should give that memory BACK! TBB
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::super::gd::{
        gd_image_color_allocate, gd_image_color_allocate_alpha, gd_image_set_pixel,
    };
    use super::*;

    #[test]
    fn resolution_conversions_round_like_c() {
        // 96 dpi is 3779.527... dpm, rounded to 3780; back again 96.012 -> 96.
        assert_eq!(dpi2dpm(96), 3780);
        assert_eq!(dpm2dpi(3780), 96);
        assert_eq!(dpi2dpm(0), 0);
        assert_eq!(dpm2dpi(2835), 72); // 72.009
        assert_eq!(dpi2dpm(72), 2835); // 2834.645... + 0.5
    }

    #[test]
    fn alpha_conversion_repeats_the_msb() {
        assert_eq!(png_alpha_from_gd(0), 255);
        assert_eq!(png_alpha_from_gd(127), 0);
        assert_eq!(png_alpha_from_gd(64), 255 - (128 + 1));
        assert_eq!(png_alpha_from_gd(63), 255 - 126);
    }

    #[test]
    fn filter_and_strategy_mapping() {
        assert_eq!(png_filters_from_gd(GD_PNG_FILTER_NONE), PNG_FILTER_NONE);
        assert_eq!(png_filters_from_gd(GD_PNG_FILTER_ALL), 0xf8);
        assert_eq!(
            png_filters_from_gd(GD_PNG_FILTER_SUB | GD_PNG_FILTER_PAETH),
            0x90
        );
        assert_eq!(zlib_strategy(GD_PNG_COMPRESSION_STRATEGY_RLE), Z_RLE);
        assert_eq!(
            zlib_strategy(GD_PNG_COMPRESSION_STRATEGY_DEFAULT),
            Z_DEFAULT_STRATEGY
        );
    }

    #[test]
    fn options_validation() {
        let mut options = default_options();
        gd_png_write_options_init(&mut options);
        assert!(gd_png_write_options_valid(&options));
        options.compression_level = 10;
        assert!(!gd_png_write_options_valid(&options));
        options.compression_level = 9;
        options.filters = 1 << 31;
        assert!(!gd_png_write_options_valid(&options));
    }

    #[test]
    fn version_string_is_the_headers() {
        assert_eq!(gd_png_get_version_string(), "1.6.43");
    }

    #[test]
    fn palette_image_bytes_match_c() {
        // php8.5 (libpng 1.6.43, system zlib): imagecreate(2, 2), red background, blue pixel at
        // (1, 1), imagepng().
        let mut im = gd_image_create(2, 2).expect("image");
        let _red = gd_image_color_allocate(&mut im, 255, 0, 0);
        let blue = gd_image_color_allocate(&mut im, 0, 0, 255);
        gd_image_set_pixel(&mut im, 1, 1, blue);
        let png = gd_image_png_ptr(&im).expect("png");
        assert_eq!(hex(&png), PALETTE_2X2_PNG);
    }

    #[test]
    fn palette_round_trip() {
        let mut im = gd_image_create(3, 2).expect("image");
        let a = gd_image_color_allocate(&mut im, 1, 2, 3);
        let b = gd_image_color_allocate_alpha(&mut im, 200, 100, 50, 64);
        gd_image_set_pixel(&mut im, 2, 1, b);
        let png = gd_image_png_ptr(&im).expect("png");
        let back = gd_image_create_from_png_ptr(&png).expect("decoded");
        assert_eq!(back.true_color, 0);
        assert_eq!((back.sx, back.sy), (3, 2));
        let pa = back.pixels[0][0] as usize;
        let pb = back.pixels[1][2] as usize;
        assert_eq!(
            (back.red[pa], back.green[pa], back.blue[pa], back.alpha[pa]),
            (1, 2, 3, 0)
        );
        // 64 -> 8-bit 126 -> back to 127 - 63 = 64.
        assert_eq!(
            (back.red[pb], back.green[pb], back.blue[pb], back.alpha[pb]),
            (200, 100, 50, 64)
        );
        let _ = a;
    }

    #[test]
    fn truecolor_alpha_round_trip() {
        let mut im = gd_image_create_true_color(2, 1).expect("image");
        im.save_alpha_flag = 1;
        im.tpixels[0][0] = gd_true_color_alpha(10, 20, 30, 0);
        im.tpixels[0][1] = gd_true_color_alpha(40, 50, 60, 127);
        let png = gd_image_png_ptr(&im).expect("png");
        let back = gd_image_create_from_png_ptr(&png).expect("decoded");
        assert_eq!(back.true_color, 1);
        assert_eq!(back.tpixels[0][0], gd_true_color_alpha(10, 20, 30, 0));
        assert_eq!(back.tpixels[0][1], gd_true_color_alpha(40, 50, 60, 127));
    }

    #[test]
    fn truncated_png_fails_with_libpngs_message() {
        let mut im = gd_image_create_true_color(4, 4).expect("image");
        im.tpixels[1][1] = gd_true_color(1, 2, 3);
        let png = gd_image_png_ptr(&im).expect("png");
        assert!(gd_image_create_from_png_ptr(&png[..png.len() - 20]).is_none());
        assert!(gd_image_create_from_png_ptr(b"not a png at all").is_none());
    }

    fn hex(bytes: &[u8]) -> String {
        use std::fmt::Write as _;
        bytes.iter().fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
    }

    /// `/usr/bin/php8.5` (system libgd 2.3.3 over the same libpng 1.6.43 and zlib, whose PNG
    /// writer makes the same libpng calls for this image).
    const PALETTE_2X2_PNG: &str = concat!(
        "89504e470d0a1a0a0000000d494844520000000200000002010300000048789f67",
        "00000006504c5445ff00000000ff6ca1fd8e000000097048597300000ec400000e",
        "c401952b0e1b0000000c49444154089963606070000000440041c292457d000000",
        "0049454e44ae426082"
    );
}
