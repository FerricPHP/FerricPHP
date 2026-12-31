// buzzs-rust-php-project - Copyright (c) 2026 git001 (Aleks)
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The byte-level codec of the bytecode cache: a [`Writer`] that appends
//! little-endian primitives and collects every string into one string
//! table, a [`Reader`] that reads them back with bounds checks, and the
//! [`Codec`] trait for the value types of the compiled graph.
//!
//! Strings are written once (`zend_file_cache_serialize_interned`): a
//! [`ZStr`] is stored as an index into the string table, together with
//! its interned and valid-UTF-8 flags, which are observable from PHP
//! (`debug_zval_dump()` refcounts, the runtime caches' immutability
//! checks), so a decoded string is interned again exactly when the
//! compiler had interned it.
//!
//! ref: `ext/opcache/zend_file_cache.c` (`zend_file_cache_serialize_zval`,
//! `zend_file_cache_serialize_interned`, `zend_file_cache_serialize_hash`)

use crate::few::Few;
use php_runtime::string::{append_uncounted_block, uncounted_block_size, UNCOUNTED_BLOCK_TEXT};
use php_runtime::{ArrayKey, BinaryOp, HashTable, Value, ZArray, ZStr};
use php_runtime::{KeyOwned, KeyRef, Kind};
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::fmt;

/// Why a cached image could not be decoded. Any decode error makes the
/// cache entry unusable; the caller compiles the script instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub &'static str);

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "corrupted bytecode cache entry: {}", self.0)
    }
}

/// Result of a decode step.
pub type DResult<T> = Result<T, DecodeError>;

/// Why a compiled unit could not be encoded: it holds a value that has no
/// compile-time form (an object, a resource or a reference). Such a unit
/// is simply not cached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeError(pub &'static str);

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot cache compiled script: {}", self.0)
    }
}

/// Result of an encode step.
pub type EResult<T = ()> = Result<T, EncodeError>;

/// String flag: the string was interned.
const STR_INTERNED: u8 = 1;
/// String flag: the string carries `IS_STR_VALID_UTF8`.
const STR_VALID_UTF8: u8 = 2;

/// String flag: the record is a block a [`ZStr`] can point at, where the
/// image lies ([`StringTable`]); the string is not interned, and too long to
/// be held in the word.
const STR_BLOCK: u8 = 4;

/// Not in the string table with these flags.
const NO_ID: u32 = u32::MAX;

/// Appends the encoded form of a compiled graph.
#[derive(Debug, Default)]
pub struct Writer {
    buf: Vec<u8>,
    /// `(string, flags)` of every distinct string, in first-use order.
    strings: Vec<(ZStr, u8)>,
    /// By string, its id with each value of the flags ([`NO_ID`]: none).
    string_ids: FxHashMap<ByHash, [u32; 4]>,
    /// Addresses, and the strings met that lie there ([`Writer::watch`]).
    #[cfg(debug_assertions)]
    watched: (std::ops::Range<usize>, Vec<String>),
}

/// A string found by the hash it carries (`zend_string_hash_val`): a script
/// names each of its strings a few times, and hashing their bytes anew each
/// time, and once more for each new one, was most of what the table cost.
#[derive(Debug, PartialEq, Eq)]
struct ByHash(ZStr);

impl std::hash::Hash for ByHash {
    #[inline]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u64(self.0.hash_value());
    }
}

impl Writer {
    /// A new, empty writer.
    #[must_use]
    pub fn new() -> Self {
        Writer {
            // (A script's image is often this long.)
            buf: Vec::with_capacity(1 << 14),
            // (Few have more, and growing it moves every string.)
            string_ids: FxHashMap::with_capacity_and_hasher(200, rustc_hash::FxBuildHasher),
            ..Self::default()
        }
    }

    /// The body written so far.
    #[must_use]
    pub fn body(&self) -> &[u8] {
        &self.buf
    }

    /// The image: `prefix`, the length of the encoded string table, the
    /// table, the body.
    #[must_use]
    pub fn finish(self, prefix: &[u8]) -> Vec<u8> {
        let (mut image, body) = self.finish_in_two(prefix);
        image.extend_from_slice(&body);
        image
    }

