// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The charset converters behind `UConverter`, on the `encoding_rs` crate
//! rather than ICU's `ucnv_*`.
//!
//! [`Converter`] keeps the shape of the ICU API php-src's converter.cpp
//! drives: open by name, the converter type, substitution characters, and
//! conversion to and from UTF-16 with error callbacks, including the
//! `REASON_RESET`, `REASON_CLOSE` and `REASON_CLONE` calls ICU makes.
//!
//! US-ASCII, ISO-8859-1, UTF-16 and UTF-32 (with a byte order mark or in
//! either byte order) are ICU's algorithmic converters, which `encoding_rs`
//! leaves out or folds into others; they are written here, with ICU's
//! names, aliases, types, substitution bytes and error reports. The other
//! encodings, their names and their mappings are `encoding_rs`'s, which are
//! the WHATWG Encoding Standard's, so they differ from ICU's:
//!
//! * their names resolve as WHATWG labels (`windows-1252`, not ICU's
//!   `ibm-5348_P100-1997`);
//! * there is no UTF-7, CESU-8, SCSU, BOCU-1, EBCDIC or ISO-2022-KR/CN;
//! * a malformed sequence is reported as `encoding_rs` splits it (an
//!   overlong UTF-8 pair is two errors, not one), as `REASON_UNASSIGNED`
//!   in a single-byte encoding and `REASON_ILLEGAL` in the others;
//! * `getAliases()` gives the encoding's own name and `getStandards()`
//!   the one standard, `WHATWG`.

use std::cell::RefCell;

use encoding_rs::{
    DecoderResult, EncoderResult, Encoding, BIG5, EUC_JP, EUC_KR, GB18030, GBK, IBM866,
    ISO_2022_JP, ISO_8859_10, ISO_8859_13, ISO_8859_14, ISO_8859_15, ISO_8859_16, ISO_8859_2,
    ISO_8859_3, ISO_8859_4, ISO_8859_5, ISO_8859_6, ISO_8859_7, ISO_8859_8, ISO_8859_8_I, KOI8_R,
    KOI8_U, MACINTOSH, SHIFT_JIS, UTF_16BE, UTF_16LE, UTF_8, WINDOWS_1250, WINDOWS_1251,
    WINDOWS_1252, WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257,
    WINDOWS_1258, WINDOWS_874, X_MAC_CYRILLIC, X_USER_DEFINED,
};

use crate::cnv_sbcs::{SbcsInfo, SBCS};
use crate::error::UErrorCode;

/// `UConverterCallbackReason`: `UCNV_UNASSIGNED`.
const REASON_UNASSIGNED: i32 = 0;
/// `UCNV_ILLEGAL`.
const REASON_ILLEGAL: i32 = 1;
/// `UCNV_RESET`.
const REASON_RESET: i32 = 3;
/// `UCNV_CLOSE`.
const REASON_CLOSE: i32 = 4;
/// `UCNV_CLONE`.
const REASON_CLONE: i32 = 5;

/// `UConverterType` values (`UConverter::SBCS` …) of the encodings here.
pub mod conv_type {
    /// `UCNV_SBCS`.
    pub const SBCS: i32 = 0;
    /// `UCNV_MBCS`.
    pub const MBCS: i32 = 2;
    /// `UCNV_LATIN_1`.
    pub const LATIN_1: i32 = 3;
    /// `UCNV_UTF8`.
    pub const UTF8: i32 = 4;
    /// `UCNV_UTF16_BigEndian`.
    pub const UTF16_BIG_ENDIAN: i32 = 5;
    /// `UCNV_UTF16_LittleEndian`.
    pub const UTF16_LITTLE_ENDIAN: i32 = 6;
    /// `UCNV_UTF32_BigEndian`.
    pub const UTF32_BIG_ENDIAN: i32 = 7;
    /// `UCNV_UTF32_LittleEndian`.
    pub const UTF32_LITTLE_ENDIAN: i32 = 8;
    /// `UCNV_ISO_2022`.
    pub const ISO_2022: i32 = 10;
    /// `UCNV_US_ASCII`.
    pub const US_ASCII: i32 = 26;
    /// `UCNV_UTF7`.
    pub const UTF7: i32 = 27;
    /// `UCNV_UTF16`.
    pub const UTF16: i32 = 29;
    /// `UCNV_UTF32`.
    pub const UTF32: i32 = 30;
    /// `UCNV_CESU8`.
    pub const CESU8: i32 = 31;
    /// `UCNV_IMAP_MAILBOX`.
    pub const IMAP_MAILBOX: i32 = 32;
}

/// The byte order of a UTF-16 or UTF-32 converter: `Mark` reads a byte
/// order mark (big-endian without one) and writes one, in the platform's
/// order, as ICU's `UTF-16` and `UTF-32` do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    Big,
    Little,
    Mark,
}

/// An algorithmic converter (ICU's `ucnvlat1.cpp`, `ucnv_u16.cpp`,
/// `ucnv_u32.cpp`, `ucnv_u7.cpp` and `ucnv_u8.cpp`): one `encoding_rs` lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Algo {
    Ascii,
    Latin1,
    Utf16(Order),
    Utf32(Order),
    Utf7,
    ImapMailbox,
    Cesu8,
}

/// What a converter converts with.
#[derive(Clone, Copy)]
enum Codec {
    Rs(&'static Encoding),
    Algo(Algo),
    Sbcs(&'static SbcsInfo),
}

impl std::fmt::Debug for Codec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rs(e) => f.debug_tuple("Rs").field(&e.name()).finish(),
            Self::Algo(a) => f.debug_tuple("Algo").field(a).finish(),
            Self::Sbcs(s) => f.debug_tuple("Sbcs").field(&s.name).finish(),
        }
    }
}

impl PartialEq for Codec {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Rs(a), Self::Rs(b)) => a == b,
            (Self::Algo(a), Self::Algo(b)) => a == b,
            (Self::Sbcs(a), Self::Sbcs(b)) => a.name == b.name,
            _ => false,
        }
    }
}

impl Eq for Codec {}

/// An algorithmic converter's ICU name, type and aliases (ICU 74's
/// convrtrs.txt, in its order).
struct AlgoInfo {
    algo: Algo,
    name: &'static str,
    ty: i32,
    aliases: &'static [&'static str],
}

