// /********************************************/
// /* gd interface to freetype library         */
// /*                                          */
// /* John Ellson   ellson@graphviz.org        */
// /********************************************/
//
// /**
//  * File: FreeType font rendering
//  */
//
// gdTcl_UtfToUniChar is borrowed from Tcl:
//
//  * tclUtf.c --
//  *
//  *      Routines for manipulating UTF-8 strings.
//  *
//  * Copyright (c) 1997-1998 Sun Microsystems, Inc.
//  *
//  * See the file "license.terms" for information on usage and redistribution
//  * of this file, and for a DISCLAIMER OF ALL WARRANTIES.
//  *
//  * SCCS: @(#) tclUtf.c 1.25 98/01/28 18:02:43
//
// The entity table is entities.h:
//
//  * Generated file - do not edit directly.
//  *
//  * This file was generated from:
//  *       http://www.w3.org/TR/REC-html40/sgml/entities.html
//  * by means of the script:
//  *       entities.tcl
//
// Derived from php-src ext/gd/libgd/gdft.c and entities.h, with the
// gdFTStringExtra declarations of gd.h (the libgd copy PHP bundles).
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: GD AND TCL

//! FreeType text rendering: imagettftext() / imagefttext() / their bbox
//! variants (gdImageStringFT, gdImageStringFTEx).
//!
//! This is the build PHP makes of the bundled libgd: FreeType without
//! fontconfig (ext/gd's config.m4 never defines HAVE_LIBFONTCONFIG), without
//! libraqm (kerning-only layout) and without JISX0208. So font names are
//! looked up as file names along GDFONTPATH, and gdFTUseFontConfig is a no-op.
//!
//! The font cache is process-wide and survives between calls until
//! [`gd_font_cache_shutdown`] (PHP's RSHUTDOWN); a `Mutex` stands in for
//! gdFontCacheMutex and is held for the whole of a rendering call, as C holds
//! it. FreeType itself is reached through `ffi_freetype.rs`.

use std::ffi::{c_long, CString};
use std::os::unix::ffi::OsStringExt;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::ffi_freetype::{
    access_readable, BitmapView, Face, FtMatrix, FtPos, FtVector, Library,
    FT_ENCODING_ADOBE_CUSTOM, FT_ENCODING_ADOBE_STANDARD, FT_ENCODING_APPLE_ROMAN,
    FT_ENCODING_BIG5, FT_ENCODING_MS_SYMBOL, FT_ENCODING_SJIS, FT_ENCODING_UNICODE,
    FT_GLYPH_FORMAT_BITMAP, FT_KERNING_DEFAULT, FT_LOAD_DEFAULT, FT_LOAD_MONOCHROME,
    FT_PIXEL_MODE_GRAY, FT_PIXEL_MODE_MONO, FT_RENDER_MODE_NORMAL,
};
use super::gd::{gd_alpha_blend, gd_image_color_resolve};
use super::gd_h::{
    gd_true_color_alpha, gd_true_color_get_alpha, gd_true_color_get_blue,
    gd_true_color_get_green, gd_true_color_get_red, GdImage, GD_ALPHA_MAX, GD_ALPHA_OPAQUE,
    GD_ALPHA_TRANSPARENT,
};
use super::gdcache::{gd_cache_create, gd_cache_delete, gd_cache_get, GdCache};
use super::gdkanji::any2eucjp;

/// number of antialised colors for indexed bitmaps
const GD_NUMCOLORS: i32 = 8;

/// number of fonts cached before least recently used is replaced
const FONTCACHESIZE: i32 = 6;

/// number of antialias color lookups cached
const TWEENCOLORCACHESIZE: i32 = 32;

/// Line separation as a factor of font height.
const LINESPACE: f64 = 1.05;

/// The character used to separate alternate fonts in the fontlist.
const LISTSEPARATOR: u8 = b';';

/// default fontpath for unix systems
const DEFAULT_FONTPATH: &[u8] = b"/usr/X11R6/lib/X11/fonts/TrueType:/usr/X11R6/lib/X11/fonts/truetype:/\
usr/X11R6/lib/X11/fonts/TTF:/usr/share/fonts/TrueType:/usr/share/fonts/\
truetype:/usr/openwin/lib/X11/fonts/TrueType:/usr/X11R6/lib/X11/fonts/\
Type1:/usr/lib/X11/fonts/Type1:/usr/openwin/lib/X11/fonts/Type1";

const PATHSEPARATOR: u8 = b':';

/// the platform-independent resolution used for size and position calculations
const METRIC_RES: i32 = 300;

/// GD_RESOLUTION (gd.h): pixels per inch
const GD_RESOLUTION: i32 = 96;

/// BUFSIZ of glibc's stdio.h, the size of gdImageStringFTEx's Shift_JIS buffer.
const BUFSIZ: u32 = 8192;

const ENTITY_NAME_LENGTH_MAX: usize = 8;

// gd.h: gdFTStringExtra flags.
pub(crate) const GD_FTEX_LINESPACE: i32 = 1;
pub(crate) const GD_FTEX_CHARMAP: i32 = 2;
pub(crate) const GD_FTEX_RESOLUTION: i32 = 4;
pub(crate) const GD_FTEX_DISABLE_KERNING: i32 = 8;
pub(crate) const GD_FTEX_XSHOW: i32 = 16;
pub(crate) const GD_FTEX_FONTPATHNAME: i32 = 32;
pub(crate) const GD_FTEX_FONTCONFIG: i32 = 64;
pub(crate) const GD_FTEX_RETURNFONTPATHNAME: i32 = 128;

// gd.h: the charmap values of gdFTStringExtra.
pub(crate) const GD_FTEX_UNICODE: i32 = 0;
pub(crate) const GD_FTEX_SHIFT_JIS: i32 = 1;
pub(crate) const GD_FTEX_BIG5: i32 = 2;
pub(crate) const GD_FTEX_ADOBE_CUSTOM: i32 = 3;

/// gdFTStringExtra (gd.h). `xshow` and `fontpath` are outputs (C's
/// gdMalloc'ed strings, here without the NUL).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct GdFtStringExtra {
    /// Logical OR of GD_FTEX_ values
    pub(crate) flags: i32,
    /// fine tune line spacing for '\n'
    pub(crate) linespacing: f64,
    /// GD_FTEX_UNICODE, GD_FTEX_SHIFT_JIS, GD_FTEX_BIG5 or GD_FTEX_ADOBE_CUSTOM
    pub(crate) charmap: i32,
    /// if (flags & GD_FTEX_RESOLUTION)
    pub(crate) hdpi: i32,
    /// if (flags & GD_FTEX_RESOLUTION)
    pub(crate) vdpi: i32,
    /// result if GD_FTEX_XSHOW is set
    pub(crate) xshow: Option<Vec<u8>>,
    /// result if GD_FTEX_RETURNFONTPATHNAME is set
    pub(crate) fontpath: Option<Vec<u8>>,
}

/// font_t
#[derive(Debug)]
struct Font {
    /// key
    fontlist: Vec<u8>,
    /// key
    flags: i32,
    fontpath: Vec<u8>,
    face: Face,
}

