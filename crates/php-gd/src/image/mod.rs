// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! ext/gd's view of libgd: [`Image`] owns an image of the Rust port of the
//! libgd php-src bundles ([`crate::libgd`]) and makes the libgd calls gd.c
//! makes, with gd.c's arguments.
//!
//! The methods take `&self` even when they change the image: gd.c passes
//! one image twice (`imagecopy($im, $im, ...)`), which the port's `*_self`
//! functions take as one `&mut`. An image draws with another through its
//! brush and tile, which C keeps as pointers, so that later changes to the
//! brush show in later strokes; the port's image keeps a copy, which is
//! refreshed from the live image before each stroke that uses it.

// The parameter names follow libgd's prototypes.
#![allow(clippy::many_single_char_names, clippy::too_many_arguments)]

pub mod errors;
mod io;

use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::io::Write;
use std::rc::Rc;

use crate::libgd::gd_h::{
    GdFont, GdFtStringExtra, GdImage, GD_BRUSHED, GD_FTEX_LINESPACE, GD_MAX_COLORS,
    GD_QUANT_JQUANT, GD_STYLED_BRUSHED, GD_TILED,
};
use crate::libgd::{
    gd, gd_bmp, gd_color_match, gd_crop, gd_filter, gd_gd, gd_gd2, gd_gif_in, gd_gif_out, gd_h,
    gd_interpolation, gd_io_file, gd_jpeg, gd_png, gd_tga, gd_topal, gd_transform, gd_wbmp,
    gd_webp, gd_xbm, gdfontg, gdfontl, gdfontmb, gdfonts, gdfontt, gdft, gdxpm,
};

pub use crate::libgd::gd_h::{GdPoint as Point, GdRect as Rect};

/// `gdAntiAliased`.
pub const GD_ANTI_ALIASED: i32 = gd_h::GD_ANTI_ALIASED;

/// A libgd image (`gdImagePtr`).
pub struct Image {
    im: RefCell<Box<GdImage>>,
    /// Bumped by every change, so that a copy of this image used as another
    /// image's brush or tile knows when it is stale.
    generation: Cell<u64>,
    brush: RefCell<Option<Link>>,
    tile: RefCell<Option<Link>>,
}

/// The image another image draws with (`im->brush`, `im->tile`).
struct Link {
    /// The brush or tile; `None` when it is the image itself.
    source: Option<Rc<Image>>,
    /// The source's generation when the copy was taken.
    generation: u64,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Image")
            .field("sx", &self.width())
            .field("sy", &self.height())
            .field("truecolor", &self.is_truecolor())
            .finish_non_exhaustive()
    }
}

/// A decoder of [`Image::decode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoder {
    /// `gdImageCreateFromPngPtr`.
    Png,
    /// `gdImageCreateFromGifPtr`.
    Gif,
    /// `gdImageCreateFromJpegPtrEx` (`ignore_warning`).
    Jpeg(bool),
    /// `gdImageCreateFromWebpPtr`.
    Webp,
    /// `gdImageCreateFromWBMPPtr`.
    Wbmp,
    /// `gdImageCreateFromGdPtr`.
    Gd,
    /// `gdImageCreateFromGd2Ptr`.
    Gd2,
    /// `gdImageCreateFromGd2PartPtr(x, y, w, h)`.
    Gd2Part(i32, i32, i32, i32),
    /// `gdImageCreateFromBmpPtr`.
    Bmp,
    /// `gdImageCreateFromTgaPtr`.
    Tga,
    /// `gdImageCreateFromXbm`, which reads a `FILE *`.
    Xbm,
}

/// An encoder of [`Image::encode`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Encoder {
    /// `gdImagePngCtxEx(level)`.
    Png(i32),
    /// `gdImageGifCtx`.
    Gif,
    /// `gdImageJpegCtx(quality)`.
    Jpeg(i32),
    /// `gdImageWebpCtx(quality)`.
    Webp(i32),
    /// `gdImageWBMPCtx(foreground)`.
    Wbmp(i32),
    /// `gdImageBmpCtx(compression)`.
    Bmp(bool),
    /// `gdImageXbmCtx(file_name, foreground)`.
    Xbm(Vec<u8>, i32),
    /// `gdImageGd`.
    Gd,
    /// `gdImageGd2(chunk_size, fmt)`.
    Gd2(i32, i32),
}

/// A copy of `im` without its own brush and tile (which a brush stroke
/// never reads), so that copying a brush does not copy a chain of them.
fn detached(im: &mut GdImage) -> Box<GdImage> {
    let (brush, tile) = (im.brush.take(), im.tile.take());
    let copy = Box::new(im.clone());
    im.brush = brush;
    im.tile = tile;
    copy
}

/// The bytes of `s` before its first NUL, as C's `char *` sees them.
fn c_str(s: &[u8]) -> &[u8] {
    s.split(|&b| b == 0).next().unwrap_or_default()
}

impl Image {
    fn wrap(im: Box<GdImage>) -> Image {
        Image {
            im: RefCell::new(im),
            generation: Cell::new(0),
            brush: RefCell::new(None),
            tile: RefCell::new(None),
        }
    }

