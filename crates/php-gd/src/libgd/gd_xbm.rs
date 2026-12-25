// Derived from php-src ext/gd/libgd/gd_xbm.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! XBM IO: read and write XBM images.
//!
//! PHP's copy reads with stdio (`rewind`, `fgets`, `sscanf`, `getc`); the
//! reader here runs the same steps over a [`FileCtx`], with the three
//! `sscanf` formats it uses (`%s`, `%d`, `%x`, literals and whitespace
//! directives) interpreted as glibc does.

use std::io::{Read, Seek, Write};

use super::gd::{
    gd_error, gd_image_color_allocate, gd_image_create, gd_image_get_pixel, gd_image_set_pixel,
};
use super::gd_h::GdImage;
use super::gd_io_file::{gd_new_file_ctx, FileCtx};
use super::gd_io_h::{GdIoCtx, EOF};

const MAX_XBM_LINE_SIZE: usize = 255;

/// C's isspace in the "C" locale.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// One `sscanf` conversion's result.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Scanned {
    Str(Vec<u8>),
    Int(i32),
    Hex(u32),
}

/// glibc `sscanf` over the directives this file uses: ordinary characters
/// match themselves, a space matches any run of whitespace (or none), `%s`,
/// `%d` and `%x` convert. Returns C's result (conversions assigned, or EOF
/// when the input ends before the first) and the values converted.
fn sscanf(input: &[u8], format: &[u8]) -> (i32, Vec<Scanned>) {
    // The input is a C string.
    let input = input.split(|&b| b == 0).next().unwrap_or(&[]);
    let mut out = Vec::new();
    let mut ip = 0;
    let mut fp = 0;
    // EOF if the input ran out before the first conversion.
    let input_failure = |out: &Vec<Scanned>| -> (i32, Vec<Scanned>) {
        if out.is_empty() {
            (EOF, Vec::new())
        } else {
            (i32::try_from(out.len()).unwrap_or(i32::MAX), out.clone())
        }
    };
    while fp < format.len() {
        let f = format[fp];
        if is_space(f) {
            while ip < input.len() && is_space(input[ip]) {
                ip += 1;
            }
            fp += 1;
            continue;
        }
        if f != b'%' {
            if ip >= input.len() {
                return input_failure(&out);
            }
            if input[ip] != f {
                break;
            }
            ip += 1;
            fp += 1;
            continue;
        }
        let conv = format.get(fp + 1).copied().unwrap_or(0);
        fp += 2;
        while ip < input.len() && is_space(input[ip]) {
            ip += 1;
        }
        if ip >= input.len() {
            return input_failure(&out);
        }
        match conv {
            b's' => {
                let start = ip;
                while ip < input.len() && !is_space(input[ip]) {
                    ip += 1;
                }
                out.push(Scanned::Str(input[start..ip].to_vec()));
            }
            b'd' | b'x' => {
                let hex = conv == b'x';
                let mut neg = false;
                if input[ip] == b'+' || input[ip] == b'-' {
                    neg = input[ip] == b'-';
                    ip += 1;
                }
                let mut any = false;
                let mut mag: u64 = 0;
                let mut overflow = false;
                if hex
                    && ip < input.len()
                    && input[ip] == b'0'
                    && matches!(input.get(ip + 1), Some(b'x' | b'X'))
                {
                    // "0x" is consumed as a prefix; with no digits after
                    // it, glibc converts the "0".
                    ip += 2;
                    any = true;
                }
                let radix = if hex { 16 } else { 10 };
                while ip < input.len() {
                    let Some(d) = char::from(input[ip]).to_digit(radix) else {
                        break;
                    };
                    any = true;
                    match mag
                        .checked_mul(u64::from(radix))
                        .and_then(|m| m.checked_add(u64::from(d)))
                    {
                        Some(m) => mag = m,
                        None => overflow = true,
                    }
                    ip += 1;
                }
                if !any {
                    break;
                }
                if hex {
                    // strtoul: saturates at ULONG_MAX; a sign negates; the
                    // unsigned long is stored into an unsigned int.
                    let v = if overflow { u64::MAX } else { mag };
                    let v = if neg { v.wrapping_neg() } else { v };
                    out.push(Scanned::Hex(v as u32));
                } else {
                    // strtol: saturates at LONG_MIN/LONG_MAX; the long is
                    // stored into an int.
                    let v: i64 = if neg {
                        if overflow || mag > 1u64 << 63 {
                            i64::MIN
                        } else {
                            (mag as i64).wrapping_neg()
                        }
                    } else if overflow || mag > i64::MAX as u64 {
                        i64::MAX
                    } else {
                        mag as i64
                    };
                    out.push(Scanned::Int(v as i32));
                }
            }
            _ => break,
        }
    }
    (i32::try_from(out.len()).unwrap_or(i32::MAX), out)
}

