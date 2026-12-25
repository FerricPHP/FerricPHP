// Derived from php-src ext/gd/libgd/gd_gif_in.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! GIF input: `gdImageCreateFromGifCtx` / `gdImageCreateFromGifPtr` and
//! the LZW decoder they use.
//!
//! The animated-GIF iterator API (`gdGifReadOpen*`, `gdGifReadNextFrame`,
//! `gdGifReadNextImage`, `gdGifReadCloneImage`, `gdGifIsAnimated*`) is not
//! ported: neither PHP's ext/gd nor another libgd file PHP builds calls it.
//! `gdImageCreateFromGif(FILE *)` is `gd_image_create_from_gif_ctx` over a
//! file ctx.

// The casts mirror C's implicit int/unsigned char conversions.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines
)]

use super::gd::{gd_image_color_transparent, gd_image_create, gd_image_set_pixel};
use super::gd_h::{GdImage, GD_MAX_COLORS};
use super::gd_io::gd_get_buf;
use super::gd_io_dp::gd_new_dynamic_ctx;
use super::gd_io_h::GdIoCtx;

const MAXCOLORMAPSIZE: usize = 256;

const CM_RED: usize = 0;
const CM_GREEN: usize = 1;
const CM_BLUE: usize = 2;

const MAX_LWZ_BITS: i32 = 12;
/// `1 << MAX_LWZ_BITS`
const LWZ_TABLE: usize = 1 << MAX_LWZ_BITS;

const INTERLACE: u8 = 0x40;
const LOCALCOLORMAP: u8 = 0x80;

const STACK_SIZE: usize = (1 << MAX_LWZ_BITS) * 2;

const CSD_BUF_SIZE: usize = 280;

type ColorMap = [[u8; MAXCOLORMAPSIZE]; 3];

/// `BitSet(byte, bit)`
#[inline]
fn bit_set(byte: u8, bit: u8) -> bool {
    (byte & bit) == bit
}

/// `ReadOK(file, buffer, len)`
#[inline]
fn read_ok(fd: &mut dyn GdIoCtx, buffer: &mut [u8]) -> bool {
    gd_get_buf(buffer, fd) == buffer.len() as i32
}

/// `LM_to_uint(a, b)`
#[inline]
fn lm_to_uint(a: u8, b: u8) -> i32 {
    (i32::from(b) << 8) | i32::from(a)
}

/// `CODE_STATIC_DATA`
struct CodeStaticData {
    buf: [u8; CSD_BUF_SIZE],
    curbit: i32,
    lastbit: i32,
    done: bool,
    last_byte: i32,
}

/// `LZW_STATIC_DATA`
struct LzwStaticData {
    fresh: bool,
    code_size: i32,
    set_code_size: i32,
    max_code: i32,
    max_code_size: i32,
    firstcode: i32,
    oldcode: i32,
    clear_code: i32,
    end_code: i32,
    /// `int table[2][1 << MAX_LWZ_BITS]`, flattened so that an index of -1
    /// into `table[1]` lands on `table[0][4095]`, as it does in C's layout.
    table: Vec<i32>,
    stack: Vec<i32>,
    /// Index of `sp` into `stack`.
    sp: usize,
    scd: CodeStaticData,
}

impl LzwStaticData {
    fn new() -> Self {
        LzwStaticData {
            fresh: false,
            code_size: 0,
            set_code_size: 0,
            max_code: 0,
            max_code_size: 0,
            firstcode: 0,
            oldcode: 0,
            clear_code: 0,
            end_code: 0,
            table: vec![0; 2 * LWZ_TABLE],
            stack: vec![0; STACK_SIZE],
            sp: 0,
            scd: CodeStaticData {
                buf: [0; CSD_BUF_SIZE],
                curbit: 0,
                lastbit: 0,
                done: false,
                last_byte: 0,
            },
        }
    }

    #[inline]
    fn t0(&self, code: i32) -> i32 {
        self.table[code as usize]
    }

    #[inline]
    fn t1(&self, code: i32) -> i32 {
        self.table[(LWZ_TABLE as i32 + code) as usize]
    }

    #[inline]
    fn set_t0(&mut self, code: i32, v: i32) {
        self.table[code as usize] = v;
    }

    #[inline]
    fn set_t1(&mut self, code: i32, v: i32) {
        self.table[(LWZ_TABLE as i32 + code) as usize] = v;
    }

    /// Reset the string table: codes below `clear_code` are themselves,
    /// the rest empty.
    fn reset_table(&mut self) {
        let mut i = 0;
        while i < self.clear_code {
            self.set_t0(i, 0);
            self.set_t1(i, i);
            i += 1;
        }
        while i < LWZ_TABLE as i32 {
            self.set_t0(i, 0);
            self.set_t1(i, 0);
            i += 1;
        }
    }