/// The algorithmic converters, in the order `ucnv_getAvailableName()`
/// lists the ones it starts with.
static ALGOS: [AlgoInfo; 11] = [
    AlgoInfo {
        algo: Algo::Utf16(Order::Mark),
        name: "UTF-16",
        ty: conv_type::UTF16,
        aliases: &[
            "UTF-16",
            "ISO-10646-UCS-2",
            "ibm-1204",
            "ibm-1205",
            "unicode",
            "csUnicode",
            "ucs-2",
        ],
    },
    AlgoInfo {
        algo: Algo::Utf16(Order::Big),
        name: "UTF-16BE",
        ty: conv_type::UTF16_BIG_ENDIAN,
        aliases: &[
            "UTF-16BE",
            "x-utf-16be",
            "UnicodeBigUnmarked",
            "ibm-1200",
            "ibm-1201",
            "ibm-13488",
            "ibm-13489",
            "ibm-17584",
            "ibm-17585",
            "ibm-21680",
            "ibm-21681",
            "ibm-25776",
            "ibm-25777",
            "ibm-29872",
            "ibm-29873",
            "ibm-61955",
            "ibm-61956",
            "windows-1201",
            "cp1200",
            "cp1201",
            "UTF16_BigEndian",
        ],
    },
    AlgoInfo {
        algo: Algo::Utf16(Order::Little),
        name: "UTF-16LE",
        ty: conv_type::UTF16_LITTLE_ENDIAN,
        aliases: &[
            "UTF-16LE",
            "x-utf-16le",
            "UnicodeLittleUnmarked",
            "ibm-1202",
            "ibm-1203",
            "ibm-13490",
            "ibm-13491",
            "ibm-17586",
            "ibm-17587",
            "ibm-21682",
            "ibm-21683",
            "ibm-25778",
            "ibm-25779",
            "ibm-29874",
            "ibm-29875",
            "UTF16_LittleEndian",
            "windows-1200",
        ],
    },
    AlgoInfo {
        algo: Algo::Utf32(Order::Mark),
        name: "UTF-32",
        ty: conv_type::UTF32,
        aliases: &[
            "UTF-32",
            "ISO-10646-UCS-4",
            "ibm-1236",
            "ibm-1237",
            "csUCS4",
            "ucs-4",
        ],
    },
    AlgoInfo {
        algo: Algo::Utf32(Order::Big),
        name: "UTF-32BE",
        ty: conv_type::UTF32_BIG_ENDIAN,
        aliases: &[
            "UTF-32BE",
            "UTF32_BigEndian",
            "ibm-1232",
            "ibm-1233",
            "ibm-9424",
        ],
    },
    AlgoInfo {
        algo: Algo::Utf32(Order::Little),
        name: "UTF-32LE",
        ty: conv_type::UTF32_LITTLE_ENDIAN,
        aliases: &["UTF-32LE", "UTF32_LittleEndian", "ibm-1234", "ibm-1235"],
    },
    AlgoInfo {
        algo: Algo::Utf7,
        name: "UTF-7",
        ty: conv_type::UTF7,
        aliases: &[
            "UTF-7",
            "windows-65000",
            "unicode-1-1-utf-7",
            "unicode-2-0-utf-7",
            "csUnicode11UTF7",
        ],
    },
    AlgoInfo {
        algo: Algo::ImapMailbox,
        name: "IMAP-mailbox-name",
        ty: conv_type::IMAP_MAILBOX,
        aliases: &["IMAP-mailbox-name", "UTF7-IMAP", "UTF-7-IMAP"],
    },
    AlgoInfo {
        algo: Algo::Cesu8,
        name: "CESU-8",
        ty: conv_type::CESU8,
        aliases: &["CESU-8", "ibm-9400", "csCESU-8"],
    },
    AlgoInfo {
        algo: Algo::Latin1,
        name: "ISO-8859-1",
        ty: conv_type::LATIN_1,
        aliases: &[
            "ISO-8859-1",
            "ibm-819",
            "IBM819",
            "cp819",
            "latin1",
            "8859_1",
            "csISOLatin1",
            "iso-ir-100",
            "ISO_8859-1:1987",
            "l1",
            "819",
        ],
    },
    AlgoInfo {
        algo: Algo::Ascii,
        name: "US-ASCII",
        ty: conv_type::US_ASCII,
        aliases: &[
            "US-ASCII",
            "ASCII",
            "ANSI_X3.4-1968",
            "ANSI_X3.4-1986",
            "ISO_646.irv:1991",
            "iso_646.irv:1983",
            "ISO646-US",
            "us",
            "csASCII",
            "iso-ir-6",
            "cp367",
            "ascii7",
            "646",
            "windows-20127",
            "ibm-367",
            "IBM367",
        ],
    },
];

/// A converter name as ICU compares it: letters lowercased, digits kept
/// but for a zero that starts a number of several digits, anything else
/// dropped (`ucnv_compareNames()`).
fn name_key(name: &str) -> String {
    let b = name.as_bytes();
    let mut out = String::with_capacity(b.len());
    let mut after_digit = false;
    for (i, &c) in b.iter().enumerate() {
        if c.is_ascii_alphabetic() {
            out.push(char::from(c.to_ascii_lowercase()));
            after_digit = false;
        } else if c == b'0' {
            if !after_digit && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
                continue;
            }
            out.push('0');
        } else if c.is_ascii_digit() {
            out.push(char::from(c));
            after_digit = true;
        } else {
            after_digit = false;
        }
    }
    out
}

/// The algorithmic converter `name` is an ICU alias of.
fn algo_info(name: &str) -> Option<&'static AlgoInfo> {
    let key = name_key(name);
    ALGOS
        .iter()
        .find(|a| a.aliases.iter().any(|n| name_key(n) == key))
}

/// The single-byte table converter `name` is an ICU alias of.
fn sbcs_info(name: &str) -> Option<&'static SbcsInfo> {
    let key = name_key(name);
    SBCS.iter()
        .find(|s| s.aliases.iter().any(|n| name_key(n) == key))
}

fn info_of(algo: Algo) -> &'static AlgoInfo {
    ALGOS.iter().find(|a| a.algo == algo).unwrap_or(&ALGOS[0])
}

/// Whether ICU's `UTF-16` and `UTF-32` write little-endian here.
const LITTLE_ENDIAN: bool = cfg!(target_endian = "little");

/// Every encoding a name can open, in the Encoding Standard's order (its
/// `replacement` encoding is left out: it only stands for refused ones).
static ENCODINGS: [&Encoding; 39] = [
    UTF_8,
    IBM866,
    ISO_8859_2,
    ISO_8859_3,
    ISO_8859_4,
    ISO_8859_5,
    ISO_8859_6,
    ISO_8859_7,
    ISO_8859_8,
    ISO_8859_8_I,
    ISO_8859_10,
    ISO_8859_13,
    ISO_8859_14,
    ISO_8859_15,
    ISO_8859_16,
    KOI8_R,
    KOI8_U,
    MACINTOSH,
    WINDOWS_874,
    WINDOWS_1250,
    WINDOWS_1251,
    WINDOWS_1252,
    WINDOWS_1253,
    WINDOWS_1254,
    WINDOWS_1255,
    WINDOWS_1256,
    WINDOWS_1257,
    WINDOWS_1258,
    X_MAC_CYRILLIC,
    GBK,
    GB18030,
    BIG5,
    EUC_JP,
    ISO_2022_JP,
    SHIFT_JIS,
    EUC_KR,
    UTF_16BE,
    UTF_16LE,
    X_USER_DEFINED,
];

/// The output of a to-Unicode callback.
#[derive(Debug)]
pub struct U16Sink<'a> {
    out: &'a mut Vec<u16>,
}

impl U16Sink<'_> {
    /// Free space in UTF-16 code units: the output grows as needed.
    #[allow(clippy::unused_self)]
    pub fn available(&self) -> i64 {
        i64::MAX
    }

    /// Appends one code unit.
    pub fn push(&mut self, u: u16) {
        self.out.push(u);
    }
}

/// The output of a from-Unicode callback.
#[derive(Debug)]
pub struct ByteSink<'a> {
    out: &'a mut Vec<u8>,
}

impl ByteSink<'_> {
    /// Free space in bytes: the output grows as needed.
    #[allow(clippy::unused_self)]
    pub fn available(&self) -> i64 {
        i64::MAX
    }

    /// Appends bytes.
    pub fn push(&mut self, b: &[u8]) {
        self.out.extend_from_slice(b);
    }
}

/// Receives a converter's callbacks, as ICU's `UConverterToUCallback` and
/// `UConverterFromUCallback` do.
#[allow(clippy::wrong_self_convention)]
pub trait Callbacks {
    /// To-Unicode callback: `source` is the input after the offending
    /// bytes, `units` those bytes; `error` is the in/out status.
    fn to_u(
        &mut self,
        reason: i32,
        source: &[u8],
        units: &[u8],
        error: &mut i32,
        sink: &mut U16Sink<'_>,
    );
    /// From-Unicode callback: `units` are the offending code units.
    fn from_u(
        &mut self,
        reason: i32,
        units: &[u16],
        code_point: i32,
        error: &mut i32,
        sink: &mut ByteSink<'_>,
    );
}

