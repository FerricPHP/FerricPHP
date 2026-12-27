// gdkanji.c (Kanji code converter)
//                 written by Masahito Yamaga (ma@yama-ga.com)
//
// Derived from php-src ext/gd/libgd/gdkanji.c (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD

//! `any2eucjp()`: detects the Kanji code of a string (JIS, `Shift_JIS`, EUC)
//! and converts it to EUC-JP, turning half-width kana into full-width.
//!
//! The conversion is libgd's own (the `!HAVE_ICONV` branch of
//! `do_convert`), not iconv's. C works in fixed `BUFSIZ` buffers and NUL-
//! terminated strings; here the strings are byte slices read as C strings
//! (a read past the end yields NUL) and the buffers are `Vec`s whose
//! overflow checks keep C's limits.

use std::sync::atomic::{AtomicI32, Ordering};

use super::gd::{gd_error, gd_error_ex, GD_DEBUG};

/// stdio's BUFSIZ on glibc.
const BUFSIZ: usize = 8192;

const NEW: i32 = 1;
const OLD: i32 = 2;
const ESCI: i32 = 3;
const NEC: i32 = 4;
const EUC: i32 = 5;
const SJIS: i32 = 6;
const EUCORSJIS: i32 = 7;
const ASCII: i32 = 8;

const NEWJISSTR: &str = "JIS7";
const OLDJISSTR: &str = "jis";
const SJISSTR: &str = "SJIS";

const ESC: u8 = 27;
const SS2: u8 = 142;

/// `DetectKanjiCode`'s `static int whatcode`, kept between calls.
static WHATCODE: AtomicI32 = AtomicI32::new(ASCII);

/// Byte `i` of a C string (NUL at and past its end).
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// The bytes of `s` up to its first NUL.
fn c_str(s: &[u8]) -> &[u8] {
    s.split(|&b| b == 0).next().unwrap_or(&[])
}

/// `DetectKanjiCode()` derived from `DetectCodeType()` by Ken Lunde.
#[allow(clippy::too_many_lines)]
fn detect_kanji_code(s: &[u8]) -> i32 {
    let mut whatcode = WHATCODE.load(Ordering::Relaxed);
    let mut oldcode = ASCII;
    let mut c: i32 = 1;
    let mut i = 0usize;
    let next = |i: &mut usize| -> i32 {
        let b = i32::from(at(s, *i));
        *i += 1;
        b
    };

    if whatcode != EUCORSJIS && whatcode != ASCII {
        oldcode = whatcode;
        whatcode = ASCII;
    }

    while (whatcode == EUCORSJIS || whatcode == ASCII) && c != 0 {
        c = next(&mut i);
        if c == 0 {
            break;
        }
        if c == i32::from(ESC) {
            c = next(&mut i);
            if c == i32::from(b'$') {
                c = next(&mut i);
                if c == i32::from(b'B') {
                    whatcode = NEW;
                } else if c == i32::from(b'@') {
                    whatcode = OLD;
                }
            } else if c == i32::from(b'(') {
                c = next(&mut i);
                if c == i32::from(b'I') {
                    whatcode = ESCI;
                }
            } else if c == i32::from(b'K') {
                whatcode = NEC;
            }
        } else if (129..=141).contains(&c) || (143..=159).contains(&c) {
            whatcode = SJIS;
        } else if c == i32::from(SS2) {
            c = next(&mut i);
            if (64..=126).contains(&c) || (128..=160).contains(&c) || (224..=252).contains(&c) {
                whatcode = SJIS;
            } else if (161..=223).contains(&c) {
                whatcode = EUCORSJIS;
            }
        } else if (161..=223).contains(&c) {
            c = next(&mut i);
            if (240..=254).contains(&c) {
                whatcode = EUC;
            } else if (161..=223).contains(&c) {
                whatcode = EUCORSJIS;
            } else if (224..=239).contains(&c) {
                whatcode = EUCORSJIS;
                while c >= 64 && whatcode == EUCORSJIS {
                    if c >= 129 {
                        if c <= 141 || (143..=159).contains(&c) {
                            whatcode = SJIS;
                        } else if (253..=254).contains(&c) {
                            whatcode = EUC;
                        }
                    }
                    c = next(&mut i);
                }
            } else if c <= 159 {
                whatcode = SJIS;
            }
        } else if (240..=254).contains(&c) {
            whatcode = EUC;
        } else if (224..=239).contains(&c) {
            c = next(&mut i);
            if (64..=126).contains(&c) || (128..=160).contains(&c) {
                whatcode = SJIS;
            } else if (253..=254).contains(&c) {
                whatcode = EUC;
            } else if (161..=252).contains(&c) {
                whatcode = EUCORSJIS;
            }
        }
    }

    if whatcode == EUCORSJIS && oldcode != ASCII {
        whatcode = oldcode;
    }

    if whatcode == EUCORSJIS {
        let lang = ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .find_map(std::env::var_os);
        if let Some(lang) = lang {
            let lang = lang.as_encoded_bytes();
            if lang == b"ja_JP.SJIS" || lang == b"ja_JP.mscode" || lang == b"ja_JP.PCK" {
                whatcode = SJIS;
            } else if lang.starts_with(b"ja") {
                whatcode = EUC;
            }
        }
    }

    if whatcode == EUCORSJIS {
        whatcode = EUC;
    }

    WHATCODE.store(whatcode, Ordering::Relaxed);
    whatcode
}