    #[inline]
    fn push(&mut self, v: i32) {
        self.stack[self.sp] = v;
        self.sp += 1;
    }

    #[inline]
    fn pop(&mut self) -> i32 {
        self.sp -= 1;
        self.stack[self.sp]
    }
}

/// `gdImageCreateFromGifPtr`
pub(crate) fn gd_image_create_from_gif_ptr(data: &[u8]) -> Option<Box<GdImage>> {
    let mut input = gd_new_dynamic_ctx(data.len() as i32, Some(data.to_vec()));
    gd_image_create_from_gif_ctx(&mut input)
}

/// `gdImageCreateFromGifCtx`: the first image of a GIF stream, or None.
pub(crate) fn gd_image_create_from_gif_ctx(fd: &mut dyn GdIoCtx) -> Option<Box<GdImage>> {
    let mut transparent: i32 = -1;
    let mut buf = [0u8; 16];
    let mut c = [0u8; 1];
    let mut color_map: ColorMap = [[0; MAXCOLORMAPSIZE]; 3];
    let mut local_color_map: ColorMap = [[0; MAXCOLORMAPSIZE]; 3];
    // 2.0.28: threadsafe storage
    let mut zero_data_block = false;

    if !read_ok(fd, &mut buf[..6]) {
        return None;
    }

    if &buf[..3] != b"GIF" {
        return None;
    }

    // GIF87a or GIF89a
    if &buf[3..6] != b"87a" && &buf[3..6] != b"89a" {
        return None;
    }

    if !read_ok(fd, &mut buf[..7]) {
        return None;
    }

    let bit_pixel_global = 2 << (buf[4] & 0x07);
    let screen_width = lm_to_uint(buf[0], buf[1]);
    let screen_height = lm_to_uint(buf[2], buf[3]);

    let have_global_colormap = bit_set(buf[4], LOCALCOLORMAP); // Global Colormap
    if have_global_colormap && read_color_map(fd, bit_pixel_global, &mut color_map) {
        return None;
    }

    let mut im: Option<Box<GdImage>> = None;

    loop {
        if !read_ok(fd, &mut c) {
            return None;
        }

        if c[0] == b';' {
            // GIF terminator
            break;
        }

        if c[0] == b'!' {
            // Extension
            if !read_ok(fd, &mut c) {
                return None;
            }

            do_extension(fd, i32::from(c[0]), &mut transparent, &mut zero_data_block);
            continue;
        }

        if c[0] != b',' {
            // Not a valid start character
            continue;
        }

        if !read_ok(fd, &mut buf[..9]) {
            return None;
        }

        let use_global_colormap = !bit_set(buf[8], LOCALCOLORMAP);

        let bit_pixel = 1 << ((buf[8] & 0x07) + 1);
        let left = lm_to_uint(buf[0], buf[1]);
        let top = lm_to_uint(buf[2], buf[3]);
        let width = lm_to_uint(buf[4], buf[5]);
        let height = lm_to_uint(buf[6], buf[7]);

        if (left + width) > screen_width || (top + height) > screen_height {
            // Frame is not confined to screen dimension.
            return None;
        }

        let mut img = gd_image_create(width, height)?;

        img.interlace = i32::from(bit_set(buf[8], INTERLACE));
        if use_global_colormap {
            if !have_global_colormap {
                // Still a valid gif, apply a simple default palette as per
                // the spec.
                color_map[CM_RED][1] = 0xff;
                color_map[CM_GREEN][1] = 0xff;
                color_map[CM_BLUE][1] = 0xff;
            }

            // Legacy gdImageCreateFromGif* is intentionally tolerant of
            // out-of-palette LZW results and maps them to colour 0.
            if !read_image(
                &mut img,
                fd,
                width,
                height,
                &color_map,
                0,
                bit_set(buf[8], INTERLACE),
                &mut zero_data_block,
            ) {
                return None;
            }
        } else {
            if read_color_map(fd, bit_pixel, &mut local_color_map) {
                return None;
            }

            if !read_image(
                &mut img,
                fd,
                width,
                height,
                &local_color_map,
                0,
                bit_set(buf[8], INTERLACE),
                &mut zero_data_block,
            ) {
                return None;
            }
        }

        if transparent != -1 {
            gd_image_color_transparent(&mut img, transparent);
        }

        im = Some(img);
        break;
    }

    // terminated: a terminator before any image was declared.
    let mut im = im?;

    // Check for open colours at the end, so colorsTotal and ultimately
    // BitsPerPixel can be reduced.
    let mut i = im.colors_total - 1;
    while i >= 0 {
        if im.open[i as usize] != 0 {
            im.colors_total -= 1;
        } else {
            break;
        }
        i -= 1;
    }

    if im.colors_total == 0 {
        return None;
    }

    Some(im)
}