/// A boxed [`Callbacks`].
pub type CallbackCell = Box<dyn Callbacks>;

/// One converter: an encoding, its substitution bytes and the callbacks.
pub struct Converter {
    codec: Codec,
    subst: Vec<u8>,
    callbacks: RefCell<Option<CallbackCell>>,
}

impl std::fmt::Debug for Converter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Converter")
            .field("codec", &self.codec)
            .field("subst", &self.subst)
            .finish_non_exhaustive()
    }
}

/// The shortest and longest substitution an encoding takes (ICU's
/// `minBytesPerChar` and `maxBytesPerChar`, which `ucnv_setSubstChars`
/// checks against).
fn subst_len_range(codec: Codec) -> (usize, usize) {
    let enc = match codec {
        Codec::Rs(e) => e,
        Codec::Algo(Algo::Ascii | Algo::Latin1) | Codec::Sbcs(_) => return (1, 1),
        Codec::Algo(Algo::Utf16(_)) => return (2, 2),
        Codec::Algo(Algo::Utf32(_)) => return (4, 4),
        Codec::Algo(Algo::Utf7 | Algo::ImapMailbox) => return (1, 4),
        Codec::Algo(Algo::Cesu8) => return (1, 3),
    };
    if enc == UTF_8 {
        (1, 3)
    } else if enc == UTF_16BE || enc == UTF_16LE {
        (2, 2)
    } else if enc.is_single_byte() {
        (1, 1)
    } else if enc == GB18030 {
        (1, 4)
    } else if enc == EUC_JP || enc == ISO_2022_JP {
        (1, 3)
    } else {
        (1, 2)
    }
}

/// The substitution bytes an encoding starts with: U+FFFD in the UTF
/// encodings, the control character SUB (0x1A) in the others.
fn default_subst(codec: Codec) -> Vec<u8> {
    let little = |o: Order| o == Order::Little || o == Order::Mark && LITTLE_ENDIAN;
    let enc = match codec {
        Codec::Rs(e) => e,
        Codec::Algo(Algo::Ascii | Algo::Latin1) | Codec::Sbcs(_) => return vec![0x1a],
        Codec::Algo(Algo::Utf7 | Algo::ImapMailbox | Algo::Cesu8) => {
            return "\u{fffd}".as_bytes().to_vec();
        }
        Codec::Algo(Algo::Utf16(o)) => {
            return if little(o) {
                vec![0xfd, 0xff]
            } else {
                vec![0xff, 0xfd]
            };
        }
        Codec::Algo(Algo::Utf32(o)) => {
            return if little(o) {
                vec![0xfd, 0xff, 0, 0]
            } else {
                vec![0, 0, 0xff, 0xfd]
            };
        }
    };
    if enc == UTF_8 {
        "\u{fffd}".as_bytes().to_vec()
    } else if enc == UTF_16BE {
        vec![0xff, 0xfd]
    } else if enc == UTF_16LE {
        vec![0xfd, 0xff]
    } else {
        vec![0x1a]
    }
}

impl Converter {
    /// Opens the converter an ICU alias of an algorithmic converter or a
    /// WHATWG label names, with the status `ucnv_open` would leave (no
    /// warning: these names are never ambiguous).
    ///
    /// # Errors
    /// `U_FILE_ACCESS_ERROR`, ICU's error for an unknown converter, when
    /// the name is neither.
    pub fn open(name: &str) -> Result<(Self, UErrorCode), UErrorCode> {
        let codec = if let Some(a) = algo_info(name) {
            Codec::Algo(a.algo)
        } else if let Some(e) = Encoding::for_label_no_replacement(name.as_bytes()) {
            Codec::Rs(e)
        } else if let Some(s) = sbcs_info(name) {
            Codec::Sbcs(s)
        } else {
            return Err(UErrorCode::FILE_ACCESS_ERROR);
        };
        Ok((
            Self {
                codec,
                subst: default_subst(codec),
                callbacks: RefCell::new(None),
            },
            UErrorCode::ZERO,
        ))
    }

    /// Routes this converter's callbacks to `cell`.
    ///
    /// # Errors
    /// None; the result keeps ICU's signature.
    pub fn set_callbacks(&mut self, cell: CallbackCell) -> Result<(), UErrorCode> {
        *self.callbacks.get_mut() = Some(cell);
        Ok(())
    }

    /// Calls the callbacks with a reason that reports no error: the
    /// to-Unicode one when `to`, the from-Unicode one when `from`.
    fn notify(&self, reason: i32, to: bool, from: bool) {
        let Ok(mut cb) = self.callbacks.try_borrow_mut() else {
            return;
        };
        let Some(cb) = cb.as_mut() else { return };
        if to {
            let (mut e, mut out) = (0, Vec::new());
            cb.to_u(reason, &[], &[], &mut e, &mut U16Sink { out: &mut out });
        }
        if from {
            let (mut e, mut out) = (0, Vec::new());
            cb.from_u(reason, &[], 0, &mut e, &mut ByteSink { out: &mut out });
        }
    }

    /// A copy of the converter without callbacks, as `ucnv_clone()` makes
    /// one: this converter's callbacks are called with `REASON_CLONE`.
    ///
    /// # Errors
    /// None; the result keeps ICU's signature.
    pub fn duplicate(&self) -> Result<Self, UErrorCode> {
        self.notify(REASON_CLONE, true, true);
        Ok(Self {
            codec: self.codec,
            subst: self.subst.clone(),
            callbacks: RefCell::new(None),
        })
    }

    /// The encoding's name.
    ///
    /// # Errors
    /// None; the result keeps ICU's signature.
    pub fn name(&self) -> Result<String, UErrorCode> {
        Ok(match self.codec {
            Codec::Rs(e) => e.name(),
            Codec::Algo(a) => info_of(a).name,
            Codec::Sbcs(s) => s.name,
        }
        .to_owned())
    }

    /// The `UConverterType` closest to the encoding.
    pub fn conv_type(&self) -> i32 {
        let e = match self.codec {
            Codec::Rs(e) => e,
            Codec::Algo(a) => return info_of(a).ty,
            Codec::Sbcs(_) => return conv_type::SBCS,
        };
        if e == UTF_8 {
            conv_type::UTF8
        } else if e == UTF_16BE {
            conv_type::UTF16_BIG_ENDIAN
        } else if e == UTF_16LE {
            conv_type::UTF16_LITTLE_ENDIAN
        } else if e == ISO_2022_JP {
            conv_type::ISO_2022
        } else if e.is_single_byte() {
            conv_type::SBCS
        } else {
            conv_type::MBCS
        }
    }

    /// Sets the bytes written for a character the encoding cannot hold.
    ///
    /// # Errors
    /// `U_ILLEGAL_ARGUMENT_ERROR` when their length is outside what one
    /// character of the encoding takes, as `ucnv_setSubstChars()` checks.
    pub fn set_subst_chars(&mut self, chars: &[u8]) -> Result<(), UErrorCode> {
        let (min, max) = subst_len_range(self.codec);
        if !(min..=max).contains(&chars.len()) {
            return Err(UErrorCode::ILLEGAL_ARGUMENT_ERROR);
        }
        self.subst = chars.to_vec();
        Ok(())
    }

    /// The substitution bytes.
    ///
    /// # Errors
    /// None; the result keeps ICU's signature.
    pub fn subst_chars(&self) -> Result<Vec<u8>, UErrorCode> {
        Ok(self.subst.clone())
    }

    /// Decodes `src` to UTF-16. php-src calls `ucnv_toUChars()` twice, to
    /// size its buffer and then to convert, and ICU resets the converter
    /// before each: the callbacks see both runs.
    ///
    /// # Errors
    /// The status a callback leaves failed.
    pub fn to_uchars(&mut self, src: &[u8]) -> Result<Vec<u16>, UErrorCode> {
        self.decode(src)?;
        self.decode(src)
    }