/// fontkey_t (the library is passed to the fetch separately)
#[derive(Debug)]
struct FontKey<'a> {
    fontlist: &'a [u8],
    flags: i32,
}

/// tweencolor_t; the image is fixed for a cache's lifetime (one call), so
/// it is not part of the key here.
#[derive(Debug, Clone, Copy)]
struct TweenColor {
    pixel: i32,
    bgcolor: i32,
    /// -ve means no antialias
    fgcolor: i32,
    tweencolor: i32,
}

/// tweencolorkey_t
#[derive(Debug, Clone, Copy)]
struct TweenColorKey {
    pixel: i32,
    bgcolor: i32,
    fgcolor: i32,
}

/// The font cache and the FreeType library its faces belong to.
#[derive(Debug)]
struct FontState {
    // Field order matters: the cached faces are released (FT_Done_Face)
    // before the library (FT_Done_FreeType), as gdFontCacheShutdown does.
    cache: GdCache<Font>,
    library: Library,
}

/// fontCache, library and gdFontCacheMutex. Persistent font cache until
/// explicitly cleared; fonts can be used across multiple images.
static FONT_CACHE: Mutex<Option<FontState>> = Mutex::new(None);

fn lock_font_cache() -> MutexGuard<'static, Option<FontState>> {
    FONT_CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The bytes of `s` before its first NUL: what C's string functions see.
fn c_str(s: &[u8]) -> &[u8] {
    s.iter().position(|&b| b == 0).map_or(s, |n| &s[..n])
}

/// strstr(haystack, needle) as an offset.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// GD_FT_ACCESS(path, R_OK) == 0
fn readable(path: &[u8]) -> bool {
    CString::new(path).is_ok_and(|p| access_readable(&p))
}

/// entities.h: HTML 4.0 entity names (sorted, as bsearch needs) and code points.
#[rustfmt::skip]
static ENTITIES: [(&[u8], i32); 252] = [
    (b"AElig", 198), (b"Aacute", 193), (b"Acirc", 194), (b"Agrave", 192), (b"Alpha", 913),
    (b"Aring", 197), (b"Atilde", 195), (b"Auml", 196), (b"Beta", 914), (b"Ccedil", 199),
    (b"Chi", 935), (b"Dagger", 8225), (b"Delta", 916), (b"ETH", 208), (b"Eacute", 201),
    (b"Ecirc", 202), (b"Egrave", 200), (b"Epsilon", 917), (b"Eta", 919), (b"Euml", 203),
    (b"Gamma", 915), (b"Iacute", 205), (b"Icirc", 206), (b"Igrave", 204), (b"Iota", 921),
    (b"Iuml", 207), (b"Kappa", 922), (b"Lambda", 923), (b"Mu", 924), (b"Ntilde", 209),
    (b"Nu", 925), (b"OElig", 338), (b"Oacute", 211), (b"Ocirc", 212), (b"Ograve", 210),
    (b"Omega", 937), (b"Omicron", 927), (b"Oslash", 216), (b"Otilde", 213), (b"Ouml", 214),
    (b"Phi", 934), (b"Pi", 928), (b"Prime", 8243), (b"Psi", 936), (b"Rho", 929), (b"Scaron", 352),
    (b"Sigma", 931), (b"THORN", 222), (b"Tau", 932), (b"Theta", 920), (b"Uacute", 218),
    (b"Ucirc", 219), (b"Ugrave", 217), (b"Upsilon", 933), (b"Uuml", 220), (b"Xi", 926),
    (b"Yacute", 221), (b"Yuml", 376), (b"Zeta", 918), (b"aacute", 225), (b"acirc", 226),
    (b"acute", 180), (b"aelig", 230), (b"agrave", 224), (b"alefsym", 8501), (b"alpha", 945),
    (b"amp", 38), (b"and", 8743), (b"ang", 8736), (b"aring", 229), (b"asymp", 8776),
    (b"atilde", 227), (b"auml", 228), (b"bdquo", 8222), (b"beta", 946), (b"brvbar", 166),
    (b"bull", 8226), (b"cap", 8745), (b"ccedil", 231), (b"cedil", 184), (b"cent", 162),
    (b"chi", 967), (b"circ", 710), (b"clubs", 9827), (b"cong", 8773), (b"copy", 169),
    (b"crarr", 8629), (b"cup", 8746), (b"curren", 164), (b"dArr", 8659), (b"dagger", 8224),
    (b"darr", 8595), (b"deg", 176), (b"delta", 948), (b"diams", 9830), (b"divide", 247),
    (b"eacute", 233), (b"ecirc", 234), (b"egrave", 232), (b"empty", 8709), (b"emsp", 8195),
    (b"ensp", 8194), (b"epsilon", 949), (b"equiv", 8801), (b"eta", 951), (b"eth", 240),
    (b"euml", 235), (b"euro", 8364), (b"exist", 8707), (b"fnof", 402), (b"forall", 8704),
    (b"frac12", 189), (b"frac14", 188), (b"frac34", 190), (b"frasl", 8260), (b"gamma", 947),
    (b"ge", 8805), (b"gt", 62), (b"hArr", 8660), (b"harr", 8596), (b"hearts", 9829),
    (b"hellip", 8230), (b"iacute", 237), (b"icirc", 238), (b"iexcl", 161), (b"igrave", 236),
    (b"image", 8465), (b"infin", 8734), (b"int", 8747), (b"iota", 953), (b"iquest", 191),
    (b"isin", 8712), (b"iuml", 239), (b"kappa", 954), (b"lArr", 8656), (b"lambda", 955),
    (b"lang", 9001), (b"laquo", 171), (b"larr", 8592), (b"lceil", 8968), (b"ldquo", 8220),
    (b"le", 8804), (b"lfloor", 8970), (b"lowast", 8727), (b"loz", 9674), (b"lrm", 8206),
    (b"lsaquo", 8249), (b"lsquo", 8216), (b"lt", 60), (b"macr", 175), (b"mdash", 8212),
    (b"micro", 181), (b"middot", 183), (b"minus", 8722), (b"mu", 956), (b"nabla", 8711),
    (b"nbsp", 160), (b"ndash", 8211), (b"ne", 8800), (b"ni", 8715), (b"not", 172),
    (b"notin", 8713), (b"nsub", 8836), (b"ntilde", 241), (b"nu", 957), (b"oacute", 243),
    (b"ocirc", 244), (b"oelig", 339), (b"ograve", 242), (b"oline", 8254), (b"omega", 969),
    (b"omicron", 959), (b"oplus", 8853), (b"or", 8744), (b"ordf", 170), (b"ordm", 186),
    (b"oslash", 248), (b"otilde", 245), (b"otimes", 8855), (b"ouml", 246), (b"para", 182),
    (b"part", 8706), (b"permil", 8240), (b"perp", 8869), (b"phi", 966), (b"pi", 960),
    (b"piv", 982), (b"plusmn", 177), (b"pound", 163), (b"prime", 8242), (b"prod", 8719),
    (b"prop", 8733), (b"psi", 968), (b"quot", 34), (b"rArr", 8658), (b"radic", 8730),
    (b"rang", 9002), (b"raquo", 187), (b"rarr", 8594), (b"rceil", 8969), (b"rdquo", 8221),
    (b"real", 8476), (b"reg", 174), (b"rfloor", 8971), (b"rho", 961), (b"rlm", 8207),
    (b"rsaquo", 8250), (b"rsquo", 8217), (b"sbquo", 8218), (b"scaron", 353), (b"sdot", 8901),
    (b"sect", 167), (b"shy", 173), (b"sigma", 963), (b"sigmaf", 962), (b"sim", 8764),
    (b"spades", 9824), (b"sub", 8834), (b"sube", 8838), (b"sum", 8721), (b"sup", 8835),
    (b"sup1", 185), (b"sup2", 178), (b"sup3", 179), (b"supe", 8839), (b"szlig", 223),
    (b"tau", 964), (b"there4", 8756), (b"theta", 952), (b"thetasym", 977), (b"thinsp", 8201),
    (b"thorn", 254), (b"tilde", 732), (b"times", 215), (b"trade", 8482), (b"uArr", 8657),
    (b"uacute", 250), (b"uarr", 8593), (b"ucirc", 251), (b"ugrave", 249), (b"uml", 168),
    (b"upsih", 978), (b"upsilon", 965), (b"uuml", 252), (b"weierp", 8472), (b"xi", 958),
    (b"yacute", 253), (b"yen", 165), (b"yuml", 255), (b"zeta", 950), (b"zwj", 8205),
    (b"zwnj", 8204),
];