/// `ReadColorMap`: returns TRUE (true) on a short read.
fn read_color_map(fd: &mut dyn GdIoCtx, number: i32, buffer: &mut ColorMap) -> bool {
    let mut rgb = [0u8; 3];

    for i in 0..number.max(0) as usize {
        if !read_ok(fd, &mut rgb) {
            return true;
        }

        buffer[CM_RED][i] = rgb[0];
        buffer[CM_GREEN][i] = rgb[1];
        buffer[CM_BLUE][i] = rgb[2];
    }

    false
}

/// `DoExtension`: a Graphic Control Extension may set the transparent
/// index; every extension's sub-blocks are skipped.
fn do_extension(
    fd: &mut dyn GdIoCtx,
    label: i32,
    transparent: &mut i32,
    zero_data_block: &mut bool,
) -> i32 {
    let mut buf = [0u8; 256];

    if label == 0xf9 {
        // Graphic Control Extension. A few bytes are zeroed in case the
        // next read fails.
        buf[..4].fill(0);
        let _ = get_data_block(fd, &mut buf, zero_data_block);
        if (buf[0] & 0x1) != 0 {
            *transparent = i32::from(buf[3]);
        }

        while get_data_block(fd, &mut buf, zero_data_block) > 0 {}
        return 0;
    }

    while get_data_block(fd, &mut buf, zero_data_block) > 0 {}

    0
}

/// `GetDataBlock`: one length-prefixed sub-block into `buf`; returns its
/// length, 0 for the terminator, -1 on a short read.
fn get_data_block(fd: &mut dyn GdIoCtx, buf: &mut [u8], zero_data_block: &mut bool) -> i32 {
    let mut count = [0u8; 1];

    if !read_ok(fd, &mut count) {
        return -1;
    }

    let count = count[0];
    *zero_data_block = count == 0;

    if count != 0 && !read_ok(fd, &mut buf[..usize::from(count)]) {
        return -1;
    }

    i32::from(count)
}

/// `GetCode`: the next `code_size`-bit code, LSB first; -1 at the end of the
/// data. `flag` resets the bit reader.
fn get_code(
    fd: &mut dyn GdIoCtx,
    scd: &mut CodeStaticData,
    code_size: i32,
    flag: bool,
    zero_data_block: &mut bool,
) -> i32 {
    if flag {
        scd.curbit = 0;
        scd.lastbit = 0;
        scd.last_byte = 2;
        scd.done = false;
        return 0;
    }

    if (scd.curbit + code_size) >= scd.lastbit {
        if scd.done {
            // Oh well (ran off the end of the bits).
            return -1;
        }

        scd.buf[0] = scd.buf[(scd.last_byte - 2) as usize];
        scd.buf[1] = scd.buf[(scd.last_byte - 1) as usize];
        scd.last_byte = 2;
        scd.curbit = (scd.curbit - scd.lastbit) + 16;
        scd.lastbit = 16;

        loop {
            if scd.last_byte > (CSD_BUF_SIZE as i32 - 255) {
                return -1;
            }

            let count = get_data_block(fd, &mut scd.buf[scd.last_byte as usize..], zero_data_block);
            if count <= 0 {
                scd.done = true;
                break;
            }

            scd.last_byte += count;
            scd.lastbit += count * 8;
            if (scd.curbit + code_size) <= scd.lastbit {
                break;
            }
        }
    }

    if (scd.curbit + code_size) > scd.lastbit {
        return -1;
    }

    let ret = if (scd.curbit + code_size - 1) >= (CSD_BUF_SIZE as i32 * 8) {
        -1
    } else {
        let mut ret = 0;
        let mut i = scd.curbit;
        for j in 0..code_size {
            let bit = (scd.buf[(i / 8) as usize] & (1 << (i % 8))) != 0;
            ret |= i32::from(bit) << j;
            i += 1;
        }
        ret
    };

    scd.curbit += code_size;

    ret
}

