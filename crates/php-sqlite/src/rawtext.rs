// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Lossless raw-byte `TEXT` encoding and database encoding helpers.
//!
//! Turso's `Value::Text` holds valid UTF-8 (`str`), whereas SQLite allows
//! arbitrary byte sequences inside `TEXT` values (and `PRAGMA encoding =
//! 'UTF-16le' | 'UTF-16be'`). This module maps invalid UTF-8 bytes
//! `0x80..=0xFF` bijectively into Plane 15 Private Use Area code points
//! `U+F0080..=U+F00FF` (with `U+F0100` escaping any literal PUA character in
//! `U+F0080..=U+F0100`). Valid UTF-8 strings take a zero-allocation fast path.
//!
//! Every `U+F0080..=U+F00FF` code point is 1 Unicode scalar value, so Turso's
//! `length()`, `substr()`, `upper()`, `lower()`, `trim()`, `replace()`,
//! `quote()`, `printf()`, `typeof()`, `CHECK`, `STRICT`, and `ORDER BY`
//! preserve invalid bytes as 1-character `TEXT` values automatically.
//! On disk (`disk::DbFile`, `disk::RawTextFile`), B-tree pages with non-UTF-8
//! `TEXT` cells are transcoded transparently so files written by SQLite can be
//! read and files written by us store raw bytes on disk.

use std::borrow::Cow;

/// Base of the Plane 15 PUA range used for raw invalid bytes (`U+F0080..=U+F00FF`).
const RAW_BASE: u32 = 0x000F_0000;
const RAW_MIN: char = '\u{F0080}';
const RAW_MAX: char = '\u{F00FF}';
/// Escape prefix for literal input characters in `U+F0080..=U+F0100`.
const ESCAPE_CHAR: char = '\u{F0100}';

/// Database text encoding (`PRAGMA encoding`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DbEncoding {
    #[default]
    Utf8,
    Utf16le,
    Utf16be,
}

impl DbEncoding {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf16le => "UTF-16le",
            Self::Utf16be => "UTF-16be",
        }
    }

    pub fn parse(v: &str) -> Option<Self> {
        match v.to_ascii_lowercase().as_str() {
            "utf8" | "utf-8" => Some(Self::Utf8),
            "utf16" | "utf-16" | "utf16le" | "utf-16le" => Some(Self::Utf16le),
            "utf16be" | "utf-16be" => Some(Self::Utf16be),
            _ => None,
        }
    }
}

/// Fast check for whether UTF-8 bytes might contain `U+F0080..=U+F0100`
/// (whose UTF-8 encoding always starts with `0xF3, 0xB0`).
#[inline]
pub(crate) fn has_sentinel_bytes(bytes: &[u8]) -> bool {
    // Each block is looked at to its end, which is many bytes in one step: every
    // page of every commit comes here, and hardly any has the first byte.
    let first = |block: &[u8]| block.iter().fold(false, |any, &b| any | (b == 0xF3));
    bytes.chunks(256).any(first) && bytes.windows(2).any(|w| w == [0xF3, 0xB0])
}

#[inline]
fn is_sentinel(c: char) -> bool {
    (RAW_MIN..=ESCAPE_CHAR).contains(&c)
}

/// Encodes arbitrary raw bytes into a valid UTF-8 string losslessly.
pub(crate) fn encode_bytes(bytes: &[u8]) -> Cow<'_, str> {
    if let Ok(s) = std::str::from_utf8(bytes) {
        if !has_sentinel_bytes(bytes) || !s.chars().any(is_sentinel) {
            return Cow::Borrowed(s);
        }
    }
    let mut out = String::with_capacity(bytes.len() + 8);
    let mut rest = bytes;
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                push_escaped_valid(&mut out, valid);
                break;
            }
            Err(err) => {
                let good_len = err.valid_up_to();
                if good_len > 0 {
                    // SAFETY: `valid_up_to()` guarantees `rest[..good_len]` is valid UTF-8.
                    let good = std::str::from_utf8(&rest[..good_len]).unwrap_or("");
                    push_escaped_valid(&mut out, good);
                }
                let bad_len = err.error_len().unwrap_or(rest.len() - good_len);
                for &b in &rest[good_len..good_len + bad_len] {
                    // Invalid UTF-8 bytes are always >= 0x80.
                    if let Some(ch) = char::from_u32(RAW_BASE + u32::from(b)) {
                        out.push(ch);
                    }
                }
                rest = &rest[good_len + bad_len..];
            }
        }
    }
    Cow::Owned(out)
}

