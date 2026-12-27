// gd.h: declarations file for the graphic-draw module.
// Permission to use, copy, modify, and distribute this software and its
// documentation for any purpose and without fee is hereby granted, provided
// that the above copyright notice appear in all copies and that both that
// copyright notice and this permission notice appear in supporting
// documentation.  This software is provided "AS IS." Thomas Boutell and
// Boutell.Com, Inc. disclaim all warranties, either express or implied,
// including but not limited to implied warranties of merchantability and
// fitness for a particular purpose, with respect to this code and accompanying
// documentation.
//
// Derived from php-src ext/gd/libgd/gd.h, gd_errors.h and gdfx.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! The types, constants and accessor macros of `gd.h`.
//!
//! Function declarations of gd.h are implemented in the file that defines
//! them in C (`gd.rs`, `gd_png.rs`, …); this file only holds what the
//! header itself defines. C enums are `i32` type aliases with one `const`
//! per enumerator, so C's integer semantics carry over unchanged.

#![allow(dead_code)]

pub(crate) use super::gd_metadata::GdImageMetadata;

// ---------------------------------------------------------------------------
// Version
// ---------------------------------------------------------------------------

pub(crate) const GD_MAJOR_VERSION: i32 = 2;
pub(crate) const GD_MINOR_VERSION: i32 = 4;
pub(crate) const GD_RELEASE_VERSION: i32 = 0;
pub(crate) const GD_EXTRA_VERSION: &str = "";
pub(crate) const GD_VERSION_STRING: &str = "2.4.0";

// ---------------------------------------------------------------------------
// gd_errors.h: priorities passed to gd_error_ex (syslog levels)
// ---------------------------------------------------------------------------

/// `GD_ERROR` = `LOG_ERR`.
pub(crate) const GD_ERROR: i32 = 3;
/// `GD_WARNING` = `LOG_WARNING`.
pub(crate) const GD_WARNING: i32 = 4;
/// `GD_NOTICE` = `LOG_NOTICE`.
pub(crate) const GD_NOTICE: i32 = 5;
/// `GD_INFO` = `LOG_INFO`.
pub(crate) const GD_INFO: i32 = 6;
/// `GD_DEBUG` = `LOG_DEBUG`.
pub(crate) const GD_DEBUG: i32 = 7;

// ---------------------------------------------------------------------------
// Palette size, alpha and channel limits
// ---------------------------------------------------------------------------

/// `gdMaxColors`: the maximum number of palette entries.
pub(crate) const GD_MAX_COLORS: usize = 256;

pub(crate) const GD_ALPHA_MAX: i32 = 127;
pub(crate) const GD_ALPHA_OPAQUE: i32 = 0;
pub(crate) const GD_ALPHA_TRANSPARENT: i32 = 127;
pub(crate) const GD_RED_MAX: i32 = 255;
pub(crate) const GD_GREEN_MAX: i32 = 255;
pub(crate) const GD_BLUE_MAX: i32 = 255;

// ---------------------------------------------------------------------------
// Effects (gdImageAlphaBlending modes)
// ---------------------------------------------------------------------------

pub(crate) const GD_EFFECT_REPLACE: i32 = 0;
pub(crate) const GD_EFFECT_ALPHA_BLEND: i32 = 1;
pub(crate) const GD_EFFECT_NORMAL: i32 = 2;
pub(crate) const GD_EFFECT_OVERLAY: i32 = 3;
pub(crate) const GD_EFFECT_MULTIPLY: i32 = 4;

pub(crate) const GD_TRUE: i32 = 1;
pub(crate) const GD_FALSE: i32 = 0;

pub(crate) const GD_EPSILON: f64 = 1e-6;
pub(crate) const M_PI: f64 = std::f64::consts::PI;

// ---------------------------------------------------------------------------
// gdInterpolationMethod
// ---------------------------------------------------------------------------

