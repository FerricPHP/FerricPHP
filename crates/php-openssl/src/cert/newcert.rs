// Derived from OpenSSL 3.0.13 crypto/x509/x_x509.c, crypto/x509/x509_set.c,
// crypto/x509/x509_vfy.c (X509_gmtime_adj), crypto/asn1/a_time.c,
// crypto/o_time.c, crypto/asn1/f_int.c and crypto/asn1/a_int.c.
//   Copyright 1995-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! A certificate `openssl_csr_sign` builds: its serial number
//! (`a2i_ASN1_INTEGER`, `ASN1_INTEGER_set_int64`), its validity
//! (`X509_gmtime_adj`) and the `X509_CINF` it signs.

use super::v3conf::{extensions_der, Ext};
use crate::pk::err::{lib, raise};

/// `ASN1_R_ODD_NUMBER_OF_CHARS`.
const ODD_NUMBER_OF_CHARS: u32 = 145;
/// `ASN1_R_SHORT_LINE`.
const SHORT_LINE: u32 = 150;

/// `V_ASN1_UTCTIME`.
pub const UTCTIME: u8 = 0x17;
/// `V_ASN1_GENERALIZEDTIME`.
pub const GENERALIZEDTIME: u8 = 0x18;

/// `BIO_gets(bp, buf, 256)` on a memory BIO: up to 255 bytes, or up to
/// and including the first newline.
fn mem_gets(rest: &mut &[u8]) -> Vec<u8> {
    let j = rest.len().min(255);
    let i = rest[..j]
        .iter()
        .position(|&c| c == b'\n')
        .map_or(j, |p| p + 1);
    let line = rest[..i].to_vec();
    *rest = &rest[i..];
    line
}

/// `a2i_ASN1_INTEGER(BIO_new_mem_buf(text), bs, buf, 256)`: the hex
/// digits of `text`'s lines (a line ending in `\` goes on), one leading
/// `00` dropped, as the positive integer's contents octets (kept as
/// read, leading zeros included). `None` with the error raised.
pub fn a2i_integer(text: &[u8]) -> Option<Vec<u8>> {
    let mut rest = text;
    let mut s = Vec::new();
    let mut first = true;
    let mut buf = mem_gets(&mut rest);
    let short = || {
        raise(lib::ASN1, SHORT_LINE);
        None
    };
    loop {
        let mut i = buf.len();
        if i < 1 {
            return short();
        }
        if buf[i - 1] == b'\n' {
            i -= 1;
        }
        if i == 0 {
            return short();
        }
        if buf[i - 1] == b'\r' {
            i -= 1;
        }
        if i == 0 {
            return short();
        }
        let again = buf[i - 1] == b'\\';
        if let Some(j) = buf[..i].iter().position(|c| !c.is_ascii_hexdigit()) {
            i = j;
        }
        if i < 2 {
            return short();
        }
        let mut b = &buf[..i];
        if first {
            first = false;
            if b[0] == b'0' && b[1] == b'0' {
                b = &b[2..];
            }
        }
        // `i -= again`: the backslash was already cut off with the rest
        // after the digits, so a continued line gives up one more digit.
        let n = b.len().checked_sub(usize::from(again));
        let Some(n) = n.filter(|n| n % 2 == 0) else {
            raise(lib::ASN1, ODD_NUMBER_OF_CHARS);
            return None;
        };
        let hex = |c: u8| {
            char::from(c)
                .to_digit(16)
                .and_then(|d| u8::try_from(d).ok())
                .unwrap_or(0)
        };
        for &[hi, lo] in b[..n].as_chunks::<2>().0 {
            s.push(hex(hi) << 4 | hex(lo));
        }
        if !again {
            return Some(s);
        }
        buf = mem_gets(&mut rest);
    }
}

/// `i2c_ASN1_INTEGER`'s contents octets of a positive integer held as
/// `mag` (leading zeros kept, a zero byte added before a high bit).
pub fn positive_contents(mag: &[u8]) -> Vec<u8> {
    match mag.first() {
        None => vec![0],
        Some(&b) if b > 127 => [&[0][..], mag].concat(),
        Some(_) => mag.to_vec(),
    }
}