fn push_escaped_valid(out: &mut String, valid: &str) {
    if !has_sentinel_bytes(valid.as_bytes()) {
        out.push_str(valid);
        return;
    }
    for c in valid.chars() {
        if is_sentinel(c) {
            out.push(ESCAPE_CHAR);
        }
        out.push(c);
    }
}

/// Decodes a PUA-escaped UTF-8 string back into its original raw bytes.
pub(crate) fn decode_str(s: &str) -> Cow<'_, [u8]> {
    if !has_sentinel_bytes(s.as_bytes()) {
        return Cow::Borrowed(s.as_bytes());
    }
    let mut out = Vec::with_capacity(s.len());
    let mut chars = s.chars();
    let mut buf = [0u8; 4];
    while let Some(c) = chars.next() {
        if c == ESCAPE_CHAR {
            if let Some(next) = chars.next() {
                out.extend_from_slice(next.encode_utf8(&mut buf).as_bytes());
            }
        } else if (RAW_MIN..=RAW_MAX).contains(&c) {
            out.push((c as u32 - RAW_BASE) as u8);
        } else {
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
    Cow::Owned(out)
}

/// Counts characters in a PUA-escaped string (handling literal `ESCAPE_CHAR` pairs).
pub(crate) fn char_len(s: &str) -> i64 {
    if !has_sentinel_bytes(s.as_bytes()) {
        return s.chars().count() as i64;
    }
    let mut count = 0i64;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == ESCAPE_CHAR {
            let _ = chars.next();
        }
        count += 1;
    }
    count
}

/// Uppercase hexadecimal string for raw bytes.
pub(crate) fn upper_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Computes SQLite `hex(text)` according to the database's `PRAGMA encoding`
/// and raw-byte PUA escapes.
pub(crate) fn hex_of_text(s: &str, enc: DbEncoding) -> String {
    match enc {
        DbEncoding::Utf8 => upper_hex(&decode_str(s)),
        DbEncoding::Utf16le => {
            let mut bytes = Vec::with_capacity(s.len() * 2);
            for u in s.encode_utf16() {
                bytes.extend_from_slice(&u.to_le_bytes());
            }
            upper_hex(&bytes)
        }
        DbEncoding::Utf16be => {
            let mut bytes = Vec::with_capacity(s.len() * 2);
            for u in s.encode_utf16() {
                bytes.extend_from_slice(&u.to_be_bytes());
            }
            upper_hex(&bytes)
        }
    }
}

// ============================================================================
// SQLite Leaf B-Tree Page Transcoding (Disk <-> Engine)
// ============================================================================

/// The number at `pos` and how many bytes it has: nearly always one or two.
#[inline]
fn read_varint(data: &[u8], pos: usize) -> Option<(u64, usize)> {
    let first = *data.get(pos)?;
    if first < 0x80 {
        return Some((u64::from(first), 1));
    }
    let second = *data.get(pos + 1)?;
    if second < 0x80 {
        return Some((u64::from(first & 0x7f) << 7 | u64::from(second), 2));
    }
    read_long_varint(data, pos)
}

fn read_long_varint(data: &[u8], pos: usize) -> Option<(u64, usize)> {
    let mut val = 0u64;
    for i in 0..9 {
        let b = *data.get(pos + i)?;
        if i == 8 {
            val = (val << 8) | u64::from(b);
            return Some((val, 9));
        }
        val = (val << 7) | u64::from(b & 0x7f);
        if b & 0x80 == 0 {
            return Some((val, i + 1));
        }
    }
    None
}