    fn get(&self) -> Ref<'_, Box<GdImage>> {
        self.im.borrow()
    }

    fn get_mut(&self) -> RefMut<'_, Box<GdImage>> {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.im.borrow_mut()
    }

    /// The image, to draw on in `color`, with the brush or tile that color
    /// strokes with brought up to date.
    fn draw(&self, color: i32) -> RefMut<'_, Box<GdImage>> {
        if color == GD_BRUSHED || color == GD_STYLED_BRUSHED {
            self.refresh(&self.brush, true);
        } else if color == GD_TILED {
            self.refresh(&self.tile, false);
        }
        self.get_mut()
    }

    /// Replaces the copy of a brush (or tile) that changed since it was taken.
    fn refresh(&self, slot: &RefCell<Option<Link>>, brush: bool) {
        let mut slot = slot.borrow_mut();
        let Some(link) = slot.as_mut() else {
            return;
        };
        let generation = link
            .source
            .as_ref()
            .map_or(self.generation.get(), |s| s.generation.get());
        if generation == link.generation {
            return;
        }
        link.generation = generation;
        let copy = match &link.source {
            Some(s) => detached(&mut s.im.borrow_mut()),
            None => detached(&mut self.im.borrow_mut()),
        };
        let mut im = self.im.borrow_mut();
        if brush {
            im.brush = Some(copy);
        } else {
            im.tile = Some(copy);
        }
    }

    /// `gdImageSetBrush` (`brush`) or `gdImageSetTile`.
    fn link(&self, slot: &RefCell<Option<Link>>, source: &Rc<Image>, brush: bool) {
        let itself = std::ptr::eq(self, &raw const **source);
        let copy = if itself {
            detached(&mut self.im.borrow_mut())
        } else {
            detached(&mut source.im.borrow_mut())
        };
        if brush {
            gd::gd_image_set_brush(&mut self.get_mut(), &copy);
        } else {
            gd::gd_image_set_tile(&mut self.get_mut(), &copy);
        }
        let generation = if itself {
            self.generation.get()
        } else {
            source.generation.get()
        };
        *slot.borrow_mut() = Some(Link {
            source: (!itself).then(|| Rc::clone(source)),
            generation,
        });
    }

    /// `gdImageCreate`.
    pub fn new_palette(sx: i32, sy: i32) -> Option<Image> {
        gd::gd_image_create(sx, sy).map(Image::wrap)
    }

    /// `gdImageCreateTrueColor`.
    pub fn new_truecolor(sx: i32, sy: i32) -> Option<Image> {
        gd::gd_image_create_true_color(sx, sy).map(Image::wrap)
    }

    /// Decodes an image held in memory. `None` when libgd fails (its
    /// messages are queued in [`errors`]) or the data exceeds `INT_MAX`.
    pub fn decode(dec: Decoder, data: &[u8]) -> Option<Image> {
        i32::try_from(data.len()).ok()?;
        let im = match dec {
            Decoder::Png => gd_png::gd_image_create_from_png_ptr(data),
            Decoder::Gif => gd_gif_in::gd_image_create_from_gif_ptr(data),
            Decoder::Jpeg(ignore) => {
                gd_jpeg::gd_image_create_from_jpeg_ptr_ex(data, i32::from(ignore))
            }
            Decoder::Webp => gd_webp::gd_image_create_from_webp_ptr(data),
            Decoder::Wbmp => gd_wbmp::gd_image_create_from_wbmp_ptr(data),
            Decoder::Gd => gd_gd::gd_image_create_from_gd_ptr(data),
            Decoder::Gd2 => gd_gd2::gd_image_create_from_gd2_ptr(data),
            Decoder::Gd2Part(x, y, w, h) => {
                gd_gd2::gd_image_create_from_gd2_part_ptr(data, x, y, w, h)
            }
            Decoder::Bmp => gd_bmp::gd_image_create_from_bmp_ptr(data),
            Decoder::Tga => gd_tga::gd_image_create_from_tga_ptr(data),
            Decoder::Xbm => {
                if data.is_empty() {
                    return None;
                }
                gd_xbm::gd_image_create_from_xbm(std::io::Cursor::new(data.to_vec()))
            }
        };
        im.map(Image::wrap)
    }

    /// Decodes a plain file through libgd's `FILE *` readers
    /// (`gdImageCreateFromPng(fp)` and the rest), which read it as they go,
    /// as `_php_image_create_from()` does for a `PHP_STREAM_IS_STDIO`
    /// stream: the file is never held in memory whole.
    pub fn decode_file(dec: Decoder, file: std::fs::File) -> Option<Image> {
        if dec == Decoder::Xbm {
            return gd_xbm::gd_image_create_from_xbm(file).map(Image::wrap);
        }
        let mut ctx = gd_io_file::gd_new_file_ctx(file);
        let im = match dec {
            Decoder::Png => gd_png::gd_image_create_from_png_ctx(&mut ctx),
            Decoder::Gif => gd_gif_in::gd_image_create_from_gif_ctx(&mut ctx),
            Decoder::Jpeg(ignore) => {
                gd_jpeg::gd_image_create_from_jpeg_ctx_ex(&mut ctx, i32::from(ignore))
            }
            Decoder::Webp => gd_webp::gd_image_create_from_webp_ctx(&mut ctx),
            Decoder::Wbmp => gd_wbmp::gd_image_create_from_wbmp_ctx(&mut ctx),
            Decoder::Gd => gd_gd::gd_image_create_from_gd_ctx(&mut ctx),
            Decoder::Gd2 => gd_gd2::gd_image_create_from_gd2_ctx(&mut ctx),
            Decoder::Gd2Part(x, y, w, h) => {
                gd_gd2::gd_image_create_from_gd2_part_ctx(&mut ctx, x, y, w, h)
            }
            Decoder::Bmp => gd_bmp::gd_image_create_from_bmp_ctx(&mut ctx),
            Decoder::Tga => gd_tga::gd_image_create_from_tga_ctx(&mut ctx),
            Decoder::Xbm => None,
        };
        im.map(Image::wrap)
    }

    /// `gdImageCreateFromXpm(filename)`: libXpm reads the file itself.
    pub fn decode_xpm_file(path: &[u8]) -> Option<Image> {
        gdxpm::gd_image_create_from_xpm(c_str(path)).map(Image::wrap)
    }

    /// Encodes the image into `out`, each of libgd's writes as it makes it.
    pub fn encode(&self, enc: &Encoder, out: &mut dyn Write) -> std::io::Result<()> {
        match enc {
            Encoder::Gd => out.write_all(&gd_gd::gd_image_gd_ptr(&self.get())),
            Encoder::Gd2(cs, fmt) => match gd_gd2::gd_image_gd2_ptr(&self.get(), *cs, *fmt) {
                Some(b) => out.write_all(&b),
                None => Ok(()),
            },
            _ => {
                let mut ctx = io::WriteCtx::new(out);
                match enc {
                    Encoder::Png(level) => {
                        gd_png::gd_image_png_ctx_ex(&self.get(), &mut ctx, *level);
                    }
                    Encoder::Gif => gd_gif_out::gd_image_gif_ctx(&self.get(), &mut ctx),
                    Encoder::Jpeg(q) => gd_jpeg::gd_image_jpeg_ctx(&self.get(), &mut ctx, *q),
                    Encoder::Webp(q) => gd_webp::gd_image_webp_ctx(&self.get(), &mut ctx, *q),
                    Encoder::Wbmp(fg) => {
                        gd_wbmp::gd_image_wbmp_ctx(&mut self.get_mut(), *fg, &mut ctx);
                    }
                    Encoder::Bmp(z) => {
                        gd_bmp::gd_image_bmp_ctx(&self.get(), &mut ctx, i32::from(*z));
                    }
                    Encoder::Xbm(name, fg) => {
                        gd_xbm::gd_image_xbm_ctx(&mut self.get_mut(), c_str(name), *fg, &mut ctx);
                    }
                    Encoder::Gd | Encoder::Gd2(..) => {}
                }
                ctx.finish()
            }
        }
    }

    /// `gdImageSX`.
    pub fn width(&self) -> i32 {
        self.get().sx
    }

    /// `gdImageSY`.
    pub fn height(&self) -> i32 {
        self.get().sy
    }

    /// `gdImageTrueColor`.
    pub fn is_truecolor(&self) -> bool {
        self.get().true_color != 0
    }

    /// `gdImageColorsTotal`.
    pub fn colors_total(&self) -> i32 {
        self.get().colors_total
    }

    /// `gdImageGetTransparent`.
    pub fn transparent(&self) -> i32 {
        self.get().transparent
    }

    /// `gdImageGetInterlaced`.
    pub fn interlaced(&self) -> bool {
        self.get().interlace != 0
    }

    /// `im->AA`.
    pub fn antialias(&self) -> bool {
        self.get().aa != 0
    }

    /// `im->AA = v`.
    pub fn set_antialias_flag(&self, v: bool) {
        self.get_mut().aa = i32::from(v);
    }

    /// `im->interpolation_id`.
    pub fn interpolation_id(&self) -> i32 {
        self.get().interpolation_id
    }

    /// `gdImageResolutionX/Y`.
    pub fn resolution(&self) -> (u32, u32) {
        let im = self.get();
        (im.res_x, im.res_y)
    }

    /// `gdImageRed/Green/Blue/Alpha(im, c)`: for truecolor images the
    /// components of the color value, otherwise palette entry `c`
    /// (`None` outside the 256-entry tables).
    pub fn color_components(&self, c: i32) -> Option<[i32; 4]> {
        let im = self.get();
        if im.true_color != 0 {
            return Some([
                (c >> 16) & 0xff,
                (c >> 8) & 0xff,
                c & 0xff,
                (c >> 24) & 0x7f,
            ]);
        }
        let i = usize::try_from(c).ok().filter(|&i| i < GD_MAX_COLORS)?;
        Some([im.red[i], im.green[i], im.blue[i], im.alpha[i]])
    }

    /// Sets palette entry `i` (`imagecolorset`, `imagegammacorrect`).
    pub fn set_palette_entry(&self, i: i32, rgba: [i32; 4]) {
        let Some(i) = usize::try_from(i).ok().filter(|&i| i < GD_MAX_COLORS) else {
            return;
        };
        let mut im = self.get_mut();
        im.red[i] = rgba[0];
        im.green[i] = rgba[1];
        im.blue[i] = rgba[2];
        im.alpha[i] = rgba[3];
    }

    /// `imagecolorat()`: the raw pixel value when `(x, y)` is inside the
    /// image (`gdImageBoundsSafe`, which honours the clip rectangle).
    pub fn pixel_at(&self, x: i32, y: i32) -> Option<i32> {
        let im = self.get();
        if !gd_h::gd_image_bounds_safe(&im, x, y) {
            return None;
        }
        let (xi, yi) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        if im.true_color != 0 {
            im.tpixels.get(yi)?.get(xi).copied()
        } else {
            im.pixels.get(yi)?.get(xi).map(|&p| i32::from(p))
        }
    }

    /// `gdImageBoundsSafe`.
    pub fn bounds_safe(&self, x: i32, y: i32) -> bool {
        gd_h::gd_image_bounds_safe(&self.get(), x, y)
    }

    /// `gdImageGetPixel`.
    pub fn get_pixel(&self, x: i32, y: i32) -> i32 {
        gd::gd_image_get_pixel(&self.get(), x, y)
    }

    /// `gdImageGetTrueColorPixel`.
    pub fn get_truecolor_pixel(&self, x: i32, y: i32) -> i32 {
        gd::gd_image_get_true_color_pixel(&self.get(), x, y)
    }

    /// `gdImageSetPixel`.
    pub fn set_pixel(&self, x: i32, y: i32, color: i32) {
        gd::gd_image_set_pixel(&mut self.draw(color), x, y, color);
    }

    /// `gdImageSetStyle`.
    pub fn set_style(&self, style: &[i32]) {
        let n = i32::try_from(style.len()).unwrap_or(i32::MAX);
        gd::gd_image_set_style(&mut self.get_mut(), style, n);
    }

    /// `gdImageSetThickness`.
    pub fn set_thickness(&self, t: i32) {
        gd::gd_image_set_thickness(&mut self.get_mut(), t);
    }

    /// `gdImageSetBrush`; later changes to `brush` show in later strokes.
    pub fn set_brush(&self, brush: &Rc<Image>) {
        self.link(&self.brush, brush, true);
    }

    /// `gdImageSetTile`; later changes to `tile` show in later fills.
    pub fn set_tile(&self, tile: &Rc<Image>) {
        self.link(&self.tile, tile, false);
    }

    /// `gdImageSetAntiAliased`.
    pub fn set_antialiased_color(&self, c: i32) {
        gd::gd_image_set_anti_aliased(&mut self.get_mut(), c);
    }

    /// `gdImageAlphaBlending`.
    pub fn alpha_blending(&self, mode: i32) {
        gd::gd_image_alpha_blending(&mut self.get_mut(), mode);
    }

    /// `gdImageSaveAlpha`.
    pub fn save_alpha(&self, v: bool) {
        gd::gd_image_save_alpha(&mut self.get_mut(), i32::from(v));
    }

    /// `gdImageSetClip`.
    pub fn set_clip(&self, x1: i32, y1: i32, x2: i32, y2: i32) {
        gd::gd_image_set_clip(&mut self.get_mut(), x1, y1, x2, y2);
    }

    /// `gdImageGetClip`.
    pub fn clip(&self) -> [i32; 4] {
        let (mut a, mut b, mut c, mut d) = (0, 0, 0, 0);
        gd::gd_image_get_clip(&self.get(), &mut a, &mut b, &mut c, &mut d);
        [a, b, c, d]
    }

    /// `gdImageSetResolution`.
    pub fn set_resolution(&self, x: u32, y: u32) {
        gd::gd_image_set_resolution(&mut self.get_mut(), x, y);
    }

    /// `gdImageInterlace`.
    pub fn set_interlace(&self, v: bool) {
        gd::gd_image_interlace(&mut self.get_mut(), i32::from(v));
    }

    /// `gdImageColorTransparent`.
    pub fn color_transparent(&self, c: i32) {
        gd::gd_image_color_transparent(&mut self.get_mut(), c);
    }

    /// `gdImageSetInterpolationMethod`.
    pub fn set_interpolation(&self, id: i32) -> bool {
        gd_interpolation::gd_image_set_interpolation_method(&mut self.get_mut(), id)
    }

    /// `gdImageColorAllocate`.
    pub fn color_allocate(&self, r: i32, g: i32, b: i32) -> i32 {
        gd::gd_image_color_allocate(&mut self.get_mut(), r, g, b)
    }

    /// `gdImageColorAllocateAlpha`.
    pub fn color_allocate_alpha(&self, r: i32, g: i32, b: i32, a: i32) -> i32 {
        gd::gd_image_color_allocate_alpha(&mut self.get_mut(), r, g, b, a)
    }

    /// `gdImageColorClosest`.
    pub fn color_closest(&self, r: i32, g: i32, b: i32) -> i32 {
        gd::gd_image_color_closest(&self.get(), r, g, b)
    }

    /// `gdImageColorClosestAlpha`.
    pub fn color_closest_alpha(&self, r: i32, g: i32, b: i32, a: i32) -> i32 {
        gd::gd_image_color_closest_alpha(&self.get(), r, g, b, a)
    }

    /// `gdImageColorClosestHWB`.
    pub fn color_closest_hwb(&self, r: i32, g: i32, b: i32) -> i32 {
        gd::gd_image_color_closest_hwb(&self.get(), r, g, b)
    }

    /// `gdImageColorExact`.
    pub fn color_exact(&self, r: i32, g: i32, b: i32) -> i32 {
        gd::gd_image_color_exact(&self.get(), r, g, b)
    }

    /// `gdImageColorExactAlpha`.
    pub fn color_exact_alpha(&self, r: i32, g: i32, b: i32, a: i32) -> i32 {
        gd::gd_image_color_exact_alpha(&self.get(), r, g, b, a)
    }

    /// `gdImageColorResolve`.
    pub fn color_resolve(&self, r: i32, g: i32, b: i32) -> i32 {
        gd::gd_image_color_resolve(&mut self.get_mut(), r, g, b)
    }

    /// `gdImageColorResolveAlpha`.
    pub fn color_resolve_alpha(&self, r: i32, g: i32, b: i32, a: i32) -> i32 {
        gd::gd_image_color_resolve_alpha(&mut self.get_mut(), r, g, b, a)
    }

    /// `gdImageColorDeallocate`.
    pub fn color_deallocate(&self, c: i32) {
        gd::gd_image_color_deallocate(&mut self.get_mut(), c);
    }

    /// `gdImagePaletteCopy(dst, src)`.
    pub fn palette_copy(dst: &Image, src: &Image) {
        if std::ptr::eq(dst, src) {
            gd::gd_image_palette_copy_self(&mut dst.get_mut());
        } else {
            gd::gd_image_palette_copy(&mut dst.get_mut(), &src.get());
        }
    }

    /// `gdImageColorMatch(im1, im2)`: 0 or libgd's negative error code.
    pub fn color_match(im1: &Image, im2: &Image) -> i32 {
        if std::ptr::eq(im1, im2) {
            // One image is not both truecolor and palette: libgd returns its
            // error before touching either.
            let copy = detached(&mut im1.im.borrow_mut());
            return gd_color_match::gd_image_color_match(&copy, &mut im2.get_mut());
        }
        gd_color_match::gd_image_color_match(&im1.get(), &mut im2.get_mut())
    }

    /// `gdImageTrueColorToPalette` with `GD_QUANT_JQUANT`, which gd.c sets
    /// to keep PHP's historical conversion.
    pub fn truecolor_to_palette(&self, dither: bool, colors: i32) -> bool {
        let mut im = self.get_mut();
        gd_topal::gd_image_true_color_to_palette_set_method(&mut im, GD_QUANT_JQUANT, 0);
        gd_topal::gd_image_true_color_to_palette(&mut im, i32::from(dither), colors) != 0
    }

    /// `gdImagePaletteToTrueColor`.
    pub fn palette_to_truecolor(&self) -> bool {
        gd::gd_image_palette_to_true_color(&mut self.get_mut()) != 0
    }

    /// `gdImageLine`.
    pub fn line(&self, x1: i32, y1: i32, x2: i32, y2: i32, c: i32) {
        gd::gd_image_line(&mut self.draw(c), x1, y1, x2, y2, c);
    }

    /// `gdImageDashedLine`.
    pub fn dashed_line(&self, x1: i32, y1: i32, x2: i32, y2: i32, c: i32) {
        gd::gd_image_dashed_line(&mut self.draw(c), x1, y1, x2, y2, c);
    }

    /// `gdImageRectangle`.
    pub fn rectangle(&self, x1: i32, y1: i32, x2: i32, y2: i32, c: i32) {
        gd::gd_image_rectangle(&mut self.draw(c), x1, y1, x2, y2, c);
    }

    /// `gdImageFilledRectangle`.
    pub fn filled_rectangle(&self, x1: i32, y1: i32, x2: i32, y2: i32, c: i32) {
        gd::gd_image_filled_rectangle(&mut self.draw(c), x1, y1, x2, y2, c);
    }

    /// `gdImageArc`.
    pub fn arc(&self, cx: i32, cy: i32, w: i32, h: i32, s: i32, e: i32, c: i32) {
        gd::gd_image_arc(&mut self.draw(c), cx, cy, w, h, s, e, c);
    }

    /// `gdImageFilledArc`.
    pub fn filled_arc(&self, cx: i32, cy: i32, w: i32, h: i32, s: i32, e: i32, c: i32, style: i32) {
        gd::gd_image_filled_arc(&mut self.draw(c), cx, cy, w, h, s, e, c, style);
    }

    /// `gdImageEllipse`.
    pub fn ellipse(&self, cx: i32, cy: i32, w: i32, h: i32, c: i32) {
        gd::gd_image_ellipse(&mut self.draw(c), cx, cy, w, h, c);
    }

    /// `gdImageFilledEllipse`.
    pub fn filled_ellipse(&self, cx: i32, cy: i32, w: i32, h: i32, c: i32) {
        gd::gd_image_filled_ellipse(&mut self.draw(c), cx, cy, w, h, c);
    }

    /// `gdImageFillToBorder`.
    pub fn fill_to_border(&self, x: i32, y: i32, border: i32, c: i32) {
        gd::gd_image_fill_to_border(&mut self.draw(c), x, y, border, c);
    }

    /// `gdImageFill`.
    pub fn fill(&self, x: i32, y: i32, c: i32) {
        gd::gd_image_fill(&mut self.draw(c), x, y, c);
    }

    /// `gdImagePolygon` (`kind` 0), `gdImageOpenPolygon` (-1) or
    /// `gdImageFilledPolygon` (1).
    pub fn polygon(&self, points: &[Point], kind: i32, c: i32) {
        let n = i32::try_from(points.len()).unwrap_or(i32::MAX);
        let mut im = self.draw(c);
        match kind {
            -1 => gd::gd_image_open_polygon(&mut im, points, n, c),
            0 => gd::gd_image_polygon(&mut im, points, n, c),
            _ => gd::gd_image_filled_polygon(&mut im, points, n, c),
        }
    }

    /// `gdImageChar`.
    pub fn draw_char(&self, font: &Font, x: i32, y: i32, ch: i32, color: i32) {
        gd::gd_image_char(&mut self.draw(color), &font.0, x, y, ch, color);
    }

    /// `gdImageCharUp`.
    pub fn draw_char_up(&self, font: &Font, x: i32, y: i32, ch: i32, color: i32) {
        gd::gd_image_char_up(&mut self.draw(color), &font.0, x, y, ch, color);
    }

    /// `gdImageCopy`.
    pub fn copy(dst: &Image, src: &Image, dx: i32, dy: i32, sx: i32, sy: i32, w: i32, h: i32) {
        if std::ptr::eq(dst, src) {
            gd::gd_image_copy_self(&mut dst.get_mut(), dx, dy, sx, sy, w, h);
        } else {
            gd::gd_image_copy(&mut dst.get_mut(), &src.get(), dx, dy, sx, sy, w, h);
        }
    }

    /// `gdImageCopyMerge` (`gray` selects `gdImageCopyMergeGray`).
    pub fn copy_merge(
        dst: &Image,
        src: &Image,
        gray: bool,
        d: (i32, i32),
        s: (i32, i32),
        w: i32,
        h: i32,
        pct: i32,
    ) {
        let same = std::ptr::eq(dst, src);
        let mut im = dst.get_mut();
        match (gray, same) {
            (false, false) => {
                gd::gd_image_copy_merge(&mut im, &src.get(), d.0, d.1, s.0, s.1, w, h, pct);
            }
            (false, true) => gd::gd_image_copy_merge_self(&mut im, d.0, d.1, s.0, s.1, w, h, pct),
            (true, false) => {
                gd::gd_image_copy_merge_gray(&mut im, &src.get(), d.0, d.1, s.0, s.1, w, h, pct);
            }
            (true, true) => {
                gd::gd_image_copy_merge_gray_self(&mut im, d.0, d.1, s.0, s.1, w, h, pct);
            }
        }
    }

    /// `gdImageCopyResized` / `gdImageCopyResampled`.
    pub fn copy_resized(
        dst: &Image,
        src: &Image,
        resample: bool,
        d: (i32, i32),
        s: (i32, i32),
        dsize: (i32, i32),
        ssize: (i32, i32),
    ) {
        let same = std::ptr::eq(dst, src);
        let mut im = dst.get_mut();
        let (dw, dh, sw, sh) = (dsize.0, dsize.1, ssize.0, ssize.1);
        match (resample, same) {
            (false, false) => {
                gd::gd_image_copy_resized(&mut im, &src.get(), d.0, d.1, s.0, s.1, dw, dh, sw, sh);
            }
            (false, true) => {
                gd::gd_image_copy_resized_self(&mut im, d.0, d.1, s.0, s.1, dw, dh, sw, sh);
            }
            (true, false) => {
                gd::gd_image_copy_resampled(
                    &mut im,
                    &src.get(),
                    d.0,
                    d.1,
                    s.0,
                    s.1,
                    dw,
                    dh,
                    sw,
                    sh,
                );
            }
            (true, true) => {
                gd::gd_image_copy_resampled_self(&mut im, d.0, d.1, s.0, s.1, dw, dh, sw, sh);
            }
        }
    }

    /// `gdImageClone`.
    pub fn try_clone(&self) -> Option<Image> {
        gd::gd_image_clone(&self.get()).map(Image::wrap)
    }

    /// `gdImageRotateInterpolated`.
    pub fn rotate(&self, angle: f32, bg: i32) -> Option<Image> {
        gd_interpolation::gd_image_rotate_interpolated(&self.get(), angle, bg).map(Image::wrap)
    }

    /// `gdImageCrop`.
    pub fn crop(&self, r: Rect) -> Option<Image> {
        gd_crop::gd_image_crop(&self.get(), &r).map(Image::wrap)
    }

    /// `gdImageCropAuto`.
    pub fn crop_auto(&self, mode: u32) -> Option<Image> {
        let mode = i32::try_from(mode).unwrap_or(i32::MAX);
        gd_crop::gd_image_crop_auto(&self.get(), mode).map(Image::wrap)
    }

    /// `gdImageCropThreshold`.
    pub fn crop_threshold(&self, color: u32, threshold: f32) -> Option<Image> {
        gd_crop::gd_image_crop_threshold(&self.get(), color, threshold).map(Image::wrap)
    }

    /// `gdImageScale`.
    pub fn scale(&self, w: u32, h: u32) -> Option<Image> {
        gd_interpolation::gd_image_scale(&mut self.get_mut(), w, h).map(Image::wrap)
    }

    /// `gdTransformAffineGetImage`.
    pub fn affine(&self, m: &[f64; 6], clip: Option<Rect>) -> Option<Image> {
        gd_interpolation::gd_transform_affine_get_image(&mut self.get_mut(), clip.as_ref(), m)
            .map(Image::wrap)
    }

    /// `gdImageFlipHorizontal` (1), `gdImageFlipVertical` (2) or
    /// `gdImageFlipBoth` (3).
    pub fn flip(&self, mode: i32) {
        let mut im = self.get_mut();
        match mode {
            1 => gd_transform::gd_image_flip_horizontal(&mut im),
            2 => gd_transform::gd_image_flip_vertical(&mut im),
            _ => gd_transform::gd_image_flip_both(&mut im),
        }
    }

    /// The `imagefilter()` filters implemented by libgd.
    pub fn filter(&self, f: &Filter) -> bool {
        let mut im = self.get_mut();
        let im = &mut **im;
        match f {
            Filter::Negate => gd_filter::gd_image_negate(im),
            Filter::Grayscale => gd_filter::gd_image_gray_scale(im),
            Filter::Brightness(b) => gd_filter::gd_image_brightness(im, *b),
            Filter::Contrast(c) => gd_filter::gd_image_contrast(im, *c),
            Filter::Colorize(r, g, b, a) => gd_filter::gd_image_color(im, *r, *g, *b, *a),
            Filter::EdgeDetect => gd_filter::gd_image_edge_detect_quick(im),
            Filter::Emboss => gd_filter::gd_image_emboss(im),
            Filter::GaussianBlur => gd_filter::gd_image_gaussian_blur(im),
            Filter::SelectiveBlur => gd_filter::gd_image_selective_blur(im),
            Filter::MeanRemoval => gd_filter::gd_image_mean_removal(im),
            Filter::Smooth(w) => gd_filter::gd_image_smooth(im, *w),
            Filter::Pixelate(bs, mode) => gd_filter::gd_image_pixelate(im, *bs, i32::from(*mode)),
            Filter::Scatter(sub, plus, colors) => {
                if colors.is_empty() {
                    gd_filter::gd_image_scatter(im, *sub, *plus)
                } else {
                    gd_filter::gd_image_scatter_color(im, *sub, *plus, colors)
                }
            }
            Filter::Convolution(m, div, offset) => {
                gd_filter::gd_image_convolution(im, m, *div, *offset)
            }
        }
    }

    /// `gdImageStringFT` / `gdImageStringFTEx` (with `linespacing`): draws
    /// on `im` (or only measures when `None`). Returns the bounding box or
    /// libgd's error text.
    pub fn string_ft(
        im: Option<&Image>,
        fg: i32,
        font: &[u8],
        size: f64,
        angle: f64,
        x: i32,
        y: i32,
        text: &[u8],
        linespacing: Option<f64>,
    ) -> Result<[i32; 8], Vec<u8>> {
        let mut brect = [0; 8];
        let mut extra = linespacing.map(|linespacing| GdFtStringExtra {
            flags: GD_FTEX_LINESPACE,
            linespacing,
            ..GdFtStringExtra::default()
        });
        let mut target = im.map(|i| i.draw(fg));
        let target = target.as_mut().map(|t| &mut ***t);
        let r = match extra.as_mut() {
            Some(ex) => gdft::gd_image_string_ft_ex(
                target,
                Some(&mut brect),
                fg,
                font,
                size,
                angle,
                x,
                y,
                text,
                Some(ex),
            ),
            None => gdft::gd_image_string_ft(
                target,
                Some(&mut brect),
                fg,
                font,
                size,
                angle,
                x,
                y,
                text,
            ),
        };
        r.map(|()| brect).map_err(|e| e.as_bytes().to_vec())
    }
}

