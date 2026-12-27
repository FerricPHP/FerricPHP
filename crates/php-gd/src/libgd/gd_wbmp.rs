// WBMP: Wireless Bitmap Type 0: B/W, Uncompressed Bitmap
// Specification of the WBMP format can be found in the file:
// SPEC-WAESpec-19990524.pdf
// You can download the WAP specification on: http://www.wapforum.com/
//
// gd_wbmp.c
//
// Copyright (C) Johan Van den Brande (johan@vandenbrande.com)
//
// Fixed: gdImageWBMPPtr, gdImageWBMP
//
// Recoded: gdImageWBMPCtx for use with my wbmp library
// (wbmp library included, but you can find the latest distribution
// at http://www.vandenbrande.com/wbmp)
//
// Implemented: gdImageCreateFromWBMPCtx, gdImageCreateFromWBMP
//
//--------------------------------------------------------------------------
//
// Parts of this code are from Maurice Smurlo.
//
//
//* Copyright (C) Maurice Szmurlo --- T-SIT --- January 2000
//* (Maurice.Szmurlo@info.unicaen.fr)
//*
//* Permission to use, copy, modify, and distribute this software and its
//* documentation for any purpose and without fee is hereby granted, provided
//* that the above copyright notice appear in all copies and that both that
//* copyright notice and this permission notice appear in supporting
//* documentation.  This software is provided "as is" without express or
//* implied warranty.
//
//--------------------------------------------------------------------------
// Parts of this code are inspired by  'pbmtowbmp.c' and 'wbmptopbm.c' by
// Terje Sannum <terje@looplab.com>.
//
//* Permission to use, copy, modify, and distribute this software and its
//* documentation for any purpose and without fee is hereby granted, provided
//* that the above copyright notice appear in all copies and that both that
//* copyright notice and this permission notice appear in supporting
//* documentation.  This software is provided "as is" without express or
//* implied warranty.
//
//--------------------------------------------------------------------------
//
// Todo:
//
// gdCreateFromWBMP function for reading WBMP files
//
//--------------------------------------------------------------------------
//
// Derived from php-src ext/gd/libgd/gd_wbmp.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! WBMP IO: read and write WBMP images through [`super::wbmp`].

use std::io::{Read, Seek, Write};

use super::gd::{
    gd_error, gd_image_color_allocate, gd_image_create, gd_image_get_pixel, gd_image_set_pixel,
};
use super::gd_h::GdImage;
use super::gd_io::{gd_get_c, gd_put_c};
use super::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx, gd_new_dynamic_ctx_ex};
use super::gd_io_file::gd_new_file_ctx;
use super::gd_io_h::GdIoCtx;
use super::wbmp::{createwbmp, readwbmp, writewbmp, WBMP_BLACK, WBMP_WHITE};

/// gdImageWBMPCtx: writes the image as a wbmp; `fg` is the index of the
/// foreground color, any other value is background.
pub(crate) fn gd_image_wbmp_ctx(image: &mut GdImage, fg: i32, out: &mut dyn GdIoCtx) {
    gd_image_wbmp_ctx_inner(image, fg, out);
}

/// _gdImageWBMPCtx: returns 0 on success, 1 on failure.
fn gd_image_wbmp_ctx_inner(image: &mut GdImage, fg: i32, out: &mut dyn GdIoCtx) -> i32 {
    // create the WBMP
    let Some(mut wbmp) = createwbmp(image.sx, image.sy, WBMP_WHITE) else {
        gd_error("Could not create WBMP\n");
        return 1;
    };

    // fill up the WBMP structure
    let mut pos = 0usize;
    for y in 0..image.sy {
        for x in 0..image.sx {
            if gd_image_get_pixel(image, x, y) == fg {
                wbmp.bitmap[pos] = WBMP_BLACK;
            }
            pos += 1;
        }
    }

    // write the WBMP to a gd file descriptor (gd_putout: gdPutC)
    if writewbmp(&wbmp, &mut |c| gd_put_c(c as u8, out)) != 0 {
        gd_error("Could not save WBMP\n");
        return 1;
    }
    0
}

/// gdImageCreateFromWBMPCtx
pub(crate) fn gd_image_create_from_wbmp_ctx(infile: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    // gd_getin: gdGetC
    let wbmp = readwbmp(&mut || gd_get_c(infile))?;

    let mut im = gd_image_create(wbmp.width, wbmp.height)?;

    // create the background color
    let white = gd_image_color_allocate(&mut im, 255, 255, 255);
    // create foreground color
    let black = gd_image_color_allocate(&mut im, 0, 0, 0);

    // fill in image (in a wbmp 1 = white/ 0 = black)
    let mut pos = 0usize;
    for row in 0..wbmp.height {
        for col in 0..wbmp.width {
            let c = if wbmp.bitmap[pos] == WBMP_WHITE {
                white
            } else {
                black
            };
            pos += 1;
            gd_image_set_pixel(&mut im, col, row, c);
        }
    }
    Some(im)
}

/// gdImageCreateFromWBMP
pub(crate) fn gd_image_create_from_wbmp<F: Read + Write + Seek>(
    in_file: F,
) -> Option<Box<GdImage>> {
    let mut input = gd_new_file_ctx(in_file);
    gd_image_create_from_wbmp_ctx(&mut input)
}

/// gdImageCreateFromWBMPPtr
pub(crate) fn gd_image_create_from_wbmp_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    let size = i32::try_from(data.len()).ok()?;
    let mut input = gd_new_dynamic_ctx_ex(size, Some(data.to_vec()), false);
    gd_image_create_from_wbmp_ctx(&mut input)
}

/// gdImageWBMP
pub(crate) fn gd_image_wbmp<F: Read + Write + Seek>(im: &mut GdImage, fg: i32, out_file: F) {
    let mut out = gd_new_file_ctx(out_file);
    gd_image_wbmp_ctx(im, fg, &mut out);
}

/// gdImageWBMPPtr
pub(crate) fn gd_image_wbmp_ptr(im: &mut GdImage, fg: i32) -> Option<Vec<u8>> {
    let mut out = gd_new_dynamic_ctx(2048, None);
    if gd_image_wbmp_ctx_inner(im, fg, &mut out) == 0 {
        Some(gd_dp_extract_data(&mut out))
    } else {
        None
    }
}
