// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The libgd that php-src bundles (ext/gd/libgd, "bundled (2.4.0
//! compatible)"), ported to Rust file by file: each module is the C file of
//! the same name, `gd_h` and `gd_io_h` are the headers, and the `ffi_*`
//! modules hold the declarations of the image-format libraries libgd calls
//! (libpng, libjpeg, libwebp, libXpm, `FreeType`), the only `unsafe` code.
//! [`crate::image`] wraps it in ext/gd's terms.

// The port keeps every function of the C files, whether or not ext/gd
// calls it, so that it can be read against the C file by file.
#![allow(dead_code)]
// The port keeps C's int arithmetic line by line: coordinates, colours and
// sizes move between `int`, `unsigned`, `long` and `double` exactly where
// libgd converts them, truncating, wrapping and rounding as the C does, so
// that every pixel and every byte of every format comes out the same.
// Names, function bodies and `switch` case groups follow the C as well, so
// that the port can be read against it line by line.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::match_same_arms
)]

pub(crate) mod gd;
pub(crate) mod gd_avif;
pub(crate) mod gd_bmp;
pub(crate) mod gd_color;
pub(crate) mod gd_color_map;
pub(crate) mod gd_color_match;
pub(crate) mod gd_crop;
pub(crate) mod gd_filter;
pub(crate) mod gd_gd;
pub(crate) mod gd_gd2;
pub(crate) mod gd_gif_in;
pub(crate) mod gd_gif_out;
pub(crate) mod gd_h;
pub(crate) mod gd_intern;
pub(crate) mod gd_interpolation;
pub(crate) mod gd_io;
pub(crate) mod gd_io_dp;
pub(crate) mod gd_io_file;
pub(crate) mod gd_io_h;
pub(crate) mod gd_io_ss;
pub(crate) mod gd_jpeg;
pub(crate) mod gd_matrix;
pub(crate) mod gd_metadata;
pub(crate) mod gd_nnquant;
pub(crate) mod gd_png;
pub(crate) mod gd_qoi;
pub(crate) mod gd_rotate;
pub(crate) mod gd_security;
pub(crate) mod gd_ss;
pub(crate) mod gd_tga;
pub(crate) mod gd_topal;
pub(crate) mod gd_transform;
pub(crate) mod gd_version;
pub(crate) mod gd_wbmp;
pub(crate) mod gd_webp;
pub(crate) mod gd_xbm;
pub(crate) mod gdcache;
pub(crate) mod gdfontg;
pub(crate) mod gdfontl;
pub(crate) mod gdfontmb;
pub(crate) mod gdfonts;
pub(crate) mod gdfontt;
pub(crate) mod gdft;
pub(crate) mod gdhelpers;
pub(crate) mod gdkanji;
pub(crate) mod gdtables;
pub(crate) mod gdxpm;
pub(crate) mod wbmp;

pub(crate) mod ffi_freetype;
pub(crate) mod ffi_jpeg;
pub(crate) mod ffi_png;
pub(crate) mod ffi_webp;
pub(crate) mod ffi_xpm;