    /// One `ucnv_toUChars()` run.
    fn decode(&mut self, src: &[u8]) -> Result<Vec<u16>, UErrorCode> {
        self.notify(REASON_RESET, true, false);
        let enc = match self.codec {
            Codec::Rs(e) => e,
            Codec::Algo(a) => return decode_algo(a, src, self.callbacks.get_mut()),
            Codec::Sbcs(s) => return decode_sbcs(s, src, self.callbacks.get_mut()),
        };
        let cb = self.callbacks.get_mut();
        let mut dec = enc.new_decoder_without_bom_handling();
        let mut out: Vec<u16> = Vec::new();
        let mut pos = 0;
        loop {
            let need = dec
                .max_utf16_buffer_length(src.len() - pos)
                .ok_or(UErrorCode::MEMORY_ALLOCATION_ERROR)?;
            let start = out.len();
            out.resize(start + need.max(1), 0);
            let (res, read, written) =
                dec.decode_to_utf16_without_replacement(&src[pos..], &mut out[start..], true);
            out.truncate(start + written);
            pos += read;
            match res {
                DecoderResult::InputEmpty => return Ok(out),
                DecoderResult::OutputFull => {}
                DecoderResult::Malformed(bad, after) => {
                    let end = pos.saturating_sub(usize::from(after));
                    let begin = end.saturating_sub(usize::from(bad));
                    match cb.as_mut() {
                        // UCNV_TO_U_CALLBACK_SUBSTITUTE.
                        None => out.push(0xfffd),
                        Some(cb) => {
                            let (reason, code) = if enc.is_single_byte() {
                                (REASON_UNASSIGNED, UErrorCode::INVALID_CHAR_FOUND)
                            } else {
                                (REASON_ILLEGAL, UErrorCode::ILLEGAL_CHAR_FOUND)
                            };
                            let mut err = code.0;
                            cb.to_u(
                                reason,
                                &src[end..],
                                &src[begin..end],
                                &mut err,
                                &mut U16Sink { out: &mut out },
                            );
                            if UErrorCode(err).is_failure() {
                                return Err(UErrorCode(err));
                            }
                        }
                    }
                }
            }
        }
    }

    /// Encodes `src`; run twice for php-src's sizing call, as
    /// [`Self::to_uchars`] is.
    ///
    /// # Errors
    /// `U_UNSUPPORTED_ERROR` for an encoding `encoding_rs` only decodes,
    /// or the status a callback leaves failed.
    pub fn from_uchars(&mut self, src: &[u16]) -> Result<Vec<u8>, UErrorCode> {
        if let Codec::Rs(e) = self.codec {
            if e.output_encoding() != e {
                return Err(UErrorCode::UNSUPPORTED_ERROR);
            }
        }
        self.encode(src)?;
        self.encode(src)
    }

    /// One `ucnv_fromUChars()` run.
    fn encode(&mut self, src: &[u16]) -> Result<Vec<u8>, UErrorCode> {
        self.notify(REASON_RESET, false, true);
        let enc = match self.codec {
            Codec::Rs(e) => e,
            Codec::Algo(a) => return encode_algo(a, src, &self.subst, self.callbacks.get_mut()),
            Codec::Sbcs(s) => return encode_sbcs(s, src, &self.subst, self.callbacks.get_mut()),
        };
        let cb = self.callbacks.get_mut();
        let mut encoder = enc.new_encoder();
        let mut out: Vec<u8> = Vec::new();
        let mut pos = 0;
        loop {
            let need = encoder
                .max_buffer_length_from_utf16_without_replacement(src.len() - pos)
                .ok_or(UErrorCode::MEMORY_ALLOCATION_ERROR)?;
            let start = out.len();
            out.resize(start + need.max(1), 0);
            let (res, read, written) =
                encoder.encode_from_utf16_without_replacement(&src[pos..], &mut out[start..], true);
            out.truncate(start + written);
            pos += read;
            match res {
                EncoderResult::InputEmpty => return Ok(out),
                EncoderResult::OutputFull => {}
                EncoderResult::Unmappable(c) => match cb.as_mut() {
                    // UCNV_FROM_U_CALLBACK_SUBSTITUTE.
                    None => out.extend_from_slice(&self.subst),
                    Some(cb) => {
                        let mut buf = [0u16; 2];
                        let units = c.encode_utf16(&mut buf);
                        let mut err = UErrorCode::INVALID_CHAR_FOUND.0;
                        #[allow(clippy::cast_possible_wrap)]
                        let code_point = u32::from(c) as i32;
                        cb.from_u(
                            REASON_UNASSIGNED,
                            units,
                            code_point,
                            &mut err,
                            &mut ByteSink { out: &mut out },
                        );
                        if UErrorCode(err).is_failure() {
                            return Err(UErrorCode(err));
                        }
                    }
                },
            }
        }
    }
}

/// Reports a to-Unicode error: the callback, or U+FFFD without one
/// (`UCNV_TO_U_CALLBACK_SUBSTITUTE`).
fn to_u_error(
    cb: &mut Option<CallbackCell>,
    out: &mut Vec<u16>,
    code: UErrorCode,
    rest: &[u8],
    units: &[u8],
) -> Result<(), UErrorCode> {
    let Some(cb) = cb.as_mut() else {
        out.push(0xfffd);
        return Ok(());
    };
    let mut err = code.0;
    cb.to_u(REASON_ILLEGAL, rest, units, &mut err, &mut U16Sink { out });
    if UErrorCode(err).is_failure() {
        Err(UErrorCode(err))
    } else {
        Ok(())
    }
}

/// Pushes code point `c` as UTF-16.
fn push_u16(out: &mut Vec<u16>, c: u32) {
    if let Some(ch) = char::from_u32(c) {
        let mut buf = [0u16; 2];
        out.extend_from_slice(ch.encode_utf16(&mut buf));
    }
}

