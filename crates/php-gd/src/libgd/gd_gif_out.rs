// Code drawn from ppmtogif.c, from the pbmplus package
//
// Based on GIFENCOD by David Rowley <mgardi@watdscu.waterloo.edu>. A
// Lempel-Zim compression based on "compress".
//
// Modified by Marcel Wijkstra <wijkstra@fwi.uva.nl>
//
// Copyright (C) 1989 by Jef Poskanzer.
//
// Permission to use, copy, modify, and distribute this software and its
// documentation for any purpose and without fee is hereby granted, provided
// that the above copyright notice appear in all copies and that both that
// copyright notice and this permission notice appear in supporting
// documentation.  This software is provided "as is" without express or
// implied warranty.
//
// The Graphics Interchange Format(c) is the Copyright property of
// CompuServe Incorporated.  GIF(sm) is a Service Mark property of
// CompuServe Incorporated.
//
// GIF Image compression - modified 'compress'
//
// Based on: compress.c - File compression ala IEEE Computer, June 1984.
//
// By Authors:  Spencer W. Thomas       (decvax!harpo!utah-cs!utah-gr!thomas)
//              Jim McKie               (decvax!mcvax!jim)
//              Steve Davies            (decvax!vax135!petsd!peora!srd)
//              Ken Turkowski           (decvax!decwrl!turtlevax!ken)
//              James A. Woods          (decvax!ihnp4!ames!jaw)
//              Joe Orost               (decvax!vax135!petsd!joe)
//
// Derived from php-src ext/gd/libgd/gd_gif_out.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! GIF output: `gdImageGifCtx` / `gdImageGifPtr`, `GIFEncode` and the LZW
//! compressor. A truecolor image is written through a temporary palette
//! copy made by `gdImageCreatePaletteFromTrueColor(im, 1, 256)`.
//!
//! The animation writers (`gdImageGifAnim*`) are not ported: neither PHP's
//! ext/gd nor another libgd file PHP builds calls them.

// The casts mirror C's implicit int/long/unsigned char conversions.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::too_many_lines
)]

use super::gd::gd_image_get_pixel;
use super::gd_h::GdImage;
use super::gd_io::{gd_put_buf, gd_put_c};
use super::gd_io_dp::{gd_dp_extract_data, gd_new_dynamic_ctx};
use super::gd_io_h::GdIoCtx;
use super::gd_topal::gd_image_create_palette_from_true_color;

/// `GIFBITS`: a `code_int` holds 2**GIFBITS values and -1.
const GIFBITS: i32 = 12;
const MAXBITS: i32 = GIFBITS;
/// `maxmaxcode`: should NEVER be generated.
const MAXMAXCODE: i32 = 1 << GIFBITS;
/// `HSIZE`: 80% occupancy.
const HSIZE: usize = 5003;
/// `EOF` from stdio.
const EOF: i32 = -1;
/// Marks output as done: after the EOF code no more data is expected.
const CUR_BITS_FINISHED: i32 = -1000;

const MASKS: [u64; 17] = [
    0x0000, 0x0001, 0x0003, 0x0007, 0x000F, 0x001F, 0x003F, 0x007F, 0x00FF, 0x01FF, 0x03FF, 0x07FF,
    0x0FFF, 0x1FFF, 0x3FFF, 0x7FFF, 0xFFFF,
];

/// MAXCODE(`n_bits`)
#[inline]
fn maxcode_of(n_bits: i32) -> i32 {
    (1 << n_bits) - 1
}

/// `GifCtx`: the encoder state (threadsafe since 2.0.28).
struct GifCtx<'a> {
    width: i32,
    height: i32,
    curx: i32,
    cury: i32,
    count_down: i64,
    pass: i32,
    interlace: i32,
    n_bits: i32,
    maxcode: i32,
    htab: Vec<i64>,
    codetab: Vec<u16>,
    /// First unused entry.
    free_ent: i32,
    /// Block compression parameters: after all codes are used up, and
    /// compression rate changes, start over.
    clear_flg: i32,
    // C's offset, in_count and out_count are debugging counters that
    // nothing reads; they are left out.
    g_init_bits: i32,
    g_outfile: &'a mut dyn GdIoCtx,
    clear_code: i32,
    eof_code: i32,
    cur_accum: u64,
    cur_bits: i32,
    a_count: i32,
    accum: [u8; 256],
}

/// `gdImageGifPtr`: the GIF bytes of `im`, or None on failure.
pub(crate) fn gd_image_gif_ptr(im: &GdImage) -> Option<Vec<u8>> {
    let mut out = gd_new_dynamic_ctx(2048, None);
    if gd_image_gif_ctx_inner(im, &mut out) == 0 {
        Some(gd_dp_extract_data(&mut out))
    } else {
        None
    }
}

/// `gdImageGifCtx`: write `im` as a GIF via `out`.
pub(crate) fn gd_image_gif_ctx(im: &GdImage, out: &mut dyn GdIoCtx) {
    gd_image_gif_ctx_inner(im, out);
}