/// `SJIStoJIS()` is `sjis2jis()` by Ken Lunde.
fn sjis_to_jis(p1: &mut i32, p2: &mut i32) {
    let c1 = *p1 as u8;
    let c2 = *p2 as u8;
    let adjust = i32::from(c2 < 159);
    let row_offset = if c1 < 160 { 112 } else { 176 };
    let cell_offset = if adjust != 0 {
        31 + i32::from(c2 > 127)
    } else {
        126
    };

    *p1 = ((i32::from(c1) - row_offset) << 1) - adjust;
    *p2 -= cell_offset;
}

fn is_daku(c: i32) -> bool {
    (182..=196).contains(&c) || (202..=206).contains(&c) || c == 179
}

fn is_handaku(c: i32) -> bool {
    (202..=206).contains(&c)
}

/// `han2zen()` was derived from `han2zen()` written by Ken Lunde.
fn han2zen(p1: &mut i32, p2: &mut i32) {
    const MTABLE: [[i32; 2]; 63] = [
        [129, 66],
        [129, 117],
        [129, 118],
        [129, 65],
        [129, 69],
        [131, 146],
        [131, 64],
        [131, 66],
        [131, 68],
        [131, 70],
        [131, 72],
        [131, 131],
        [131, 133],
        [131, 135],
        [131, 98],
        [129, 91],
        [131, 65],
        [131, 67],
        [131, 69],
        [131, 71],
        [131, 73],
        [131, 74],
        [131, 76],
        [131, 78],
        [131, 80],
        [131, 82],
        [131, 84],
        [131, 86],
        [131, 88],
        [131, 90],
        [131, 92],
        [131, 94],
        [131, 96],
        [131, 99],
        [131, 101],
        [131, 103],
        [131, 105],
        [131, 106],
        [131, 107],
        [131, 108],
        [131, 109],
        [131, 110],
        [131, 113],
        [131, 116],
        [131, 119],
        [131, 122],
        [131, 125],
        [131, 126],
        [131, 128],
        [131, 129],
        [131, 130],
        [131, 132],
        [131, 134],
        [131, 136],
        [131, 137],
        [131, 138],
        [131, 139],
        [131, 140],
        [131, 141],
        [131, 143],
        [131, 147],
        [129, 74],
        [129, 75],
    ];
    let c = *p1;
    let mut daku = false;
    let mut handaku = false;

    if *p2 == 222 && is_daku(*p1) {
        daku = true; // Daku-ten
    } else if *p2 == 223 && is_handaku(*p1) {
        handaku = true; // Han-daku-ten
    }

    // C indexes the table out of bounds for a code outside 161..=223;
    // such a pair is left as it is here.
    let Some(entry) = usize::try_from(c - 161).ok().and_then(|k| MTABLE.get(k)) else {
        return;
    };
    *p1 = entry[0];
    *p2 = entry[1];

    if daku {
        if (74..=103).contains(p2) || (110..=122).contains(p2) {
            *p2 += 1;
        } else if *p2 == 131 || *p2 == 69 {
            *p2 = 148;
        }
    } else if handaku && (110..=122).contains(p2) {
        *p2 += 2;
    }
}