    /// [`finish`](Self::finish)'s image as what comes before the body and the
    /// body, to be put together where the image goes: most of it is the body.
    #[must_use]
    pub fn finish_in_two(self, prefix: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let is_block = |s: &ZStr, flags: u8| flags & STR_INTERNED == 0 && s.len() > BLOCK_FROM;
        let mut offsets = Vec::with_capacity(self.strings.len() + 1);
        let mut records_len = 0;
        for (s, flags) in &self.strings {
            offsets.push(table_u32(records_len));
            records_len += 5;
            records_len = if is_block(s, *flags) {
                records_len.next_multiple_of(8) + uncounted_block_size(s.len())
            } else {
                records_len + s.len()
            };
        }
        // (An even number, so that the records are aligned as the image is.)
        if offsets.len() % 2 != 0 {
            offsets.push(0);
        }
        let table_len = 8 + 4 * offsets.len() + records_len;
        let mut out = Writer {
            buf: Vec::with_capacity(prefix.len() + 8 + table_len),
            ..Writer::default()
        };
        out.buf.extend_from_slice(prefix);
        out.count(table_len);
        out.count(self.strings.len());
        // Where each string's record begins, so that a function's body can
        // be read without the strings before its own ([`StringTable`]).
        for at in offsets {
            out.u32(at);
        }
        let records = out.buf.len();
        for (s, flags) in &self.strings {
            let block = is_block(s, *flags);
            out.u8(flags | if block { STR_BLOCK } else { 0 });
            out.u32(table_u32(s.len()));
            if block {
                let at = (out.buf.len() - records).next_multiple_of(8);
                out.buf.resize(records + at, 0);
                let utf8 = flags & STR_VALID_UTF8 != 0;
                append_uncounted_block(&mut out.buf, s.as_bytes(), utf8);
            } else {
                out.buf.extend_from_slice(s.as_bytes());
            }
        }
        debug_assert_eq!(out.buf.len(), prefix.len() + 8 + table_len);
        (out.buf, self.buf)
    }

    /// One byte.
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    /// A bool as one byte.
    pub fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }

    /// A little-endian `u32`.
    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// A little-endian `u64`.
    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// A little-endian `i64`.
    pub fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// An `f64` by its bit pattern (keeps `-0.0` and NaN payloads).
    pub fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }

    /// A length or index; lengths above `u32::MAX` cannot occur in a
    /// compiled script (op arrays and tables are indexed by `u32`).
    pub fn count(&mut self, n: usize) {
        self.u64(n as u64);
    }

    /// Raw bytes with their length.
    pub fn bytes(&mut self, b: &[u8]) {
        self.count(b.len());
        self.buf.extend_from_slice(b);
    }

    /// `f` of each of `items`, one after the other.
    pub(crate) fn records<T, const N: usize>(&mut self, items: &[T], f: impl Fn(&T) -> [u8; N]) {
        self.buf.reserve(items.len() * N);
        self.buf.extend(items.iter().flat_map(f));
    }

    /// What `f` writes, after its length, so that a reader can leave it for
    /// later ([`Reader::sized`]); where that is in the body.
    pub(crate) fn sized(
        &mut self,
        f: impl FnOnce(&mut Self) -> EResult,
    ) -> EResult<std::ops::Range<usize>> {
        let at = self.buf.len();
        self.u32(0);
        f(self)?;
        let len = table_u32(self.buf.len() - at - 4);
        self.buf[at..at + 4].copy_from_slice(&len.to_le_bytes());
        Ok(at + 4..self.buf.len())
    }

    /// A Rust string (warnings, default texts).
    pub fn string(&mut self, s: &str) {
        self.bytes(s.as_bytes());
    }

    /// Notes the strings written from now on that lie in `range`.
    #[cfg(debug_assertions)]
    pub(crate) fn watch(&mut self, range: std::ops::Range<usize>) {
        self.watched.0 = range;
    }

    /// What [`Writer::watch`] noted.
    #[cfg(debug_assertions)]
    pub(crate) fn watched(self) -> Vec<String> {
        self.watched.1
    }

    /// A [`ZStr`] as an index into the string table.
    pub fn zstr(&mut self, s: &ZStr) {
        #[cfg(debug_assertions)]
        if self.watched.0.contains(&s.as_bytes().as_ptr().addr()) {
            self.watched.1.push(format!("{s:?}"));
        }
        let mut flags = 0;
        if s.is_interned() {
            flags |= STR_INTERNED;
        }
        if s.is_valid_utf8() {
            flags |= STR_VALID_UTF8;
        }
        let ids = self.string_ids.entry(ByHash(s.clone()));
        let id = &mut ids.or_insert([NO_ID; 4])[usize::from(flags)];
        if *id == NO_ID {
            *id = u32::try_from(self.strings.len()).unwrap_or(NO_ID);
            self.strings.push((s.clone(), flags));
        }
        let id = *id;
        self.u32(id);
    }
}

/// A length or offset of an image, which `u32` holds: past it, a value no
/// reader accepts (a compiled script is indexed by `u32` throughout).
fn table_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Strings longer than this that are not interned (doc comments, mostly) are
/// stored as blocks. (A shorter one may be held in the word.)
const BLOCK_FROM: usize = 16;