pub(crate) type GdInterpolationMethod = i32;
pub(crate) const GD_DEFAULT: GdInterpolationMethod = 0;
pub(crate) const GD_BELL: GdInterpolationMethod = 1;
pub(crate) const GD_BESSEL: GdInterpolationMethod = 2;
pub(crate) const GD_BILINEAR_FIXED: GdInterpolationMethod = 3;
pub(crate) const GD_BICUBIC: GdInterpolationMethod = 4;
pub(crate) const GD_BICUBIC_FIXED: GdInterpolationMethod = 5;
pub(crate) const GD_BLACKMAN: GdInterpolationMethod = 6;
pub(crate) const GD_BOX: GdInterpolationMethod = 7;
pub(crate) const GD_BSPLINE: GdInterpolationMethod = 8;
pub(crate) const GD_CATMULLROM: GdInterpolationMethod = 9;
pub(crate) const GD_GAUSSIAN: GdInterpolationMethod = 10;
pub(crate) const GD_GENERALIZED_CUBIC: GdInterpolationMethod = 11;
pub(crate) const GD_HERMITE: GdInterpolationMethod = 12;
pub(crate) const GD_HAMMING: GdInterpolationMethod = 13;
pub(crate) const GD_HANNING: GdInterpolationMethod = 14;
pub(crate) const GD_MITCHELL: GdInterpolationMethod = 15;
pub(crate) const GD_NEAREST_NEIGHBOUR: GdInterpolationMethod = 16;
pub(crate) const GD_POWER: GdInterpolationMethod = 17;
pub(crate) const GD_QUADRATIC: GdInterpolationMethod = 18;
pub(crate) const GD_SINC: GdInterpolationMethod = 19;
pub(crate) const GD_TRIANGLE: GdInterpolationMethod = 20;
pub(crate) const GD_WEIGHTED4: GdInterpolationMethod = 21;
pub(crate) const GD_LINEAR: GdInterpolationMethod = 22;
pub(crate) const GD_LANCZOS3: GdInterpolationMethod = 23;
pub(crate) const GD_LANCZOS8: GdInterpolationMethod = 24;
pub(crate) const GD_BLACKMAN_BESSEL: GdInterpolationMethod = 25;
pub(crate) const GD_BLACKMAN_SINC: GdInterpolationMethod = 26;
pub(crate) const GD_QUADRATIC_BSPLINE: GdInterpolationMethod = 27;
pub(crate) const GD_CUBIC_SPLINE: GdInterpolationMethod = 28;
pub(crate) const GD_COSINE: GdInterpolationMethod = 29;
pub(crate) const GD_WELSH: GdInterpolationMethod = 30;
pub(crate) const GD_METHOD_COUNT: GdInterpolationMethod = 30;

/// `interpolation_method`: an interpolation kernel.
pub(crate) type InterpolationMethod = fn(f64, f64) -> f64;

// ---------------------------------------------------------------------------
// gdImage
// ---------------------------------------------------------------------------

/// `gdImage`. `pixels` holds `sy` rows of `sx` palette indexes (empty for a
/// truecolor image); `tpixels` holds `sy` rows of `sx` ARGB values (empty for
/// a palette image).
///
/// `brush` and `tile` are owned copies here, where C keeps borrowed
/// pointers to images the caller owns.
#[derive(Clone, Debug)]
pub(crate) struct GdImage {
    /// Palette-based image pixels.
    pub(crate) pixels: Vec<Vec<u8>>,
    pub(crate) sx: i32,
    pub(crate) sy: i32,
    /// Valid in palette images only.
    pub(crate) colors_total: i32,
    pub(crate) red: [i32; GD_MAX_COLORS],
    pub(crate) green: [i32; GD_MAX_COLORS],
    pub(crate) blue: [i32; GD_MAX_COLORS],
    pub(crate) open: [i32; GD_MAX_COLORS],
    /// The first palette entry with 100% transparency, set and reset by
    /// gdImageColorTransparent; -1 for none.
    pub(crate) transparent: i32,
    pub(crate) poly_ints: Vec<i32>,
    pub(crate) poly_allocated: i32,
    pub(crate) brush: Option<Box<GdImage>>,
    pub(crate) tile: Option<Box<GdImage>>,
    pub(crate) brush_color_map: [i32; GD_MAX_COLORS],
    pub(crate) tile_color_map: [i32; GD_MAX_COLORS],
    pub(crate) style_length: i32,
    pub(crate) style_pos: i32,
    pub(crate) style: Vec<i32>,
    pub(crate) interlace: i32,
    /// Thickness of lines. Initialized to 1.
    pub(crate) thick: i32,
    /// Alpha channel for palettes.
    pub(crate) alpha: [i32; GD_MAX_COLORS],
    /// Truecolor flag.
    pub(crate) true_color: i32,
    /// Truecolor pixels.
    pub(crate) tpixels: Vec<Vec<i32>>,
    /// Whether the alpha channel is applied (blended) each time a pixel is
    /// drawn, or copied. Truecolor images only.
    pub(crate) alpha_blending_flag: i32,
    /// Whether the alpha channel of the image is saved (PNG, WebP, …).
    pub(crate) save_alpha_flag: i32,
    /// C's `AA`.
    pub(crate) aa: i32,
    /// C's `AA_color`.
    pub(crate) aa_color: i32,
    /// C's `AA_dont_blend`.
    pub(crate) aa_dont_blend: i32,
    /// Clipping rectangle; set through gdImageSetClip.
    pub(crate) cx1: i32,
    pub(crate) cy1: i32,
    pub(crate) cx2: i32,
    pub(crate) cy2: i32,
    /// Resolution in dpi.
    pub(crate) res_x: u32,
    pub(crate) res_y: u32,
    /// See gdImageTrueColorToPaletteSetMethod and `GD_QUANT_*`.
    pub(crate) palette_quantization_method: i32,
    pub(crate) palette_quantization_speed: i32,
    pub(crate) palette_quantization_min_quality: i32,
    pub(crate) palette_quantization_max_quality: i32,
    pub(crate) interpolation_id: GdInterpolationMethod,
    pub(crate) interpolation: Option<InterpolationMethod>,
}