/// _gdImageGifCtx: returns 0 on success, 1 on failure.
fn gd_image_gif_ctx_inner(im: &GdImage, out: &mut dyn GdIoCtx) -> i32 {
    let interlace = im.interlace;

    let pim;
    let tim: &GdImage = if im.true_color != 0 {
        // Expensive, but the only way that produces an acceptable result:
        // mix down to a palette based temporary image.
        let Some(p) = gd_image_create_palette_from_true_color(im, 1, 256) else {
            return 1;
        };
        pim = p;
        &pim
    } else {
        im
    };

    let bits_per_pixel = colorstobpp(tim.colors_total);

    // All set, let's do it.
    gif_encode(
        out,
        tim.sx,
        tim.sy,
        interlace,
        0,
        tim.transparent,
        bits_per_pixel,
        &tim.red,
        &tim.green,
        &tim.blue,
        tim,
    );

    0
}

/// colorstobpp
fn colorstobpp(colors: i32) -> i32 {
    if colors <= 2 {
        1
    } else if colors <= 4 {
        2
    } else if colors <= 8 {
        3
    } else if colors <= 16 {
        4
    } else if colors <= 32 {
        5
    } else if colors <= 64 {
        6
    } else if colors <= 128 {
        7
    } else if colors <= 256 {
        8
    } else {
        0
    }
}

impl GifCtx<'_> {
    /// `BumpPixel`: advance curx/cury to the next pixel, following the
    /// interlace passes.
    fn bump_pixel(&mut self) {
        self.curx += 1;

        // At the end of a scan line, go back to the beginning and move to
        // the next row (or the next row of this interlace pass).
        if self.curx == self.width {
            self.curx = 0;

            if self.interlace == 0 {
                self.cury += 1;
            } else {
                match self.pass {
                    0 => {
                        self.cury += 8;
                        if self.cury >= self.height {
                            self.pass += 1;
                            self.cury = 4;
                        }
                    }
                    1 => {
                        self.cury += 8;
                        if self.cury >= self.height {
                            self.pass += 1;
                            self.cury = 2;
                        }
                    }
                    2 => {
                        self.cury += 4;
                        if self.cury >= self.height {
                            self.pass += 1;
                            self.cury = 1;
                        }
                    }
                    3 => {
                        self.cury += 2;
                    }
                    _ => {}
                }
            }
        }
    }

    /// `GIFNextPixel`: the next pixel of the image, or EOF.
    fn next_pixel(&mut self, im: &GdImage) -> i32 {
        if self.count_down == 0 {
            return EOF;
        }

        self.count_down -= 1;

        let r = gd_image_get_pixel(im, self.curx, self.cury);

        self.bump_pixel();

        r
    }

    /// compress: LZW-compress the image's pixels to the output.
    fn compress(&mut self, init_bits: i32, im: &GdImage) {
        // Set up the globals: g_init_bits - initial number of bits.
        self.g_init_bits = init_bits;

        // Set up the necessary values.
        self.clear_flg = 0;
        self.n_bits = self.g_init_bits;
        self.maxcode = maxcode_of(self.n_bits);

        self.clear_code = 1 << (init_bits - 1);
        self.eof_code = self.clear_code + 1;
        self.free_ent = self.clear_code + 2;

        self.char_init();

        let mut ent = self.next_pixel(im);

        let mut hshift = 0;
        let mut fcode: i64 = HSIZE as i64;
        while fcode < 65536 {
            hshift += 1;
            fcode *= 2;
        }
        hshift = 8 - hshift; // set hash code range bound

        let hsize_reg = HSIZE as i32;
        self.cl_hash(HSIZE); // clear hash table

        self.output(self.clear_code);

        loop {
            let c = self.next_pixel(im);
            if c == EOF {
                break;
            }

            let fcode: i64 = (i64::from(c) << MAXBITS) + i64::from(ent);
            let mut i: i32 = (c << hshift) ^ ent; // xor hashing

            let matched = 'search: {
                if self.htab[i as usize] == fcode {
                    break 'search true;
                } else if self.htab[i as usize] < 0 {
                    // Empty slot.
                    break 'search false;
                }

                // Secondary hash (after G. Knott).
                let mut disp = hsize_reg - i;
                if i == 0 {
                    disp = 1;
                }

                loop {
                    // probe:
                    i -= disp;
                    if i < 0 {
                        i += hsize_reg;
                    }

                    if self.htab[i as usize] == fcode {
                        break 'search true;
                    }

                    if self.htab[i as usize] <= 0 {
                        break 'search false;
                    }
                }
            };

            if matched {
                ent = i32::from(self.codetab[i as usize]);
                continue;
            }

            // nomatch:
            self.output(ent);
            ent = c;
            if self.free_ent < MAXMAXCODE {
                // code -> hashtable
                self.codetab[i as usize] = self.free_ent as u16;
                self.free_ent += 1;
                self.htab[i as usize] = fcode;
            } else {
                self.cl_block();
            }
        }

        // Put out the final code.
        self.output(ent);
        self.output(self.eof_code);
    }

    /// output: emit one `n_bits`-bit code, buffering whole bytes into
    /// packets.
    fn output(&mut self, code: i32) {
        if self.cur_bits == CUR_BITS_FINISHED {
            return;
        }
        self.cur_accum &= MASKS[self.cur_bits as usize];

        if self.cur_bits > 0 {
            self.cur_accum |= (i64::from(code) << self.cur_bits) as u64;
        } else {
            self.cur_accum = i64::from(code) as u64;
        }

        self.cur_bits += self.n_bits;

        while self.cur_bits >= 8 {
            self.char_out((self.cur_accum & 0xff) as u8);
            self.cur_accum >>= 8;
            self.cur_bits -= 8;
        }

        // If the next entry is going to be too big for the code size, then
        // increase it, if possible.
        if self.free_ent > self.maxcode || self.clear_flg != 0 {
            if self.clear_flg != 0 {
                self.n_bits = self.g_init_bits;
                self.maxcode = maxcode_of(self.n_bits);
                self.clear_flg = 0;
            } else {
                self.n_bits += 1;
                if self.n_bits == MAXBITS {
                    self.maxcode = MAXMAXCODE;
                } else {
                    self.maxcode = maxcode_of(self.n_bits);
                }
            }
        }

        if code == self.eof_code {
            // At EOF, write the rest of the buffer.
            while self.cur_bits > 0 {
                self.char_out((self.cur_accum & 0xff) as u8);
                self.cur_accum >>= 8;
                self.cur_bits -= 8;
            }
            // Flag that it's done to prevent re-entry.
            self.cur_bits = CUR_BITS_FINISHED;

            self.flush_char();
        }
    }

    /// `cl_block`: table clear for block compress.
    fn cl_block(&mut self) {
        self.cl_hash(HSIZE);
        self.free_ent = self.clear_code + 2;
        self.clear_flg = 1;

        self.output(self.clear_code);
    }

    /// `cl_hash`: reset the code table.
    fn cl_hash(&mut self, chsize: usize) {
        self.htab[..chsize].fill(-1);
    }

    /// `char_init`: set up the byte output routine.
    fn char_init(&mut self) {
        self.a_count = 0;
    }

    /// `char_out`: add a byte to the current packet, flushing it at 254.
    fn char_out(&mut self, c: u8) {
        self.accum[self.a_count as usize] = c;
        self.a_count += 1;
        if self.a_count >= 254 {
            self.flush_char();
        }
    }

    /// `flush_char`: write the packet and reset the accumulator.
    fn flush_char(&mut self) {
        if self.a_count > 0 {
            gd_put_c(self.a_count as u8, self.g_outfile);
            gd_put_buf(&self.accum[..self.a_count as usize], self.g_outfile);
            self.a_count = 0;
        }
    }
}