/// gdTcl_UtfToUniChar: the character at the start of `s` (UTF-8, or an
/// HTML 4.0 entity such as `&#197;`, `&#x6C34;` or `&Aring;`) and the
/// number of bytes it takes. Bad UTF-8 bytes stand for themselves. `s` is
/// read as if NUL-terminated.
fn gd_tcl_utf_to_uni_char(s: &[u8]) -> (usize, i32) {
    let at = |i: usize| -> i32 { i32::from(s.get(i).copied().unwrap_or(0)) };

    // HTML4.0 entities in decimal form, e.g. &#197;
    // or in hexadecimal form, e.g. &#x6C34;
    let mut byte = at(0);
    if byte == i32::from(b'&') {
        let mut n: i32 = 0;

        byte = at(1);
        if byte == i32::from(b'#') {
            let mut i: usize;
            byte = at(2);
            if byte == i32::from(b'x') || byte == i32::from(b'X') {
                i = 3;
                while i < 8 {
                    byte = at(i);
                    if (i32::from(b'A')..=i32::from(b'F')).contains(&byte) {
                        byte = byte - i32::from(b'A') + 10;
                    } else if (i32::from(b'a')..=i32::from(b'f')).contains(&byte) {
                        byte = byte - i32::from(b'a') + 10;
                    } else if (i32::from(b'0')..=i32::from(b'9')).contains(&byte) {
                        byte -= i32::from(b'0');
                    } else {
                        break;
                    }
                    n = (n * 16) + byte;
                    i += 1;
                }
            } else {
                i = 2;
                while i < 8 {
                    byte = at(i);
                    if (i32::from(b'0')..=i32::from(b'9')).contains(&byte) {
                        n = (n * 10) + (byte - i32::from(b'0'));
                    } else {
                        break;
                    }
                    i += 1;
                }
            }
            if byte == i32::from(b';') {
                return (i + 1, n);
            }
        } else {
            let mut name: Vec<u8> = Vec::with_capacity(ENTITY_NAME_LENGTH_MAX + 1);
            let mut i = 1;
            while i <= 1 + ENTITY_NAME_LENGTH_MAX {
                byte = at(i);
                if byte == 0 {
                    break;
                }
                if byte == i32::from(b';') {
                    if let Ok(k) = ENTITIES.binary_search_by(|(e, _)| (*e).cmp(name.as_slice())) {
                        return (i + 1, ENTITIES[k].1);
                    }
                    break;
                }
                if let Some(&b) = s.get(i) {
                    name.push(b);
                }
                i += 1;
            }
        }
    }

    // Unroll 1 to 3 byte UTF-8 sequences.
    let byte = at(0);
    if byte < 0xC0 {
        // Properly formed UTF-8 characters between 0x01 and 0x7F; also \0
        // and naked trail bytes 0x80 to 0xBF stand for themselves.
        return (1, byte);
    }
    if byte < 0xE0 {
        if (at(1) & 0xC0) == 0x80 {
            // Two-byte-character lead-byte followed by a trail-byte.
            return (2, ((byte & 0x1F) << 6) | (at(1) & 0x3F));
        }
        // A two-byte-character lead-byte not followed by trail-byte
        // represents itself.
        return (1, byte);
    }
    if byte < 0xF0 {
        if (at(1) & 0xC0) == 0x80 && (at(2) & 0xC0) == 0x80 {
            // Three-byte-character lead byte followed by two trail bytes.
            return (
                3,
                ((byte & 0x0F) << 12) | ((at(1) & 0x3F) << 6) | (at(2) & 0x3F),
            );
        }
        // A three-byte-character lead-byte not followed by two trail-bytes
        // represents itself.
        return (1, byte);
    }
    // TCL_UTF_MAX is 3: longer sequences are not decoded.
    (1, byte)
}

/// glyphInfo
#[derive(Debug, Clone, Copy, Default)]
struct GlyphInfo {
    index: u32,
    x_advance: FtPos,
    y_advance: FtPos,
    x_offset: FtPos,
    y_offset: FtPos,
    cluster: usize,
}

/// textLayout without libraqm: one glyph per character, with the kerning
/// distance added to the previous glyph's advance. None if a glyph cannot
/// be loaded.
fn text_layout(text: &[u32], face: &Face, strex: Option<&GdFtStringExtra>) -> Option<Vec<GlyphInfo>> {
    if text.is_empty() {
        return Some(Vec::new());
    }

    let mut previous: u32 = 0;
    let mut info: Vec<GlyphInfo> = Vec::with_capacity(text.len());
    for (count, &c) in text.iter().enumerate() {
        // Convert character code to glyph index
        let glyph_index = face.get_char_index(c);

        // retrieve kerning distance
        let delta = if !strex.is_some_and(|s| s.flags & GD_FTEX_DISABLE_KERNING != 0)
            && !face.is_fixed_width()
            && face.has_kerning()
            && previous != 0
            && glyph_index != 0
        {
            face.get_kerning(previous, glyph_index, FT_KERNING_DEFAULT)
        } else {
            FtVector::default()
        };

        if face.load_glyph(glyph_index, FT_LOAD_DEFAULT) != 0 {
            return None;
        }
        if delta.x != 0 {
            if let Some(last) = info.last_mut() {
                last.x_advance = last.x_advance.wrapping_add(delta.x);
            }
        }
        info.push(GlyphInfo {
            index: glyph_index,
            x_advance: face.glyph_metrics().hori_advance,
            y_advance: 0,
            x_offset: 0,
            y_offset: 0,
            cluster: count,
        });

        // carriage returns or newlines
        previous = if c == u32::from(b'\r') || c == u32::from(b'\n') {
            0 // clear kerning flag
        } else {
            glyph_index
        };
    }
    Some(info)
}