/// `gdFontCacheShutdown` (`PHP_RSHUTDOWN(gd)`).
pub fn font_cache_shutdown() {
    gdft::gd_font_cache_shutdown();
}

/// The `imagefilter()` filters.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    /// `IMG_FILTER_NEGATE`.
    Negate,
    /// `IMG_FILTER_GRAYSCALE`.
    Grayscale,
    /// `IMG_FILTER_BRIGHTNESS`.
    Brightness(i32),
    /// `IMG_FILTER_CONTRAST`.
    Contrast(f64),
    /// `IMG_FILTER_COLORIZE`.
    Colorize(i32, i32, i32, i32),
    /// `IMG_FILTER_EDGEDETECT`.
    EdgeDetect,
    /// `IMG_FILTER_EMBOSS`.
    Emboss,
    /// `IMG_FILTER_GAUSSIAN_BLUR`.
    GaussianBlur,
    /// `IMG_FILTER_SELECTIVE_BLUR`.
    SelectiveBlur,
    /// `IMG_FILTER_MEAN_REMOVAL`.
    MeanRemoval,
    /// `IMG_FILTER_SMOOTH`.
    Smooth(f32),
    /// `IMG_FILTER_PIXELATE` (block size, advanced mode).
    Pixelate(i32, bool),
    /// `IMG_FILTER_SCATTER` (sub, plus, colors).
    Scatter(i32, i32, Vec<i32>),
    /// `imageconvolution()`.
    Convolution([[f32; 3]; 3], f32, f32),
}