/// `GIFEncode`: the `GIF87a`/`GIF89a` stream of one palette image.
#[allow(clippy::too_many_arguments)] // GIFEncode's signature
fn gif_encode(
    fp: &mut dyn GdIoCtx,
    gwidth: i32,
    gheight: i32,
    ginterlace: i32,
    background: i32,
    transparent: i32,
    bits_per_pixel: i32,
    red: &[i32],
    green: &[i32],
    blue: &[i32],
    im: &GdImage,
) {
    let color_map_size = 1usize << bits_per_pixel;

    let rwidth = gwidth;
    let rheight = gheight;
    let left_ofs = 0;
    let top_ofs = 0;

    let resolution = bits_per_pixel;

    // The initial code size.
    let init_code_size = if bits_per_pixel <= 1 {
        2
    } else {
        bits_per_pixel
    };

    // Write the Magic header.
    gd_put_buf(
        if transparent < 0 {
            b"GIF87a"
        } else {
            b"GIF89a"
        },
        fp,
    );

    // Write out the screen width and height.
    gif_put_word(rwidth, fp);
    gif_put_word(rheight, fp);

    // Indicate that there is a global colour map.
    let mut b: i32 = 0x80;
    // OR in the resolution.
    b |= (resolution - 1) << 4;
    // OR in the Bits per Pixel.
    b |= bits_per_pixel - 1;
    // Write it out.
    gd_put_c(b as u8, fp);

    // Write out the Background colour.
    gd_put_c(background as u8, fp);

    // Byte of 0's (future expansion).
    gd_put_c(0, fp);

    // Write out the Global Colour Map.
    for ((&r, &g), &b) in red.iter().zip(green).zip(blue).take(color_map_size) {
        gd_put_c(r as u8, fp);
        gd_put_c(g as u8, fp);
        gd_put_c(b as u8, fp);
    }

    // Write out the extension for the transparent colour index, if
    // necessary.
    if transparent >= 0 {
        gd_put_c(b'!', fp);
        gd_put_c(0xf9, fp);
        gd_put_c(4, fp);
        gd_put_c(1, fp);
        gd_put_c(0, fp);
        gd_put_c(0, fp);
        gd_put_c(transparent as u8, fp);
        gd_put_c(0, fp);
    }

    // Write an Image separator.
    gd_put_c(b',', fp);

    // Write the Image header.
    gif_put_word(left_ofs, fp);
    gif_put_word(top_ofs, fp);
    gif_put_word(gwidth, fp);
    gif_put_word(gheight, fp);

    // Write out whether or not the image is interlaced.
    if ginterlace != 0 {
        gd_put_c(0x40, fp);
    } else {
        gd_put_c(0x00, fp);
    }

    // Write out the initial code size.
    gd_put_c(init_code_size as u8, fp);

    {
        let mut ctx = GifCtx {
            width: gwidth,
            height: gheight,
            curx: 0,
            cury: 0,
            // The number of pixels expected.
            count_down: i64::from(gwidth) * i64::from(gheight),
            // The interlace pass.
            pass: 0,
            interlace: ginterlace,
            n_bits: 0,
            maxcode: 0,
            htab: vec![0; HSIZE],
            codetab: vec![0; HSIZE],
            free_ent: 0,
            clear_flg: 0,
            g_init_bits: 0,
            g_outfile: &mut *fp,
            clear_code: 0,
            eof_code: 0,
            cur_accum: 0,
            cur_bits: 0,
            a_count: 0,
            accum: [0; 256],
        };

        // Go and actually compress the data.
        ctx.compress(init_code_size + 1, im);
    }

    // Write out a Zero-length packet (to end the series).
    gd_put_c(0, fp);

    // Write the GIF file terminator.
    gd_put_c(b';', fp);
}