/// One to-Unicode run of an algorithmic converter. Every error is
/// `REASON_ILLEGAL`: `U_TRUNCATED_CHAR_FOUND` for an incomplete character
/// at the end, `U_ILLEGAL_CHAR_FOUND` otherwise.
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
fn decode_algo(
    algo: Algo,
    src: &[u8],
    cb: &mut Option<CallbackCell>,
) -> Result<Vec<u16>, UErrorCode> {
    let mut out: Vec<u16> = Vec::with_capacity(src.len());
    match algo {
        Algo::Latin1 => out.extend(src.iter().map(|&b| u16::from(b))),
        Algo::Ascii => {
            for (i, &b) in src.iter().enumerate() {
                if b < 0x80 {
                    out.push(u16::from(b));
                } else {
                    to_u_error(
                        cb,
                        &mut out,
                        UErrorCode::ILLEGAL_CHAR_FOUND,
                        &src[i + 1..],
                        &src[i..=i],
                    )?;
                }
            }
        }
        Algo::Utf16(order) => {
            let (big, mut i) = match (order, src) {
                (Order::Little, _) => (false, 0),
                (Order::Mark, [0xfe, 0xff, ..]) => (true, 2),
                (Order::Mark, [0xff, 0xfe, ..]) => (false, 2),
                (Order::Big | Order::Mark, _) => (true, 0),
            };
            let unit = |j: usize| {
                let (a, b) = (src[j], src[j + 1]);
                if big {
                    u16::from_be_bytes([a, b])
                } else {
                    u16::from_le_bytes([a, b])
                }
            };
            while i < src.len() {
                if src.len() - i < 2 {
                    to_u_error(
                        cb,
                        &mut out,
                        UErrorCode::TRUNCATED_CHAR_FOUND,
                        &[],
                        &src[i..],
                    )?;
                    break;
                }
                let u = unit(i);
                if (0xd800..0xdc00).contains(&u) {
                    if src.len() - i < 4 {
                        to_u_error(
                            cb,
                            &mut out,
                            UErrorCode::TRUNCATED_CHAR_FOUND,
                            &[],
                            &src[i..],
                        )?;
                        break;
                    }
                    let t = unit(i + 2);
                    if (0xdc00..0xe000).contains(&t) {
                        out.extend_from_slice(&[u, t]);
                        i += 4;
                    } else {
                        to_u_error(
                            cb,
                            &mut out,
                            UErrorCode::ILLEGAL_CHAR_FOUND,
                            &src[i + 2..],
                            &src[i..i + 2],
                        )?;
                        i += 2;
                    }
                } else if (0xdc00..0xe000).contains(&u) {
                    to_u_error(
                        cb,
                        &mut out,
                        UErrorCode::ILLEGAL_CHAR_FOUND,
                        &src[i + 2..],
                        &src[i..i + 2],
                    )?;
                    i += 2;
                } else {
                    out.push(u);
                    i += 2;
                }
            }
        }
        Algo::Utf32(order) => {
            let (big, mut i) = match (order, src) {
                (Order::Little, _) => (false, 0),
                (Order::Mark, [0, 0, 0xfe, 0xff, ..]) => (true, 4),
                (Order::Mark, [0xff, 0xfe, 0, 0, ..]) => (false, 4),
                (Order::Big | Order::Mark, _) => (true, 0),
            };
            while i < src.len() {
                let Some(&[a, b, c, d]) = src.get(i..i + 4) else {
                    to_u_error(
                        cb,
                        &mut out,
                        UErrorCode::TRUNCATED_CHAR_FOUND,
                        &[],
                        &src[i..],
                    )?;
                    break;
                };
                let v = if big {
                    u32::from_be_bytes([a, b, c, d])
                } else {
                    u32::from_le_bytes([a, b, c, d])
                };
                if char::from_u32(v).is_some() {
                    push_u16(&mut out, v);
                } else {
                    to_u_error(
                        cb,
                        &mut out,
                        UErrorCode::ILLEGAL_CHAR_FOUND,
                        &src[i + 4..],
                        &src[i..i + 4],
                    )?;
                }
                i += 4;
            }
        }
        Algo::Utf7 => decode_utf7(src, false, cb, &mut out)?,
        Algo::ImapMailbox => decode_utf7(src, true, cb, &mut out)?,
        Algo::Cesu8 => decode_cesu8(src, cb, &mut out)?,
    }
    Ok(out)
}

const B64_STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const B64_IMAP: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";

fn b64_val(b: u8, imap: bool) -> Option<u32> {
    match b {
        b'A'..=b'Z' => Some(u32::from(b - b'A')),
        b'a'..=b'z' => Some(u32::from(b - b'a') + 26),
        b'0'..=b'9' => Some(u32::from(b - b'0') + 52),
        b'+' => Some(62),
        b'/' if !imap => Some(63),
        b',' if imap => Some(63),
        _ => None,
    }
}

fn is_utf7_direct(u: u16, imap: bool) -> bool {
    if imap {
        (0x20..=0x7e).contains(&u) && u != u16::from(b'&')
    } else {
        matches!(u, 9 | 10 | 13) || ((0x20..=0x7d).contains(&u) && u != u16::from(b'+') && u != u16::from(b'\\'))
    }
}

fn decode_utf7(
    src: &[u8],
    imap: bool,
    cb: &mut Option<CallbackCell>,
    out: &mut Vec<u16>,
) -> Result<(), UErrorCode> {
    let shift = if imap { b'&' } else { b'+' };
    let mut i = 0;
    while i < src.len() {
        let b = src[i];
        if b == shift {
            if src.get(i + 1) == Some(&b'-') {
                out.push(u16::from(shift));
                i += 2;
                continue;
            }
            let start = i;
            i += 1;
            let mut bits: u32 = 0;
            let mut nbits: u32 = 0;
            let mut saw_digit = false;
            while i < src.len() {
                let c = src[i];
                if let Some(v) = b64_val(c, imap) {
                    saw_digit = true;
                    bits = (bits << 6) | v;
                    nbits += 6;
                    if nbits >= 16 {
                        nbits -= 16;
                        out.push(((bits >> nbits) & 0xffff) as u16);
                        bits &= (1u32 << nbits) - 1;
                    }
                    i += 1;
                } else {
                    break;
                }
            }
            let valid_pad = bits == 0 && nbits < 6;
            if i < src.len() && src[i] == b'-' {
                i += 1;
                if !saw_digit || !valid_pad {
                    to_u_error(cb, out, UErrorCode::ILLEGAL_CHAR_FOUND, &src[i..], &src[start..i])?;
                }
            } else if imap || !saw_digit || !valid_pad {
                let code = if i == src.len() {
                    UErrorCode::TRUNCATED_CHAR_FOUND
                } else {
                    UErrorCode::ILLEGAL_CHAR_FOUND
                };
                to_u_error(cb, out, code, &src[i..], &src[start..i])?;
            }
        } else if b < 0x80 && (!imap || (0x20..=0x7e).contains(&b)) {
            out.push(u16::from(b));
            i += 1;
        } else {
            to_u_error(cb, out, UErrorCode::ILLEGAL_CHAR_FOUND, &src[i + 1..], &src[i..=i])?;
            i += 1;
        }
    }
    Ok(())
}

fn encode_utf7(src: &[u16], imap: bool, out: &mut Vec<u8>) {
    let shift = if imap { b'&' } else { b'+' };
    let alpha = if imap { B64_IMAP } else { B64_STD };
    let mut i = 0;
    while i < src.len() {
        let u = src[i];
        if u == u16::from(shift) {
            out.push(shift);
            out.push(b'-');
            i += 1;
        } else if is_utf7_direct(u, imap) {
            #[allow(clippy::cast_possible_truncation)]
            out.push(u as u8);
            i += 1;
        } else {
            out.push(shift);
            let mut bits: u32 = 0;
            let mut nbits: u32 = 0;
            while i < src.len() && !is_utf7_direct(src[i], imap) && src[i] != u16::from(shift) {
                bits = (bits << 16) | u32::from(src[i]);
                nbits += 16;
                while nbits >= 6 {
                    nbits -= 6;
                    out.push(alpha[((bits >> nbits) & 0x3f) as usize]);
                }
                bits &= (1u32 << nbits) - 1;
                i += 1;
            }
            if nbits > 0 {
                out.push(alpha[((bits << (6 - nbits)) & 0x3f) as usize]);
            }
            let need_dash = imap
                || i == src.len()
                || src[i] == u16::from(b'-')
                || (src[i] < 0x80 && b64_val(src[i] as u8, imap).is_some());
            if need_dash {
                out.push(b'-');
            }
        }
    }
}