// font cache functions

/// fontTest
fn font_test(a: &Font, b: &FontKey<'_>) -> bool {
    a.flags == b.flags && a.fontlist == b.fontlist
}

/// fontFetch
fn font_fetch(error: &mut Option<&'static str>, b: &FontKey<'_>, library: &Library) -> Option<Font> {
    *error = None;

    let fontlist = b.fontlist.to_vec();
    let fontpath = match font_path(&fontlist) {
        Ok(p) => p,
        Err(e) => {
            *error = Some(e);
            return None;
        }
    };
    if fontpath.is_empty() {
        *error = Some("font_path() returned an empty font pathname");
        return None;
    }

    let face = CString::new(fontpath.as_slice())
        .ok()
        .and_then(|p| Face::new(library, &p, 0).ok());
    let Some(face) = face else {
        *error = Some("Could not read font");
        return None;
    };

    // Read kerning metrics for Postscript fonts. As in C, the font path is
    // rewritten in place: cut at the first ".pfa" (else ".pfb") and given
    // the ".afm", then the ".pfm" suffix.
    let mut fontpath = fontpath;
    if let Some(suffix) = find(&fontpath, b".pfa").or_else(|| find(&fontpath, b".pfb")) {
        fontpath.truncate(suffix);
        fontpath.extend_from_slice(b".afm");
        let mut found = readable(&fontpath);
        if !found {
            fontpath.truncate(suffix);
            fontpath.extend_from_slice(b".pfm");
            found = readable(&fontpath);
        }
        if found {
            let err = CString::new(fontpath.as_slice()).map_or(-1, |p| face.attach_file(&p));
            if err != 0 {
                *error = Some("Could not read font");
                return None;
            }
        }
    }

    Some(Font {
        fontlist,
        flags: b.flags,
        fontpath,
        face,
    })
}

// tweencolor cache functions

/// tweenColorTest
fn tween_color_test(a: &TweenColor, b: &TweenColorKey) -> bool {
    a.pixel == b.pixel && a.bgcolor == b.bgcolor && a.fgcolor == b.fgcolor
}

/// tweenColorFetch: a color in im's color table part way between the
/// background and foreground colors, proportional to the gray pixel value
/// in the range 0-GD_NUMCOLORS. For truecolor images the result simply has
/// an alpha component.
fn tween_color_fetch(im: &mut GdImage, b: &TweenColorKey) -> TweenColor {
    let pixel = b.pixel;
    let bg = b.bgcolor;
    let fg = b.fgcolor;

    let tweencolor = if fg < 0 {
        // if fg is specified by a negative color idx, then don't antialias
        if (pixel + pixel) >= GD_NUMCOLORS {
            fg.wrapping_neg()
        } else {
            bg
        }
    } else {
        let npixel = GD_NUMCOLORS - pixel;
        if im.true_color != 0 {
            gd_true_color_alpha(
                gd_true_color_get_red(fg),
                gd_true_color_get_green(fg),
                gd_true_color_get_blue(fg),
                GD_ALPHA_MAX - (gd_true_color_get_alpha(fg) * pixel / GD_NUMCOLORS),
            )
        } else {
            let channel = |table: &[i32], c: i32| -> i32 {
                usize::try_from(c).ok().and_then(|c| table.get(c)).copied().unwrap_or(0)
            };
            let r = (pixel * channel(&im.red, fg) + npixel * channel(&im.red, bg)) / GD_NUMCOLORS;
            let g =
                (pixel * channel(&im.green, fg) + npixel * channel(&im.green, bg)) / GD_NUMCOLORS;
            let bl =
                (pixel * channel(&im.blue, fg) + npixel * channel(&im.blue, bg)) / GD_NUMCOLORS;
            gd_image_color_resolve(im, r, g, bl)
        }
    };
    TweenColor {
        pixel,
        bgcolor: bg,
        fgcolor: fg,
        tweencolor,
    }
}

/// The byte of a glyph bitmap at `idx`; 0 outside the buffer (where C
/// would read out of bounds).
fn bitmap_byte(bitmap: &BitmapView<'_>, idx: i64) -> i32 {
    usize::try_from(idx)
        .ok()
        .and_then(|i| bitmap.buffer.get(i))
        .map_or(0, |&b| i32::from(b))
}

/// Whether bit `col` of the monochrome row starting at byte `pcr` is set.
fn mono_bit(bitmap: &BitmapView<'_>, col: u32, pcr: i32) -> bool {
    bitmap_byte(bitmap, i64::from(col >> 3) + i64::from(pcr)) & (1 << (!col & 0x07)) != 0
}

