// Derived from php-src ext/gd/libgd/gd_ss.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! The obsolete source/sink PNG entry points, layered on [`SsCtx`]. PHP
//! always builds with libpng, so only the `HAVE_LIBPNG` branch is ported.

use super::gd_h::GdImage;
use super::gd_io_ss::{gd_new_ss_ctx, GdSink, GdSource};
use super::gd_png::{gd_image_create_from_png_ctx, gd_image_png_ctx};

/// gdImagePngToSink
pub(crate) fn gd_image_png_to_sink<'a>(im: &mut GdImage, out_sink: &'a mut GdSink<'a>) {
    let mut out = gd_new_ss_ctx(None, Some(out_sink));
    gd_image_png_ctx(im, &mut out);
}

/// gdImageCreateFromPngSource
pub(crate) fn gd_image_create_from_png_source<'a>(
    in_source: &'a mut GdSource<'a>,
) -> Option<Box<GdImage>> {
    let mut input = gd_new_ss_ctx(Some(in_source), None);
    gd_image_create_from_png_ctx(&mut input)
}