impl Default for GdImage {
    /// An all-zero image, as C's `gdCalloc(1, sizeof(gdImage))` leaves it.
    fn default() -> Self {
        GdImage {
            pixels: Vec::new(),
            sx: 0,
            sy: 0,
            colors_total: 0,
            red: [0; GD_MAX_COLORS],
            green: [0; GD_MAX_COLORS],
            blue: [0; GD_MAX_COLORS],
            open: [0; GD_MAX_COLORS],
            transparent: 0,
            poly_ints: Vec::new(),
            poly_allocated: 0,
            brush: None,
            tile: None,
            brush_color_map: [0; GD_MAX_COLORS],
            tile_color_map: [0; GD_MAX_COLORS],
            style_length: 0,
            style_pos: 0,
            style: Vec::new(),
            interlace: 0,
            thick: 0,
            alpha: [0; GD_MAX_COLORS],
            true_color: 0,
            tpixels: Vec::new(),
            alpha_blending_flag: 0,
            save_alpha_flag: 0,
            aa: 0,
            aa_color: 0,
            aa_dont_blend: 0,
            cx1: 0,
            cy1: 0,
            cx2: 0,
            cy2: 0,
            res_x: 0,
            res_y: 0,
            palette_quantization_method: 0,
            palette_quantization_speed: 0,
            palette_quantization_min_quality: 0,
            palette_quantization_max_quality: 0,
            interpolation_id: GD_DEFAULT,
            interpolation: None,
        }
    }
}

/// `gdImagePtr` as an owned handle (functions returning a new image return
/// `Option<GdImagePtr>`, None for C's NULL).
pub(crate) type GdImagePtr = Box<GdImage>;

// ---------------------------------------------------------------------------
// Metadata status codes and limits (the type itself is in gd_metadata.rs)
// ---------------------------------------------------------------------------

pub(crate) const GD_META_OK: i32 = 0;
pub(crate) const GD_META_ERR_FORMAT: i32 = -1;
pub(crate) const GD_META_ERR_PARSE: i32 = -2;
pub(crate) const GD_META_ERR_NOMEM: i32 = -3;
pub(crate) const GD_META_ERR_LIMIT: i32 = -4;
pub(crate) const GD_META_ERR_UNSUPPORTED: i32 = -5;
pub(crate) const GD_META_ERR_INVALID: i32 = -6;

pub(crate) const GD_METADATA_DEFAULT_MAX_PROFILE_SIZE: usize = 64 * 1024 * 1024;
pub(crate) const GD_METADATA_DEFAULT_MAX_TOTAL_SIZE: usize = 256 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Points, rectangles, fonts
// ---------------------------------------------------------------------------

/// `gdPointF`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct GdPointF {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

/// `gdFont`: the bitmaps of all characters of a font, one row after another.
/// The built-in fonts borrow static data; a font `imageloadfont()` read owns
/// its bitmap.
#[derive(Clone, Debug)]
pub(crate) struct GdFont {
    /// Number of characters in the font.
    pub(crate) nchars: i32,
    /// First character is numbered... (usually 32 = space).
    pub(crate) offset: i32,
    /// Character width and height.
    pub(crate) w: i32,
    pub(crate) h: i32,
    /// Font data; `nchars * w * h` bytes.
    pub(crate) data: std::borrow::Cow<'static, [u8]>,
}

/// `gdFontPtr`.
pub(crate) type GdFontPtr = &'static GdFont;

/// `gdErrorMethod`: receives the priority and the formatted message.
pub(crate) type GdErrorMethod = fn(i32, &str);

/// `gdDashSize`, for backwards compatibility only.
pub(crate) const GD_DASH_SIZE: i32 = 4;

// ---------------------------------------------------------------------------
// Special colors
// ---------------------------------------------------------------------------

pub(crate) const GD_STYLED: i32 = -2;
pub(crate) const GD_BRUSHED: i32 = -3;
pub(crate) const GD_STYLED_BRUSHED: i32 = -4;
pub(crate) const GD_TILED: i32 = -5;
/// NOT the same as the transparent color index. Used in line styles only.
pub(crate) const GD_TRANSPARENT: i32 = -6;
pub(crate) const GD_ANTI_ALIASED: i32 = -7;

// ---------------------------------------------------------------------------
// PNG
// ---------------------------------------------------------------------------

pub(crate) const GD_PNG_FILTER_AUTO: u32 = 0;
pub(crate) const GD_PNG_FILTER_NONE: u32 = 1 << 0;
pub(crate) const GD_PNG_FILTER_SUB: u32 = 1 << 1;
pub(crate) const GD_PNG_FILTER_UP: u32 = 1 << 2;
pub(crate) const GD_PNG_FILTER_AVERAGE: u32 = 1 << 3;
pub(crate) const GD_PNG_FILTER_PAETH: u32 = 1 << 4;
pub(crate) const GD_PNG_FILTER_ALL: u32 = GD_PNG_FILTER_NONE
    | GD_PNG_FILTER_SUB
    | GD_PNG_FILTER_UP
    | GD_PNG_FILTER_AVERAGE
    | GD_PNG_FILTER_PAETH;