/// gdft_draw_bitmap: transfers glyph bitmap to GD image.
fn gdft_draw_bitmap(
    tc_cache: &mut GdCache<TweenColor>,
    im: &mut GdImage,
    fg: i32,
    bitmap: &BitmapView<'_>,
    pen_x: i32,
    pen_y: i32,
) -> Result<(), &'static str> {
    let num_grays = i32::from(bitmap.num_grays);

    // Truecolor version; does not require the cache
    if im.true_color != 0 {
        for row in 0..bitmap.rows {
            // C: `row * bitmap.pitch` in unsigned arithmetic, stored in an int.
            let pc0 = row.wrapping_mul(bitmap.pitch as u32) as i32;
            let pcr = pc0;
            let y = pen_y.wrapping_add(row as i32);
            // clip if out of bounds
            // 2.0.16: clipping rectangle, not image bounds
            if (y > im.cy2) || (y < im.cy1) {
                continue;
            }
            for col in 0..bitmap.width {
                let pc = pc0.wrapping_add(col as i32);
                let mut level: i32;
                if bitmap.pixel_mode == FT_PIXEL_MODE_GRAY {
                    // Scale to 128 levels of alpha for gd use.
                    // alpha 0 is opacity, so be sure to invert at the end
                    level = (bitmap_byte(bitmap, i64::from(pc)) * GD_ALPHA_MAX)
                        .checked_div(num_grays - 1)
                        .unwrap_or(0);
                } else if bitmap.pixel_mode == FT_PIXEL_MODE_MONO {
                    // 2.0.5: mode_mono fix from Giuliano Pochini
                    level = if mono_bit(bitmap, col, pcr) {
                        GD_ALPHA_TRANSPARENT
                    } else {
                        GD_ALPHA_OPAQUE
                    };
                } else {
                    return Err("Unsupported ft_pixel_mode");
                }
                if level == 0 {
                    // if background
                    continue;
                }

                if (fg >= 0) && (im.true_color != 0) {
                    // Consider alpha in the foreground color itself to be an
                    // upper bound on how opaque things get.
                    level = level * (GD_ALPHA_MAX - gd_true_color_get_alpha(fg)) / GD_ALPHA_MAX;
                }
                level = GD_ALPHA_MAX - level; // inverting to get alpha
                let x = pen_x.wrapping_add(col as i32);
                // clip if out of bounds
                // 2.0.16: clip to clipping rectangle, Matt McNabb
                if (x > im.cx2) || (x < im.cx1) {
                    continue;
                }
                let alpha_blending = im.alpha_blending_flag != 0;
                // get pixel location in gd buffer
                let (Ok(yi), Ok(xi)) = (usize::try_from(y), usize::try_from(x)) else {
                    continue;
                };
                let Some(tpixel) = im.tpixels.get_mut(yi).and_then(|r| r.get_mut(xi)) else {
                    continue;
                };
                if fg < 0 {
                    if level < (GD_ALPHA_MAX / 2) {
                        *tpixel = fg.wrapping_neg();
                    }
                } else if alpha_blending {
                    let opixel = *tpixel;
                    if gd_true_color_get_alpha(opixel) == GD_ALPHA_TRANSPARENT {
                        *tpixel = (level << 24) + (fg & 0x00FF_FFFF);
                    } else {
                        *tpixel = gd_alpha_blend(opixel, (level << 24) + (fg & 0x00FF_FFFF));
                    }
                } else {
                    *tpixel = (level << 24) + (fg & 0x00FF_FFFF);
                }
            }
        }
        return Ok(());
    }

    // Non-truecolor case, restored to its more or less original form
    for row in 0..bitmap.rows {
        let pcr = row.wrapping_mul(bitmap.pitch as u32) as i32;
        let mut pc0 = pcr;
        if bitmap.pixel_mode == FT_PIXEL_MODE_MONO {
            pc0 = pc0.wrapping_mul(8); // pc is measured in bits for monochrome images
        }

        let y = pen_y.wrapping_add(row as i32);

        // clip if out of bounds
        if y > im.cy2 || y < im.cy1 {
            continue;
        }

        for col in 0..bitmap.width {
            let pc = pc0.wrapping_add(col as i32);
            let tc_pixel = if bitmap.pixel_mode == FT_PIXEL_MODE_GRAY {
                // Round to GD_NUMCOLORS levels of antialiasing for index
                // color images since only 256 colors are available.
                ((bitmap_byte(bitmap, i64::from(pc)) * GD_NUMCOLORS) + num_grays / 2)
                    .checked_div(num_grays - 1)
                    .unwrap_or(0)
            } else if bitmap.pixel_mode == FT_PIXEL_MODE_MONO {
                // 2.0.5: mode_mono fix from Giuliano Pochini
                if mono_bit(bitmap, col, pcr) {
                    GD_NUMCOLORS
                } else {
                    0
                }
            } else {
                return Err("Unsupported ft_pixel_mode");
            };
            if tc_pixel == 0 {
                // if background
                continue;
            }

            let x = pen_x.wrapping_add(col as i32);

            // clip if out of bounds
            if x > im.cx2 || x < im.cx1 {
                continue;
            }
            // get pixel location in gd buffer
            let (Ok(yi), Ok(xi)) = (usize::try_from(y), usize::try_from(x)) else {
                continue;
            };
            let Some(&current) = im.pixels.get(yi).and_then(|r| r.get(xi)) else {
                continue;
            };
            let new = if tc_pixel == GD_NUMCOLORS {
                // use fg color directly. gd 2.0.2: watch out for negative
                // indexes (thanks to David Marwood).
                if fg < 0 {
                    fg.wrapping_neg()
                } else {
                    fg
                }
            } else {
                // find antialised color
                let tc_key = TweenColorKey {
                    pixel: tc_pixel,
                    bgcolor: i32::from(current),
                    fgcolor: fg,
                };
                let elem = gd_cache_get(tc_cache, &tc_key, tween_color_test, |_, key| {
                    Some(tween_color_fetch(im, key))
                });
                match elem {
                    Some(e) => e.tweencolor,
                    // C returns the cache's error, which tweenColorFetch never
                    // sets: NULL, so not an error.
                    None => return Ok(()),
                }
            };
            if let Some(p) = im.pixels.get_mut(yi).and_then(|r| r.get_mut(xi)) {
                *p = new as u8;
            }
        }
    }
    Ok(())
}

/// gdFontCacheMutexSetup: the mutex is a static here, so nothing to do.
pub(crate) fn gd_font_cache_mutex_setup() {}

/// gdFontCacheMutexShutdown: the mutex is a static here, so nothing to do.
pub(crate) fn gd_font_cache_mutex_shutdown() {}

/// gdFontCacheShutdown: shut down the font cache and free the allocated
/// resources. Harmless to call more than once.
pub(crate) fn gd_font_cache_shutdown() {
    let mut state = lock_font_cache();
    // 2.0.16: Gustavo Scotti: make sure we don't free this twice
    if let Some(FontState { cache, library }) = state.take() {
        gd_cache_delete(cache);
        drop(library); // FT_Done_FreeType
    }
}

/// gdFontCacheSetup on the locked state: 0, -1 if FreeType cannot start.
fn font_cache_setup(state: &mut Option<FontState>) -> i32 {
    if state.is_some() {
        // Already set up
        return 0;
    }
    let Ok(library) = Library::init() else {
        return -1;
    };
    *state = Some(FontState {
        cache: gd_cache_create(FONTCACHESIZE),
        library,
    });
    0
}

/// gdFontCacheSetup: set up the font cache (the string functions do it on
/// first use).
pub(crate) fn gd_font_cache_setup() -> i32 {
    font_cache_setup(&mut lock_font_cache())
}

/// gdImageStringFT: render a UTF-8 string onto `im` (None: only measure,
/// as imagettfbbox does). `brect` receives the bounding rectangle (lower
/// left, lower right, upper right, upper left corners). The error is the
/// text PHP shows in its warning.
#[allow(clippy::too_many_arguments)] // gdImageStringFT's C signature
pub(crate) fn gd_image_string_ft(
    im: Option<&mut GdImage>,
    brect: Option<&mut [i32; 8]>,
    fg: i32,
    fontlist: &[u8],
    ptsize: f64,
    angle: f64,
    x: i32,
    y: i32,
    string: &[u8],
) -> Result<(), &'static str> {
    gd_image_string_ft_ex(im, brect, fg, fontlist, ptsize, angle, x, y, string, None)
}