/// fgets(buf, MAX_XBM_LINE_SIZE, fd): a line of at most 254 bytes,
/// including its newline; None at EOF with nothing read.
fn fgets<F: Read + Write + Seek>(fd: &mut FileCtx<F>) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    while line.len() < MAX_XBM_LINE_SIZE - 1 {
        let c = fd.get_c();
        if c == EOF {
            break;
        }
        line.push(c as u8);
        if c == i32::from(b'\n') {
            break;
        }
    }
    if line.is_empty() {
        None
    } else {
        Some(line)
    }
}

/// strrchr(iname, '_') + 1, or the whole name.
fn after_last_underscore(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&b| b == b'_') {
        Some(p) => &name[p + 1..],
        None => name,
    }
}

/// gdImageCreateFromXbm: loads an X11 (char[]) or X10 (short[]) bitmap.
#[allow(clippy::too_many_lines)]
pub(crate) fn gd_image_create_from_xbm<F: Read + Write + Seek>(fd: F) -> Option<Box<GdImage>> {
    let mut fd = gd_new_file_ctx(fd);
    let mut iname: Vec<u8> = Vec::new();
    let mut width: u32 = 0;
    let mut height: u32 = 0;
    let mut max_bit: u32 = 0;
    let mut bytes: i32 = 0;

    // rewind(fd)
    fd.seek(0);
    while let Some(fline) = fgets(&mut fd) {
        // fline[MAX_XBM_LINE_SIZE - 1] = '\0'; strlen stops at a NUL.
        let len = fline.iter().position(|&b| b == 0).unwrap_or(fline.len());
        if len == MAX_XBM_LINE_SIZE - 1 {
            return None;
        }
        let (n, vals) = sscanf(&fline, b"#define %s %d");
        if let Some(Scanned::Str(s)) = vals.first() {
            iname.clone_from(s);
        }
        if n == 2 {
            let value = match vals.get(1) {
                Some(Scanned::Int(v)) => *v,
                _ => 0,
            };
            let type_ = after_last_underscore(&iname);
            if type_ == b"width" {
                width = value as u32;
            }
            if type_ == b"height" {
                height = value as u32;
            }
        } else {
            let mut try_decl = |fmt: &[u8]| -> bool {
                let (n, vals) = sscanf(&fline, fmt);
                if let Some(Scanned::Str(s)) = vals.first() {
                    iname.clone_from(s);
                }
                n == 1
            };
            if try_decl(b"static unsigned char %s = {") || try_decl(b"static char %s = {") {
                max_bit = 128;
            } else if try_decl(b"static unsigned short %s = {") || try_decl(b"static short %s = {")
            {
                max_bit = 32768;
            }
            if max_bit != 0 {
                bytes = (width.wrapping_add(7) / 8).wrapping_mul(height) as i32;
                if bytes == 0 {
                    return None;
                }
                if after_last_underscore(&iname) == b"bits[]" {
                    break;
                }
            }
        }
    }
    if bytes == 0 || max_bit == 0 {
        return None;
    }

    let mut im = gd_image_create(width as i32, height as i32)?;
    gd_image_color_allocate(&mut im, 255, 255, 255);
    gd_image_color_allocate(&mut im, 0, 0, 0);

    let mut h = [0u8; 8];
    let (mut x, mut y) = (0i32, 0i32);
    'bytes: for _ in 0..bytes {
        loop {
            let ch = fd.get_c();
            if ch == EOF {
                break 'bytes;
            }
            if ch == i32::from(b'x') {
                break;
            }
        }
        // Get hex value
        let digits = if max_bit == 32768 { 4 } else { 2 };
        for slot in h.iter_mut().take(digits) {
            let ch = fd.get_c();
            if ch == EOF {
                break 'bytes;
            }
            *slot = ch as u8;
        }
        // h[2] and h[4] are NUL: the string is 2 or 4 characters.
        let b = match sscanf(&h[..digits], b"%x") {
            (1, vals) => match vals.first() {
                Some(Scanned::Hex(v)) => *v,
                _ => 0,
            },
            _ => {
                gd_error("Invalid XBM");
                return None;
            }
        };
        let mut bit: u32 = 1;
        while bit <= max_bit {
            gd_image_set_pixel(&mut im, x, y, i32::from(b & bit != 0));
            x += 1;
            if x == im.sx {
                x = 0;
                y += 1;
                if y == im.sy {
                    return Some(im);
                }
                break;
            }
            bit <<= 1;
        }
    }

    gd_error("EOF before image was complete");
    None
}