/// The string table of an image: the number of strings, where each one's
/// record begins, the records: flags, length, bytes, or for the long strings
/// that are not interned the block of an uncounted string, at a multiple of 8
/// from the image's start. In the shared segment such a string is not copied
/// (`zend_accel_memdup` of a doc comment in `zend_persist.c`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct StringTable<'a> {
    len: usize,
    offsets: &'a [u8],
    records: &'a [u8],
    /// Whether strings may point into `records` ([`StringTable::in_place`]).
    lasting: bool,
}

impl<'a> StringTable<'a> {
    pub(crate) fn new(table: &'a [u8]) -> DResult<Self> {
        const LONG: DecodeError = DecodeError("length exceeds input");
        let (n, rest) = table
            .split_first_chunk::<8>()
            .ok_or(DecodeError("truncated"))?;
        let len = usize::try_from(u64::from_le_bytes(*n)).map_err(|_| LONG)?;
        let (offsets, records) = len
            .checked_next_multiple_of(2)
            .and_then(|n| n.checked_mul(4))
            .and_then(|n| rest.split_at_checked(n))
            .ok_or(LONG)?;
        Ok(StringTable {
            len,
            offsets,
            records,
            lasting: false,
        })
    }

    /// The table, for strings that point into it.
    ///
    /// # Safety
    /// The table's bytes stay what they are as long as any string read from
    /// it, or a copy of one, is looked at.
    pub(crate) unsafe fn in_place(self) -> Self {
        StringTable {
            lasting: true,
            ..self
        }
    }

    /// The flags and bytes of string `id`, and where its record ends.
    fn get(self, id: usize) -> DResult<(u8, &'a [u8], usize)> {
        let at = (self.offsets)
            .get(id * 4..id * 4 + 4)
            .filter(|_| id < self.len)
            .and_then(|b| b.first_chunk::<4>())
            .ok_or(DecodeError("string index out of range"))?;
        let at = u32::from_le_bytes(*at) as usize;
        let mut r = Reader {
            data: self.records,
            pos: at.min(self.records.len()),
            strings: Strings::All(Vec::new()),
        };
        let flags = r.u8()?;
        let len = r.u32()? as usize;
        if flags & STR_BLOCK == 0 {
            let bytes = r.take(len)?;
            return Ok((flags, bytes, r.pos));
        }
        r.take(r.pos.next_multiple_of(8) - r.pos)?;
        let block = r.take(php_runtime::string::uncounted_block_size(len))?;
        let bytes = block
            .get(UNCOUNTED_BLOCK_TEXT..UNCOUNTED_BLOCK_TEXT + len)
            .ok_or(DecodeError("truncated"))?;
        Ok((flags, bytes, r.pos))
    }

    /// String `id`, a new one unless it is interned.
    fn make(self, id: usize) -> DResult<ZStr> {
        let (flags, bytes, _) = self.get(id)?;
        if self.lasting && flags & STR_BLOCK != 0 {
            let block = bytes
                .as_ptr()
                .wrapping_sub(UNCOUNTED_BLOCK_TEXT - 1)
                .cast_mut();
            if block.addr() % 8 == 1 {
                // SAFETY: the block `Writer::finish` made for the string
                // (`get` found all of it within the table), at an address as
                // it needs one; it lasts (`in_place`), and an uncounted
                // static block is never written.
                return Ok(unsafe { php_runtime::string::zstr_from_uncounted(block) });
            }
        }
        let s = if flags & STR_INTERNED != 0 {
            // (The unit outlives the request that reads it.)
            ZStr::intern_permanent(bytes)
        } else {
            ZStr::from(bytes)
        };
        if flags & STR_VALID_UTF8 != 0 {
            s.mark_valid_utf8();
        }
        Ok(s)
    }
}

/// The strings of an image read in parts that are not interned, by their
/// index: each is one string however many parts name it, as when the image
/// is read in one go.
pub(crate) type CountedStrings = RefCell<FxHashMap<u32, ZStr>>;

/// Where a [`Reader`] takes the strings from that its input names by index.
#[derive(Debug)]
enum Strings<'a> {
    /// The whole table, read before the rest.
    All(Vec<ZStr>),
    /// Each when it is first named.
    Asked {
        table: StringTable<'a>,
        /// By index, those named before; empty to look each up again.
        seen: Vec<Option<ZStr>>,
        counted: &'a CountedStrings,
    },
}

/// Reads an encoded graph back.
#[derive(Debug)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    strings: Strings<'a>,
}