/// `LWZReadByte`: the next decoded pixel value; `flag` initialises the
/// decoder for `input_code_size`. Returns -1 on bad data, -2 at the end
/// code.
fn lwz_read_byte(
    fd: &mut dyn GdIoCtx,
    sd: &mut LzwStaticData,
    flag: bool,
    input_code_size: i32,
    zero_data_block: &mut bool,
) -> i32 {
    if flag {
        sd.set_code_size = input_code_size;
        sd.code_size = sd.set_code_size + 1;
        sd.clear_code = 1 << sd.set_code_size;
        sd.end_code = sd.clear_code + 1;
        sd.max_code_size = 2 * sd.clear_code;
        sd.max_code = sd.clear_code + 2;

        get_code(fd, &mut sd.scd, 0, true, zero_data_block);

        sd.fresh = true;

        sd.reset_table();

        sd.sp = 0;

        return 0;
    } else if sd.fresh {
        sd.fresh = false;

        loop {
            let code = get_code(fd, &mut sd.scd, sd.code_size, false, zero_data_block);
            sd.firstcode = code;
            sd.oldcode = code;
            if sd.firstcode != sd.clear_code {
                break;
            }
        }

        return sd.firstcode;
    }

    if sd.sp > 0 {
        return sd.pop();
    }

    let mut code;
    loop {
        code = get_code(fd, &mut sd.scd, sd.code_size, false, zero_data_block);
        if code < 0 {
            break;
        }

        if code == sd.clear_code {
            sd.reset_table();

            sd.code_size = sd.set_code_size + 1;
            sd.max_code_size = 2 * sd.clear_code;
            sd.max_code = sd.clear_code + 2;
            sd.sp = 0;
            let first = get_code(fd, &mut sd.scd, sd.code_size, false, zero_data_block);
            sd.firstcode = first;
            sd.oldcode = first;

            return sd.firstcode;
        } else if code == sd.end_code {
            let mut buf = [0u8; 260];

            if *zero_data_block {
                return -2;
            }

            while get_data_block(fd, &mut buf, zero_data_block) > 0 {}

            return -2;
        }

        let incode = code;

        if sd.sp == STACK_SIZE {
            // Bad compressed data stream.
            return -1;
        }

        if code >= sd.max_code {
            sd.push(sd.firstcode);
            code = sd.oldcode;
        }

        while code >= sd.clear_code {
            if sd.sp == STACK_SIZE {
                // Bad compressed data stream.
                return -1;
            }
            if code >= LWZ_TABLE as i32 {
                // Corrupted code.
                return -1;
            }

            sd.push(sd.t1(code));

            code = sd.t0(code);
        }
        if code >= LWZ_TABLE as i32 {
            // Corrupted code.
            return -1;
        }

        sd.firstcode = sd.t1(code);
        sd.push(sd.firstcode);

        code = sd.max_code;
        if code < LWZ_TABLE as i32 {
            sd.set_t0(code, sd.oldcode);
            sd.set_t1(code, sd.firstcode);
            sd.max_code += 1;

            if sd.max_code >= sd.max_code_size && sd.max_code_size < LWZ_TABLE as i32 {
                sd.max_code_size *= 2;
                sd.code_size += 1;
            }
        }

        sd.oldcode = incode;

        if sd.sp > 0 {
            return sd.pop();
        }
    }

    code
}

