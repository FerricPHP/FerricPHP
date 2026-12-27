// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ext/gd` for phprust, on a Rust port of the libgd that php-src bundles,
//! with PHP's `ext/gd` semantics (ref: ext/gd/gd.c, ext/gd/gd.stub.php).
//! VM-independent; `php-ext-gd` exposes it to PHP.
//!
//! * [`image`]: libgd as gd.c calls it ([`Image`], [`Font`],
//!   decoders/encoders, filters, `FreeType` text) and libgd's messages
//!   ([`errors`]);
//! * [`formats`]: `imagecreatefromstring()`'s type detection;
//! * [`font`]: `imageloadfont()`'s file format and `imagecharup()`;
//! * [`filters`]: operations gd.c implements itself;
//! * [`info`]: `gd_info()`, `imagetypes()`, the constants.
//!
//! `libgd` is the port, file by file; only its `ffi_*` modules, the
//! declarations of the image-format libraries libgd calls, use `unsafe`.

pub mod filters;
pub mod font;
pub mod formats;
pub mod image;
pub mod info;
mod libgd;

pub use image::{affine, errors, Decoder, Encoder, Filter, Font, Image, Point, Rect};

/// `PHP_GD_VERSION_STRING`.
#[must_use]
pub fn gd_version() -> &'static str {
    info::VERSION_STRING
}