impl<'a> Reader<'a> {
    /// A reader over `body`, resolving strings from `string_table` (the
    /// first half of [`Writer::finish`]).
    ///
    /// # Errors
    /// When the string table is truncated or malformed.
    pub fn new(string_table: &[u8], body: &'a [u8]) -> DResult<Self> {
        let table = StringTable::new(string_table)?;
        let mut strings = prealloc(table.len);
        let mut end = 0;
        for id in 0..table.len {
            strings.push(table.make(id)?);
            end = table.get(id)?.2;
        }
        if end != table.records.len() {
            return Err(DecodeError("trailing bytes"));
        }
        Ok(Reader {
            data: body,
            pos: 0,
            strings: Strings::All(strings),
        })
    }

    /// A reader over `body` that takes a string from `table` only when the
    /// input names it. `long`: `body` names many, some of them often.
    pub(crate) fn asking(
        table: StringTable<'a>,
        body: &'a [u8],
        counted: &'a CountedStrings,
        long: bool,
    ) -> Self {
        Reader {
            data: body,
            pos: 0,
            strings: Strings::Asked {
                table,
                seen: vec![None; if long { table.len } else { 0 }],
                counted,
            },
        }
    }

    /// Where the next byte is read.
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    /// The length of the input.
    pub(crate) fn len(&self) -> usize {
        self.data.len()
    }

    /// Reads on at `at`.
    pub(crate) fn go_to(&mut self, at: usize) -> DResult<()> {
        if at > self.data.len() {
            return Err(DecodeError("offset exceeds input"));
        }
        self.pos = at;
        Ok(())
    }

    /// The length of what [`Writer::sized`] wrote, which follows.
    pub(crate) fn sized(&mut self) -> DResult<usize> {
        let n = self.u32()? as usize;
        if n > self.data.len() - self.pos {
            return Err(DecodeError("length exceeds input"));
        }
        Ok(n)
    }

    /// Leaves out `n` bytes.
    pub(crate) fn skip(&mut self, n: usize) -> DResult<()> {
        self.take(n).map(|_| ())
    }

    /// Fails unless every byte was consumed.
    ///
    /// # Errors
    /// When trailing bytes remain.
    pub fn expect_end(&self) -> DResult<()> {
        if self.pos == self.data.len() {
            Ok(())
        } else {
            Err(DecodeError("trailing bytes"))
        }
    }

    fn take(&mut self, n: usize) -> DResult<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.data.len())
            .ok_or(DecodeError("truncated"))?;
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> DResult<[u8; N]> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    /// One byte.
    ///
    /// # Errors
    /// When the input is exhausted.
    pub fn u8(&mut self) -> DResult<u8> {
        Ok(self.take(1)?[0])
    }

    /// A bool; any byte other than 0 or 1 is corruption.
    ///
    /// # Errors
    /// When the input is exhausted or the byte is not 0 or 1.
    pub fn bool(&mut self) -> DResult<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(DecodeError("invalid bool")),
        }
    }

    /// A little-endian `u32`.
    ///
    /// # Errors
    /// When the input is exhausted.
    pub fn u32(&mut self) -> DResult<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    /// A little-endian `u64`.
    ///
    /// # Errors
    /// When the input is exhausted.
    pub fn u64(&mut self) -> DResult<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// A little-endian `i64`.
    ///
    /// # Errors
    /// When the input is exhausted.
    pub fn i64(&mut self) -> DResult<i64> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    /// An `f64` from its bit pattern.
    ///
    /// # Errors
    /// When the input is exhausted.
    pub fn f64(&mut self) -> DResult<f64> {
        Ok(f64::from_bits(self.u64()?))
    }

    /// A length; bounded by the remaining input so a corrupted length
    /// cannot trigger a huge allocation.
    ///
    /// # Errors
    /// When the input is exhausted or the length exceeds the input.
    pub fn count(&mut self) -> DResult<usize> {
        let n = usize::try_from(self.u64()?).map_err(|_| DecodeError("length overflow"))?;
        if n > self.data.len() - self.pos {
            return Err(DecodeError("length exceeds input"));
        }
        Ok(n)
    }

    /// Raw bytes with their length.
    ///
    /// # Errors
    /// When the input is truncated.
    pub fn bytes(&mut self) -> DResult<&'a [u8]> {
        let n = self.count()?;
        self.take(n)
    }

    /// A Rust string.
    ///
    /// # Errors
    /// When the input is truncated or not UTF-8.
    pub fn string(&mut self) -> DResult<String> {
        String::from_utf8(self.bytes()?.to_vec()).map_err(|_| DecodeError("invalid UTF-8"))
    }

    /// A [`ZStr`] from the string table.
    ///
    /// # Errors
    /// When the index is out of range.
    pub fn zstr(&mut self) -> DResult<ZStr> {
        let id = self.u32()?;
        let at = id as usize;
        match &mut self.strings {
            Strings::All(strings) => strings
                .get(at)
                .cloned()
                .ok_or(DecodeError("string index out of range")),
            Strings::Asked {
                table,
                seen,
                counted,
            } => {
                if let Some(Some(s)) = seen.get(at) {
                    return Ok(s.clone());
                }
                let known = counted.borrow().get(&id).cloned();
                let s = if let Some(s) = known {
                    s
                } else {
                    let s = table.make(at)?;
                    if !s.is_interned() {
                        counted.borrow_mut().insert(id, s.clone());
                    }
                    s
                };
                if let Some(slot) = seen.get_mut(at) {
                    *slot = Some(s.clone());
                }
                Ok(s)
            }
        }
    }
}