pub(crate) const GD_PNG_COMPRESSION_STRATEGY_DEFAULT: i32 = 0;
pub(crate) const GD_PNG_COMPRESSION_STRATEGY_FILTERED: i32 = 1;
pub(crate) const GD_PNG_COMPRESSION_STRATEGY_HUFFMAN_ONLY: i32 = 2;
pub(crate) const GD_PNG_COMPRESSION_STRATEGY_RLE: i32 = 3;
pub(crate) const GD_PNG_COMPRESSION_STRATEGY_FIXED: i32 = 4;

/// `gdPngWriteOptions`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GdPngWriteOptions<'a> {
    pub(crate) struct_size: usize,
    pub(crate) compression_level: i32,
    pub(crate) filters: u32,
    pub(crate) compression_strategy: i32,
    pub(crate) metadata: Option<&'a GdImageMetadata>,
}

// ---------------------------------------------------------------------------
// QOI
// ---------------------------------------------------------------------------

pub(crate) const GD_QOI_SRGB: i32 = 0;
pub(crate) const GD_QOI_LINEAR: i32 = 1;

// ---------------------------------------------------------------------------
// GIF
// ---------------------------------------------------------------------------

/// `gdGifInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GdGifInfo {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) background_index: i32,
    pub(crate) global_color_table: i32,
    pub(crate) loop_count: i32,
}

/// `gdGifFrameInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GdGifFrameInfo {
    pub(crate) frame_index: i32,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) delay: i32,
    pub(crate) disposal: i32,
    pub(crate) transparent_index: i32,
    pub(crate) local_color_table: i32,
    pub(crate) interlace: i32,
}

pub(crate) const GD_DISPOSAL_UNKNOWN: i32 = 0;
pub(crate) const GD_DISPOSAL_NONE: i32 = 1;
pub(crate) const GD_DISPOSAL_RESTORE_BACKGROUND: i32 = 2;
pub(crate) const GD_DISPOSAL_RESTORE_PREVIOUS: i32 = 3;

// ---------------------------------------------------------------------------
// WebP
// ---------------------------------------------------------------------------

/// `gdWebpInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GdWebpInfo {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) frame_count: i32,
    pub(crate) loop_count: i32,
    pub(crate) background_color: i32,
    pub(crate) format_flags: i32,
}

/// `gdWebpFrameInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GdWebpFrameInfo {
    pub(crate) frame_index: i32,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) duration: i32,
    pub(crate) timestamp: i32,
    pub(crate) dispose: i32,
    pub(crate) blend: i32,
    pub(crate) has_alpha: i32,
    pub(crate) complete: i32,
}

/// `gdWebpWriteOptions`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GdWebpWriteOptions {
    pub(crate) canvas_width: i32,
    pub(crate) canvas_height: i32,
    pub(crate) loop_count: i32,
    pub(crate) background_color: i32,
    pub(crate) quality: i32,
    pub(crate) lossless: i32,
    pub(crate) method: i32,
    pub(crate) minimize_size: i32,
    pub(crate) kmin: i32,
    pub(crate) kmax: i32,
    pub(crate) allow_mixed: i32,
}

pub(crate) const GD_WEBP_DISPOSE_NONE: i32 = 0;
pub(crate) const GD_WEBP_DISPOSE_BACKGROUND: i32 = 1;
pub(crate) const GD_WEBP_BLEND_ALPHA: i32 = 0;
pub(crate) const GD_WEBP_BLEND_NONE: i32 = 1;

/// `gdWebpLossless`: the quality value that selects lossless encoding.
pub(crate) const GD_WEBP_LOSSLESS: i32 = 101;

// ---------------------------------------------------------------------------
// JPEG XL
// ---------------------------------------------------------------------------

/// `gdJxlFrameInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GdJxlFrameInfo {
    pub(crate) delay_ms: i32,
    pub(crate) x_offset: i32,
    pub(crate) y_offset: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) blend_mode: i32,
    pub(crate) is_last: i32,
}

pub(crate) const GD_JXL_BLEND_REPLACE: i32 = 0;
pub(crate) const GD_JXL_BLEND_ADD: i32 = 1;
pub(crate) const GD_JXL_BLEND_BLEND: i32 = 2;
pub(crate) const GD_JXL_BLEND_MULADD: i32 = 3;
pub(crate) const GD_JXL_BLEND_MUL: i32 = 4;

// ---------------------------------------------------------------------------
// HEIF
// ---------------------------------------------------------------------------

pub(crate) type GdHeifCodec = i32;
pub(crate) const GD_HEIF_CODEC_UNKNOWN: GdHeifCodec = 0;
pub(crate) const GD_HEIF_CODEC_HEVC: GdHeifCodec = 1;
pub(crate) const GD_HEIF_CODEC_AV1: GdHeifCodec = 4;

pub(crate) type GdHeifChroma = &'static str;
pub(crate) const GD_HEIF_CHROMA_420: GdHeifChroma = "420";
pub(crate) const GD_HEIF_CHROMA_422: GdHeifChroma = "422";
pub(crate) const GD_HEIF_CHROMA_444: GdHeifChroma = "444";