/// gdImageXbmCtx: writes `image` to `out` as an X11 bitmap; pixels of
/// color `fg` are set. `file_name`'s base name, less a ".xbm" suffix and
/// with every character outside [A-Za-z0-9_] replaced by '_', prefixes the
/// identifiers ("image" if empty).
pub(crate) fn gd_image_xbm_ctx(
    image: &mut GdImage,
    file_name: &[u8],
    fg: i32,
    out: &mut dyn GdIoCtx,
) {
    // The name is a C string.
    let mut name = file_name.split(|&b| b == 0).next().unwrap_or(&[]);
    if let Some(p) = name.iter().rposition(|&b| b == b'/') {
        name = &name[p + 1..];
    }
    if let Some(p) = name.iter().rposition(|&b| b == b'\\') {
        name = &name[p + 1..];
    }
    let mut name = name.to_vec();
    if let Some(p) = name.iter().rposition(|&b| b == b'.') {
        if name[p..].eq_ignore_ascii_case(b".XBM") {
            name.truncate(p);
        }
    }
    if name.is_empty() {
        name = b"image".to_vec();
    } else {
        for c in &mut name {
            // Explicitly check for valid ASCII ranges and the underscore;
            // anything else (spaces, punctuation, accents, UTF-8 bytes)
            // becomes '_'
            if !(c.is_ascii_alphanumeric() || *c == b'_') {
                *c = b'_';
            }
        }
    }

    // #define <name>_width 1234
    out.put_buf(b"#define ");
    out.put_buf(&name);
    out.put_buf(b"_width ");
    out.put_buf(format!("{}\n", image.sx).as_bytes());

    // #define <name>_height 1234
    out.put_buf(b"#define ");
    out.put_buf(&name);
    out.put_buf(b"_height ");
    out.put_buf(format!("{}\n", image.sy).as_bytes());

    // static unsigned char <name>_bits[] = {\n
    out.put_buf(b"static unsigned char ");
    out.put_buf(&name);
    out.put_buf(b"_bits[] = {\n  ");

    let mut b = 1;
    let mut p = 0;
    let mut c = 0;
    let sx = image.sx;
    let sy = image.sy;
    for y in 0..sy {
        for x in 0..sx {
            if gd_image_get_pixel(image, x, y) == fg {
                c |= b;
            }
            if b == 128 || x == sx - 1 {
                b = 1;
                if p != 0 {
                    out.put_buf(b", ");
                    if p % 12 == 0 {
                        out.put_buf(b"\n  ");
                        p = 12;
                    }
                }
                p += 1;
                out.put_buf(format!("0x{c:02X}").as_bytes());
                c = 0;
            } else {
                b <<= 1;
            }
        }
    }
    out.put_buf(b"};\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(v: &[Scanned]) -> Vec<Scanned> {
        v.to_vec()
    }

    #[test]
    fn sscanf_hex_like_glibc() {
        let cases: [(&[u8], i32, Option<u32>); 12] = [
            (b"0x", 1, Some(0)),
            (b"0X1", 1, Some(1)),
            (b"-1", 1, Some(u32::MAX)),
            (b" 1", 1, Some(1)),
            (b"1G", 1, Some(1)),
            (b"G1", 0, None),
            (b"+", 0, None),
            (b"x1", 0, None),
            (b"", -1, None),
            (b"-0x1f", 1, Some(4_294_967_265)),
            (b"FFFF", 1, Some(65535)),
            (b"\t7", 1, Some(7)),
        ];
        for (input, n, v) in cases {
            let (got, vals) = sscanf(input, b"%x");
            assert_eq!(got, n, "{input:?}");
            assert_eq!(
                ints(&vals),
                v.map(Scanned::Hex).into_iter().collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn sscanf_define_like_glibc() {
        let s = |x: &str| Scanned::Str(x.as_bytes().to_vec());
        let cases: [(&[u8], i32, Vec<Scanned>); 9] = [
            (
                b"#define x_width 10\n",
                2,
                vec![s("x_width"), Scanned::Int(10)],
            ),
            (
                b"#definex_width 10",
                2,
                vec![s("x_width"), Scanned::Int(10)],
            ),
            (b"#define x_width", 1, vec![s("x_width")]),
            (b"#define a 4294967297", 2, vec![s("a"), Scanned::Int(1)]),
            (
                b"#define a 99999999999999999999",
                2,
                vec![s("a"), Scanned::Int(-1)],
            ),
            (
                b"#define a -99999999999999999999",
                2,
                vec![s("a"), Scanned::Int(0)],
            ),
            (b"#define a - 5", 1, vec![s("a")]),
            (b" #define a 5", 0, vec![]),
            (b"#define", -1, vec![]),
        ];
        for (input, n, v) in cases {
            assert_eq!(sscanf(input, b"#define %s %d"), (n, v), "{input:?}");
        }
        assert_eq!(
            sscanf(b"staticunsignedcharfoo", b"static unsigned char %s = {").0,
            1
        );
        assert_eq!(sscanf(b"static char ", b"static char %s = {").0, -1);
        assert_eq!(
            sscanf(b"static char  b_bits[]={", b"static char %s = {"),
            (1, vec![s("b_bits[]={")])
        );
    }
}