fn decode_cesu8(
    src: &[u8],
    cb: &mut Option<CallbackCell>,
    out: &mut Vec<u16>,
) -> Result<(), UErrorCode> {
    let mut i = 0;
    while i < src.len() {
        let b0 = src[i];
        if b0 < 0x80 {
            out.push(u16::from(b0));
            i += 1;
        } else if (0xc2..=0xdf).contains(&b0) {
            if i + 1 >= src.len() {
                to_u_error(cb, out, UErrorCode::TRUNCATED_CHAR_FOUND, &[], &src[i..])?;
                break;
            }
            let b1 = src[i + 1];
            if (b1 & 0xc0) != 0x80 {
                to_u_error(cb, out, UErrorCode::ILLEGAL_CHAR_FOUND, &src[i + 1..], &src[i..=i])?;
                i += 1;
            } else {
                out.push((u16::from(b0 & 0x1f) << 6) | u16::from(b1 & 0x3f));
                i += 2;
            }
        } else if (0xe0..=0xef).contains(&b0) {
            if i + 1 >= src.len() {
                to_u_error(cb, out, UErrorCode::TRUNCATED_CHAR_FOUND, &[], &src[i..])?;
                break;
            }
            let b1 = src[i + 1];
            let valid_b1 = if b0 == 0xe0 {
                (0xa0..=0xbf).contains(&b1)
            } else {
                (0x80..=0xbf).contains(&b1)
            };
            if !valid_b1 {
                to_u_error(cb, out, UErrorCode::ILLEGAL_CHAR_FOUND, &src[i + 1..], &src[i..=i])?;
                i += 1;
                continue;
            }
            if i + 2 >= src.len() {
                to_u_error(cb, out, UErrorCode::TRUNCATED_CHAR_FOUND, &[], &src[i..])?;
                break;
            }
            let b2 = src[i + 2];
            if (b2 & 0xc0) != 0x80 {
                to_u_error(cb, out, UErrorCode::ILLEGAL_CHAR_FOUND, &src[i + 2..], &src[i..i + 2])?;
                i += 2;
            } else {
                let u = (u16::from(b0 & 0x0f) << 12)
                    | (u16::from(b1 & 0x3f) << 6)
                    | u16::from(b2 & 0x3f);
                out.push(u);
                i += 3;
            }
        } else {
            to_u_error(cb, out, UErrorCode::ILLEGAL_CHAR_FOUND, &src[i + 1..], &src[i..=i])?;
            i += 1;
        }
    }
    Ok(())
}

fn encode_cesu8(src: &[u16], out: &mut Vec<u8>) {
    for &u in src {
        if u < 0x80 {
            #[allow(clippy::cast_possible_truncation)]
            out.push(u as u8);
        } else if u < 0x800 {
            #[allow(clippy::cast_possible_truncation)]
            out.push(0xc0 | ((u >> 6) as u8));
            #[allow(clippy::cast_possible_truncation)]
            out.push(0x80 | ((u & 0x3f) as u8));
        } else {
            #[allow(clippy::cast_possible_truncation)]
            out.push(0xe0 | ((u >> 12) as u8));
            #[allow(clippy::cast_possible_truncation)]
            out.push(0x80 | (((u >> 6) & 0x3f) as u8));
            #[allow(clippy::cast_possible_truncation)]
            out.push(0x80 | ((u & 0x3f) as u8));
        }
    }
}

fn decode_sbcs(
    info: &SbcsInfo,
    src: &[u8],
    cb: &mut Option<CallbackCell>,
) -> Result<Vec<u16>, UErrorCode> {
    let mut out = Vec::with_capacity(src.len());
    for (i, &b) in src.iter().enumerate() {
        let u = info.to_u16[usize::from(b)];
        if u != 0xffff {
            out.push(u);
        } else {
            let Some(cb) = cb.as_mut() else {
                out.push(0xfffd);
                continue;
            };
            let mut err = UErrorCode::INVALID_CHAR_FOUND.0;
            cb.to_u(
                REASON_UNASSIGNED,
                &src[i + 1..],
                &src[i..=i],
                &mut err,
                &mut U16Sink { out: &mut out },
            );
            if UErrorCode(err).is_failure() {
                return Err(UErrorCode(err));
            }
        }
    }
    Ok(out)
}

fn encode_sbcs(
    info: &SbcsInfo,
    src: &[u16],
    subst: &[u8],
    cb: &mut Option<CallbackCell>,
) -> Result<Vec<u8>, UErrorCode> {
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0;
    while i < src.len() {
        let u = src[i];
        let (c, n) = if (0xd800..0xdc00).contains(&u)
            && src.get(i + 1).is_some_and(|t| (0xdc00..0xe000).contains(t))
        {
            let t = src[i + 1];
            (
                0x10000 + ((u32::from(u) - 0xd800) << 10) + (u32::from(t) - 0xdc00),
                2,
            )
        } else {
            (u32::from(u), 1)
        };
        let units = &src[i..i + n];
        i += n;
        let lone = (0xd800..0xe000).contains(&c);
        if !lone && c < 0xffff {
            #[allow(clippy::cast_possible_truncation)]
            let target = c as u16;
            if let Some(byte) = info.to_u16.iter().position(|&v| v == target) {
                #[allow(clippy::cast_possible_truncation)]
                out.push(byte as u8);
                continue;
            }
        }
        let Some(cb) = cb.as_mut() else {
            out.extend_from_slice(subst);
            continue;
        };
        let (reason, code) = if lone {
            (REASON_ILLEGAL, UErrorCode::ILLEGAL_CHAR_FOUND)
        } else {
            (REASON_UNASSIGNED, UErrorCode::INVALID_CHAR_FOUND)
        };
        let mut err = code.0;
        #[allow(clippy::cast_possible_wrap)]
        let code_point = c as i32;
        cb.from_u(
            reason,
            units,
            code_point,
            &mut err,
            &mut ByteSink { out: &mut out },
        );
        if UErrorCode(err).is_failure() {
            return Err(UErrorCode(err));
        }
    }
    Ok(out)
}

/// One from-Unicode run of an algorithmic converter: a lone surrogate is
/// `REASON_ILLEGAL`, a character US-ASCII or ISO-8859-1 lacks
/// `REASON_UNASSIGNED`; without callbacks both write `subst`.
#[allow(clippy::many_single_char_names)]
fn encode_algo(
    algo: Algo,
    src: &[u16],
    subst: &[u8],
    cb: &mut Option<CallbackCell>,
) -> Result<Vec<u8>, UErrorCode> {
    let mut out: Vec<u8> = Vec::with_capacity(src.len() * 2);
    match algo {
        Algo::Utf7 => {
            encode_utf7(src, false, &mut out);
            return Ok(out);
        }
        Algo::ImapMailbox => {
            encode_utf7(src, true, &mut out);
            return Ok(out);
        }
        Algo::Cesu8 => {
            encode_cesu8(src, &mut out);
            return Ok(out);
        }
        _ => {}
    }
    let little = |o: Order| o == Order::Little || o == Order::Mark && LITTLE_ENDIAN;
    match algo {
        Algo::Utf16(Order::Mark) if !src.is_empty() => {
            out.extend_from_slice(if LITTLE_ENDIAN {
                &[0xff, 0xfe]
            } else {
                &[0xfe, 0xff]
            });
        }
        Algo::Utf32(Order::Mark) if !src.is_empty() => {
            out.extend_from_slice(if LITTLE_ENDIAN {
                &[0xff, 0xfe, 0, 0]
            } else {
                &[0, 0, 0xfe, 0xff]
            });
        }
        _ => {}
    }
    let mut i = 0;
    while i < src.len() {
        let u = src[i];
        let (c, n) = if (0xd800..0xdc00).contains(&u)
            && src.get(i + 1).is_some_and(|t| (0xdc00..0xe000).contains(t))
        {
            let t = src[i + 1];
            (
                0x10000 + ((u32::from(u) - 0xd800) << 10) + (u32::from(t) - 0xdc00),
                2,
            )
        } else {
            (u32::from(u), 1)
        };
        let units = &src[i..i + n];
        i += n;
        let lone = (0xd800..0xe000).contains(&c);
        let fits = !lone
            && match algo {
                Algo::Ascii => c < 0x80,
                Algo::Latin1 => c < 0x100,
                Algo::Utf16(_) | Algo::Utf32(_) => true,
                Algo::Utf7 | Algo::ImapMailbox | Algo::Cesu8 => unreachable!(),
            };
        if fits {
            match algo {
                #[allow(clippy::cast_possible_truncation)]
                Algo::Ascii | Algo::Latin1 => out.push(c as u8),
                Algo::Utf16(o) => {
                    for &w in units {
                        out.extend_from_slice(&if little(o) {
                            w.to_le_bytes()
                        } else {
                            w.to_be_bytes()
                        });
                    }
                }
                Algo::Utf32(o) => {
                    out.extend_from_slice(&if little(o) {
                        c.to_le_bytes()
                    } else {
                        c.to_be_bytes()
                    });
                }
                Algo::Utf7 | Algo::ImapMailbox | Algo::Cesu8 => unreachable!(),
            }
            continue;
        }
        let Some(cb) = cb.as_mut() else {
            out.extend_from_slice(subst);
            continue;
        };
        let (reason, code) = if lone {
            (REASON_ILLEGAL, UErrorCode::ILLEGAL_CHAR_FOUND)
        } else {
            (REASON_UNASSIGNED, UErrorCode::INVALID_CHAR_FOUND)
        };
        let mut err = code.0;
        #[allow(clippy::cast_possible_wrap)]
        let code_point = c as i32;
        cb.from_u(
            reason,
            units,
            code_point,
            &mut err,
            &mut ByteSink { out: &mut out },
        );
        if UErrorCode(err).is_failure() {
            return Err(UErrorCode(err));
        }
    }
    Ok(out)
}