// ---------------------------------------------------------------------------
// TIFF
// ---------------------------------------------------------------------------

/// `gdTiffInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct GdTiffInfo {
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) page_count: i32,
    pub(crate) bits_per_sample: i32,
    pub(crate) samples_per_pixel: i32,
    pub(crate) compression: i32,
    pub(crate) photometric: i32,
    pub(crate) x_resolution: f32,
    pub(crate) y_resolution: f32,
    pub(crate) resolution_unit: i32,
}

/// `gdTiffPageInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct GdTiffPageInfo {
    pub(crate) page_index: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) bits_per_sample: i32,
    pub(crate) samples_per_pixel: i32,
    pub(crate) compression: i32,
    pub(crate) photometric: i32,
    pub(crate) planar: i32,
    pub(crate) has_alpha: i32,
    pub(crate) is_tiled: i32,
    pub(crate) x_resolution: f32,
    pub(crate) y_resolution: f32,
    pub(crate) resolution_unit: i32,
}

pub(crate) const GD_TIFF_RGB: i32 = 1;
pub(crate) const GD_TIFF_RGBA: i32 = 2;
pub(crate) const GD_TIFF_GRAY: i32 = 3;
pub(crate) const GD_TIFF_BILEVEL: i32 = 4;

pub(crate) const GD_TIFF_RESUNIT_NONE: i32 = 1;
pub(crate) const GD_TIFF_RESUNIT_INCH: i32 = 2;
pub(crate) const GD_TIFF_RESUNIT_CENTIMETER: i32 = 3;

pub(crate) const GD_TIFF_ALPHA_UNASSOCIATED: i32 = 1;
pub(crate) const GD_TIFF_ALPHA_ASSOCIATED: i32 = 2;

/// `gdTiffWriteOptions`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct GdTiffWriteOptions {
    pub(crate) bit_depth: i32,
    pub(crate) colorspace: i32,
    pub(crate) compression: i32,
    pub(crate) jpeg_quality: i32,
    pub(crate) min_is_white: i32,
    pub(crate) resolution_unit: i32,
    pub(crate) x_resolution: f32,
    pub(crate) y_resolution: f32,
    pub(crate) alpha_type: i32,
}

// ---------------------------------------------------------------------------
// UltraHDR
// ---------------------------------------------------------------------------

pub(crate) const GD_UHDR_SUCCESS: i32 = 0;
pub(crate) const GD_UHDR_NOT_AVAILABLE: i32 = -1;
pub(crate) const GD_UHDR_E_INVALID: i32 = -2;
pub(crate) const GD_UHDR_E_UNSUPPORTED: i32 = -3;
pub(crate) const GD_UHDR_E_ENCODE: i32 = -4;
pub(crate) const GD_UHDR_E_DECODE: i32 = -5;

pub(crate) const GD_UHDR_MIRROR_HORIZONTAL: i32 = 0;
pub(crate) const GD_UHDR_MIRROR_VERTICAL: i32 = 1;

pub(crate) type GdUhdrFormat = i32;
pub(crate) const GD_UHDR_FORMAT_JPEG: GdUhdrFormat = 0;
pub(crate) const GD_UHDR_FORMAT_WEBP: GdUhdrFormat = 1;
pub(crate) const GD_UHDR_FORMAT_HEIF: GdUhdrFormat = 2;

/// `gdUhdrError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GdUhdrError {
    pub(crate) code: i32,
    pub(crate) provider_code: i32,
    pub(crate) message: [u8; 128],
}

impl Default for GdUhdrError {
    fn default() -> Self {
        GdUhdrError {
            code: 0,
            provider_code: 0,
            message: [0; 128],
        }
    }
}

// ---------------------------------------------------------------------------
// Sources and sinks (gd_ss.c / gd_io_ss.c). C's `context` pointer is what
// the closure captures.
// ---------------------------------------------------------------------------

/// `gdSource`'s `source` callback (with its `context`).
pub(crate) type GdSourceFn = Box<dyn FnMut(&mut [u8]) -> i32>;

/// `gdSink`'s `sink` callback (with its `context`).
pub(crate) type GdSinkFn = Box<dyn FnMut(&[u8]) -> i32>;

/// `gdSource`: `source(buffer)` fills up to `buffer.len()` bytes and returns
/// the count read, 0 at end of input, or negative on error.
pub(crate) struct GdSource {
    pub(crate) source: GdSourceFn,
}

/// `gdSink`: `sink(buffer)` consumes the bytes and returns the count
/// written, or a negative value on error.
pub(crate) struct GdSink {
    pub(crate) sink: GdSinkFn,
}

// ---------------------------------------------------------------------------
// BMP
// ---------------------------------------------------------------------------

pub(crate) const GD_BMP_COMPRESS_NONE: i32 = 0;
pub(crate) const GD_BMP_COMPRESS_RLE8: i32 = 1;
pub(crate) const GD_BMP_COMPRESS_RLE4: i32 = 2;