/// A type of the compiled graph that has a cache encoding. Types holding
/// shared `Rc`s (functions, op arrays, classes, declaration tables) are
/// encoded by the graph encoder instead, which keeps their identity.
pub trait Codec: Sized {
    /// Appends `self`.
    ///
    /// # Errors
    /// When `self` holds something without a compile-time form.
    fn encode(&self, w: &mut Writer) -> EResult;

    /// Reads a value written by [`Codec::encode`].
    ///
    /// # Errors
    /// When the input is truncated or malformed.
    fn decode(r: &mut Reader<'_>) -> DResult<Self>;
}

impl Codec for u8 {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.u8(*self);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        r.u8()
    }
}

impl Codec for bool {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.bool(*self);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        r.bool()
    }
}

impl Codec for u32 {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.u32(*self);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        r.u32()
    }
}

impl Codec for i64 {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.i64(*self);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        r.i64()
    }
}

impl Codec for f64 {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.f64(*self);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        r.f64()
    }
}

impl Codec for usize {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.count(*self);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        usize::try_from(r.u64()?).map_err(|_| DecodeError("usize overflow"))
    }
}

impl Codec for String {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.string(self);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        r.string()
    }
}

impl Codec for Box<str> {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.string(self);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        r.string().map(String::into_boxed_str)
    }
}

impl Codec for ZStr {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.zstr(self);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        r.zstr()
    }
}

impl<T: Codec> Codec for Option<T> {
    fn encode(&self, w: &mut Writer) -> EResult {
        match self {
            None => {
                w.u8(0);
                Ok(())
            }
            Some(v) => {
                w.u8(1);
                v.encode(w)
            }
        }
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        match r.u8()? {
            0 => Ok(None),
            1 => Ok(Some(T::decode(r)?)),
            _ => Err(DecodeError("invalid option tag")),
        }
    }
}

/// The most elements a decoder reserves room for before it has read them.
/// A length is bounded by the input left ([`Reader::count`]), but an
/// element takes far more memory than its shortest encoding, so a corrupt
/// length in a short entry could still reserve a lot; past this, a vector
/// grows as its elements are actually decoded (each consumes input).
pub(crate) const PREALLOC_LIMIT: usize = 1024;

/// A vector with room for `n` decoded elements, up to [`PREALLOC_LIMIT`].
pub(crate) fn prealloc<T>(n: usize) -> Vec<T> {
    Vec::with_capacity(n.min(PREALLOC_LIMIT))
}

impl<T: Codec> Codec for Vec<T> {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.count(self.len());
        self.iter().try_for_each(|v| v.encode(w))
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        let n = r.count()?;
        let mut out = prealloc(n);
        for _ in 0..n {
            out.push(T::decode(r)?);
        }
        Ok(out)
    }
}

impl<T: Codec> Codec for Few<T> {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.count(self.len());
        self.iter().try_for_each(|v| v.encode(w))
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        Vec::decode(r).map(Few::from)
    }
}

impl<T: Codec> Codec for Box<[T]> {
    fn encode(&self, w: &mut Writer) -> EResult {
        w.count(self.len());
        self.iter().try_for_each(|v| v.encode(w))
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        Ok(Vec::<T>::decode(r)?.into_boxed_slice())
    }
}

impl<T: Codec> Codec for Box<T> {
    fn encode(&self, w: &mut Writer) -> EResult {
        (**self).encode(w)
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        Ok(Box::new(T::decode(r)?))
    }
}

impl<T: Codec, const N: usize> Codec for [T; N] {
    fn encode(&self, w: &mut Writer) -> EResult {
        self.iter().try_for_each(|v| v.encode(w))
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        let mut items = Vec::with_capacity(N);
        for _ in 0..N {
            items.push(T::decode(r)?);
        }
        items
            .try_into()
            .map_err(|_| DecodeError("array length mismatch"))
    }
}