/// `ReadImage`: decode one image's LZW data into `im`'s pixels, with the
/// colour map stashed into its palette. Returns false on failure.
#[allow(clippy::too_many_arguments)] // ReadImage's signature
fn read_image(
    im: &mut GdImage,
    fd: &mut dyn GdIoCtx,
    len: i32,
    height: i32,
    cmap: &ColorMap,
    color_count: i32,
    interlace: bool,
    zero_data_block: &mut bool,
) -> bool {
    let mut c = [0u8; 1];
    let mut xpos = 0;
    let mut ypos = 0;
    let mut pass = 0;
    let mut sd = LzwStaticData::new();

    // Initialize the compression routines.
    if !read_ok(fd, &mut c) {
        return false;
    }
    let c = i32::from(c[0]);

    if c > MAX_LWZ_BITS {
        return false;
    }

    // Stash the colour map into the image.
    for i in 0..GD_MAX_COLORS {
        im.red[i] = i32::from(cmap[CM_RED][i]);
        im.green[i] = i32::from(cmap[CM_GREEN][i]);
        im.blue[i] = i32::from(cmap[CM_BLUE][i]);
        im.open[i] = 1;
    }

    // Many (perhaps most) of these colours will remain marked open.
    im.colors_total = GD_MAX_COLORS as i32;
    if lwz_read_byte(fd, &mut sd, true, c, zero_data_block) < 0 {
        return false;
    }

    'fini: loop {
        let mut v = lwz_read_byte(fd, &mut sd, false, c, zero_data_block);
        if v < 0 {
            break;
        }
        if color_count > 0 && v >= color_count {
            return false;
        }
        if v >= GD_MAX_COLORS as i32 {
            v = 0;
        }

        // This is how the colours actually used are recognised.
        if im.open[v as usize] != 0 {
            im.open[v as usize] = 0;
        }

        gd_image_set_pixel(im, xpos, ypos, v);

        xpos += 1;
        if xpos == len {
            xpos = 0;
            if interlace {
                match pass {
                    0 | 1 => ypos += 8,
                    2 => ypos += 4,
                    3 => ypos += 2,
                    _ => {}
                }

                if ypos >= height {
                    pass += 1;
                    match pass {
                        1 => ypos = 4,
                        2 => ypos = 2,
                        3 => ypos = 1,
                        _ => break 'fini,
                    }
                }
            } else {
                ypos += 1;
            }
        }

        if ypos >= height {
            break;
        }
    }

    // fini: ignore extra data.
    let _ = lwz_read_byte(fd, &mut sd, false, c, zero_data_block);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lm_to_uint_is_little_endian() {
        assert_eq!(lm_to_uint(0x34, 0x12), 0x1234);
        assert_eq!(lm_to_uint(0xff, 0xff), 0xffff);
    }

    #[test]
    fn table_minus_one_aliases_c_layout() {
        let mut sd = LzwStaticData::new();
        sd.set_t0(4095, 77);
        // table[1][-1] is table[0][4095] in C's int[2][4096].
        assert_eq!(sd.t1(-1), 77);
    }

    #[test]
    fn bit_set_needs_all_bits() {
        assert!(bit_set(0xc0, 0x40));
        assert!(!bit_set(0x80, 0x40));
    }
}

#[cfg(test)]
mod c_input_tests {
    use super::super::gd_gif_out::test_support::{c_vectors, f1, f2, VecCtx};
    use super::*;

    fn decode(data: &[u8]) -> Box<GdImage> {
        let mut input = VecCtx::reader(data);
        gd_image_create_from_gif_ctx(&mut input).expect("decodes")
    }

    fn assert_pixels(im: &GdImage, f: fn(i32, i32) -> i32) {
        for y in 0..im.sy {
            for x in 0..im.sx {
                assert_eq!(
                    i32::from(im.pixels[y as usize][x as usize]),
                    f(x, y),
                    "({x},{y})"
                );
            }
        }
    }

    #[test]
    fn decodes_c_small() {
        let im = decode(&c_vectors::GIF_4X3);
        assert_eq!((im.sx, im.sy, im.interlace, im.transparent), (4, 3, 0, -1));
        assert_pixels(&im, f1);
        assert_eq!(im.colors_total, 3);
        assert_eq!(&im.red[..3], &[0, 1, 2]);
        assert_eq!(&im.green[..3], &[255, 254, 253]);
        assert_eq!(&im.blue[..3], &[0, 7, 14]);
    }

    #[test]
    fn decodes_c_interlaced_transparent() {
        let im = decode(&c_vectors::GIF_5X5_INTERLACED_TRANSPARENT);
        assert_eq!((im.sx, im.sy, im.interlace, im.transparent), (5, 5, 1, 2));
        assert_pixels(&im, f1);
        assert_eq!(im.colors_total, 3);
    }

    #[test]
    fn decodes_c_interlaced_two_rows() {
        // The encoder wrote row 0 and then "row 4"; the decoder stops after
        // pass 0 moves past the image, so row 1 keeps colour 0.
        let im = decode(&c_vectors::GIF_2X2_INTERLACED);
        assert_eq!(&im.pixels[0][..2], &[1, 1]);
        assert_eq!(&im.pixels[1][..2], &[0, 0]);
        assert_eq!(im.colors_total, 2);
    }

    #[test]
    fn decodes_c_code_width_growth() {
        let im = decode(&c_vectors::GIF_64X64_200);
        assert_pixels(&im, f2);
        assert_eq!(im.colors_total, 200);
    }

    #[test]
    fn rejects_bad_signature_and_truncation() {
        let mut bad = c_vectors::GIF_4X3;
        bad[4] = b'8';
        assert!(gd_image_create_from_gif_ctx(&mut VecCtx::reader(&bad)).is_none());
        assert!(
            gd_image_create_from_gif_ctx(&mut VecCtx::reader(&c_vectors::GIF_4X3[..20])).is_none()
        );
        // A terminator before any image.
        let mut no_image = c_vectors::GIF_4X3[..25].to_vec();
        no_image.push(b';');
        assert!(gd_image_create_from_gif_ctx(&mut VecCtx::reader(&no_image)).is_none());
    }
}