pub(crate) const GD_BMP_FLAG_NONE: i32 = 0;
pub(crate) const GD_BMP_FLAG_FORCE_V4HDR: i32 = 1 << 0;
pub(crate) const GD_BMP_FLAG_QUANTIZE: i32 = 1 << 1;
pub(crate) const GD_BMP_FLAG_RGB555: i32 = 1 << 2;

// ---------------------------------------------------------------------------
// Color composition and decomposition macros
// ---------------------------------------------------------------------------

/// `gdTrueColor(r, g, b)`: `((r) << 16) + ((g) << 8) + (b)`.
#[inline]
#[must_use]
pub(crate) fn gd_true_color(r: i32, g: i32, b: i32) -> i32 {
    (r << 16).wrapping_add(g << 8).wrapping_add(b)
}

/// `gdTrueColorAlpha(r, g, b, a)`: `((a) << 24) + ((r) << 16) + ((g) << 8) + (b)`.
#[inline]
#[must_use]
pub(crate) fn gd_true_color_alpha(r: i32, g: i32, b: i32, a: i32) -> i32 {
    (a << 24)
        .wrapping_add(r << 16)
        .wrapping_add(g << 8)
        .wrapping_add(b)
}

/// `gdTrueColorGetAlpha(c)`: `((c) & 0x7F000000) >> 24`.
#[inline]
#[must_use]
pub(crate) fn gd_true_color_get_alpha(c: i32) -> i32 {
    (c & 0x7F00_0000) >> 24
}

/// `gdTrueColorGetRed(c)`: `((c) & 0xFF0000) >> 16`.
#[inline]
#[must_use]
pub(crate) fn gd_true_color_get_red(c: i32) -> i32 {
    (c & 0xFF_0000) >> 16
}

/// `gdTrueColorGetGreen(c)`: `((c) & 0x00FF00) >> 8`.
#[inline]
#[must_use]
pub(crate) fn gd_true_color_get_green(c: i32) -> i32 {
    (c & 0x00_FF00) >> 8
}

/// `gdTrueColorGetBlue(c)`: `(c) & 0x0000FF`.
#[inline]
#[must_use]
pub(crate) fn gd_true_color_get_blue(c: i32) -> i32 {
    c & 0x00_00FF
}

/// `gdCallbackImageColor`.
pub(crate) type GdCallbackImageColor = fn(&mut GdImage, i32) -> i32;

// ---------------------------------------------------------------------------
// FreeType
// ---------------------------------------------------------------------------

/// `gdFTStringExtra`. `xshow` and `fontpath` are results C returns in
/// gdMalloc'ed strings; here they are owned byte strings.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GdFtStringExtra {
    /// Logical OR of `GD_FTEX_*` values.
    pub(crate) flags: i32,
    /// Fine tune line spacing for '\n'.
    pub(crate) linespacing: f64,
    /// `GD_FTEX_UNICODE`, `GD_FTEX_SHIFT_JIS`, `GD_FTEX_BIG5` or
    /// `GD_FTEX_ADOBE_CUSTOM`/`GD_FTEX_MAC_ROMAN`.
    pub(crate) charmap: i32,
    /// `if (flags & gdFTEX_RESOLUTION)`.
    pub(crate) hdpi: i32,
    pub(crate) vdpi: i32,
    /// Result if `GD_FTEX_XSHOW` is set.
    pub(crate) xshow: Option<Vec<u8>>,
    /// Result if `GD_FTEX_RETURNFONTPATHNAME` is set.
    pub(crate) fontpath: Option<Vec<u8>>,
}

pub(crate) const GD_FTEX_LINESPACE: i32 = 1;
pub(crate) const GD_FTEX_CHARMAP: i32 = 2;
pub(crate) const GD_FTEX_RESOLUTION: i32 = 4;
pub(crate) const GD_FTEX_DISABLE_KERNING: i32 = 8;
pub(crate) const GD_FTEX_XSHOW: i32 = 16;
pub(crate) const GD_FTEX_FONTPATHNAME: i32 = 32;
pub(crate) const GD_FTEX_FONTCONFIG: i32 = 64;
pub(crate) const GD_FTEX_RETURNFONTPATHNAME: i32 = 128;

pub(crate) const GD_FTEX_UNICODE: i32 = 0;
pub(crate) const GD_FTEX_SHIFT_JIS: i32 = 1;
pub(crate) const GD_FTEX_BIG5: i32 = 2;
pub(crate) const GD_FTEX_ADOBE_CUSTOM: i32 = 3;
pub(crate) const GD_FTEX_MAC_ROMAN: i32 = GD_FTEX_ADOBE_CUSTOM;

/// `gdPoint`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GdPoint {
    /// x.
    pub x: i32,
    /// y.
    pub y: i32,
}

/// `gdRect`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GdRect {
    /// x.
    pub x: i32,
    /// y.
    pub y: i32,
    /// width.
    pub width: i32,
    /// height.
    pub height: i32,
}

// ---------------------------------------------------------------------------
// Arc styles (gdImageFilledArc)
// ---------------------------------------------------------------------------

pub(crate) const GD_ARC: i32 = 0;
pub(crate) const GD_PIE: i32 = GD_ARC;
pub(crate) const GD_CHORD: i32 = 1;
pub(crate) const GD_NO_FILL: i32 = 2;
pub(crate) const GD_EDGED: i32 = 4;