/// The affine matrix helpers of `gd_matrix.c`.
pub mod affine {
    use crate::libgd::gd_matrix;

    fn make(f: impl FnOnce(&mut [f64; 6]) -> bool) -> Option<[f64; 6]> {
        let mut m = [0.0; 6];
        f(&mut m).then_some(m)
    }

    /// `gdAffineTranslate`.
    pub fn translate(x: f64, y: f64) -> Option<[f64; 6]> {
        make(|m| gd_matrix::gd_affine_translate(m, x, y))
    }

    /// `gdAffineScale`.
    pub fn scale(x: f64, y: f64) -> Option<[f64; 6]> {
        make(|m| gd_matrix::gd_affine_scale(m, x, y))
    }

    /// `gdAffineRotate`.
    pub fn rotate(angle: f64) -> Option<[f64; 6]> {
        make(|m| gd_matrix::gd_affine_rotate(m, angle))
    }

    /// `gdAffineShearHorizontal`.
    pub fn shear_horizontal(angle: f64) -> Option<[f64; 6]> {
        make(|m| gd_matrix::gd_affine_shear_horizontal(m, angle))
    }

    /// `gdAffineShearVertical`.
    pub fn shear_vertical(angle: f64) -> Option<[f64; 6]> {
        make(|m| gd_matrix::gd_affine_shear_vertical(m, angle))
    }