fn write_varint(mut v: u64, out: &mut Vec<u8>) {
    if v <= 0x7f {
        out.push(v as u8);
        return;
    }
    if v & (0xffu64 << 56) != 0 {
        let mut buf = [0u8; 9];
        buf[8] = (v & 0xff) as u8;
        v >>= 8;
        for i in (0..8).rev() {
            buf[i] = ((v & 0x7f) as u8) | 0x80;
            v >>= 7;
        }
        out.extend_from_slice(&buf);
        return;
    }
    let mut buf = [0u8; 9];
    let mut n = 0usize;
    buf[0] = (v & 0x7f) as u8;
    v >>= 7;
    n += 1;
    while v > 0 {
        buf[n] = ((v & 0x7f) as u8) | 0x80;
        v >>= 7;
        n += 1;
    }
    for i in (0..n).rev() {
        out.push(buf[i]);
    }
}

fn varint_len(v: u64) -> usize {
    let mut tmp = Vec::with_capacity(9);
    write_varint(v, &mut tmp);
    tmp.len()
}

#[inline]
fn serial_type_len(st: u64) -> Option<usize> {
    match st {
        0 | 8 | 9 => Some(0),
        1 => Some(1),
        2 => Some(2),
        3 => Some(3),
        4 => Some(4),
        5 => Some(6),
        6 | 7 => Some(8),
        10 | 11 => None,
        n if n >= 12 => usize::try_from((n - 12) / 2).ok(),
        _ => None,
    }
}

/// Whether [`transcode_record`] may have a text of `payload` to change: its walk
/// over the fields without a copy. None for a record that is damaged before such
/// a text, which it leaves as it is.
#[inline]
fn record_may_change(payload: &[u8], to_pua: bool) -> Option<bool> {
    let (header, mut pos) = read_varint(payload, 0)?;
    let header = usize::try_from(header).ok()?;
    let mut start = header;
    while pos < header {
        let (serial, n) = read_varint(payload, pos)?;
        pos += n;
        let end = start.checked_add(serial_type_len(serial)?)?;
        if serial > 13 && serial % 2 == 1 && text_may_change(payload.get(start..end)?, to_pua) {
            return Some(true);
        }
        start = end;
    }
    Some(false)
}

fn text_may_change(text: &[u8], to_pua: bool) -> bool {
    if to_pua {
        !text.is_ascii() && (std::str::from_utf8(text).is_err() || has_sentinel_bytes(text))
    } else {
        has_sentinel_bytes(text)
    }
}

/// The record whose size is at `at` in a page (`table`: with a row number after
/// it), if all of it is on the page.
#[inline]
fn inline_record(page: &[u8], at: usize, table: bool, max_local: usize) -> Option<&[u8]> {
    let (size, n) = read_varint(page, at)?;
    let rowid = if table {
        read_varint(page, at + n)?.1
    } else {
        0
    };
    let size = usize::try_from(size).ok().filter(|&s| s <= max_local)?;
    let start = at + n + rowid;
    page.get(start..start + size)
}