/// "%g" of C's printf (precision 6), for the xshow vector.
fn format_g(v: f64) -> String {
    if v.is_nan() {
        return if v.is_sign_negative() { "-nan" } else { "nan" }.to_string();
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    let strip = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    let e = format!("{v:.5e}");
    let (mantissa, exp) = e.split_once('e').unwrap_or((e.as_str(), "0"));
    let x: i32 = exp.parse().unwrap_or(0);
    if (-4..6).contains(&x) {
        let prec = usize::try_from(5 - x).unwrap_or(0);
        strip(&format!("{v:.prec$}"))
    } else {
        format!(
            "{}e{}{:02}",
            strip(mantissa),
            if x < 0 { '-' } else { '+' },
            x.unsigned_abs()
        )
    }
}

/// gdImageStringFTEx: gdImageStringFT with the extra parameters of
/// `strex` (line spacing, charmap, resolution, kerning, xshow, font path).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // gdImageStringFTEx's C signature
pub(crate) fn gd_image_string_ft_ex(
    mut im: Option<&mut GdImage>,
    brect: Option<&mut [i32; 8]>,
    fg: i32,
    fontlist: &[u8],
    ptsize: f64,
    angle: f64,
    x: i32,
    y: i32,
    string: &[u8],
    mut strex: Option<&mut GdFtStringExtra>,
) -> Result<(), &'static str> {
    let fontlist = c_str(fontlist);
    let string = c_str(string);
    let sin_a = angle.sin();
    let cos_a = angle.cos();
    let render = im
        .as_deref()
        .is_some_and(|im| im.true_color != 0 || (-255..=255).contains(&fg));
    // 2.0.13: Bob Ostermann: don't force autohint
    let mut render_mode = FT_LOAD_DEFAULT;
    // Now tuneable thanks to Wez Furlong
    let mut linespace = LINESPACE;

    if let Some(s) = strex.as_deref() {
        if (s.flags & GD_FTEX_LINESPACE) == GD_FTEX_LINESPACE {
            linespace = s.linespacing;
        }
    }
    // make a new tweenColorCache on every call because caching
    // colormappings between calls is not safe.
    let mut tc_cache: GdCache<TweenColor> = gd_cache_create(TWEENCOLORCACHESIZE);

    // initialize font library and font cache on first call
    let mut state = lock_font_cache();
    if font_cache_setup(&mut state) != 0 {
        return Err("Failure to initialize font library");
    }
    let Some(FontState { cache, library }) = state.as_mut() else {
        return Err("Failure to initialize font library");
    };

    // get the font (via font cache)
    let fontkey = FontKey {
        fontlist,
        flags: strex
            .as_deref()
            .map_or(0, |s| s.flags & (GD_FTEX_FONTPATHNAME | GD_FTEX_FONTCONFIG)),
    };
    let library: &Library = library;
    let font = gd_cache_get(cache, &fontkey, font_test, |error, key| {
        font_fetch(error, key, library)
    });
    let Some(font) = font else {
        return Err(cache.error.unwrap_or("Could not read font"));
    };
    let face = &font.face;

    let mut total_min = FtVector::default();
    let mut total_max = FtVector::default();

    // hdpi and vdpi support images at non-screen resolutions
    let mut hdpi = GD_RESOLUTION;
    let mut vdpi = GD_RESOLUTION;
    let mut encoding = GD_FTEX_UNICODE;
    if let Some(s) = strex.as_deref_mut() {
        if s.flags & GD_FTEX_RESOLUTION != 0 {
            hdpi = s.hdpi;
            vdpi = s.vdpi;
        }
        if s.flags & GD_FTEX_XSHOW != 0 {
            s.xshow = None;
        }
        // 2.0.12: allow explicit specification of the preferred map; but we
        // still fall back if it is not available.
        if s.flags & GD_FTEX_CHARMAP != 0 {
            encoding = s.charmap;
        }
        // 2.0.29: we can return the font path if desired
        if s.flags & GD_FTEX_RETURNFONTPATHNAME != 0 {
            s.fontpath = Some(font.fontpath.clone());
        }
    }

    let xx = (cos_a * f64::from(1 << 16)) as c_long;
    let yx = (sin_a * f64::from(1 << 16)) as c_long;
    let matrix = FtMatrix {
        xx,
        xy: yx.wrapping_neg(),
        yx,
        yy: xx,
    };

    // set rotation transform
    face.set_transform(Some(&matrix));

    let char_size = (ptsize * 64.0) as FtPos;
    let Some(platform_independent) = face.new_size() else {
        return Err("Could not set character size");
    };
    platform_independent.activate();
    if face.set_char_size(0, char_size, METRIC_RES.cast_unsigned(), METRIC_RES.cast_unsigned()) != 0 {
        return Err("Could not set character size");
    }

    let platform_specific = if render {
        let Some(ps) = face.new_size() else {
            return Err("Could not set character size");
        };
        ps.activate();
        if face.set_char_size(0, char_size, hdpi.cast_unsigned(), vdpi.cast_unsigned()) != 0 {
            return Err("Could not set character size");
        }
        Some(ps)
    } else {
        None
    };

    if fg < 0 {
        render_mode |= FT_LOAD_MONOCHROME;
    }

    // find requested charmap
    let mut encodingfound = false;
    let mut charmap: Option<i32> = None;
    let mut fallback_charmap: Option<i32> = None;
    for i in 0..face.num_charmaps() {
        charmap = Some(i);
        let enc = face.charmap_encoding(i).unwrap_or(0);

        if encoding == GD_FTEX_UNICODE {
            if enc == FT_ENCODING_UNICODE {
                encodingfound = true;
                break;
            }
            if fallback_charmap.is_none()
                && (enc == FT_ENCODING_MS_SYMBOL
                    || enc == FT_ENCODING_ADOBE_CUSTOM
                    || enc == FT_ENCODING_ADOBE_STANDARD)
            {
                fallback_charmap = Some(i);
            }
        } else if encoding == GD_FTEX_ADOBE_CUSTOM {
            if enc == FT_ENCODING_ADOBE_CUSTOM {
                encodingfound = true;
                break;
            }
            if fallback_charmap.is_none() && enc == FT_ENCODING_APPLE_ROMAN {
                fallback_charmap = Some(i);
            }
        } else if encoding == GD_FTEX_BIG5 {
            if enc == FT_ENCODING_BIG5 {
                encodingfound = true;
                break;
            }
        } else if encoding == GD_FTEX_SHIFT_JIS && enc == FT_ENCODING_SJIS {
            encodingfound = true;
            break;
        }
    }
    if !encodingfound && fallback_charmap.is_some() {
        charmap = fallback_charmap;
        encodingfound = true;
    }
    let Some(charmap) = charmap.filter(|_| encodingfound) else {
        // No character set found!
        return Err("No character set found");
    };
    face.set_charmap(charmap);
    let charmap_encoding = face.charmap_encoding(charmap).unwrap_or(0);

    let tmpstr: Vec<u8>;
    let next: &[u8] = if encoding == GD_FTEX_SHIFT_JIS {
        tmpstr = any2eucjp(string, BUFSIZ).1;
        c_str(&tmpstr)
    } else {
        string
    };

    // running position of non-rotated glyphs
    let mut penf = FtVector::default();
    // for postscript xshow operator
    let mut oldpenf = FtVector::default();
    let at = |p: usize| -> u8 { next.get(p).copied().unwrap_or(0) };
    let mut text: Vec<u32> = Vec::with_capacity(next.len());
    let mut p = 0usize;
    while at(p) != 0 {
        let ch: i32 = match encoding {
            GD_FTEX_UNICODE => {
                // use UTF-8 mapping from ASCII
                let (len, mut ch) = gd_tcl_utf_to_uni_char(&next[p..]);
                if charmap_encoding == FT_ENCODING_MS_SYMBOL {
                    // The constant 0xf000 was determined by inspection of the
                    // character codes stored in Microsoft font symbol.ttf.
                    ch |= 0xf000;
                }
                p += len;
                ch
            }
            GD_FTEX_SHIFT_JIS => {
                let c = at(p);
                let ch = if (0xA1..=0xFE).contains(&c) {
                    p += 1;
                    let mut jiscode = 0x100 * i32::from(c & 0x7F) + i32::from(at(p) & 0x7F);

                    let mut ch = (jiscode >> 8) & 0xFF;
                    jiscode &= 0xFF;

                    if ch & 1 != 0 {
                        jiscode += 0x40 - 0x21;
                    } else {
                        jiscode += 0x9E - 0x21;
                    }

                    if jiscode >= 0x7F {
                        jiscode += 1;
                    }
                    ch = (ch - 0x21) / 2 + 0x81;
                    if ch >= 0xA0 {
                        ch += 0x40;
                    }

                    (ch << 8) + jiscode
                } else {
                    i32::from(c) // don't extend sign
                };
                if at(p) != 0 {
                    p += 1;
                }
                ch
            }
            GD_FTEX_BIG5 => {
                // Big 5 mapping: use "JIS-8 half-width katakana" coding from
                // 8-bit characters.
                let mut ch = i32::from(at(p)); // don't extend sign
                p += 1;
                if ch >= 161 // first code of JIS-8 pair
                    && at(p) != 0
                {
                    // don't advance past '\0'
                    // TBB: Fix from Kwok Wah On: & 255 needed
                    ch = (ch * 256) + i32::from(at(p));
                    p += 1;
                }
                ch
            }
            // GD_FTEX_ADOBE_CUSTOM and anything else
            _ => {
                let ch = i32::from(at(p));
                p += 1;
                ch
            }
        };
        text.push(ch.cast_unsigned());
    }

    platform_independent.activate();

    let Some(info) = text_layout(&text, face, strex.as_deref()) else {
        return Err("Problem doing text layout");
    };

    for (i, gi) in info.iter().enumerate() {
        platform_independent.activate();

        let ch = text.get(gi.cluster).copied().unwrap_or(0);

        // carriage returns
        if ch == u32::from(b'\r') {
            penf.x = 0;
            continue;
        }

        // newlines
        if ch == u32::from(b'\n') {
            // 2.0.13: reset penf.x. Christopher J. Grayce
            penf.x = 0;
            penf.y = (penf.y as f64
                + linespace * ptsize * 64.0 * f64::from(METRIC_RES) / 72.0)
                as FtPos;
            penf.y &= !63; // round down to 1/METRIC_RES
            continue;
        }

        let glyph_index = gi.index;
        // When we know the position of the second or subsequent character,
        // save the (kerned) advance from the preceeding character in the
        // xshow vector
        if i != 0 {
            if let Some(s) = strex.as_deref_mut() {
                if s.flags & GD_FTEX_XSHOW != 0 {
                    let advance = penf.x.wrapping_sub(oldpenf.x) as f64 * f64::from(hdpi)
                        / f64::from(64 * METRIC_RES);
                    let xshow = s.xshow.get_or_insert_with(Vec::new);
                    xshow.extend_from_slice(format_g(advance).as_bytes());
                    xshow.push(b' ');
                }
            }
        }
        oldpenf.x = penf.x;

        // load glyph image into the slot (erase previous one)
        if face.load_glyph(glyph_index, FT_LOAD_DEFAULT) != 0 {
            return Err("Problem loading glyph");
        }

        let hori_advance = gi.x_advance as i32;
        let vert_advance = gi.y_advance as i32;

        if brect.is_some() {
            // only if need brect
            let metrics = face.glyph_metrics();
            let glyph_min = FtVector {
                x: penf.x.wrapping_add(metrics.hori_bearing_x),
                y: penf.y.wrapping_sub(metrics.hori_bearing_y),
            };
            let glyph_max = FtVector {
                x: penf.x.wrapping_add(c_long::from(hori_advance)),
                y: glyph_min.y.wrapping_add(metrics.height),
            };

            if i == 0 {
                total_min = glyph_min;
                total_max = glyph_max;
            } else {
                total_min.x = total_min.x.min(glyph_min.x);
                total_min.y = total_min.y.min(glyph_min.y);
                total_max.x = total_max.x.max(glyph_max.x);
                total_max.y = total_max.y.max(glyph_max.y);
            }
        }

        if let (Some(ps), Some(im)) = (platform_specific.as_ref(), im.as_deref_mut()) {
            ps.activate();

            // load glyph again into the slot (erase previous one) - this
            // time with scaling
            if face.load_glyph(glyph_index, render_mode) != 0 {
                return Err("Problem loading glyph");
            }

            // load and transform glyph image
            let Ok(mut image) = face.get_glyph() else {
                return Err("Problem rendering glyph");
            };

            if image.format() != FT_GLYPH_FORMAT_BITMAP
                && image.to_bitmap(FT_RENDER_MODE_NORMAL) != 0
            {
                return Err("Problem rendering glyph");
            }

            // now, draw to our target surface
            if let Some(bm) = image.bitmap() {
                // position rounded down to nearest pixel at current dpi
                let pen_x = penf.x.wrapping_add(gi.x_offset);
                let pen_y = penf.y.wrapping_sub(gi.y_offset);
                let draw_x = (f64::from(x)
                    + (pen_x as f64 * cos_a + pen_y as f64 * sin_a) * f64::from(hdpi)
                        / f64::from(METRIC_RES * 64)
                    + f64::from(bm.left)) as i32;
                let draw_y = (f64::from(y)
                    - (pen_x as f64 * sin_a - pen_y as f64 * cos_a) * f64::from(vdpi)
                        / f64::from(METRIC_RES * 64)
                    - f64::from(bm.top)) as i32;
                // C ignores the result.
                let _ = gdft_draw_bitmap(&mut tc_cache, im, fg, &bm, draw_x, draw_y);
            }
            // FT_Done_Glyph(image) as `image` drops
        }

        penf.x = penf.x.wrapping_add(c_long::from(hori_advance));
        penf.y = penf.y.wrapping_add(c_long::from(vert_advance));
    }

    // Save the (unkerned) advance from the last character in the xshow vector
    if let Some(s) = strex.as_deref_mut() {
        if s.flags & GD_FTEX_XSHOW != 0 {
            if let Some(xshow) = s.xshow.as_mut() {
                let advance = penf.x.wrapping_sub(oldpenf.x) as f64 * f64::from(hdpi)
                    / f64::from(64 * METRIC_RES);
                xshow.extend_from_slice(format_g(advance).as_bytes());
            }
        }
    }

    if let Some(brect) = brect {
        // rotate bounding rectangle, scale and round to int pixels, and
        // translate
        let scalex = f64::from(hdpi) / f64::from(64 * METRIC_RES);
        let scaley = f64::from(vdpi) / f64::from(64 * METRIC_RES);
        let (min_x, min_y) = (total_min.x as f64, total_min.y as f64);
        let (max_x, max_y) = (total_max.x as f64, total_max.y as f64);
        let (fx, fy) = (f64::from(x), f64::from(y));

        brect[0] = (fx + (min_x * cos_a + max_y * sin_a) * scalex) as i32;
        brect[1] = (fy - (min_x * sin_a - max_y * cos_a) * scaley) as i32;
        brect[2] = (fx + (max_x * cos_a + max_y * sin_a) * scalex) as i32;
        brect[3] = (fy - (max_x * sin_a - max_y * cos_a) * scaley) as i32;
        brect[4] = (fx + (max_x * cos_a + min_y * sin_a) * scalex) as i32;
        brect[5] = (fy - (max_x * sin_a - min_y * cos_a) * scaley) as i32;
        brect[6] = (fx + (min_x * cos_a + min_y * sin_a) * scalex) as i32;
        brect[7] = (fy - (min_x * sin_a - min_y * cos_a) * scaley) as i32;
    }

    // FT_Done_Size, in C's order
    drop(platform_independent);
    drop(platform_specific);
    Ok(())
}