impl<A: Codec, B: Codec> Codec for (A, B) {
    fn encode(&self, w: &mut Writer) -> EResult {
        self.0.encode(w)?;
        self.1.encode(w)
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        Ok((A::decode(r)?, B::decode(r)?))
    }
}

impl<A: Codec, B: Codec, C: Codec> Codec for (A, B, C) {
    fn encode(&self, w: &mut Writer) -> EResult {
        self.0.encode(w)?;
        self.1.encode(w)?;
        self.2.encode(w)
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        Ok((A::decode(r)?, B::decode(r)?, C::decode(r)?))
    }
}

/// Every [`BinaryOp`], in tag order. Decoding maps a tag back through
/// this table, so adding an operator only appends here.
const BINARY_OPS: [BinaryOp; 15] = [
    BinaryOp::Add,
    BinaryOp::Sub,
    BinaryOp::Mul,
    BinaryOp::Div,
    BinaryOp::Mod,
    BinaryOp::Pow,
    BinaryOp::ShiftLeft,
    BinaryOp::ShiftRight,
    BinaryOp::BitOr,
    BinaryOp::BitAnd,
    BinaryOp::BitXor,
    BinaryOp::Concat,
    BinaryOp::BoolXor,
    BinaryOp::BitNot,
    BinaryOp::BoolNot,
];

impl Codec for BinaryOp {
    fn encode(&self, w: &mut Writer) -> EResult {
        // Exhaustive on purpose: a new operator fails to compile here
        // until it gets a tag (appended to `BINARY_OPS`).
        let tag: u8 = match self {
            BinaryOp::Add => 0,
            BinaryOp::Sub => 1,
            BinaryOp::Mul => 2,
            BinaryOp::Div => 3,
            BinaryOp::Mod => 4,
            BinaryOp::Pow => 5,
            BinaryOp::ShiftLeft => 6,
            BinaryOp::ShiftRight => 7,
            BinaryOp::BitOr => 8,
            BinaryOp::BitAnd => 9,
            BinaryOp::BitXor => 10,
            BinaryOp::Concat => 11,
            BinaryOp::BoolXor => 12,
            BinaryOp::BitNot => 13,
            BinaryOp::BoolNot => 14,
        };
        debug_assert_eq!(BINARY_OPS[usize::from(tag)], *self);
        w.u8(tag);
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        BINARY_OPS
            .get(usize::from(r.u8()?))
            .copied()
            .ok_or(DecodeError("invalid binary operator"))
    }
}

/// Value tags. Objects, resources and references have no compile-time
/// form and are rejected by the encoder.
const V_NULL: u8 = 0;
const V_FALSE: u8 = 1;
const V_TRUE: u8 = 2;
const V_INT: u8 = 3;
const V_FLOAT: u8 = 4;
const V_STR: u8 = 5;
const V_ARRAY: u8 = 6;

impl Codec for Value {
    fn encode(&self, w: &mut Writer) -> EResult {
        match self.kind() {
            Kind::Undef | Kind::Null => w.u8(V_NULL),
            Kind::Bool(false) => w.u8(V_FALSE),
            Kind::Bool(true) => w.u8(V_TRUE),
            Kind::Int(i) => {
                w.u8(V_INT);
                w.i64(*i);
            }
            Kind::Float(f) => {
                w.u8(V_FLOAT);
                w.f64(*f);
            }
            Kind::Str(s) => {
                w.u8(V_STR);
                w.zstr(s);
            }
            Kind::Array(a) => {
                w.u8(V_ARRAY);
                encode_array(a, w)?;
            }
            Kind::Object(_) => return Err(EncodeError("object in compiled data")),
            Kind::Resource(_) => return Err(EncodeError("resource in compiled data")),
            Kind::Reference(_) => return Err(EncodeError("reference in compiled data")),
        }
        Ok(())
    }

    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        Ok(match r.u8()? {
            V_NULL => Value::Null,
            V_FALSE => Value::Bool(false),
            V_TRUE => Value::Bool(true),
            V_INT => Value::Int(r.i64()?),
            V_FLOAT => Value::Float(r.f64()?),
            V_STR => Value::Str(r.zstr()?),
            V_ARRAY => Value::Array(decode_array(r)?),
            _ => return Err(DecodeError("invalid value tag")),
        })
    }
}

/// Key tags of [`ArrayKey`].
const K_INT: u8 = 0;
const K_STR: u8 = 1;

