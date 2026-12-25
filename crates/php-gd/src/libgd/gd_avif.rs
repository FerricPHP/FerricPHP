// File: AVIF IO
//
// Read and write AVIF images using libavif
// (https://github.com/AOMediaCodec/libavif) . Currently, the only ICC profile
// we support is sRGB. Since that's what web browsers use, it's sufficient for
// now.
//
// Derived from php-src ext/gd/libgd/gd_avif.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! AVIF IO, as the C file compiles without `HAVE_LIBAVIF`.
//!
//! PHP's `config.m4` enables AVIF (`--with-avif`) only when pkg-config finds libavif, and
//! libavif is not installed on this host (no `avif/avif.h`, no `libavif.so`, no `libavif.pc`),
//! so PHP's build of the bundled libgd compiles the `#else /* !HAVE_LIBAVIF */` branch of
//! gd_avif.c: every entry point reports "AVIF image support has been disabled" and returns
//! nothing. That branch is what is ported here. The libavif branch (`quality2Quantizer`,
//! `setEncoderTilesAndThreads`, `isAvifSrgbImage`, the `avifIO` reader over a `gdIOCtx`,
//! the decoder and `_gdImageAvifCtx`) is not, and there is no `ffi_avif.rs`: without the
//! library's headers its struct layouts could not be checked, and nothing could link it.
//! ext/gd itself calls these functions only under `HAVE_GD_AVIF`, which is off in that build.
//!
//! The `FILE *` variants (`gdImageCreateFromAvif`, `gdImageAvif`, `gdImageAvifEx`) are left
//! out like the other codecs' `FILE *` entry points; the binding goes through contexts.

use super::gd::gd_error;
use super::gd_h::GdImage;
use super::gd_io_h::GdIoCtx;

/// `_noAvifError`: the message every entry point reports when libavif is not compiled in.
fn no_avif_error() {
    gd_error("AVIF image support has been disabled\n");
}

/// `gdImageCreateFromAvifPtr`.
pub(crate) fn gd_image_create_from_avif_ptr(_data: &[u8]) -> Option<Box<GdImage>> {
    no_avif_error();
    None
}

/// `gdImageCreateFromAvifCtx`.
pub(crate) fn gd_image_create_from_avif_ctx(_ctx: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    no_avif_error();
    None
}

/// `gdImageAvifCtx`.
pub(crate) fn gd_image_avif_ctx(
    _im: &GdImage,
    _outfile: &mut dyn GdIoCtx,
    _quality: i32,
    _speed: i32,
) {
    no_avif_error();
}

/// `gdImageAvifPtr`.
pub(crate) fn gd_image_avif_ptr(_im: &GdImage) -> Option<Vec<u8>> {
    no_avif_error();
    None
}

/// `gdImageAvifPtrEx`.
pub(crate) fn gd_image_avif_ptr_ex(_im: &GdImage, _quality: i32, _speed: i32) -> Option<Vec<u8>> {
    no_avif_error();
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libgd::gd::gd_image_create_true_color;
    use crate::libgd::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx};

    #[test]
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    fn readers_return_nothing() {
        let data = b"\0\0\0\x1cftypavif";
        assert!(gd_image_create_from_avif_ptr(data).is_none());
        let mut ctx = gd_new_dynamic_ctx(data.len() as i32, Some(data.to_vec()));
        assert!(gd_image_create_from_avif_ctx(&mut ctx).is_none());
    }

    #[test]
    fn writers_write_nothing() {
        let im = gd_image_create_true_color(2, 2).expect("2x2 image");
        assert!(gd_image_avif_ptr(&im).is_none());
        assert!(gd_image_avif_ptr_ex(&im, 50, 6).is_none());
        let mut ctx = gd_new_dynamic_ctx(2048, None);
        gd_image_avif_ctx(&im, &mut ctx, -1, -1);
        assert!(gd_dp_extract_data(&mut ctx).is_empty());
    }
}