/// The contents octets of `ASN1_INTEGER_set_int64(a, v)`: the shortest
/// two's complement.
pub fn int64_contents(v: i64) -> Vec<u8> {
    let b = v.to_be_bytes();
    let mut i = 0;
    while i < 7 && ((b[i] == 0 && b[i + 1] & 0x80 == 0) || (b[i] == 0xff && b[i + 1] & 0x80 != 0)) {
        i += 1;
    }
    b[i..].to_vec()
}

/// `date_to_julian`, in C's `int` arithmetic.
fn date_to_julian(y: i32, m: i32, d: i32) -> i64 {
    i64::from(
        (1461 * (y + 4800 + (m - 14) / 12)) / 4 + (367 * (m - 2 - 12 * ((m - 14) / 12))) / 12
            - (3 * ((y + 4900 + (m - 14) / 12) / 100)) / 4
            + d
            - 32075,
    )
}

/// `julian_to_date`, whose `long` results go to `int`s as C converts
/// them (keeping the low 32 bits).
#[allow(clippy::cast_possible_truncation)]
fn julian_to_date(jd: i64) -> (i32, i32, i32) {
    let mut l = jd + 68569;
    let n = (4 * l) / 146_097;
    l -= (146_097 * n + 3) / 4;
    let i = (4000 * (l + 1)) / 1_461_001;
    l = l - (1461 * i) / 4 + 31;
    let j = (80 * l) / 2447;
    let d = l - (2447 * j) / 80;
    l = j / 11;
    let m = j + 2 - 12 * l;
    let y = 100 * (n - 49) + i + l;
    (y as i32, m as i32, d as i32)
}

/// `X509_gmtime_adj(s, adj)` of a new certificate's time at `now` (Unix
/// seconds): the tag and text `ossl_asn1_time_from_tm` writes, a
/// `UTCTime` for 1950 to 2049. `None` where `OPENSSL_gmtime_adj` fails,
/// which raises nothing.
pub fn gmtime_adj(now: i64, adj: i64) -> Option<(u8, Vec<u8>)> {
    // OPENSSL_gmtime: the broken-down time of `now`.
    let (mut jd, mut secs) = (2_440_588 + now.div_euclid(86_400), now.rem_euclid(86_400));
    if adj != 0 {
        // julian_adj: whole days, then the seconds of the day.
        let mut offset_day = adj / 86_400;
        let mut hms = adj - offset_day * 86_400 + secs;
        if hms >= 86_400 {
            offset_day += 1;
            hms -= 86_400;
        } else if hms < 0 {
            offset_day -= 1;
            hms += 86_400;
        }
        let (y, m, d) = julian_to_date(jd);
        jd = date_to_julian(y, m, d) + offset_day;
        if jd < 0 {
            return None;
        }
        let (y, _, _) = julian_to_date(jd);
        if !(1900..=9999).contains(&y) {
            return None;
        }
        secs = hms;
    }
    let (y, m, d) = julian_to_date(jd);
    let (hour, min, sec) = (secs / 3600, secs / 60 % 60, secs % 60);
    let tm_year = y - 1900;
    let text = if (50..=149).contains(&tm_year) {
        (
            UTCTIME,
            format!("{:02}{m:02}{d:02}{hour:02}{min:02}{sec:02}Z", tm_year % 100),
        )
    } else {
        (
            GENERALIZEDTIME,
            format!("{y:04}{m:02}{d:02}{hour:02}{min:02}{sec:02}Z"),
        )
    };
    Some((text.0, text.1.into_bytes()))
}

/// The current time, as `time(NULL)`.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The fields of a version 3 certificate being built.
#[derive(Debug, Clone)]
pub struct NewCert {
    /// The serial number's INTEGER contents.
    pub serial: Vec<u8>,
    /// The issuer's `Name` encoding.
    pub issuer: Vec<u8>,
    pub not_before: (u8, Vec<u8>),
    pub not_after: (u8, Vec<u8>),
    /// The subject's `Name` encoding.
    pub subject: Vec<u8>,
    /// The `SubjectPublicKeyInfo` encoding.
    pub spki: Vec<u8>,
    pub extensions: Vec<Ext>,
}