impl Codec for ArrayKey {
    fn encode(&self, w: &mut Writer) -> EResult {
        match self.kind() {
            KeyRef::Int(i) => {
                w.u8(K_INT);
                w.i64(*i);
            }
            KeyRef::Str(s) => {
                w.u8(K_STR);
                w.zstr(s);
            }
        }
        Ok(())
    }
    fn decode(r: &mut Reader<'_>) -> DResult<Self> {
        match r.u8()? {
            K_INT => Ok(ArrayKey::Int(r.i64()?)),
            K_STR => Ok(ArrayKey::Str(r.zstr()?)),
            _ => Err(DecodeError("invalid array key tag")),
        }
    }
}

/// The most slots of a list with holes that is read back, unless it has an
/// element in every eighth: a damaged image must not ask for more memory.
const MAX_SPARSE_SLOTS: usize = 1 << 20;

/// Whether a list of `count` elements in `slots` slots is one the reader
/// makes.
fn packed_slots_ok(slots: usize, count: usize) -> bool {
    slots >= count && (slots <= MAX_SPARSE_SLOTS || slots / 8 <= count)
}

/// A constant array: its layout, next free index and entries in order
/// (`zend_file_cache_serialize_hash`). The layout is written, not found again
/// from the keys: a jump table (`ZEND_MATCH`) with the keys 1, 2, 3 is a hash
/// where an array literal with them is a list with a hole, and
/// `debug_zval_dump()` tells the two apart.
fn encode_array(a: &ZArray, w: &mut Writer) -> EResult {
    w.bool(a.is_packed());
    w.i64(a.next_free_element());
    w.count(a.len());
    if a.is_packed() {
        // The slots up to the last element, whose keys ascend.
        let slots = match a.iter().next_back().map(|(k, _)| k.clone().into_owned()) {
            None => 0,
            Some(KeyOwned::Int(i)) => usize::try_from(i).map_or(usize::MAX, |i| i + 1),
            Some(KeyOwned::Str(_)) => return Err(EncodeError("string key in a list")),
        };
        if !packed_slots_ok(slots, a.len()) {
            return Err(EncodeError("list with too many holes"));
        }
        w.u32(table_u32(slots));
    }
    for (k, v) in a {
        k.encode(w)?;
        v.encode(w)?;
    }
    Ok(())
}

