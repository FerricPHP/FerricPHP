// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The charset converters behind `UConverter`, on the `encoding_rs` crate
//! rather than ICU's `ucnv_*`.
//!
//! [`Converter`] keeps the shape of the ICU API php-src's converter.cpp
//! drives: open by name, the converter type, substitution characters, and
//! conversion to and from UTF-16 with error callbacks, including the
//! `REASON_RESET`, `REASON_CLOSE` and `REASON_CLONE` calls ICU makes. The
//! encodings, their names and their mappings are `encoding_rs`'s, which are
//! the WHATWG Encoding Standard's, so they differ from ICU's:
//!
//! * names resolve as WHATWG labels: `latin1`, `iso-8859-1` and `ascii`
//!   are windows-1252, `utf-16` is UTF-16LE;
//! * UTF-16 decodes but does not encode (`U_UNSUPPORTED_ERROR`), and there
//!   is no UTF-32, UTF-7, CESU-8, SCSU, BOCU-1, EBCDIC or ISO-2022-KR/CN;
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
    /// `UCNV_UTF8`.
    pub const UTF8: i32 = 4;
    /// `UCNV_UTF16_BigEndian`.
    pub const UTF16_BIG_ENDIAN: i32 = 5;
    /// `UCNV_UTF16_LittleEndian`.
    pub const UTF16_LITTLE_ENDIAN: i32 = 6;
    /// `UCNV_ISO_2022`.
    pub const ISO_2022: i32 = 10;
}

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
    enc: &'static Encoding,
    subst: Vec<u8>,
    callbacks: RefCell<Option<CallbackCell>>,
}

impl std::fmt::Debug for Converter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Converter")
            .field("encoding", &self.enc.name())
            .field("subst", &self.subst)
            .finish_non_exhaustive()
    }
}

/// The shortest and longest substitution an encoding takes (ICU's
/// `minBytesPerChar` and `maxBytesPerChar`, which `ucnv_setSubstChars`
/// checks against).
fn subst_len_range(enc: &'static Encoding) -> (usize, usize) {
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
fn default_subst(enc: &'static Encoding) -> Vec<u8> {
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
    /// Opens the encoding a WHATWG label names, with the status
    /// `ucnv_open` would leave (no warning: labels are never ambiguous).
    ///
    /// # Errors
    /// `U_FILE_ACCESS_ERROR`, ICU's error for an unknown converter, when
    /// the name is no label.
    pub fn open(name: &str) -> Result<(Self, UErrorCode), UErrorCode> {
        let enc = Encoding::for_label_no_replacement(name.as_bytes())
            .ok_or(UErrorCode::FILE_ACCESS_ERROR)?;
        Ok((
            Self {
                enc,
                subst: default_subst(enc),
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
            enc: self.enc,
            subst: self.subst.clone(),
            callbacks: RefCell::new(None),
        })
    }

    /// The encoding's name.
    ///
    /// # Errors
    /// None; the result keeps ICU's signature.
    pub fn name(&self) -> Result<String, UErrorCode> {
        Ok(self.enc.name().to_owned())
    }

    /// The `UConverterType` closest to the encoding.
    pub fn conv_type(&self) -> i32 {
        let e = self.enc;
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
        let (min, max) = subst_len_range(self.enc);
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
        let enc = self.enc;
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
    /// `U_UNSUPPORTED_ERROR` for an encoding `encoding_rs` only decodes
    /// (UTF-16), or the status a callback leaves failed.
    pub fn from_uchars(&mut self, src: &[u16]) -> Result<Vec<u8>, UErrorCode> {
        if self.enc.output_encoding() != self.enc {
            return Err(UErrorCode::UNSUPPORTED_ERROR);
        }
        self.encode(src)?;
        self.encode(src)
    }

    /// One `ucnv_fromUChars()` run.
    fn encode(&mut self, src: &[u16]) -> Result<Vec<u8>, UErrorCode> {
        self.notify(REASON_RESET, false, true);
        let cb = self.callbacks.get_mut();
        let mut encoder = self.enc.new_encoder();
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

impl Drop for Converter {
    /// `ucnv_close()` calls the callbacks with `REASON_CLOSE`.
    fn drop(&mut self) {
        self.notify(REASON_CLOSE, true, true);
    }
}

/// The name of every encoding a converter can open.
pub fn available() -> Vec<String> {
    ENCODINGS.iter().map(|e| e.name().to_owned()).collect()
}

/// The names of the encoding `name` opens: its own; none when it opens
/// none.
///
/// # Errors
/// None; the result keeps ICU's signature.
pub fn aliases(name: &str) -> Result<Vec<String>, UErrorCode> {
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
    fn labels_open_the_whatwg_encodings() {
        let (c, st) = Converter::open("latin1").unwrap();
        assert_eq!(st, UErrorCode::ZERO);
        assert_eq!(c.name().unwrap(), "windows-1252");
        assert_eq!(c.conv_type(), conv_type::SBCS);
        assert_eq!(
            Converter::open("utf-8").unwrap().0.conv_type(),
            conv_type::UTF8
        );
        assert_eq!(
            Converter::open("no-such-encoding").unwrap_err(),
            UErrorCode::FILE_ACCESS_ERROR
        );
        // The Standard's "replacement" encoding is refused.
        assert!(Converter::open("iso-2022-kr").is_err());
        assert_eq!(available().len(), 39);
        assert_eq!(aliases("latin1").unwrap(), ["windows-1252"]);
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
        // UTF-16 is decode-only.
        let (mut u16c, _) = Converter::open("utf-16be").unwrap();
        assert_eq!(u16c.to_uchars(b"\x00a").unwrap(), [0x61]);
        assert_eq!(
            u16c.from_uchars(&[0x61]).unwrap_err(),
            UErrorCode::UNSUPPORTED_ERROR
        );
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