impl NewCert {
    /// The `X509_CINF` encoding with the signature algorithm `aid`: the
    /// version 3 tag, and the extensions only when there are some (a
    /// certificate gets its stack with the first one).
    pub fn tbs_der(&self, aid: &[u8]) -> Vec<u8> {
        let tlv = super::tlv;
        let mut body = tlv(0xA0, &tlv(0x02, &[2]));
        body.extend_from_slice(&tlv(0x02, &self.serial));
        body.extend_from_slice(aid);
        body.extend_from_slice(&self.issuer);
        let mut validity = tlv(self.not_before.0, &self.not_before.1);
        validity.extend_from_slice(&tlv(self.not_after.0, &self.not_after.1));
        body.extend_from_slice(&tlv(0x30, &validity));
        body.extend_from_slice(&self.subject);
        body.extend_from_slice(&self.spki);
        if !self.extensions.is_empty() {
            body.extend_from_slice(&tlv(0xA3, &extensions_der(&self.extensions)));
        }
        tlv(0x30, &body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ffi;

    fn drain() -> Vec<u64> {
        std::iter::from_fn(|| Some(crate::pk::err::get_error()).filter(|&e| e != 0)).collect()
    }

    /// Serial numbers in hex read as libcrypto reads them.
    #[test]
    fn a2i_as_libcrypto() {
        ffi::init();
        let cases: &[&[u8]] = &[
            b"01",
            b"0102",
            b"00ff",
            b"0000ff",
            b"ff",
            b"1",
            b"",
            b"00",
            b"0g",
            b"12zz",
            b"010203\\\n0405",
            b"01020\\\n0405",
            b"0102\\\n0405",
            b"01\\\n",
            b"01\\\n\n",
            b"0102\r\n",
            b"0102\n0304",
            b"0102\r",
            b"\n",
            b"abcdef",
            b"ABCDEF",
            b"00\\\n01",
            b"0\\\n01",
            b"1234\x005678",
            b" 12",
            b"12 34",
        ];
        let mut long = b"12".repeat(130);
        long.extend_from_slice(b"\\\n34");
        for t in cases.iter().copied().chain([&long[..]]) {
            drain();
            let ours = (a2i_integer(t).map(|m| positive_contents(&m)), drain());
            let theirs = (ffi::a2i_integer_contents(t), drain());
            assert_eq!(ours, theirs, "{}", String::from_utf8_lossy(t));
        }
    }

    #[test]
    fn int64_as_libcrypto() {
        for v in [
            0,
            1,
            127,
            128,
            255,
            256,
            -1,
            -127,
            -128,
            -129,
            -256,
            -257,
            i64::MAX,
            i64::MIN,
            i64::MIN + 1,
            0x7fff,
            0x8000,
            -0x8000,
            -0x8001,
        ] {
            assert_eq!(Some(int64_contents(v)), ffi::int64_contents(v), "{v}");
        }
    }

    /// `X509_gmtime_adj` of every day count PHP allows, sampled, at fixed
    /// times, as libcrypto's `X509_time_adj_ex`.
    #[test]
    fn times_as_libcrypto() {
        ffi::init();
        let max_days = i64::MAX / 86_400;
        let mut days: Vec<i64> = vec![
            0, 1, 30, 365, 9_000, 10_000, 20_000, 2_900_000, 2_932_896, 2_932_897, 3_000_000,
            max_days,
        ];
        let mut d = 1i64;
        while d < max_days / 3 {
            days.extend([d, d * 3 - 1, d * 7 + 5]);
            d *= 3;
        }
        days.retain(|&d| d <= max_days);
        for now in [
            0,
            1_766_700_000,
            2_524_607_999,
            2_524_608_000,
            86_399,
            -1,
            946_684_799,
        ] {
            for &d in &days {
                let adj = 86_400 * d;
                assert_eq!(gmtime_adj(now, adj), ffi::time_adj(now, adj), "{now} {d}");
            }
            for adj in [-1, -86_400, 1, 3600, 86_399, -86_401] {
                assert_eq!(gmtime_adj(now, adj), ffi::time_adj(now, adj), "{now} {adj}");
            }
        }
    }
}