/// Reads what [`encode_array`] wrote, into a table of that layout.
fn decode_array(r: &mut Reader<'_>) -> DResult<ZArray> {
    let packed = r.bool()?;
    let next_free = r.i64()?;
    let count = r.count()?;
    let mut table = if packed {
        let slots = r.u32()? as usize;
        if !packed_slots_ok(slots, count) {
            return Err(DecodeError("array layout"));
        }
        // (With room for the last key at once, no hole before it makes the
        // list a hash.)
        HashTable::with_capacity(slots)
    } else {
        HashTable::with_capacity_mixed(count.min(PREALLOC_LIMIT))
    };
    for _ in 0..count {
        let key = ArrayKey::decode(r)?;
        table.insert(key, Value::decode(r)?);
    }
    if table.is_packed() != packed || table.len() != count {
        return Err(DecodeError("array layout mismatch"));
    }
    if table.next_free_element() != next_free {
        table.set_next_free_element(next_free);
    }
    if count == 0 && packed && next_free == HashTable::new().next_free_element() {
        return Ok(ZArray::new());
    }
    Ok(ZArray::from_table(table))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};

    fn roundtrip<T: Codec>(v: &T) -> T {
        let mut w = Writer::new();
        v.encode(&mut w).expect("encode");
        let image = w.finish(&[]);
        let (table, body) = crate::bytecode_cache::unframe(&image).unwrap();
        let mut r = Reader::new(table, body).expect("table");
        let out = T::decode(&mut r).expect("decode");
        r.expect_end().expect("consumed");
        out
    }

    #[test]
    fn primitives_and_containers_roundtrip() {
        assert_eq!(roundtrip(&0xdead_beef_u32), 0xdead_beef);
        assert_eq!(roundtrip(&-42_i64), -42);
        assert_eq!(roundtrip(&(-0.0_f64)).to_bits(), (-0.0_f64).to_bits());
        assert!(roundtrip(&f64::NAN).is_nan());
        assert_eq!(roundtrip(&Some(7_u32)), Some(7));
        assert_eq!(roundtrip(&Option::<u32>::None), None);
        assert_eq!(roundtrip(&vec![1_u32, 2, 3]), vec![1, 2, 3]);
        assert_eq!(roundtrip(&[1_u32, 2, 3]), [1, 2, 3]);
        assert_eq!(roundtrip(&String::from("äöü")), "äöü");
        assert_eq!(roundtrip(&(1_u32, true)), (1, true));
    }

    #[test]
    fn strings_keep_bytes_and_interned_flag_and_are_shared() {
        let plain = ZStr::from(&b"plain\xff"[..]);
        let interned = ZStr::intern(b"interned_name");
        let mut w = Writer::new();
        plain.encode(&mut w).expect("encode");
        interned.encode(&mut w).expect("encode");
        interned.encode(&mut w).expect("encode");
        let image = w.finish(&[]);
        let (table, body) = crate::bytecode_cache::unframe(&image).unwrap();
        let mut r = Reader::new(table, body).expect("table");
        let p = r.zstr().expect("plain");
        let i1 = r.zstr().expect("interned");
        let i2 = r.zstr().expect("interned again");
        assert_eq!(p.as_bytes(), b"plain\xff");
        assert!(!p.is_interned());
        assert_eq!(i1.as_bytes(), b"interned_name");
        assert!(i1.is_interned());
        assert_eq!(i2.as_bytes(), b"interned_name");
    }

    #[test]
    fn values_and_nested_arrays_roundtrip() {
        let mut inner = ZArray::new();
        inner.make_mut().push(Value::Int(1)).expect("push");
        inner
            .make_mut()
            .push(Value::Str(ZStr::from("x")))
            .expect("push");
        let mut outer = ZArray::new();
        outer
            .make_mut()
            .insert(ZStr::from("k"), Value::Array(inner.clone()));
        outer.make_mut().insert(7_i64, Value::Float(1.5));
        outer.make_mut().insert(ZStr::from("n"), Value::Null);
        let v = roundtrip(&Value::Array(outer.clone()));
        let Owned::Array(back) = v.into_owned() else {
            panic!("not an array")
        };
        assert!(!back.is_packed());
        assert_eq!(back.len(), 3);
        let keys: Vec<String> = back
            .iter()
            .map(|(k, _)| match k.kind() {
                KeyRef::Int(i) => i.to_string(),
                KeyRef::Str(s) => String::from_utf8_lossy(s.as_bytes()).into_owned(),
            })
            .collect();
        assert_eq!(keys, ["k", "7", "n"]);
        assert_eq!(back.next_free_element(), outer.next_free_element());
        let Owned::Array(inner_back) = roundtrip(&Value::Array(inner)).into_owned() else {
            panic!("not an array")
        };
        assert!(inner_back.is_packed());
        assert_eq!(inner_back.len(), 2);
    }

    /// An array comes back in the layout it had, whatever its keys would
    /// make of a new one, with its next index.
    #[test]
    fn arrays_keep_their_layout_and_next_index() {
        let ints = |mut t: HashTable, keys: &[i64]| {
            for &k in keys {
                t.insert(k, Value::Int(k ^ 1));
            }
            t
        };
        let mut shorter = ints(HashTable::new(), &[0, 1, 2]);
        shorter.set_next_free_element(9);
        let mut nothing = HashTable::new();
        nothing.set_next_free_element(4);
        let tables = [
            ints(HashTable::with_capacity_mixed(3), &[1, 2, 3]),
            ints(HashTable::with_capacity_mixed(3), &[0, 1, 2]),
            ints(HashTable::with_capacity_mixed(3), &[-5, 7, 3]),
            ints(HashTable::with_capacity_mixed(3), &[]),
            ints(HashTable::new(), &[1, 2, 3]),
            ints(HashTable::with_capacity(1000), &[3, 900]),
            ints(HashTable::new(), &[]),
            ints(HashTable::new(), &[i64::MAX]),
            shorter,
            nothing,
        ];
        for t in tables {
            let (packed, next) = (t.is_packed(), t.next_free_element());
            let a = ZArray::from_table(t);
            let Owned::Array(b) = roundtrip(&Value::Array(a.clone())).into_owned() else {
                panic!("not an array")
            };
            let of = |a: &ZArray| {
                a.iter()
                    .map(|(k, v)| format!("{k:?} {v:?}"))
                    .collect::<Vec<_>>()
            };
            assert_eq!(of(&a), of(&b));
            assert_eq!(
                (b.is_packed(), b.next_free_element()),
                (packed, next),
                "{a:?}"
            );
        }
    }

    #[test]
    fn objects_cannot_be_encoded_and_garbage_cannot_be_decoded() {
        let mut w = Writer::new();
        assert!(Value::Int(1).encode(&mut w).is_ok());
        let image = w.finish(&[]);
        let (table, body) = crate::bytecode_cache::unframe(&image).unwrap();
        let truncated = &body[..body.len() - 1];
        let mut r = Reader::new(&table, truncated).expect("table");
        assert!(Value::decode(&mut r).is_err());
        let mut r = Reader::new(&table, &[99]).expect("table");
        assert!(Value::decode(&mut r).is_err());
        let huge_len = 0xffff_ffff_ffff_u64.to_le_bytes();
        assert!(Reader::new(&huge_len, &[]).is_err());
    }
}
