// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Quoted-printable (RFC 2045) — a port of `ext/standard/quot_print.c`.

const HEX: &[u8; 16] = b"0123456789ABCDEF";
/// `PHP_QPRINT_MAXL`
const MAXL: usize = 75;

/// `php_quot_print_encode()` — backs
/// `quoted_printable_encode(string $string): string`.
///
/// Control characters, DEL, bytes ≥ 0x80, `=` and a space before CR are
/// encoded as `=XX`; lines are soft-broken with `=\r\n` so that no line
/// exceeds 76 characters, never splitting a UTF-8 lead byte from the room
/// its sequence needs.  `\r\n` pairs pass through and reset the column.
/// The VM coerces the argument to string.
pub fn quoted_printable_encode(s: &[u8]) -> Vec<u8> {
    // Reads past the end see the NUL terminator.
    let at = |i: usize| s.get(i).copied().unwrap_or(0);
    let mut out = Vec::with_capacity(s.len() * 3);
    let mut lp: usize = 0;
    let mut i = 0usize;
    while i < s.len() {
        let c = s[i];
        i += 1;
        let remaining = s.len() - i;
        if c == b'\r' && at(i) == b'\n' && remaining > 0 {
            out.extend_from_slice(b"\r\n");
            i += 1;
            lp = 0;
        } else if c.is_ascii_control()
            || c & 0x80 != 0
            || c == b'='
            || (c == b' ' && at(i) == b'\r')
        {
            lp += 3;
            // GH-25284: a continuation byte (0x80..=0xbf) never starts a
            // soft line break early, so a UTF-8 character is not split.
            if (lp > MAXL && (c <= 0xbf || c > 0xf4))
                || (c > 0xbf && c <= 0xdf && lp + 3 > MAXL)
                || (c > 0xdf && c <= 0xef && lp + 6 > MAXL)
                || (c > 0xef && c <= 0xf4 && lp + 9 > MAXL)
            {
                out.extend_from_slice(b"=\r\n");
                lp = 3;
            }
            out.push(b'=');
            out.push(HEX[usize::from(c >> 4)]);
            out.push(HEX[usize::from(c & 0xf)]);
        } else {
            lp += 1;
            if lp > MAXL {
                out.extend_from_slice(b"=\r\n");
                lp = 1;
            }
            out.push(c);
        }
    }
    out
}

fn hex2int(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'A'..=b'F' => c - b'A' + 10,
        _ => c.wrapping_sub(b'a').wrapping_add(10),
    }
}

/// In-place `quoted_printable_decode` on `buf`, returning the new length
/// (`<= buf.len()`).
/// In-place `quoted_printable_decode()` starting at byte offset `start`
/// (where `buf[..start]` has no `=`), returning the new byte length.
pub fn quoted_printable_decode_in_place_from(buf: &mut [u8], start: usize) -> usize {
    let len = buf.len();
    let mut i = start;
    let mut w = start;
    while i < len {
        if buf[i] == b'=' {
            if len - i > 2 && buf[i + 1].is_ascii_hexdigit() && buf[i + 2].is_ascii_hexdigit() {
                buf[w] = (hex2int(buf[i + 1]) << 4).wrapping_add(hex2int(buf[i + 2]));
                w += 1;
                i += 3;
            } else {
                let mut k = 1;
                while k < len - i && (buf[i + k] == b' ' || buf[i + k] == b'\t') {
                    k += 1;
                }
                if k == len - i {
                    i += k;
                } else if buf[i + k] == b'\r' && k + 1 < len - i && buf[i + k + 1] == b'\n' {
                    i += k + 2;
                } else if buf[i + k] == b'\r' || buf[i + k] == b'\n' {
                    i += k + 1;
                } else {
                    buf[w] = buf[i];
                    w += 1;
                    i += 1;
                }
            }
        } else {
            buf[w] = buf[i];
            w += 1;
            i += 1;
        }
    }
    w
}

/// In-place `quoted_printable_decode()`, returning the new byte length (`<= buf.len()`).
pub fn quoted_printable_decode_in_place(buf: &mut [u8]) -> usize {
    quoted_printable_decode_in_place_from(buf, 0)
}

/// Writes `quoted_printable_decode(s)` directly into `out` without an
/// intermediate `Vec`.
pub fn quoted_printable_decode_into<S: crate::sink::ByteSink>(s: &[u8], out: &mut S) {
    // By length (php-src master, ba8c7aa4772): a NUL byte is data, not
    // the end of the input.
    let len = s.len();
    out.init(len);
    let mut i = 0usize;
    while i < len {
        if s[i] == b'=' {
            if len - i > 2 && s[i + 1].is_ascii_hexdigit() && s[i + 2].is_ascii_hexdigit() {
                out.push_byte((hex2int(s[i + 1]) << 4).wrapping_add(hex2int(s[i + 2])));
                i += 3;
            } else {
                let mut k = 1;
                while k < len - i && (s[i + k] == b' ' || s[i + k] == b'\t') {
                    k += 1;
                }
                if k == len - i {
                    i += k;
                } else if s[i + k] == b'\r' && k + 1 < len - i && s[i + k + 1] == b'\n' {
                    i += k + 2;
                } else if s[i + k] == b'\r' || s[i + k] == b'\n' {
                    i += k + 1;
                } else {
                    out.push_byte(s[i]);
                    i += 1;
                }
            }
        } else {
            out.push_byte(s[i]);
            i += 1;
        }
    }
}

/// `quoted_printable_decode(string $string): string`.
///
/// Works on the whole string, NUL bytes included.  `=XX`
/// (either case) decodes; `=` followed by optional spaces/tabs and a line
/// break (CRLF, CR or LF) or the end of input is a soft line break; any
/// other `=` is copied literally.  The VM coerces the argument to string.
pub fn quoted_printable_decode(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    quoted_printable_decode_into(s, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode() {
        assert_eq!(
            quoted_printable_encode(b"a=b \r\nc\xc3\xa9"),
            b"a=3Db=20\r\nc=C3=A9"
        );
        let long = vec![b'x'; 80];
        let e = quoted_printable_encode(&long);
        assert_eq!(&e[75..78], b"=\r\n");
    }

    #[test]
    fn decode() {
        assert_eq!(
            quoted_printable_decode(b"a=3db=\r\nc=  \nd=\re=zz="),
            b"a=bcde=zz"
        );
        // php-src master (ba8c7aa4772): a NUL byte is data.
        assert_eq!(quoted_printable_decode(b"a\0=41"), b"a\0A");
        for src in [
            &b""[..],
            b"no equals here",
            b"a=3db=\r\nc=  \nd=\re=zz=",
            b"a\0=41",
            b"=\r\n",
            b"=20=00=FF=",
        ] {
            let first = src.iter().position(|&b| b == b'=').unwrap_or(src.len());
            let mut buf = src.to_vec();
            let n = quoted_printable_decode_in_place_from(&mut buf, first);
            buf.truncate(n);
            assert_eq!(buf, quoted_printable_decode(src));
        }
    }
}