/// font_path: look up a font using font names as file names. Each
/// ';'-separated name is tried as a path (if it has a '/' or '\'), then in
/// each ':'-separated directory of GDFONTPATH (or the default path), as is
/// if it has a '.', else with the suffixes .ttf, .pfa, .pfb and .dfont.
fn font_path(name_list: &[u8]) -> Result<Vec<u8>, &'static str> {
    // Search the pathlist for any of a list of font names.
    let fontsearchpath: Vec<u8> = std::env::var_os("GDFONTPATH")
        .map_or_else(|| DEFAULT_FONTPATH.to_vec(), OsStringExt::into_vec);
    let fontsearchpath = c_str(&fontsearchpath);

    let mut fullname: Vec<u8> = Vec::new();
    let mut font_found = false;
    'names: for name in name_list
        .split(|&b| b == LISTSEPARATOR)
        .filter(|n| !n.is_empty())
    {
        // if name is an absolute or relative pathname then test directly
        if name.contains(&b'/') || name.contains(&b'\\') {
            fullname = name.to_vec();
            if readable(&fullname) {
                font_found = true;
                break;
            }
        }
        for dir in fontsearchpath
            .split(|&b| b == PATHSEPARATOR)
            .filter(|d| !d.is_empty())
        {
            if name.contains(&b'.') {
                fullname = [dir, b"/", name].concat();
                if readable(&fullname) {
                    font_found = true;
                    break 'names;
                }
                continue;
            }
            for suffix in [&b".ttf"[..], b".pfa", b".pfb", b".dfont"] {
                fullname = [dir, b"/", name, suffix].concat();
                if readable(&fullname) {
                    font_found = true;
                    break 'names;
                }
            }
        }
    }
    if !font_found {
        return Err("Could not find/open font");
    }
    Ok(fullname)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_decoding() {
        assert_eq!(gd_tcl_utf_to_uni_char(b"A"), (1, 65));
        assert_eq!(gd_tcl_utf_to_uni_char(b""), (1, 0));
        assert_eq!(gd_tcl_utf_to_uni_char("é".as_bytes()), (2, 0xE9));
        assert_eq!(gd_tcl_utf_to_uni_char("水".as_bytes()), (3, 0x6C34));
        // a lead byte without its trail bytes stands for itself
        assert_eq!(gd_tcl_utf_to_uni_char(b"\xC3"), (1, 0xC3));
        assert_eq!(gd_tcl_utf_to_uni_char(b"\xE6\xB0"), (1, 0xE6));
        // naked trail byte
        assert_eq!(gd_tcl_utf_to_uni_char(b"\x80"), (1, 0x80));
        // four-byte sequences are not decoded (TCL_UTF_MAX 3)
        assert_eq!(gd_tcl_utf_to_uni_char("😀".as_bytes()), (1, 0xF0));
    }

    #[test]
    fn numeric_entities() {
        assert_eq!(gd_tcl_utf_to_uni_char(b"&#197;x"), (6, 197));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&#x6C34;"), (8, 0x6C34));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&#X6c34;"), (8, 0x6C34));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&#;"), (3, 0));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&#x;"), (4, 0));
        // the ';' must come by offset 7: five decimal digits at most
        assert_eq!(gd_tcl_utf_to_uni_char(b"&#12345;"), (8, 12_345));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&#123456;"), (1, 38));
        // four hex digits at most, for the same reason
        assert_eq!(gd_tcl_utf_to_uni_char(b"&#x12345;"), (1, 38));
        // unterminated
        assert_eq!(gd_tcl_utf_to_uni_char(b"&#65"), (1, 38));
    }

    #[test]
    fn named_entities() {
        assert_eq!(gd_tcl_utf_to_uni_char(b"&Aring;"), (7, 197));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&amp;"), (5, 38));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&thetasym;"), (10, 977));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&zwnj;"), (6, 8204));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&nosuch;"), (1, 38));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&;"), (1, 38));
        assert_eq!(gd_tcl_utf_to_uni_char(b"&amp"), (1, 38));
    }

    #[test]
    fn entity_table_is_sorted() {
        assert!(ENTITIES.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(ENTITIES.iter().all(|(n, _)| n.len() <= ENTITY_NAME_LENGTH_MAX));
    }

    #[test]
    fn printf_g() {
        // Expected values printed by C's printf("%g").
        let cases: [(f64, &str); 22] = [
            (0.0, "0"),
            (-0.0, "-0"),
            (1.0, "1"),
            (0.5, "0.5"),
            (12.34, "12.34"),
            (1e-5, "1e-05"),
            (123_456.0, "123456"),
            (1_234_567.0, "1.23457e+06"),
            (0.0001, "0.0001"),
            (99999.95, "99999.9"),
            (999_999.5, "1e+06"),
            (1e300, "1e+300"),
            (-2.5, "-2.5"),
            (3.141_592_65, "3.14159"),
            (0.000_123_456_789, "0.000123457"),
            (100_000.0, "100000"),
            (1e-4, "0.0001"),
            (9.5e-5, "9.5e-05"),
            (5.0, "5"),
            (15.36, "15.36"),
            (7.68, "7.68"),
            (-11.52, "-11.52"),
        ];
        for (v, want) in cases {
            assert_eq!(format_g(v), want, "{v}");
        }
    }

    #[test]
    fn default_font_path() {
        assert_eq!(
            DEFAULT_FONTPATH,
            &b"/usr/X11R6/lib/X11/fonts/TrueType:/usr/X11R6/lib/X11/fonts/truetype:\
/usr/X11R6/lib/X11/fonts/TTF:/usr/share/fonts/TrueType:/usr/share/fonts/truetype:\
/usr/openwin/lib/X11/fonts/TrueType:/usr/X11R6/lib/X11/fonts/Type1:\
/usr/lib/X11/fonts/Type1:/usr/openwin/lib/X11/fonts/Type1"[..]
        );
    }

    #[test]
    fn c_string_helpers() {
        assert_eq!(c_str(b"abc\0def"), b"abc");
        assert_eq!(c_str(b"abc"), b"abc");
        assert_eq!(find(b"/x/a.pfa.pfb", b".pfb"), Some(8));
        assert_eq!(find(b"/x/a.pfa.pfb", b".pfa"), Some(4));
        assert_eq!(find(b"abc", b".pfa"), None);
    }

    #[test]
    fn missing_font_is_reported() {
        let mut brect = [0; 8];
        let err = gd_image_string_ft(
            None,
            Some(&mut brect),
            0,
            b"/nonexistent/dir/NoSuchFont.ttf",
            10.0,
            0.0,
            0,
            0,
            b"x",
        );
        assert_eq!(err, Err("Could not find/open font"));
        assert_eq!(brect, [0; 8]);
    }
}