// ---------------------------------------------------------------------------
// gdPaletteQuantizationMethod
// ---------------------------------------------------------------------------

pub(crate) type GdPaletteQuantizationMethod = i32;
pub(crate) const GD_QUANT_DEFAULT: GdPaletteQuantizationMethod = 0;
pub(crate) const GD_QUANT_JQUANT: GdPaletteQuantizationMethod = 1;
pub(crate) const GD_QUANT_NEUQUANT: GdPaletteQuantizationMethod = 2;
pub(crate) const GD_QUANT_LIQ: GdPaletteQuantizationMethod = 3;

// ---------------------------------------------------------------------------
// gdPixelateMode, gdScatter
// ---------------------------------------------------------------------------

pub(crate) type GdPixelateMode = i32;
pub(crate) const GD_PIXELATE_UPPERLEFT: GdPixelateMode = 0;
pub(crate) const GD_PIXELATE_AVERAGE: GdPixelateMode = 1;

/// `gdScatter`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GdScatter {
    pub(crate) sub: i32,
    pub(crate) plus: i32,
    pub(crate) num_colors: u32,
    pub(crate) colors: Vec<i32>,
    pub(crate) seed: u32,
}

// ---------------------------------------------------------------------------
// Accessor macros
// ---------------------------------------------------------------------------

/// `gdImageTrueColor(im)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_true_color(im: &GdImage) -> i32 {
    im.true_color
}

/// `gdImageSX(im)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_sx(im: &GdImage) -> i32 {
    im.sx
}

/// `gdImageSY(im)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_sy(im: &GdImage) -> i32 {
    im.sy
}

/// `gdImageColorsTotal(im)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_colors_total(im: &GdImage) -> i32 {
    im.colors_total
}

/// Reads palette table `t` at index `c`, as C's `t[(c)]`. An index outside
/// the table is undefined behaviour in C; it reads 0 here.
#[inline]
fn palette_entry(t: &[i32; GD_MAX_COLORS], c: i32) -> i32 {
    usize::try_from(c)
        .ok()
        .and_then(|i| t.get(i).copied())
        .unwrap_or(0)
}

/// `gdImageRed(im, c)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_red(im: &GdImage, c: i32) -> i32 {
    if im.true_color != 0 {
        gd_true_color_get_red(c)
    } else {
        palette_entry(&im.red, c)
    }
}

/// `gdImageGreen(im, c)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_green(im: &GdImage, c: i32) -> i32 {
    if im.true_color != 0 {
        gd_true_color_get_green(c)
    } else {
        palette_entry(&im.green, c)
    }
}

/// `gdImageBlue(im, c)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_blue(im: &GdImage, c: i32) -> i32 {
    if im.true_color != 0 {
        gd_true_color_get_blue(c)
    } else {
        palette_entry(&im.blue, c)
    }
}

/// `gdImageAlpha(im, c)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_alpha(im: &GdImage, c: i32) -> i32 {
    if im.true_color != 0 {
        gd_true_color_get_alpha(c)
    } else {
        palette_entry(&im.alpha, c)
    }
}

/// `gdImageGetTransparent(im)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_get_transparent(im: &GdImage) -> i32 {
    im.transparent
}

/// `gdImageGetInterlaced(im)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_get_interlaced(im: &GdImage) -> i32 {
    im.interlace
}

/// `gdImageResolutionX(im)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_resolution_x(im: &GdImage) -> u32 {
    im.res_x
}

/// `gdImageResolutionY(im)`.
#[inline]
#[must_use]
pub(crate) fn gd_image_resolution_y(im: &GdImage) -> u32 {
    im.res_y
}

/// `gdImageBoundsSafe(im, x, y)` (the gd.h macro form): whether (x, y) lies
/// inside the clipping rectangle.
#[inline]
#[must_use]
pub(crate) fn gd_image_bounds_safe(im: &GdImage, x: i32, y: i32) -> bool {
    !((y < im.cy1 || y > im.cy2) || (x < im.cx1 || x > im.cx2))
}

// ---------------------------------------------------------------------------
// GD2
// ---------------------------------------------------------------------------

pub(crate) const GD2_CHUNKSIZE: i32 = 128;
pub(crate) const GD2_CHUNKSIZE_MIN: i32 = 64;
pub(crate) const GD2_CHUNKSIZE_MAX: i32 = 4096;

pub(crate) const GD2_VERS: i32 = 2;
pub(crate) const GD2_ID: &str = "gd2";
pub(crate) const GD2_FMT_RAW: i32 = 1;
pub(crate) const GD2_FMT_COMPRESSED: i32 = 2;

// ---------------------------------------------------------------------------
// Image comparison
// ---------------------------------------------------------------------------

pub(crate) type GdImageDiffMode = i32;
pub(crate) const GD_IMAGE_DIFF_NONE: GdImageDiffMode = 0;
pub(crate) const GD_IMAGE_DIFF_OVERLAY: GdImageDiffMode = 1;
pub(crate) const GD_IMAGE_DIFF_MASK: GdImageDiffMode = 2;