impl Drop for Converter {
    /// `ucnv_close()` calls the callbacks with `REASON_CLOSE`.
    fn drop(&mut self) {
        self.notify(REASON_CLOSE, true, true);
    }
}

/// The name of every encoding a converter can open: UTF-8, the
/// algorithmic converters, `encoding_rs`'s encodings, and the single-byte
/// codepage tables.
pub fn available() -> Vec<String> {
    let mut v = vec![UTF_8.name().to_owned()];
    v.extend(ALGOS.iter().map(|a| a.name.to_owned()));
    v.extend(
        ENCODINGS
            .iter()
            .filter(|&&e| e != UTF_8 && e != UTF_16BE && e != UTF_16LE)
            .map(|e| e.name().to_owned()),
    );
    for s in &SBCS {
        if !v.iter().any(|n| n.eq_ignore_ascii_case(s.name)) {
            v.push(s.name.to_owned());
        }
    }
    v
}

/// The names of the encoding `name` opens: ICU's aliases of an
/// algorithmic or SBCS converter, else the encoding's own name; none when it
/// opens none.
///
/// # Errors
/// None; the result keeps ICU's signature.
pub fn aliases(name: &str) -> Result<Vec<String>, UErrorCode> {
    if let Some(a) = algo_info(name) {
        return Ok(a.aliases.iter().map(|&n| n.to_owned()).collect());
    }
    if let Some(s) = sbcs_info(name) {
        return Ok(s.aliases.iter().map(|&n| n.to_owned()).collect());
    }
    Ok(Encoding::for_label_no_replacement(name.as_bytes())
        .map(|e| vec![e.name().to_owned()])
        .unwrap_or_default())
}

