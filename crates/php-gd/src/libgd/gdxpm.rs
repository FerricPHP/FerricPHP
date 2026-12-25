// Add ability to load xpm files to gd, requires the xpm
// library.
// Caolan.McNamara@ul.ie
// http://www.csn.ul.ie/~caolan
//
// Derived from php-src ext/gd/libgd/gdxpm.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! XPM Input: `gdImageCreateFromXpm` over libXpm.
//
// C's integer conversions are kept as `as` casts.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use super::ffi_xpm::XpmFile;
use super::gd::{
    gd_image_color_allocate, gd_image_color_resolve, gd_image_color_transparent, gd_image_create,
    gd_image_set_pixel,
};
use super::gd_color_map::{gd_color_map_lookup, GD_COLOR_MAP_X11};
use super::gd_h::{gd_image_get_transparent, GdImage};
use super::gd_security::overflow2;

/// glibc `strtol(buf, NULL, 16)` over the short buffers gdImageCreateFromXpm builds: leading
/// white space, an optional sign, an optional `0x`/`0X` (taken only when a hex digit follows),
/// then hex digits up to the first other byte.
fn strtol16(buf: &[u8]) -> i64 {
    let mut i = 0;
    while i < buf.len() && matches!(buf[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let mut negative = false;
    if i < buf.len() && (buf[i] == b'+' || buf[i] == b'-') {
        negative = buf[i] == b'-';
        i += 1;
    }
    if buf.get(i) == Some(&b'0')
        && buf.get(i + 1).is_some_and(|&b| b | 0x20 == b'x')
        && buf.get(i + 2).is_some_and(u8::is_ascii_hexdigit)
    {
        i += 2;
    }
    let mut value: i64 = 0;
    while let Some(digit) = buf.get(i).and_then(|&b| char::from(b).to_digit(16)) {
        value = value * 16 + i64::from(digit);
        i += 1;
    }
    if negative {
        -value
    } else {
        value
    }
}

/// The digits `c_color[from..from + n]` as C's `buf` (it stops at the first NUL, which a C
/// string's bytes before its length never are).
fn hex_field(c_color: &[u8], from: usize, n: usize) -> i32 {
    strtol16(&c_color[from..from + n]) as i32
}

/// The colour of an XPM `c` key: `#rgb`, `#rrggbb`, `#rrrgggbbb`, `#rrrrggggbbbb` (scaled to 8
/// bits by C's integer division) or an X11 colour name; `None` when it is not one.
fn parse_xpm_color(c_color: &[u8]) -> Option<(i32, i32, i32)> {
    if c_color.is_empty() {
        return None;
    }
    if c_color[0] == b'#' {
        match c_color.len() {
            4 => {
                let twice = |k: usize| strtol16(&[c_color[k], c_color[k]]) as i32;
                Some((twice(1), twice(2), twice(3)))
            }
            7 => Some((
                hex_field(c_color, 1, 2),
                hex_field(c_color, 3, 2),
                hex_field(c_color, 5, 2),
            )),
            10 => Some((
                hex_field(c_color, 1, 3) / 64,
                hex_field(c_color, 4, 3) / 64,
                hex_field(c_color, 7, 3) / 64,
            )),
            13 => Some((
                hex_field(c_color, 1, 4) / 256,
                hex_field(c_color, 5, 4) / 256,
                hex_field(c_color, 9, 4) / 256,
            )),
            _ => None,
        }
    } else {
        gd_color_map_lookup(&GD_COLOR_MAP_X11, c_color)
    }
}

/// gdImageCreateFromXpm: reads the XPM file `filename` (a file name, not a stream) into a new
/// palette image, or `None` if it cannot be read or uses a colour gd does not know.
pub(crate) fn gd_image_create_from_xpm(filename: &[u8]) -> Option<Box<GdImage>> {
    let image = XpmFile::read(filename)?;

    let number = image.ncolors();
    if overflow2(std::mem::size_of::<i32>() as i32, number as i32) {
        return None;
    }
    for i in 0..number {
        // avoid NULL pointer dereference
        image.c_color(i)?;
    }

    let mut colors: Vec<i32> = vec![0; number as usize];

    let mut im = gd_image_create(image.width() as i32, image.height() as i32)?;

    for i in 0..number {
        let c_color = image.c_color(i)?;
        let slot = i as usize;
        if c_color == b"None" {
            colors[slot] = gd_image_get_transparent(&im);
            if colors[slot] == -1 {
                colors[slot] = gd_image_color_allocate(&mut im, 0, 0, 0);
            }
            if colors[slot] != -1 {
                gd_image_color_transparent(&mut im, colors[slot]);
            }
            continue;
        }
        let (red, green, blue) = parse_xpm_color(c_color)?;
        colors[slot] = gd_image_color_resolve(&mut im, red, green, blue);
    }

    let width = image.width() as usize;
    if width > 0 {
        for (i, row) in image.data().chunks_exact(width).enumerate() {
            for (j, &k) in row.iter().enumerate() {
                if k >= number {
                    return None;
                }
                gd_image_set_pixel(&mut im, j as i32, i as i32, colors[k as usize]);
            }
        }
    }

    Some(im)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strtol_like_glibc() {
        assert_eq!(strtol16(b"ff"), 255);
        assert_eq!(strtol16(b"FF"), 255);
        assert_eq!(strtol16(b"0x"), 0);
        assert_eq!(strtol16(b"0x1"), 1);
        assert_eq!(strtol16(b" 1"), 1);
        assert_eq!(strtol16(b"-1"), -1);
        assert_eq!(strtol16(b"+f"), 15);
        assert_eq!(strtol16(b"g1"), 0);
        assert_eq!(strtol16(b"1g"), 1);
        assert_eq!(strtol16(b"xx"), 0);
    }

    #[test]
    fn colour_forms() {
        assert_eq!(parse_xpm_color(b"#f0a"), Some((255, 0, 170)));
        assert_eq!(parse_xpm_color(b"#102030"), Some((16, 32, 48)));
        assert_eq!(parse_xpm_color(b"#fff000800"), Some((63, 0, 32)));
        assert_eq!(parse_xpm_color(b"#ffff00008000"), Some((255, 0, 128)));
        assert_eq!(parse_xpm_color(b"#12345"), None);
        assert_eq!(parse_xpm_color(b""), None);
    }

    #[test]
    fn reads_palette_and_transparency() {
        let dir = std::env::temp_dir().join(format!("phprust-gdxpm2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("t.xpm");
        std::fs::write(
            &path,
            "/* XPM */\nstatic char *t[] = {\n\"2 2 2 1\",\n\"a c #FF0000\",\n\"b c None\",\n\"ab\",\n\"ba\"\n};\n",
        )
        .expect("write");
        let im = gd_image_create_from_xpm(path.to_string_lossy().as_bytes()).expect("image");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((im.sx, im.sy, im.true_color), (2, 2, 0));
        let red = usize::from(im.pixels[0][0]);
        assert_eq!((im.red[red], im.green[red], im.blue[red]), (255, 0, 0));
        assert_eq!(i32::from(im.pixels[0][1]), im.transparent);
        assert_eq!(im.pixels[1][0], im.pixels[0][1]);
    }
}