/// `gifPutWord`: little-endian 16-bit word.
fn gif_put_word(w: i32, out: &mut dyn GdIoCtx) {
    gd_put_c((w & 0xFF) as u8, out);
    gd_put_c(((w >> 8) & 0xFF) as u8, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorstobpp_matches_c() {
        assert_eq!(colorstobpp(0), 1);
        assert_eq!(colorstobpp(2), 1);
        assert_eq!(colorstobpp(3), 2);
        assert_eq!(colorstobpp(5), 3);
        assert_eq!(colorstobpp(16), 4);
        assert_eq!(colorstobpp(17), 5);
        assert_eq!(colorstobpp(64), 6);
        assert_eq!(colorstobpp(128), 7);
        assert_eq!(colorstobpp(256), 8);
        assert_eq!(colorstobpp(257), 0);
    }

    #[test]
    fn maxcode_matches_macro() {
        assert_eq!(maxcode_of(3), 7);
        assert_eq!(maxcode_of(9), 511);
        assert_eq!(maxcode_of(12), 4095);
    }
}

/// Test helpers shared with `gd_gif_in`'s tests: a Vec-backed ctx and the
/// images the C vectors were made from.
#[cfg(test)]
pub(crate) mod test_support {
    use super::super::gd::gd_image_create;
    use super::super::gd_h::GdImage;
    use super::super::gd_io_h::GdIoCtx;

    /// A seekable in-memory ctx, like `gd_io_dp.c`'s.
    #[derive(Debug, Default)]
    pub(crate) struct VecCtx {
        pub(crate) data: Vec<u8>,
        pub(crate) pos: usize,
    }

    impl VecCtx {
        pub(crate) fn reader(data: &[u8]) -> Self {
            VecCtx {
                data: data.to_vec(),
                pos: 0,
            }
        }
    }

    impl GdIoCtx for VecCtx {
        fn get_c(&mut self) -> i32 {
            match self.data.get(self.pos) {
                Some(&b) => {
                    self.pos += 1;
                    i32::from(b)
                }
                None => -1,
            }
        }

        fn get_buf(&mut self, buf: &mut [u8]) -> i32 {
            let remain = self.data.len().saturating_sub(self.pos);
            let n = remain.min(buf.len());
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            i32::try_from(n).unwrap_or(i32::MAX)
        }

        fn put_c(&mut self, c: i32) {
            self.put_buf(&[c.to_le_bytes()[0]]);
        }

        fn put_buf(&mut self, buf: &[u8]) -> i32 {
            let end = self.pos + buf.len();
            if self.data.len() < end {
                self.data.resize(end, 0);
            }
            self.data[self.pos..end].copy_from_slice(buf);
            self.pos = end;
            i32::try_from(buf.len()).unwrap_or(i32::MAX)
        }

        fn seek(&mut self, pos: i32) -> i32 {
            match usize::try_from(pos) {
                Ok(p) => {
                    if self.data.len() < p {
                        self.data.resize(p, 0);
                    }
                    self.pos = p;
                    1
                }
                Err(_) => 0,
            }
        }

        fn tell(&mut self) -> i64 {
            i64::try_from(self.pos).unwrap_or(i64::MAX)
        }
    }

    /// `(x + y) % 3`
    pub(crate) fn f1(x: i32, y: i32) -> i32 {
        (x + y) % 3
    }

    /// `(x * 7 + y * 13) % 200`
    pub(crate) fn f2(x: i32, y: i32) -> i32 {
        (x * 7 + y * 13) % 200
    }

    /// Every pixel 1.
    pub(crate) fn f3(_x: i32, _y: i32) -> i32 {
        1
    }

    /// A palette image as the C harness built it: pixels `f(x, y)`,
    /// palette `red = i, green = 255 - i, blue = (i * 7) & 255` for all
    /// 256 entries, `n` colours counted.
    pub(crate) fn test_image(
        w: i32,
        h: i32,
        interlace: i32,
        transparent: i32,
        n: i32,
        f: fn(i32, i32) -> i32,
    ) -> Box<GdImage> {
        let mut im = gd_image_create(w, h).expect("gd_image_create");
        for y in 0..h {
            for x in 0..w {
                im.pixels[y as usize][x as usize] = u8::try_from(f(x, y)).expect("index");
            }
        }
        for i in 0..256i32 {
            let k = i as usize;
            im.red[k] = i;
            im.green[k] = 255 - i;
            im.blue[k] = (i * 7) & 255;
        }
        im.colors_total = n;
        im.transparent = transparent;
        im.interlace = interlace;
        im
    }

    /// GIF streams written by C's `GIFEncode` (`gd_gif_out.c`, compiled with stub
    /// pixel access and output) for the test images of `test_image`.
    pub(crate) mod c_vectors {
        #![allow(clippy::unreadable_literal)]

        /// 4x3, interlace 0, transparent -1, 3 colours.
        pub(crate) const GIF_4X3: [u8; 43] = [
            71, 73, 70, 56, 55, 97, 4, 0, 3, 0, 145, 0, 0, 0, 255, 0, 1, 254, 7, 2, 253, 14, 3,
            252, 21, 44, 0, 0, 0, 0, 4, 0, 3, 0, 0, 2, 4, 68, 100, 120, 89, 0, 59,
        ];

        /// 5x5, interlace 1, transparent 2, 3 colours.
        pub(crate) const GIF_5X5_INTERLACED_TRANSPARENT: [u8; 54] = [
            71, 73, 70, 56, 57, 97, 5, 0, 5, 0, 145, 0, 0, 0, 255, 0, 1, 254, 7, 2, 253, 14, 3,
            252, 21, 33, 249, 4, 1, 0, 0, 2, 0, 44, 0, 0, 0, 0, 5, 0, 5, 0, 64, 2, 7, 68, 100, 103,
            130, 234, 221, 10, 0, 59,
        ];

        /// 2x2, interlace 1, transparent -1, 2 colours.
        pub(crate) const GIF_2X2_INTERLACED: [u8; 36] = [
            71, 73, 70, 56, 55, 97, 2, 0, 2, 0, 128, 0, 0, 0, 255, 0, 1, 254, 7, 44, 0, 0, 0, 0, 2,
            0, 2, 0, 64, 2, 3, 76, 0, 5, 0, 59,
        ];

        /// 64x64, interlace 0, transparent -1, 200 colours.
        pub(crate) const GIF_64X64_200: [u8; 2337] = [
            71, 73, 70, 56, 55, 97, 64, 0, 64, 0, 247, 0, 0, 0, 255, 0, 1, 254, 7, 2, 253, 14, 3,
            252, 21, 4, 251, 28, 5, 250, 35, 6, 249, 42, 7, 248, 49, 8, 247, 56, 9, 246, 63, 10,
            245, 70, 11, 244, 77, 12, 243, 84, 13, 242, 91, 14, 241, 98, 15, 240, 105, 16, 239,
            112, 17, 238, 119, 18, 237, 126, 19, 236, 133, 20, 235, 140, 21, 234, 147, 22, 233,
            154, 23, 232, 161, 24, 231, 168, 25, 230, 175, 26, 229, 182, 27, 228, 189, 28, 227,
            196, 29, 226, 203, 30, 225, 210, 31, 224, 217, 32, 223, 224, 33, 222, 231, 34, 221,
            238, 35, 220, 245, 36, 219, 252, 37, 218, 3, 38, 217, 10, 39, 216, 17, 40, 215, 24, 41,
            214, 31, 42, 213, 38, 43, 212, 45, 44, 211, 52, 45, 210, 59, 46, 209, 66, 47, 208, 73,
            48, 207, 80, 49, 206, 87, 50, 205, 94, 51, 204, 101, 52, 203, 108, 53, 202, 115, 54,
            201, 122, 55, 200, 129, 56, 199, 136, 57, 198, 143, 58, 197, 150, 59, 196, 157, 60,
            195, 164, 61, 194, 171, 62, 193, 178, 63, 192, 185, 64, 191, 192, 65, 190, 199, 66,
            189, 206, 67, 188, 213, 68, 187, 220, 69, 186, 227, 70, 185, 234, 71, 184, 241, 72,
            183, 248, 73, 182, 255, 74, 181, 6, 75, 180, 13, 76, 179, 20, 77, 178, 27, 78, 177, 34,
            79, 176, 41, 80, 175, 48, 81, 174, 55, 82, 173, 62, 83, 172, 69, 84, 171, 76, 85, 170,
            83, 86, 169, 90, 87, 168, 97, 88, 167, 104, 89, 166, 111, 90, 165, 118, 91, 164, 125,
            92, 163, 132, 93, 162, 139, 94, 161, 146, 95, 160, 153, 96, 159, 160, 97, 158, 167, 98,
            157, 174, 99, 156, 181, 100, 155, 188, 101, 154, 195, 102, 153, 202, 103, 152, 209,
            104, 151, 216, 105, 150, 223, 106, 149, 230, 107, 148, 237, 108, 147, 244, 109, 146,
            251, 110, 145, 2, 111, 144, 9, 112, 143, 16, 113, 142, 23, 114, 141, 30, 115, 140, 37,
            116, 139, 44, 117, 138, 51, 118, 137, 58, 119, 136, 65, 120, 135, 72, 121, 134, 79,
            122, 133, 86, 123, 132, 93, 124, 131, 100, 125, 130, 107, 126, 129, 114, 127, 128, 121,
            128, 127, 128, 129, 126, 135, 130, 125, 142, 131, 124, 149, 132, 123, 156, 133, 122,
            163, 134, 121, 170, 135, 120, 177, 136, 119, 184, 137, 118, 191, 138, 117, 198, 139,
            116, 205, 140, 115, 212, 141, 114, 219, 142, 113, 226, 143, 112, 233, 144, 111, 240,
            145, 110, 247, 146, 109, 254, 147, 108, 5, 148, 107, 12, 149, 106, 19, 150, 105, 26,
            151, 104, 33, 152, 103, 40, 153, 102, 47, 154, 101, 54, 155, 100, 61, 156, 99, 68, 157,
            98, 75, 158, 97, 82, 159, 96, 89, 160, 95, 96, 161, 94, 103, 162, 93, 110, 163, 92,
            117, 164, 91, 124, 165, 90, 131, 166, 89, 138, 167, 88, 145, 168, 87, 152, 169, 86,
            159, 170, 85, 166, 171, 84, 173, 172, 83, 180, 173, 82, 187, 174, 81, 194, 175, 80,
            201, 176, 79, 208, 177, 78, 215, 178, 77, 222, 179, 76, 229, 180, 75, 236, 181, 74,
            243, 182, 73, 250, 183, 72, 1, 184, 71, 8, 185, 70, 15, 186, 69, 22, 187, 68, 29, 188,
            67, 36, 189, 66, 43, 190, 65, 50, 191, 64, 57, 192, 63, 64, 193, 62, 71, 194, 61, 78,
            195, 60, 85, 196, 59, 92, 197, 58, 99, 198, 57, 106, 199, 56, 113, 200, 55, 120, 201,
            54, 127, 202, 53, 134, 203, 52, 141, 204, 51, 148, 205, 50, 155, 206, 49, 162, 207, 48,
            169, 208, 47, 176, 209, 46, 183, 210, 45, 190, 211, 44, 197, 212, 43, 204, 213, 42,
            211, 214, 41, 218, 215, 40, 225, 216, 39, 232, 217, 38, 239, 218, 37, 246, 219, 36,
            253, 220, 35, 4, 221, 34, 11, 222, 33, 18, 223, 32, 25, 224, 31, 32, 225, 30, 39, 226,
            29, 46, 227, 28, 53, 228, 27, 60, 229, 26, 67, 230, 25, 74, 231, 24, 81, 232, 23, 88,
            233, 22, 95, 234, 21, 102, 235, 20, 109, 236, 19, 116, 237, 18, 123, 238, 17, 130, 239,
            16, 137, 240, 15, 144, 241, 14, 151, 242, 13, 158, 243, 12, 165, 244, 11, 172, 245, 10,
            179, 246, 9, 186, 247, 8, 193, 248, 7, 200, 249, 6, 207, 250, 5, 214, 251, 4, 221, 252,
            3, 228, 253, 2, 235, 254, 1, 242, 255, 0, 249, 44, 0, 0, 0, 0, 64, 0, 64, 0, 0, 8, 254,
            0, 1, 28, 112, 80, 129, 195, 8, 21, 49, 112, 252, 48, 210, 132, 202, 22, 49, 105, 224,
            220, 241, 83, 136, 209, 36, 77, 161, 80, 189, 178, 213, 139, 216, 0, 5, 17, 48, 124,
            48, 209, 130, 198, 14, 33, 73, 160, 92, 241, 82, 134, 205, 28, 61, 129, 16, 61, 178,
            212, 137, 212, 42, 89, 185, 128, 29, 51, 208, 128, 194, 6, 17, 41, 122, 254, 76, 1,
            227, 134, 143, 34, 76, 166, 104, 9, 131, 230, 141, 157, 62, 132, 22, 73, 202, 4, 234,
            148, 171, 90, 188, 134, 9, 72, 0, 225, 130, 135, 18, 44, 102, 232, 8, 130, 228, 137,
            149, 46, 100, 214, 200, 201, 3, 232, 144, 163, 74, 156, 70, 169, 138, 133, 235, 151,
            177, 2, 12, 38, 104, 8, 129, 226, 133, 141, 189, 125, 109, 244, 32, 178, 68, 74, 22,
            48, 103, 220, 212, 225, 51, 72, 81, 36, 76, 159, 76, 181, 162, 181, 75, 88, 0, 4, 15,
            44, 116, 32, 177, 66, 70, 14, 32, 71, 156, 84, 225, 50, 70, 77, 28, 60, 127, 12, 53,
            162, 180, 73, 84, 42, 88, 183, 124, 21, 35, 176, 64, 66, 6, 16, 39, 92, 212, 224, 49,
            36, 247, 238, 33, 74, 162, 96, 249, 98, 166, 13, 157, 61, 130, 18, 65, 186, 228, 169,
            20, 171, 89, 186, 130, 9, 36, 104, 16, 161, 66, 134, 14, 33, 74, 164, 104, 17, 163, 70,
            142, 30, 65, 254, 138, 36, 105, 18, 37, 148, 242, 41, 87, 182, 124, 25, 115, 102, 205,
            155, 57, 119, 10, 5, 90, 244, 104, 210, 165, 77, 159, 70, 157, 90, 245, 106, 214, 173,
            93, 125, 21, 214, 88, 101, 157, 69, 150, 89, 104, 169, 197, 150, 91, 112, 201, 69, 151,
            93, 120, 233, 197, 151, 95, 131, 21, 118, 88, 98, 139, 53, 246, 88, 100, 147, 85, 118,
            89, 102, 155, 117, 246, 89, 104, 163, 149, 38, 26, 105, 166, 161, 166, 26, 107, 174,
            193, 38, 27, 109, 182, 225, 166, 27, 111, 193, 13, 87, 220, 113, 201, 45, 215, 220,
            115, 209, 77, 87, 208, 65, 9, 45, 212, 208, 67, 17, 221, 65, 228, 118, 21, 93, 148,
            209, 70, 29, 125, 20, 210, 72, 37, 157, 148, 30, 75, 46, 193, 36, 19, 77, 54, 225, 164,
            19, 79, 62, 209, 103, 20, 82, 74, 49, 229, 20, 84, 249, 65, 37, 21, 85, 86, 97, 165,
            21, 87, 94, 129, 37, 214, 129, 103, 165, 181, 86, 91, 111, 197, 53, 87, 93, 119, 229,
            5, 24, 133, 132, 25, 134, 152, 98, 140, 57, 150, 161, 99, 144, 73, 70, 153, 101, 152,
            105, 198, 153, 103, 160, 157, 88, 218, 105, 169, 173, 214, 218, 107, 177, 205, 86, 219,
            109, 190, 209, 40, 28, 113, 198, 33, 167, 28, 115, 57, 50, 231, 28, 116, 210, 13, 244,
            163, 117, 66, 102, 87, 36, 119, 74, 126, 215, 164, 120, 254, 80, 162, 167, 18, 149,
            236, 93, 249, 158, 123, 89, 198, 199, 229, 80, 245, 129, 137, 223, 152, 251, 161, 233,
            223, 154, 1, 186, 73, 32, 130, 114, 46, 88, 167, 131, 184, 216, 249, 96, 158, 18, 6,
            86, 161, 159, 24, 6, 186, 161, 161, 30, 38, 26, 34, 163, 36, 162, 8, 233, 138, 147,
            186, 88, 12, 165, 47, 94, 42, 227, 111, 53, 114, 138, 227, 167, 59, 146, 234, 99, 117,
            65, 98, 119, 228, 68, 73, 122, 199, 100, 120, 224, 57, 57, 94, 148, 230, 169, 87, 101,
            123, 88, 194, 183, 229, 124, 68, 125, 121, 159, 152, 250, 157, 217, 159, 154, 0, 94,
            64, 108, 155, 3, 194, 153, 224, 156, 12, 58, 139, 103, 132, 123, 10, 214, 231, 133,
            128, 106, 88, 104, 135, 136, 130, 72, 130, 182, 139, 142, 232, 104, 138, 145, 178, 72,
            174, 165, 49, 102, 10, 220, 166, 55, 122, 170, 227, 168, 61, 154, 10, 239, 169, 241,
            14, 169, 29, 189, 221, 45, 153, 47, 172, 228, 73, 57, 235, 122, 86, 226, 42, 176, 124,
            93, 22, 236, 131, 151, 246, 133, 89, 102, 176, 11, 255, 199, 166, 128, 111, 22, 56,
            177, 178, 13, 222, 9, 161, 158, 19, 106, 188, 4, 159, 22, 254, 57, 232, 181, 32, 127,
            168, 168, 136, 141, 150, 136, 50, 184, 45, 86, 10, 35, 166, 51, 190, 140, 133, 166, 54,
            118, 26, 106, 187, 53, 83, 7, 228, 254, 117, 58, 175, 90, 175, 207, 175, 62, 25, 116,
            191, 44, 77, 73, 52, 192, 239, 105, 137, 52, 175, 6, 59, 13, 172, 194, 105, 74, 93,
            108, 196, 86, 203, 25, 167, 130, 116, 102, 253, 44, 198, 93, 79, 203, 241, 216, 31, 31,
            106, 246, 182, 38, 171, 13, 233, 163, 42, 74, 218, 118, 185, 45, 199, 157, 110, 204,
            119, 211, 92, 170, 222, 168, 202, 187, 51, 119, 72, 246, 236, 106, 120, 130, 243, 107,
            248, 191, 182, 230, 58, 112, 210, 189, 30, 252, 244, 153, 102, 242, 23, 249, 195, 84,
            31, 123, 57, 197, 203, 106, 13, 109, 198, 158, 139, 109, 109, 161, 132, 114, 40, 58,
            201, 104, 119, 139, 122, 202, 225, 186, 109, 174, 203, 175, 219, 205, 238, 168, 162,
            242, 56, 59, 206, 124, 171, 154, 123, 171, 247, 234, 27, 171, 208, 254, 214, 106, 180,
            150, 194, 47, 206, 180, 175, 8, 39, 47, 44, 195, 83, 51, 150, 196, 146, 149, 57, 139,
            65, 104, 115, 92, 147, 214, 198, 172, 231, 49, 237, 101, 75, 100, 221, 59, 217, 183,
            84, 183, 50, 24, 177, 14, 110, 232, 130, 153, 249, 102, 166, 190, 119, 237, 45, 85,
            243, 98, 149, 189, 126, 246, 36, 249, 13, 238, 119, 246, 11, 152, 226, 118, 181, 63,
            227, 61, 78, 121, 195, 106, 152, 128, 38, 87, 53, 100, 97, 174, 98, 204, 218, 90, 180,
            192, 70, 173, 142, 101, 15, 91, 254, 33, 59, 155, 103, 72, 151, 54, 111, 165, 78, 101,
            226, 122, 219, 185, 232, 166, 46, 153, 165, 207, 93, 54, 251, 160, 17, 106, 215, 183,
            247, 141, 48, 112, 251, 146, 85, 253, 138, 166, 66, 93, 17, 172, 120, 83, 104, 220,
            175, 18, 6, 67, 0, 210, 208, 121, 87, 43, 96, 14, 167, 215, 185, 5, 46, 176, 90, 13, 4,
            226, 232, 74, 86, 196, 239, 177, 173, 130, 227, 115, 157, 6, 53, 184, 46, 14, 66, 145,
            118, 57, 115, 31, 207, 224, 71, 194, 44, 210, 143, 86, 122, 64, 36, 226, 242, 199, 66,
            165, 241, 239, 120, 101, 148, 28, 196, 106, 248, 188, 5, 221, 48, 122, 8, 220, 161,
            215, 122, 8, 58, 7, 6, 145, 136, 222, 91, 219, 106, 142, 24, 190, 11, 46, 81, 110, 77,
            140, 93, 7, 163, 72, 69, 65, 138, 48, 20, 127, 219, 157, 9, 125, 55, 52, 224, 221, 207,
            139, 196, 19, 99, 255, 160, 102, 149, 72, 50, 79, 128, 149, 187, 164, 230, 46, 150, 64,
            30, 126, 238, 122, 14, 244, 228, 28, 35, 104, 58, 82, 174, 142, 101, 24, 100, 34, 236,
            206, 215, 193, 85, 2, 178, 125, 33, 140, 101, 252, 128, 70, 203, 45, 46, 242, 104, 60,
            193, 37, 227, 154, 54, 70, 255, 69, 237, 151, 148, 179, 33, 244, 134, 169, 67, 13, 176,
            81, 129, 97, 131, 227, 15, 203, 198, 61, 110, 73, 208, 153, 120, 254, 108, 89, 30, 51,
            88, 183, 62, 62, 49, 111, 236, 3, 225, 237, 180, 89, 200, 88, 25, 146, 112, 135, 11,
            30, 56, 191, 168, 75, 72, 254, 79, 146, 205, 11, 2, 48, 213, 137, 53, 3, 190, 211, 152,
            12, 156, 231, 246, 32, 104, 79, 123, 54, 19, 124, 207, 84, 34, 249, 248, 232, 68, 188,
            173, 15, 94, 216, 20, 168, 223, 116, 183, 205, 222, 105, 81, 145, 10, 93, 33, 67, 201,
            201, 20, 23, 146, 241, 161, 232, 164, 100, 26, 113, 40, 61, 206, 193, 147, 147, 199,
            140, 35, 61, 57, 90, 58, 35, 130, 52, 159, 209, 68, 37, 236, 166, 233, 71, 128, 162,
            84, 165, 86, 4, 28, 239, 14, 138, 194, 162, 165, 48, 113, 226, 108, 161, 227, 110, 122,
            78, 25, 78, 180, 146, 5, 84, 99, 79, 139, 185, 201, 160, 106, 244, 129, 66, 44, 170,
            29, 41, 72, 193, 36, 238, 83, 154, 27, 252, 231, 73, 165, 88, 197, 65, 142, 240, 138,
            83, 157, 31, 66, 109, 217, 197, 225, 141, 243, 145, 47, 196, 233, 242, 188, 154, 78,
            176, 242, 52, 147, 212, 123, 163, 15, 201, 182, 189, 141, 166, 181, 142, 162, 68, 162,
            248, 90, 199, 207, 84, 82, 243, 143, 21, 152, 107, 43, 179, 201, 210, 130, 158, 176,
            150, 87, 101, 228, 124, 26, 9, 198, 114, 242, 50, 134, 1, 44, 236, 78, 49, 73, 204, 29,
            106, 178, 122, 242, 100, 12, 44, 90, 65, 121, 207, 163, 186, 149, 178, 60, 8, 8, 0, 59,
        ];
    }
}

#[cfg(test)]
mod c_output_tests {
    use super::test_support::{c_vectors, f1, f2, f3, test_image, VecCtx};
    use super::*;

    fn encode(im: &GdImage) -> Vec<u8> {
        let mut out = VecCtx::default();
        gd_image_gif_ctx(im, &mut out);
        out.data
    }

    #[test]
    fn matches_c_small() {
        assert_eq!(encode(&test_image(4, 3, 0, -1, 3, f1)), c_vectors::GIF_4X3);
    }

    #[test]
    fn matches_c_interlaced_transparent() {
        assert_eq!(
            encode(&test_image(5, 5, 1, 2, 3, f1)),
            c_vectors::GIF_5X5_INTERLACED_TRANSPARENT
        );
    }

    #[test]
    fn matches_c_interlaced_two_rows() {
        // Height 2 interlaced: C's pass logic reads row 4 (off the image,
        // so 0) in place of row 1.
        assert_eq!(
            encode(&test_image(2, 2, 1, -1, 2, f3)),
            c_vectors::GIF_2X2_INTERLACED
        );
    }

    #[test]
    fn matches_c_code_width_growth() {
        assert_eq!(
            encode(&test_image(64, 64, 0, -1, 200, f2)),
            c_vectors::GIF_64X64_200
        );
    }
}