/// The standards names come from: the WHATWG Encoding Standard.
///
/// # Errors
/// None; the result keeps ICU's signature.
pub fn standards() -> Result<Vec<String>, UErrorCode> {
    Ok(vec!["WHATWG".to_owned()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_open_icu_algorithmic_converters_then_whatwg_labels() {
        // Names, types and aliases as php8.5 with ICU 74 reports them.
        for (name, canonical, ty) in [
            ("latin1", "ISO-8859-1", conv_type::LATIN_1),
            ("ISO_8859-1:1987", "ISO-8859-1", conv_type::LATIN_1),
            ("ascii", "US-ASCII", conv_type::US_ASCII),
            ("ANSI_X3.4-1968", "US-ASCII", conv_type::US_ASCII),
            ("ucs-2", "UTF-16", conv_type::UTF16),
            ("utf-16be", "UTF-16BE", conv_type::UTF16_BIG_ENDIAN),
            ("utf_16_le", "UTF-16LE", conv_type::UTF16_LITTLE_ENDIAN),
            ("ucs-4", "UTF-32", conv_type::UTF32),
            ("utf-32be", "UTF-32BE", conv_type::UTF32_BIG_ENDIAN),
            (
                "UTF32_LittleEndian",
                "UTF-32LE",
                conv_type::UTF32_LITTLE_ENDIAN,
            ),
            ("ibm-0819", "ISO-8859-1", conv_type::LATIN_1),
            ("utf8", "UTF-8", conv_type::UTF8),
            ("koi8-r", "KOI8-R", conv_type::SBCS),
        ] {
            let (c, st) = Converter::open(name).unwrap();
            assert_eq!(st, UErrorCode::ZERO);
            assert_eq!(c.name().unwrap(), canonical, "{name}");
            assert_eq!(c.conv_type(), ty, "{name}");
        }
        assert_eq!(
            Converter::open("no-such-encoding").unwrap_err(),
            UErrorCode::FILE_ACCESS_ERROR
        );
        // The Standard's "replacement" encoding is refused.
        assert!(Converter::open("iso-2022-kr").is_err());
        let all = available();
        assert!(all.len() > 100);
        assert!(all.iter().any(|s| s == "UTF-7"));
        assert!(all.iter().any(|s| s == "CESU-8"));
        assert_eq!(all[..4], ["UTF-8", "UTF-16", "UTF-16BE", "UTF-16LE"]);
        assert_eq!(
            aliases("latin1").unwrap()[..5],
            ["ISO-8859-1", "ibm-819", "IBM819", "cp819", "latin1"]
        );
        assert_eq!(
            aliases("utf-32be").unwrap(),
            [
                "UTF-32BE",
                "UTF32_BigEndian",
                "ibm-1232",
                "ibm-1233",
                "ibm-9424"
            ]
        );
        assert_eq!(aliases("nope").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn converts_both_ways_and_substitutes() {
        let (mut u8c, _) = Converter::open("utf-8").unwrap();
        let (mut koi, _) = Converter::open("koi8-r").unwrap();
        let u = koi.to_uchars(b"\xe4").unwrap();
        assert_eq!(u8c.from_uchars(&u).unwrap(), "\u{414}".as_bytes());
        // A character KOI8-R lacks becomes the substitution bytes.
        let snow: Vec<u16> = "a\u{2603}".encode_utf16().collect();
        assert_eq!(koi.from_uchars(&snow).unwrap(), b"a\x1a");
        koi.set_subst_chars(b"?").unwrap();
        assert_eq!(koi.from_uchars(&snow).unwrap(), b"a?");
        assert_eq!(
            koi.set_subst_chars(b"??").unwrap_err(),
            UErrorCode::ILLEGAL_ARGUMENT_ERROR
        );
        // Malformed UTF-8 decodes to U+FFFD.
        assert_eq!(u8c.to_uchars(b"a\xffb").unwrap(), [0x61, 0xfffd, 0x62]);
    }

    /// The algorithmic converters, against
    /// `bin2hex(UConverter::transcode($in, $to, $from))` in php8.5.
    #[test]
    fn algorithmic_converters_match_icu() {
        let u = |s: &str| -> Vec<u16> { s.encode_utf16().collect() };
        let enc =
            |name: &str, s: &str| Converter::open(name).unwrap().0.from_uchars(&u(s)).unwrap();
        let dec = |name: &str, b: &[u8]| Converter::open(name).unwrap().0.to_uchars(b).unwrap();
        let emoji = "A\u{e9}\u{1F600}";
        assert_eq!(
            enc("utf-16", emoji),
            b"\xff\xfeA\x00\xe9\x00\x3d\xd8\x00\xde"
        );
        assert_eq!(enc("utf-16be", emoji), b"\x00A\x00\xe9\xd8\x3d\xde\x00");
        assert_eq!(enc("utf-32", "a"), b"\xff\xfe\x00\x00a\x00\x00\x00");
        assert_eq!(enc("utf-32le", "\u{1F600}"), b"\x00\xf6\x01\x00");
        assert_eq!(enc("utf-16", ""), b"");
        assert_eq!(enc("ascii", "a\u{e9}\u{100}b"), b"a\x1a\x1ab");
        assert_eq!(enc("latin1", "a\u{e9}\u{100}b"), b"a\xe9\x1ab");
        assert_eq!(dec("latin1", b"a\xe9\x80b"), u("a\u{e9}\u{80}b"));
        assert_eq!(dec("ascii", b"a\xff\x80b"), [0x61, 0xfffd, 0xfffd, 0x62]);
        assert_eq!(dec("utf-16", b"\xff\xfeA\x00"), [0x41]);
        assert_eq!(dec("utf-16", b"\xfe\xff\x00A"), [0x41]);
        assert_eq!(dec("utf-16", b"\x00A"), [0x41]);
        assert_eq!(dec("utf-16be", b"\xff\xfeA\x00"), [0xfffe, 0x4100]);
        assert_eq!(dec("utf-32", b"\xff\xfe\x00\x00A\x00\x00\x00"), [0x41]);
        assert_eq!(
            dec("utf-32be", b"\x00\x11\x00\x00\x00\x00\x00A"),
            [0xfffd, 0x41]
        );
        let (c, _) = Converter::open("utf-32").unwrap();
        assert_eq!(c.subst_chars().unwrap(), b"\xfd\xff\x00\x00");
        let (mut c, _) = Converter::open("utf-16be").unwrap();
        assert_eq!(c.subst_chars().unwrap(), b"\xff\xfd");
        assert!(c.set_subst_chars(b"a").is_err() && c.set_subst_chars(b"ab").is_ok());
        let (mut c, _) = Converter::open("ascii").unwrap();
        assert_eq!(c.subst_chars().unwrap(), b"\x1a");
        assert!(c.set_subst_chars(b"ab").is_err());
    }

    /// The (reason, detail) of every callback, shared by the converters.
    type Calls = std::rc::Rc<RefCell<Vec<(i32, Vec<u8>)>>>;

    struct Log(Calls);

    impl Callbacks for Log {
        fn to_u(&mut self, r: i32, _: &[u8], units: &[u8], e: &mut i32, sink: &mut U16Sink<'_>) {
            self.0.borrow_mut().push((r, units.to_vec()));
            if r == REASON_ILLEGAL {
                sink.push(u16::from(b'#'));
                *e = 0;
            }
        }

        fn from_u(&mut self, r: i32, _: &[u16], cp: i32, e: &mut i32, sink: &mut ByteSink<'_>) {
            self.0
                .borrow_mut()
                .push((r + 100, cp.to_le_bytes().to_vec()));
            if r == REASON_UNASSIGNED {
                sink.push(b"<>");
                *e = 0;
            }
        }
    }

    /// One to-Unicode error: (code, rest, units).
    type ErrLog = std::rc::Rc<RefCell<Vec<(i32, Vec<u8>, Vec<u8>)>>>;

    /// Each to-Unicode error.
    struct Errs(ErrLog);

    impl Callbacks for Errs {
        fn to_u(&mut self, r: i32, s: &[u8], u: &[u8], e: &mut i32, _: &mut U16Sink<'_>) {
            if r == REASON_ILLEGAL {
                self.0.borrow_mut().push((*e, s.to_vec(), u.to_vec()));
                *e = 0;
            }
        }

        fn from_u(&mut self, r: i32, _: &[u16], cp: i32, e: &mut i32, _: &mut ByteSink<'_>) {
            if r <= REASON_ILLEGAL {
                self.0
                    .borrow_mut()
                    .push((*e, vec![], cp.to_le_bytes().to_vec()));
                *e = 0;
            }
        }
    }

    /// The (error, source, units) php8.5's `toUCallback()` sees.
    #[test]
    fn algorithmic_errors_call_back_as_icu_does() {
        let run = |name: &str, b: &[u8]| {
            let log = std::rc::Rc::new(RefCell::new(Vec::new()));
            let (mut c, _) = Converter::open(name).unwrap();
            c.set_callbacks(Box::new(Errs(log.clone()))).unwrap();
            c.decode(b).unwrap();
            let v = log.borrow().clone();
            v
        };
        let (ill, trunc) = (
            UErrorCode::ILLEGAL_CHAR_FOUND.0,
            UErrorCode::TRUNCATED_CHAR_FOUND.0,
        );
        assert_eq!(
            run("ascii", b"a\x80b"),
            [(ill, b"b".to_vec(), b"\x80".to_vec())]
        );
        assert_eq!(
            run("utf-16be", b"\x00A\x00"),
            [(trunc, vec![], b"\x00".to_vec())]
        );
        assert_eq!(
            run("utf-16be", b"\xd8\x00\x00A"),
            [(ill, b"\x00A".to_vec(), b"\xd8\x00".to_vec())]
        );
        assert_eq!(
            run("utf-16be", b"\xdc\x00\x00A"),
            [(ill, b"\x00A".to_vec(), b"\xdc\x00".to_vec())]
        );
        assert_eq!(
            run("utf-16be", b"\x00A\xd8\x3d"),
            [(trunc, vec![], b"\xd8\x3d".to_vec())]
        );
        assert_eq!(
            run("utf-16le", b"A\x00\x00\xd8"),
            [(trunc, vec![], b"\x00\xd8".to_vec())]
        );
        assert_eq!(
            run("utf-32be", b"\x00\x00\xd8\x00"),
            [(ill, vec![], b"\x00\x00\xd8\x00".to_vec())]
        );
        assert_eq!(
            run("utf-32le", b"A\x00\x00"),
            [(trunc, vec![], b"A\x00\x00".to_vec())]
        );
        assert_eq!(
            run("utf-16", b"\xff\xfeA\x00\x00"),
            [(trunc, vec![], b"\x00".to_vec())]
        );
        // From Unicode: unassigned in US-ASCII, with U_INVALID_CHAR_FOUND.
        let log = std::rc::Rc::new(RefCell::new(Vec::new()));
        let (mut c, _) = Converter::open("ascii").unwrap();
        c.set_callbacks(Box::new(Errs(log.clone()))).unwrap();
        c.encode(&[0x61, 0xd83d, 0xde00]).unwrap();
        assert_eq!(
            *log.borrow(),
            [(
                UErrorCode::INVALID_CHAR_FOUND.0,
                vec![],
                0x1f600_i32.to_le_bytes().to_vec()
            )]
        );
    }

    #[test]
    fn callbacks_see_both_runs_and_the_close() {
        let log = std::rc::Rc::new(RefCell::new(Vec::new()));
        {
            let (mut c, _) = Converter::open("utf-8").unwrap();
            c.set_callbacks(Box::new(Log(log.clone()))).unwrap();
            assert_eq!(c.to_uchars(b"x\xff").unwrap(), [0x78, 0x23]);
            let (mut k, _) = Converter::open("koi8-r").unwrap();
            k.set_callbacks(Box::new(Log(log.clone()))).unwrap();
            assert_eq!(k.from_uchars(&[0x2603]).unwrap(), b"<>");
        }
        let reasons: Vec<i32> = log.borrow().iter().map(|e| e.0).collect();
        assert_eq!(
            reasons,
            [
                REASON_RESET,
                REASON_ILLEGAL,
                REASON_RESET,
                REASON_ILLEGAL,
                100 + REASON_RESET,
                100 + REASON_UNASSIGNED,
                100 + REASON_RESET,
                100 + REASON_UNASSIGNED,
                // k is dropped first, then c.
                REASON_CLOSE,
                100 + REASON_CLOSE,
                REASON_CLOSE,
                100 + REASON_CLOSE,
            ]
        );
        assert_eq!(log.borrow()[1].1, b"\xff");
    }
}