    /// `gdAffineConcat`.
    pub fn concat(m1: &[f64; 6], m2: &[f64; 6]) -> Option<[f64; 6]> {
        make(|m| gd_matrix::gd_affine_concat(m, m1, m2))
    }
}

/// A bitmap font (`gdFont`): one of libgd's five built-in fonts or one
/// loaded by `imageloadfont()`.
#[derive(Debug)]
pub struct Font(GdFont);

impl Font {
    /// `php_find_gd_font()` for an integer: 1..=5, clamped to tiny/giant.
    pub fn builtin(n: i64) -> Font {
        Font(
            match n {
                i64::MIN..=1 => gdfontt::gd_font_get_tiny(),
                2 => gdfonts::gd_font_get_small(),
                3 => gdfontmb::gd_font_get_medium_bold(),
                4 => gdfontl::gd_font_get_large(),
                _ => gdfontg::gd_font_get_giant(),
            }
            .clone(),
        )
    }

    /// A font with the given header and glyph bitmap (one byte per pixel).
    pub fn from_parts(nchars: i32, offset: i32, w: i32, h: i32, data: Vec<u8>) -> Font {
        Font(GdFont {
            nchars,
            offset,
            w,
            h,
            data: Cow::Owned(data),
        })
    }

    /// `nchars`.
    pub fn nchars(&self) -> i32 {
        self.0.nchars
    }