/// `do_convert` (the `!HAVE_ICONV` branch): `from` in `code` to EUC-JP into
/// `to` (a C string).
fn do_convert(to: &mut Vec<u8>, from: &[u8], code: &str) {
    let mut jisx0208 = false;
    let mut hankaku = false;
    let mut out: Vec<u8> = Vec::with_capacity(BUFSIZ + 1);

    if code == NEWJISSTR || code == OLDJISSTR {
        let mut i = 0usize;
        while at(from, i) != 0 && out.len() < BUFSIZ {
            if at(from, i) == ESC {
                i += 1;
                if at(from, i) == b'$' {
                    jisx0208 = true;
                    hankaku = false;
                    i += 1;
                } else if at(from, i) == b'(' {
                    jisx0208 = false;
                    i += 1;
                    hankaku = at(from, i) == b'I';
                }
            } else if jisx0208 {
                out.push(at(from, i).wrapping_add(128));
            } else if hankaku {
                out.push(SS2);
                out.push(at(from, i).wrapping_add(128));
            } else {
                out.push(at(from, i));
            }
            i += 1;
        }
    } else if code == SJISSTR {
        let mut i = 0usize;
        while at(from, i) != 0 && out.len() < BUFSIZ {
            let mut p1 = i32::from(at(from, i));
            if p1 < 127 {
                out.push(p1 as u8);
            } else if (161..=223).contains(&p1) {
                out.push(SS2);
                out.push(p1 as u8);
            } else {
                i += 1;
                let mut p2 = i32::from(at(from, i));
                sjis_to_jis(&mut p1, &mut p2);
                out.push((p1 + 128) as u8);
                out.push((p2 + 128) as u8);
            }
            i += 1;
        }
    } else {
        gd_error(&format!("invalid code specification: \"{code}\""));
        return;
    }

    if out.len() >= BUFSIZ {
        gd_error("output buffer overflow at do_convert()");
        *to = c_str(from).to_vec();
    } else {
        *to = out;
    }
}

/// `do_check_and_conv`: converts `from` into `to`; whether it held Kanji.
fn do_check_and_conv(to: &mut Vec<u8>, from: &[u8]) -> bool {
    let mut tmp: Vec<u8> = Vec::new();
    let mut kanji = true;
    let mut copy_string = false;

    match detect_kanji_code(from) {
        NEW => {
            gd_error_ex(GD_DEBUG, "Kanji code is New JIS.");
            do_convert(&mut tmp, from, NEWJISSTR);
        }
        OLD => {
            gd_error_ex(GD_DEBUG, "Kanji code is Old JIS.");
            do_convert(&mut tmp, from, OLDJISSTR);
        }
        ESCI => {
            gd_error_ex(
                GD_DEBUG,
                "This string includes Hankaku-Kana (jisx0201) escape sequence [ESC] + ( + I.",
            );
            do_convert(&mut tmp, from, NEWJISSTR);
        }
        NEC => {
            gd_error_ex(GD_DEBUG, "Kanji code is NEC Kanji.");
            gd_error("cannot convert NEC Kanji.");
            copy_string = true;
            kanji = false;
        }
        EUC => {
            gd_error_ex(GD_DEBUG, "Kanji code is EUC.");
            copy_string = true;
        }
        SJIS => {
            gd_error_ex(GD_DEBUG, "Kanji code is SJIS.");
            do_convert(&mut tmp, from, SJISSTR);
        }
        EUCORSJIS => {
            gd_error_ex(GD_DEBUG, "Kanji code is EUC or SJIS.");
            copy_string = true;
            kanji = false;
        }
        ASCII => {
            gd_error_ex(GD_DEBUG, "This is ASCII string.");
            copy_string = true;
            kanji = false;
        }
        _ => {
            gd_error_ex(GD_DEBUG, "This string includes unknown code.");
            copy_string = true;
            kanji = false;
        }
    }

    if copy_string {
        // strncpy(tmp, from, BUFSIZ); tmp[BUFSIZ - 1] = '\0';
        let s = c_str(from);
        tmp = s[..s.len().min(BUFSIZ - 1)].to_vec();
    }

    // Hankaku Kana ---> Zenkaku Kana
    if kanji {
        let mut out: Vec<u8> = Vec::with_capacity(BUFSIZ + 1);
        let mut i = 0usize;
        while at(&tmp, i) != 0 && out.len() < BUFSIZ {
            if at(&tmp, i) == SS2 {
                i += 1;
                let mut p1 = i32::from(at(&tmp, i));
                let mut p2 = if at(&tmp, i + 1) == SS2 {
                    let p2 = i32::from(at(&tmp, i + 2));
                    if p2 == 222 || p2 == 223 {
                        i += 2;
                        p2
                    } else {
                        0
                    }
                } else {
                    0
                };
                han2zen(&mut p1, &mut p2);
                sjis_to_jis(&mut p1, &mut p2);
                out.push((p1 + 128) as u8);
                out.push((p2 + 128) as u8);
            } else {
                out.push(at(&tmp, i));
            }
            i += 1;
        }

        if out.len() >= BUFSIZ {
            gd_error("output buffer overflow at Hankaku --> Zenkaku");
            *to = c_str(&tmp).to_vec();
        } else {
            *to = out;
        }
    } else {
        *to = c_str(&tmp).to_vec();
    }
    kanji
}