/// Transcodes a single inline SQLite record's TEXT fields (`to_pua = true`:
/// raw non-UTF-8 -> PUA; `to_pua = false`: PUA -> raw bytes).
/// Returns `Some(new_payload)` only if at least one TEXT field changed.
fn transcode_record(payload: &[u8], to_pua: bool) -> Option<Vec<u8>> {
    let (hdr_len_u64, hdr_var_len) = read_varint(payload, 0)?;
    let hdr_len = usize::try_from(hdr_len_u64).ok()?;
    if hdr_len < hdr_var_len || hdr_len > payload.len() {
        return None;
    }
    let mut pos = hdr_var_len;
    let mut serials = Vec::new();
    while pos < hdr_len {
        let (st, n) = read_varint(payload, pos)?;
        serials.push(st);
        pos += n;
    }
    if pos != hdr_len {
        return None;
    }
    let mut body_pos = hdr_len;
    let mut fields: Vec<(u64, Cow<'_, [u8]>)> = Vec::with_capacity(serials.len());
    let mut changed = false;
    for st in serials {
        let len = serial_type_len(st)?;
        let end = body_pos.checked_add(len)?;
        let slice = payload.get(body_pos..end)?;
        body_pos = end;
        if st >= 13 && st % 2 == 1 {
            if to_pua {
                if std::str::from_utf8(slice).is_err() || has_sentinel_bytes(slice) {
                    let enc = encode_bytes(slice);
                    if enc.as_bytes() != slice {
                        let new_st = (enc.len() as u64) * 2 + 13;
                        fields.push((new_st, Cow::Owned(enc.into_owned().into_bytes())));
                        changed = true;
                        continue;
                    }
                }
            } else if has_sentinel_bytes(slice) {
                if let Ok(s) = std::str::from_utf8(slice) {
                    let dec = decode_str(s);
                    if dec.as_ref() != slice {
                        let new_st = (dec.len() as u64) * 2 + 13;
                        fields.push((new_st, Cow::Owned(dec.into_owned())));
                        changed = true;
                        continue;
                    }
                }
            }
        }
        fields.push((st, Cow::Borrowed(slice)));
    }
    if !changed {
        return None;
    }
    let mut st_bytes = Vec::with_capacity(hdr_len);
    for (st, _) in &fields {
        write_varint(*st, &mut st_bytes);
    }
    let mut new_hdr_len = st_bytes.len() + 1;
    while varint_len(new_hdr_len as u64) + st_bytes.len() != new_hdr_len {
        new_hdr_len = varint_len(new_hdr_len as u64) + st_bytes.len();
    }
    let total_body: usize = fields.iter().map(|(_, b)| b.len()).sum();
    let mut out = Vec::with_capacity(new_hdr_len + total_body);
    write_varint(new_hdr_len as u64, &mut out);
    out.extend_from_slice(&st_bytes);
    for (_, b) in fields {
        out.extend_from_slice(&b);
    }
    Some(out)
}

/// How many bytes at the end of each page the first `page` of a database says
/// are not the B-tree's; `None`: it is no first page.
pub(crate) fn reserved_bytes(page: &[u8]) -> Option<u8> {
    page.get(20)
        .copied()
        .filter(|_| page.starts_with(b"SQLite format 3\0"))
}

/// Rewrites inline non-UTF-8 `TEXT` cells in a SQLite B-tree page with records
/// (`0x0d`, `0x0a` or `0x02`) into PUA-escaped UTF-8 (`to_pua = true`) or back
/// to raw bytes (`to_pua = false`). The last `reserved` bytes of the page stay
/// as they are. Returns `true` if the page buffer was modified.
pub(crate) fn transcode_btree_page(
    page: &mut [u8],
    hdr_off: usize,
    reserved: u8,
    to_pua: bool,
) -> bool {
    if page.len() < 512 || !page.len().is_power_of_two() {
        return false;
    }
    let usable = page.len() - usize::from(reserved);
    let page = &mut page[..usable];
    let page_type = page[hdr_off];
    // The page before the keys of an index page above the leaves, whose
    // header ends with the one after them.
    let child = match page_type {
        0x0d | 0x0a => 0,
        0x02 => 4,
        _ => return false,
    };
    // Quick scan: skip pages without relevant bytes.
    if to_pua {
        if page[hdr_off + 8..].is_ascii() {
            return false;
        }
    } else if !has_sentinel_bytes(&page[hdr_off + 8..]) {
        return false;
    }
    let cell_count = u16::from_be_bytes([page[hdr_off + 3], page[hdr_off + 4]]) as usize;
    let ptr_start = hdr_off + 8 + child;
    let ptr_end = ptr_start + cell_count * 2;
    if cell_count == 0 || ptr_end > usable {
        return false;
    }
    let max_local = if page_type == 0x0d {
        usable.saturating_sub(35)
    } else {
        ((usable.saturating_sub(12)) * 64 / 255).saturating_sub(23)
    };
    // Hardly any page has such a text, and every page that is read comes here:
    // the cells are only copied for one that has.
    let has_one = page[ptr_start..ptr_end].chunks_exact(2).any(|p| {
        let at = usize::from(u16::from_be_bytes([p[0], p[1]]));
        inline_record(page, at + child, page_type == 0x0d, max_local)
            .and_then(|record| record_may_change(record, to_pua))
            .unwrap_or(false)
    });
    if !has_one {
        return false;
    }
    let mut cells: Vec<Vec<u8>> = Vec::with_capacity(cell_count);
    let mut any_changed = false;
    for i in 0..cell_count {
        let p = ptr_start + i * 2;
        let cell_off = u16::from_be_bytes([page[p], page[p + 1]]) as usize;
        if cell_off < ptr_end || cell_off >= usable {
            return false;
        }
        let size_off = cell_off + child;
        let Some((payload_sz_u64, sz_len)) = read_varint(page, size_off) else {
            return false;
        };
        let Ok(payload_sz) = usize::try_from(payload_sz_u64) else {
            return false;
        };
        let (rowid_slice, payload_start) = if page_type == 0x0d {
            let Some((_, rlen)) = read_varint(page, size_off + sz_len) else {
                return false;
            };
            (
                &page[size_off + sz_len..size_off + sz_len + rlen],
                size_off + sz_len + rlen,
            )
        } else {
            (&[][..], size_off + sz_len)
        };
        if payload_sz > max_local {
            // Overflow cell: compute local payload size and keep raw cell bytes as-is.
            let min_local = ((usable - 12) * 32 / 255).saturating_sub(23);
            let k = min_local + ((payload_sz - min_local) % (usable - 4));
            let local = if k <= max_local { k } else { min_local };
            let cell_end = payload_start.saturating_add(local).saturating_add(4);
            if cell_end > usable {
                return false;
            }
            cells.push(page[cell_off..cell_end].to_vec());
            continue;
        }
        let cell_end = payload_start.saturating_add(payload_sz);
        if cell_end > usable {
            return false;
        }
        let payload = &page[payload_start..cell_end];
        if let Some(new_payload) = transcode_record(payload, to_pua) {
            let mut rebuilt = Vec::with_capacity(new_payload.len() + 22);
            rebuilt.extend_from_slice(&page[cell_off..size_off]);
            write_varint(new_payload.len() as u64, &mut rebuilt);
            rebuilt.extend_from_slice(rowid_slice);
            rebuilt.extend_from_slice(&new_payload);
            cells.push(rebuilt);
            any_changed = true;
        } else {
            cells.push(page[cell_off..cell_end].to_vec());
        }
    }
    if !any_changed {
        return false;
    }
    let total_cells: usize = cells.iter().map(Vec::len).sum();
    if ptr_end + total_cells > usable {
        return false;
    }
    // Repack cells cleanly from the end of the page downwards.
    page[ptr_end..usable].fill(0);
    let mut write_at = usable;
    for (i, cell) in cells.iter().enumerate() {
        write_at -= cell.len();
        page[write_at..write_at + cell.len()].copy_from_slice(cell);
        let p = ptr_start + i * 2;
        let off = u16::try_from(write_at).unwrap_or(0);
        page[p..p + 2].copy_from_slice(&off.to_be_bytes());
    }
    // Clear first freeblock pointer & fragmented bytes; update cell content area.
    page[hdr_off + 1] = 0;
    page[hdr_off + 2] = 0;
    let cca = if write_at == 65536 {
        0u16
    } else {
        u16::try_from(write_at).unwrap_or(0)
    };
    page[hdr_off + 5..hdr_off + 7].copy_from_slice(&cca.to_be_bytes());
    page[hdr_off + 7] = 0;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_two_bytes_of_a_sentinel_are_found_wherever_they_are() {
        for len in [0, 1, 2, 15, 255, 256, 257, 600] {
            let plain = vec![b'a'; len];
            assert!(!has_sentinel_bytes(&plain));
            for at in 0..len {
                let mut text = plain.clone();
                text[at] = 0xF3;
                assert!(!has_sentinel_bytes(&text), "{len} {at}");
                if at + 1 < len {
                    text[at + 1] = 0xB0;
                    assert!(has_sentinel_bytes(&text), "{len} {at}");
                }
            }
        }
    }

    #[test]
    fn roundtrip_raw_bytes_and_pua() {
        let cases: &[&[u8]] = &[
            b"",
            b"hello world",
            "café 🚀".as_bytes(),
            b"caf\xe9",
            b"\x00\xff\x80\xfe\x61",
            b"\xff",
            &[0x80, 0x81, 0xC0, 0xC1, 0xF5, 0xFE, 0xFF],
            "\u{F0080}\u{F00FF}\u{F0100}plain".as_bytes(),
        ];
        for &raw in cases {
            let enc = encode_bytes(raw);
            let dec = decode_str(&enc);
            assert_eq!(dec.as_ref(), raw);
        }
        // Valid UTF-8 takes zero-copy path.
        assert!(matches!(encode_bytes("café".as_bytes()), Cow::Borrowed(_)));
        assert!(matches!(decode_str("café"), Cow::Borrowed(_)));
        // Character count matches SQLite for mixed invalid UTF-8.
        assert_eq!(char_len(&encode_bytes(b"caf\xe9")), 4);
    }

    #[test]
    fn hex_with_encodings() {
        assert_eq!(
            hex_of_text(&encode_bytes(b"caf\xe9"), DbEncoding::Utf8),
            "636166E9"
        );
        assert_eq!(hex_of_text("é", DbEncoding::Utf8), "C3A9");
        assert_eq!(hex_of_text("é", DbEncoding::Utf16le), "E900");
        assert_eq!(hex_of_text("é", DbEncoding::Utf16be), "00E9");
    }

    #[test]
    fn btree_leaf_page_roundtrip() {
        // Construct a minimal 4096-byte leaf-table page with row 1 = b"caf\xe9".
        let mut page = vec![0u8; 4096];
        let payload = [0x03u8, 0x00, 21, b'c', b'a', b'f', 0xe9]; // hdr=3, col0=NULL(0), col1=TEXT(len 4 -> 21)
        let mut cell = Vec::new();
        write_varint(payload.len() as u64, &mut cell);
        write_varint(1, &mut cell); // rowid=1
        cell.extend_from_slice(&payload);
        let off = 4096 - cell.len();
        page[off..].copy_from_slice(&cell);
        page[0] = 0x0d;
        page[3..5].copy_from_slice(&1u16.to_be_bytes());
        page[5..7].copy_from_slice(&(off as u16).to_be_bytes());
        page[8..10].copy_from_slice(&(off as u16).to_be_bytes());

        assert!(transcode_btree_page(&mut page, 0, 0, true));
        // Now the cell should contain PUA-encoded valid UTF-8.
        let new_off = u16::from_be_bytes([page[8], page[9]]) as usize;
        assert!(has_sentinel_bytes(&page[new_off..]));
        // Reverse transcode back to raw bytes.
        assert!(transcode_btree_page(&mut page, 0, 0, false));
        let back_off = u16::from_be_bytes([page[8], page[9]]) as usize;
        assert_eq!(&page[back_off..back_off + cell.len()], &cell);
    }

    /// A page above the leaves of an index has keys too, each after the number
    /// of a page; the bytes a database reserves at the end of its pages stay.
    #[test]
    fn index_page_above_the_leaves_roundtrip() {
        let mut page = vec![0u8; 1024];
        page[992..].fill(0xee);
        page[0] = 0x02;
        page[8..12].copy_from_slice(&9u32.to_be_bytes());
        let mut at = 992;
        for (n, text) in [b"caf\xe9", b"Z\xfcri"].iter().enumerate() {
            let cell = [&[0, 0, 0, n as u8 + 7, 6, 2, 21][..], &text[..]].concat();
            at -= cell.len();
            page[at..at + cell.len()].copy_from_slice(&cell);
            page[12 + n * 2..14 + n * 2].copy_from_slice(&(at as u16).to_be_bytes());
        }
        page[3..5].copy_from_slice(&2u16.to_be_bytes());
        page[5..7].copy_from_slice(&(at as u16).to_be_bytes());
        let file = page.clone();

        assert!(transcode_btree_page(&mut page, 0, 32, true));
        let shown: Vec<&[u8]> = [12, 14]
            .iter()
            .map(|&p| usize::from(u16::from_be_bytes([page[p], page[p + 1]])))
            .map(|at| &page[at..at + 14])
            .collect();
        assert_eq!(shown[0], b"\x00\x00\x00\x07\x09\x02\x1bcaf\xf3\xb0\x83\xa9");
        assert_eq!(shown[1], b"\x00\x00\x00\x08\x09\x02\x1bZ\xf3\xb0\x83\xbcri");
        assert_eq!(page[8..12], file[8..12], "the page after the last key");
        assert_eq!(page[992..], file[992..], "the reserved bytes");
        assert!(transcode_btree_page(&mut page, 0, 32, false));
        assert_eq!(page, file);
    }

    /// Numbers for the tests that try many records (xorshift).
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            usize::try_from(self.0 >> 20).unwrap_or(0) % n
        }
    }

    /// Texts of all kinds: ASCII, UTF-8, other bytes, the characters that stand
    /// for them, and one that only begins like those.
    const TEXTS: [&[u8]; 8] = [
        b"",
        b"plain",
        "caf\u{e9} \u{1f680}".as_bytes(),
        b"caf\xe9",
        b"\xff\xf3\xb0",
        "\u{F00E9}".as_bytes(),
        "a\u{F0100}b".as_bytes(),
        "\u{F0001}".as_bytes(),
    ];

    /// A record of up to five fields, and whether one is a text that is to be changed.
    fn record(random: &mut Numbers, to_pua: bool) -> (Vec<u8>, bool) {
        let (mut header, mut body, mut odd) = (Vec::new(), Vec::new(), false);
        for _ in 0..random.below(6) {
            let bytes = TEXTS[random.below(TEXTS.len())];
            match random.below(4) {
                0 => {
                    header.push(1);
                    body.push(0xe9);
                }
                1 => {
                    write_varint(bytes.len() as u64 * 2 + 12, &mut header);
                    body.extend_from_slice(bytes);
                }
                _ => {
                    // The engine's form of a text is valid UTF-8.
                    let bytes = if to_pua {
                        Cow::Borrowed(bytes)
                    } else {
                        Cow::Owned(encode_bytes(bytes).into_owned().into_bytes())
                    };
                    odd |= if to_pua {
                        encode_bytes(&bytes).as_bytes() != &*bytes
                    } else {
                        std::str::from_utf8(&bytes).is_ok_and(|s| *decode_str(s) != *bytes)
                    };
                    write_varint(bytes.len() as u64 * 2 + 13, &mut header);
                    body.extend_from_slice(&bytes);
                }
            }
        }
        let mut record = vec![u8::try_from(header.len() + 1).expect("a short header")];
        record.extend_from_slice(&header);
        record.extend_from_slice(&body);
        (record, odd)
    }

    #[test]
    fn no_text_to_change_is_missed() {
        let mut random = Numbers(0x2545_f491_4f6c_dd1d);
        let (mut odd_ones, mut damaged_ones) = (0, 0);
        for i in 0..20_000 {
            let to_pua = i % 2 == 0;
            let (mut bytes, odd) = record(&mut random, to_pua);
            assert_eq!(
                transcode_record(&bytes, to_pua).is_some(),
                odd,
                "{bytes:x?}"
            );
            assert!(
                record_may_change(&bytes, to_pua) == Some(true) || !odd,
                "{bytes:x?}"
            );
            odd_ones += usize::from(odd);
            // And of a damaged one: cut off, or with another byte somewhere.
            let at = random.below(bytes.len());
            if random.below(2) == 0 {
                bytes.truncate(at);
            } else {
                bytes[at] = u8::try_from(random.below(256)).unwrap_or(0);
            }
            if transcode_record(&bytes, to_pua).is_some() {
                damaged_ones += 1;
                assert_eq!(record_may_change(&bytes, to_pua), Some(true), "{bytes:x?}");
            }
        }
        assert!(
            odd_ones > 5_000 && damaged_ones > 2_000,
            "{odd_ones} {damaged_ones}"
        );
        for text in [&b"plain"[..], "caf\u{e9}".as_bytes()] {
            let mut plain = vec![2, u8::try_from(text.len() * 2 + 13).expect("short")];
            plain.extend_from_slice(text);
            assert_eq!(record_may_change(&plain, true), Some(false));
            assert_eq!(record_may_change(&plain, false), Some(false));
        }
    }
}