/// `gdImagePerceptualDiffOptions`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GdImagePerceptualDiffOptions {
    pub(crate) mode: GdImageDiffMode,
    pub(crate) highlight_color: i32,
}

/// `gdImagePerceptualDiffResult`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct GdImagePerceptualDiffResult {
    pub(crate) pixels_changed: u32,
    /// Largest normalized perceptual distance, in the range 0.0 to 1.0.
    pub(crate) maximum_delta: f64,
}

// ---------------------------------------------------------------------------
// gdCropMode
// ---------------------------------------------------------------------------

pub(crate) type GdCropMode = i32;
pub(crate) const GD_CROP_DEFAULT: GdCropMode = 0;
pub(crate) const GD_CROP_TRANSPARENT: GdCropMode = 1;
pub(crate) const GD_CROP_BLACK: GdCropMode = 2;
pub(crate) const GD_CROP_WHITE: GdCropMode = 3;
pub(crate) const GD_CROP_SIDES: GdCropMode = 4;
pub(crate) const GD_CROP_THRESHOLD: GdCropMode = 5;

// ---------------------------------------------------------------------------
// gdAffineStandardMatrix
// ---------------------------------------------------------------------------

pub(crate) type GdAffineStandardMatrix = i32;
pub(crate) const GD_AFFINE_TRANSLATE: GdAffineStandardMatrix = 0;
pub(crate) const GD_AFFINE_SCALE: GdAffineStandardMatrix = 1;
pub(crate) const GD_AFFINE_ROTATE: GdAffineStandardMatrix = 2;
pub(crate) const GD_AFFINE_SHEAR_HORIZONTAL: GdAffineStandardMatrix = 3;
pub(crate) const GD_AFFINE_SHEAR_VERTICAL: GdAffineStandardMatrix = 4;

// ---------------------------------------------------------------------------
// gdImageCompare result bits
// ---------------------------------------------------------------------------

pub(crate) const GD_CMP_IMAGE: i32 = 1;
pub(crate) const GD_CMP_NUM_COLORS: i32 = 2;
pub(crate) const GD_CMP_COLOR: i32 = 4;
pub(crate) const GD_CMP_SIZE_X: i32 = 8;
pub(crate) const GD_CMP_SIZE_Y: i32 = 16;
pub(crate) const GD_CMP_TRANSPARENT: i32 = 32;
pub(crate) const GD_CMP_BACKGROUND: i32 = 64;
pub(crate) const GD_CMP_INTERLACE: i32 = 128;
pub(crate) const GD_CMP_TRUECOLOR: i32 = 256;

/// Resolution, in pixels per inch; affects TrueType rendering (hinting).
pub(crate) const GD_RESOLUTION: i32 = 96;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn true_color_composition() {
        assert_eq!(gd_true_color(0x12, 0x34, 0x56), 0x0012_3456);
        assert_eq!(gd_true_color_alpha(0x12, 0x34, 0x56, 0x7f), 0x7f12_3456);
        assert_eq!(gd_true_color_alpha(255, 255, 255, 127), 0x7fff_ffff);
    }

    #[test]
    fn true_color_decomposition() {
        let c = 0x7f12_3456;
        assert_eq!(gd_true_color_get_alpha(c), 0x7f);
        assert_eq!(gd_true_color_get_red(c), 0x12);
        assert_eq!(gd_true_color_get_green(c), 0x34);
        assert_eq!(gd_true_color_get_blue(c), 0x56);
        // The sign bit is not part of alpha.
        assert_eq!(gd_true_color_get_alpha(-1), 0x7f);
        assert_eq!(gd_true_color_get_red(-1), 0xff);
    }

    #[test]
    fn palette_accessors() {
        let mut im = GdImage::default();
        im.red[3] = 10;
        im.green[3] = 20;
        im.blue[3] = 30;
        im.alpha[3] = 40;
        assert_eq!(gd_image_red(&im, 3), 10);
        assert_eq!(gd_image_green(&im, 3), 20);
        assert_eq!(gd_image_blue(&im, 3), 30);
        assert_eq!(gd_image_alpha(&im, 3), 40);
        assert_eq!(gd_image_red(&im, -1), 0);
        assert_eq!(gd_image_red(&im, 256), 0);
        im.true_color = 1;
        assert_eq!(gd_image_red(&im, 0x00ab_cdef), 0xab);
    }

    #[test]
    fn bounds_safe_macro_uses_clip() {
        let im = GdImage {
            cx1: 1,
            cy1: 2,
            cx2: 5,
            cy2: 6,
            ..GdImage::default()
        };
        assert!(gd_image_bounds_safe(&im, 1, 2));
        assert!(gd_image_bounds_safe(&im, 5, 6));
        assert!(!gd_image_bounds_safe(&im, 0, 2));
        assert!(!gd_image_bounds_safe(&im, 1, 7));
    }

    #[test]
    fn png_filter_all() {
        assert_eq!(GD_PNG_FILTER_ALL, 0x1f);
    }
}