/// any2eucjp: converts `src` (a C string) to EUC-JP, into a string of at
/// most `dest_max - 1` bytes. Returns C's result (1 if Kanji was found, 0
/// if not, -1 on error) and the converted string. Where C returns -1
/// before writing `dest` (input too long, bad `dest_max`), `dest` is left
/// unset there and is empty here.
pub(crate) fn any2eucjp(src: &[u8], dest_max: u32) -> (i32, Vec<u8>) {
    let src = c_str(src);
    if src.len() >= BUFSIZ {
        gd_error("input string too large");
        return (-1, Vec::new());
    }
    if dest_max as usize > BUFSIZ {
        gd_error(&format!(
            "invalid maximum size of destination\nit should be less than {BUFSIZ}."
        ));
        return (-1, Vec::new());
    }
    let mut tmp_dest = Vec::new();
    let ret = i32::from(do_check_and_conv(&mut tmp_dest, src));
    if c_str(&tmp_dest).len() >= dest_max as usize {
        gd_error("output buffer overflow");
        return (-1, src.to_vec());
    }
    (ret, c_str(&tmp_dest).to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sjis_to_jis_values() {
        // SJIS 0x82A0 (hiragana a) is JIS 0x2422.
        let (mut p1, mut p2) = (0x82, 0xA0);
        sjis_to_jis(&mut p1, &mut p2);
        assert_eq!((p1, p2), (0x24, 0x22));
        // SJIS 0x889F is JIS 0x3021.
        let (mut p1, mut p2) = (0x88, 0x9F);
        sjis_to_jis(&mut p1, &mut p2);
        assert_eq!((p1, p2), (0x30, 0x21));
    }

    #[test]
    fn han2zen_values() {
        // Half-width katakana A (0xB1) is SJIS 0x8341.
        let (mut p1, mut p2) = (0xB1, 0);
        han2zen(&mut p1, &mut p2);
        assert_eq!((p1, p2), (131, 65));
        // KA (0xB6) with daku-ten is GA: SJIS 0x834B.
        let (mut p1, mut p2) = (0xB6, 222);
        han2zen(&mut p1, &mut p2);
        assert_eq!((p1, p2), (131, 75));
    }

    #[test]
    fn sjis_string_converts_to_euc() {
        // "a" + hiragana a (SJIS 82 A0) + half-width A (B1).
        let mut out = Vec::new();
        do_convert(&mut out, b"a\x82\xa0\xb1", SJISSTR);
        assert_eq!(out, b"a\xa4\xa2\x8e\xb1");
        let mut out = Vec::new();
        do_convert(&mut out, b"x\x1b$Bhi\x1b(By", NEWJISSTR);
        assert_eq!(out, b"x\xe8\xe9y");
    }
}