    /// `offset`.
    pub fn offset(&self) -> i32 {
        self.0.offset
    }

    /// `w`.
    pub fn width(&self) -> i32 {
        self.0.w
    }

    /// `h`.
    pub fn height(&self) -> i32 {
        self.0.h
    }

    /// The glyph bitmap (`nchars * w * h` bytes).
    pub fn data(&self) -> &[u8] {
        &self.0.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brush_changes_show_in_later_strokes() {
        let im = Image::new_truecolor(4, 1).expect("image");
        let brush = Rc::new(Image::new_truecolor(1, 1).expect("brush"));
        brush.set_pixel(0, 0, 0x00ff_0000);
        im.set_brush(&brush);
        im.set_pixel(0, 0, GD_BRUSHED);
        brush.set_pixel(0, 0, 0x0000_ff00);
        im.set_pixel(2, 0, GD_BRUSHED);
        assert_eq!(im.get_pixel(0, 0), 0x00ff_0000);
        assert_eq!(im.get_pixel(2, 0), 0x0000_ff00);
    }

    #[test]
    fn tile_is_the_live_image() {
        let im = Image::new_truecolor(2, 2).expect("image");
        let tile = Rc::new(Image::new_truecolor(1, 1).expect("tile"));
        im.set_tile(&tile);
        tile.set_pixel(0, 0, 0x0012_3456);
        im.filled_rectangle(0, 0, 1, 1, GD_TILED);
        assert_eq!(im.get_pixel(1, 1), 0x0012_3456);
    }

    #[test]
    fn copy_within_one_image() {
        let im = Image::new_truecolor(4, 1).expect("image");
        im.set_pixel(0, 0, 0x0000_00ff);
        Image::copy(&im, &im, 3, 0, 0, 0, 1, 1);
        assert_eq!(im.get_pixel(3, 0), 0x0000_00ff);
    }

    #[test]
    fn builtin_fonts() {
        let f = Font::builtin(1);
        assert_eq!((f.width(), f.height()), (5, 8));
        assert_eq!(Font::builtin(9).width(), 9);
        let own = Font::from_parts(1, 65, 1, 1, vec![1]);
        assert_eq!(own.data(), [1]);
    }
}
