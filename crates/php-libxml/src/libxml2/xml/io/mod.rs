// Derived from libxml2 2.15.3 xmlIO.c and buf.c, through libxml-rs 0.1.0-alpha.60 src/xml/io/mod.rs.
//   libxml2: Copyright (C) 1998-2012 Daniel Veillard.  All Rights Reserved. Copyright (C) The Libxml2 Contributors. Author: Daniel Veillard
//   libxml-rs: Copyright (c) 2026 libxml-rs Contributors
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT AND (MIT OR Apache-2.0)
//! Custom I/O and resource loaders (§59, §85 Phase 4).
//!
//! Input/output callback infrastructure: buffers, file I/O, encoding
//! integration, input/output buffer management, and helper utilities.
//!
//! This module implements the libxml2 I/O subsystem in native Rust.
//! No C dependencies beyond `libc` for file operations.
//!
//! # Upstream contract
//!
//! Mirrors upstream `xmlIO.c` (`SRC-LIBXML2-2.15.0-XMLIO-C`, parity target
//! libxml2 2.15.3 oracle): the xmlInput/xmlOutput callback registries,
//! `xmlParserInputBuffer` / `xmlOutputBuffer` / `xmlBuffer` / `xmlBuf`
//! families, the entity loader slot (`xmlSetExternalEntityLoader` /
//! `xmlLoadExternalEntity`), and the file/fd/memory/IO input constructors.
//!
//! # Conceptual behavior
//!
//! Buffers grow per the `XML_BUFFER_ALLOC_*` scheme (DOUBLEIT=0, EXACT=1,
//! IMMUTABLE=2 — the upstream xmlBufferAllocationScheme enum order).
//! Input/output callback pairs are registered in a global table and matched
//! by URL scheme; output buffers integrate the encoding layer, where
//! `xmlOutputBufferWrite` takes the encoder path below the 256-byte
//! conversion threshold (xmlIO.c).
//!
//! # Ownership & safety invariants
//!
//! An output buffer owns its write/close callbacks and its encoder;
//! `xmlOutputBufferClose` drains and frees them. A buffer handed to a
//! writer (`xmlNewTextWriterMemory`) is borrowed — the writer appends, the
//! caller frees after the writer (OWNERSHIP_ATLAS §5). `xmlBufferDetach`
//! transfers the content pointer to the caller (caller frees with xmlFree).
//! Callback user-data pointers are stored verbatim and never dereferenced
//! (OWNERSHIP_ATLAS §6).
//!
//! # Historical quirks & epochs
//!
//! R-000151: the encoder-dependent byte-count contract (0 bytes below the
//! 256-byte threshold once an encoder is installed) comes from xmlIO.c and
//! is required by WRITER-001. R-000161: the default buffer alloc scheme is
//! EXACT (xmlBufferAllocScheme default 1) per the 2.15.3 oracle defaults
//! dump. R-000162: the NOENT external-entity path must consult
//! `xmlLoadExternalEntity` so registered entity loaders actually fire.
//!
//! # Deliberate oddities
//!
//! The deprecated `xmlBuffer*` family is kept byte-faithful (alloc scheme
//! constants in enum order) instead of being replaced by `xmlBuf*`;
//! the registry stores callbacks as raw fn pointers plus a context that is
//! passed back verbatim, mirroring xmlIO.c registration semantics.
//!
//! # Proving courts
//!
//! Exercised by WRITER-001, ENCODING-001 and CALLBACK-001
//! (`courts/suites/data-abi/*-family-probe.c`), which require byte-identical
//! output against the oracle DSO; the parallel lib test suite (cargo test)
//! covers the alloc schemes and buffer lifecycle.
//!
//! # Tempting simplifications that would break parity
//!
//! Do not make write paths always return raw byte counts: the encoder
//! threshold (R-000151) and the writer return contract depend on the 0-byte
//! behavior. Do not drop the entity-loader consultation (R-000162) and do
//! not unify the three alloc schemes into one growth policy — both are
//! observable through the C ABI.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_ptr_alignment,
    clippy::missing_safety_doc
)]

use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_uint, c_void};
use std::ptr;

pub(crate) mod http;

use libc;

use crate::libxml2::abi::allocator::{xmlFreeImpl, xmlMallocImpl, xmlReallocImpl};
use crate::libxml2::abi::callbacks::{
    xmlOutputCloseCallback, xmlOutputWriteCallback,
};
use crate::libxml2::abi::structs::{
    _xmlBuf, _xmlBuffer, _xmlCharEncodingHandler, _xmlOutputBuffer, _xmlParserInputBuffer,
};
use crate::libxml2::abi::types::{xmlChar, xmlCharEncoding};
use crate::libxml2::xml::encoding;

// ═══════════════════════════════════════════════════════════════════════════════
// Output-buffer BOM state (side table)
// ═══════════════════════════════════════════════════════════════════════════════

/// Output buffers that have already emitted their encoder's byte-order mark.
///
/// UPSTREAM-PARITY (xmlIO.c xmlCharEncOutput / xmlwriter.c
/// xmlTextWriterStartDocument, xmlsave.c xmlSaveToBuffer): after installing an
/// encoder, upstream makes one initialization call into the converter
/// (`xmlCharEncOutput(out, 1)`, or `xmlEncOutputChunk(..., NULL, ...)`), which
/// writes the encoding's BOM for the generic UTF-16/UCS-4 handlers. The crate's
/// flush rebuilds the conversion buffer from scratch on every call, so the BOM
/// cannot simply be left in it; instead the flush writes the BOM once, before
/// the first converted chunk, and records the buffer here. The entry is removed
/// by `output_buffer_close`.
static OUTPUT_BOM_EMITTED: once_cell::sync::Lazy<
    parking_lot::Mutex<std::collections::HashSet<usize>>,
> = once_cell::sync::Lazy::new(|| parking_lot::Mutex::new(std::collections::HashSet::new()));

/// Byte-order mark emitted by an encoder on its initialization call, or empty
/// when the handler writes none.
///
/// UPSTREAM-PARITY (encoding.c): the generic `UTF-16` handler
/// (XML_CHAR_ENCODING_UTF16, `UTF8ToUTF16`) emits `FF FE`; the explicit
/// `UTF-16LE`/`UTF-16BE` handlers deliberately emit none ("UTF16LE encoding has
/// no BOM").
///
/// # Safety
///
/// - `handler` must be NULL or a valid `_xmlCharEncodingHandler` whose `name`
///   is NULL or a valid NUL-terminated string.
unsafe fn encoder_bom(handler: *mut _xmlCharEncodingHandler) -> &'static [u8] {
    if handler.is_null() {
        return &[];
    }
    let name = unsafe { (*handler).name };
    if name.is_null() {
        return &[];
    }
    // SAFETY: `name` is a valid NUL-terminated C string owned by the handler.
    let name = unsafe { CStr::from_ptr(name as *const c_char) }.to_bytes();
    if name.eq_ignore_ascii_case(b"UTF-16") {
        &[0xFF, 0xFE]
    } else {
        &[]
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Constants
// ═══════════════════════════════════════════════════════════════════════════════

/// Default buffer size for new buffers.
pub(crate) const DEFAULT_BUFFER_SIZE: c_uint = 4000;

/// Minimum buffer size.
const MIN_BUFFER_SIZE: c_uint = 256;

/// Buffer allocation scheme: double the size on growth.
const XML_BUFFER_ALLOC_DOUBLEIT: c_int = 0;

/// Buffer allocation scheme: exact size on growth.
const XML_BUFFER_ALLOC_EXACT: c_int = 1;

/// Buffer allocation scheme: immutable (no growth, no free of content).
const XML_BUFFER_ALLOC_IMMUTABLE: c_int = 2;

// ═══════════════════════════════════════════════════════════════════════════════
// 1. xmlBuffer operations (deprecated)
// ═══════════════════════════════════════════════════════════════════════════════

/// Create a new xmlBuffer with the given initial size.
///
/// If `size` <= 0, a default buffer size is used.
/// The buffer content is initialized to an empty null-terminated string.
///
/// Returns a pointer to the new buffer, or NULL on allocation failure.
///
/// # Safety
///
/// - The function takes no caller-provided pointers; it allocates and
///   initializes a new `_xmlBuffer`, checking every allocation for NULL
///   before use. The caller owns the returned buffer and must release it
///   with `buf_free`.
/// Initialise a `_xmlBuffer` allocation field-by-field after zeroing the whole
/// allocation.
///
/// The allocation is sized for a `_xmlBuf` and fully zeroed first. `_xmlBuf` is
/// a strict superset of `_xmlBuffer`: both begin with
/// `{content, use_, size, alloc}`, but where `_xmlBuffer` has padding and then
/// `contentIO`, `_xmlBuf` has `error`/`buffer`/`io`. Buffer-based consumers
/// (notably lxml's `_tostring`) cast `xmlOutputBuffer.buffer` to `xmlBufPtr` and
/// call `xmlBufUse`, which returns 0 when `->error != 0`. A whole-struct
/// `ptr::write` leaves the `error` byte-range undefined padding, so `xmlBufUse`
/// could report 0 nondeterministically and the serialization came back empty.
///
/// # Safety
///
/// - `buf` must point to at least `max(size_of::<_xmlBuffer>(),
///   size_of::<_xmlBuf>())` writable bytes.
unsafe fn init_buffer(
    buf: *mut _xmlBuffer,
    content: *mut xmlChar,
    use_: c_uint,
    size: c_uint,
    alloc: c_int,
    content_io: *mut xmlChar,
) {
    let sz = size_of::<_xmlBuffer>().max(size_of::<_xmlBuf>());
    unsafe { ptr::write_bytes(buf as *mut u8, 0, sz) };
    unsafe {
        (*buf).content = content;
        (*buf).use_ = use_;
        (*buf).size = size;
        (*buf).alloc = alloc;
        (*buf).contentIO = content_io;
    }
}

pub(crate) fn buf_create(size: c_int) -> *mut _xmlBuffer {
    let buf_size = if size <= 0 {
        DEFAULT_BUFFER_SIZE
    } else {
        size as c_uint
    };
    buf_create_sized(buf_size as usize)
}

/// Create an `xmlBuffer` whose capacity is given as a `usize`.
///
/// The public `xmlBufferCreateSize` entry point takes an unsigned capacity, so
/// this is the constructor the input layer uses when it materializes an input
/// file larger than `INT_MAX` bytes (the oracle streams such files through a
/// `size_t`-sized `xmlBuf`; the candidate's materializing input path must not
/// truncate the length to `c_int`).
///
/// # Safety
///
/// The returned buffer is heap-owned and must be released with [`buf_free`].
pub(crate) fn buf_create_sized(size: usize) -> *mut _xmlBuffer {
    let buf_size = if size == 0 {
        DEFAULT_BUFFER_SIZE
    } else {
        size.min(u32::MAX as usize) as c_uint
    };

    // Ensure minimum size
    let buf_size = buf_size.max(MIN_BUFFER_SIZE);

    let sz = size_of::<_xmlBuffer>().max(size_of::<_xmlBuf>());
    let buf = unsafe { xmlMallocImpl(sz) as *mut _xmlBuffer };
    if buf.is_null() {
        return ptr::null_mut();
    }

    let content = unsafe { xmlMallocImpl(buf_size as usize) as *mut xmlChar };
    if content.is_null() {
        unsafe { xmlFreeImpl(buf as *mut c_void) };
        return ptr::null_mut();
    }

    // Initialize: null-terminate the empty buffer
    unsafe {
        ptr::write(content, 0);
        init_buffer(
            buf,
            content,
            0,
            buf_size,
            XML_BUFFER_ALLOC_DOUBLEIT,
            content,
        );
    }

    buf
}


/// Free an xmlBuffer.
///
/// If the buffer's allocation scheme is not IMMUTABLE, the content is freed.
/// The contentIO pointer (if non-NULL and different from content) is also freed.
///
/// # Safety
///
/// - `buf` must be NULL or a pointer returned by `buf_create` or
///   `buf_create_static`; the function frees the content buffer (unless the
///   allocation scheme is IMMUTABLE) and the struct itself, leaving `buf`
///   dangling. The caller must not free the content again.
pub(crate) fn buf_free(buf: *mut _xmlBuffer) {
    if buf.is_null() {
        return;
    }

    unsafe {
        let alloc = (*buf).alloc;
        let content = (*buf).content;
        let content_io = (*buf).contentIO;

        if alloc != XML_BUFFER_ALLOC_IMMUTABLE {
            // contentIO is the original allocation base (set in I/O mode).
            // content may have been advanced during reads.
            // Free the base pointer, not the possibly-advanced content.
            let base = if !content_io.is_null() {
                content_io
            } else {
                content
            };
            if !base.is_null() {
                xmlFreeImpl(base as *mut c_void);
            }
        }

        xmlFreeImpl(buf as *mut c_void);
    }
}

/// Empty an xmlBuffer (reset `use_` to 0).
///
/// The content is kept allocated but the first byte is set to null terminator.
///
/// # Safety
///
/// - `buf` must be NULL or a valid `_xmlBuffer` whose `content` field is
///   NULL or a writable buffer of at least one byte; the first byte is
///   overwritten with a NUL terminator.
pub(crate) fn buf_empty(buf: *mut _xmlBuffer) {
    if buf.is_null() {
        return;
    }

    unsafe {
        (*buf).use_ = 0;
        if !(*buf).content.is_null() {
            ptr::write((*buf).content, 0);
        }
    }
}

/// Get the content of an xmlBuffer.
///
/// # Safety
///
/// - `buf` must be NULL or a valid `_xmlBuffer`; the returned pointer
///   aliases the `content` field of `buf` and stays valid until the buffer
///   is modified or freed.
pub(crate) fn buf_content(buf: *mut _xmlBuffer) -> *mut xmlChar {
    if buf.is_null() {
        return ptr::null_mut();
    }
    unsafe { (*buf).content }
}

/// Get the used length of an xmlBuffer.
///
/// # Safety
///
/// - `buf` must be NULL or a valid `_xmlBuffer`; only the `use_` field is
///   read.
pub(crate) fn buf_length(buf: *mut _xmlBuffer) -> c_int {
    if buf.is_null() {
        return -1;
    }
    unsafe { (*buf).use_ as c_int }
}

/// Write `len` bytes from `str` to an xmlBuffer.
///
/// Grows the buffer if needed. Always maintains null termination.
/// Returns 0 on success, -1 on error (upstream buf.c `xmlBufferAdd`).
///
/// # UPSTREAM-PARITY (buf.c 2.15)
///
/// - NULL `buf` or NULL `str` returns -1;
/// - `alloc == XML_BUFFER_ALLOC_IMMUTABLE` returns -1;
/// - `len < 0` is treated as `xmlStrlen(str)` (the API has no separate
///   length-overload — hostile callers pass -1 and upstream scans);
/// - `len == 0` returns 0 without copying;
/// - the resize must stay below the allocator's 0x80000000-byte block
///   limit (`needSize > 0x80000000` fails like `xmlBufferResize`);
/// - success returns 0 (not the byte count).
///
/// # Safety
///
/// - `buf` must be NULL or a valid writable `_xmlBuffer` that is not
///   IMMUTABLE; `str` must be NULL or point to at least `len` readable
///   bytes; `len` must be positive. The buffer may be reallocated and its
///   `content` pointer replaced, so borrowed pointers into the old content
///   become invalid.
pub(crate) fn buf_add(buf: *mut _xmlBuffer, str: *const xmlChar, len: c_int) -> c_int {
    if str.is_null() {
        return -1;
    }
    let mut len = len;
    if len < 0 {
        // UPSTREAM-PARITY: negative len means strlen(str).
        let mut i: usize = 0;
        unsafe {
            while *str.add(i) != 0 {
                i += 1;
            }
        }
        len = i as c_int;
    }
    if len == 0 {
        return 0;
    }
    buf_add_limited(buf, str, len as usize, PUBLIC_BUFFER_MAX)
}

/// Append `len` bytes to an `xmlBuffer` without the public `xmlBufferAdd`
/// 2 GiB guard.
///
/// Upstream's parser input path never materializes the raw input into an
/// `xmlBuffer`: `xmlParserInputBuffer` streams through an `xmlBuf` (a
/// `size_t`-sized container), which is why the oracle parses multi-gigabyte
/// files. The candidate's `xmlNewInputFromFile` path does materialize, so the
/// public-ABI guard must not apply to it — the input constructor keeps the
/// true length instead (bounded by the 32-bit `use_`/`size` fields of
/// `_xmlBuffer`, i.e. `u32::MAX`).
///
/// # Safety
///
/// - `buf` must be NULL or a valid writable `_xmlBuffer`; `str` must be NULL
///   or point to at least `len` readable bytes.
pub(crate) fn buf_add_sz(buf: *mut _xmlBuffer, str: *const xmlChar, len: usize) -> c_int {
    if str.is_null() {
        return -1;
    }
    if len == 0 {
        return 0;
    }
    buf_add_limited(buf, str, len, u32::MAX as usize)
}

/// Shared append core. `limit` is the largest permitted `use_ + len + 1`.
fn buf_add_limited(buf: *mut _xmlBuffer, str: *const xmlChar, len: usize, limit: usize) -> c_int {
    if buf.is_null() || str.is_null() || len == 0 {
        return -1;
    }

    let b = unsafe { &mut *buf };

    // IMMUTABLE buffers cannot be written to
    if b.alloc == XML_BUFFER_ALLOC_IMMUTABLE {
        return -1;
    }

    // Ensure capacity: need use_ + len + 1 (for null terminator). The
    // upstream allocator rejects allocations beyond 0x80000000 bytes, so
    // hostile lengths must fail fast before any copy (HOSTILE-ABI C-series).
    let needed = (b.use_ as usize).saturating_add(len).saturating_add(1);
    if needed > limit {
        return -1;
    }
    if needed > b.size as usize {
        // Grow buffer
        let new_size = if b.alloc == XML_BUFFER_ALLOC_EXACT {
            needed
        } else {
            // DOUBLEIT or default: double until big enough
            let mut doubled = (b.size as usize)
                .saturating_mul(2)
                .max(MIN_BUFFER_SIZE as usize);
            while doubled < needed {
                doubled = doubled.saturating_mul(2);
            }
            doubled
        };

        let new_content =
            unsafe { xmlReallocImpl(b.content as *mut c_void, new_size) as *mut xmlChar };
        if new_content.is_null() {
            return -1;
        }
        b.content = new_content;
        b.contentIO = new_content; // Track reallocated base
                                   // `_xmlBuffer.size` is 32-bit; a doubling past `u32::MAX` must clamp
                                   // (never wrap) so the capacity check stays sound.
        b.size = new_size.min(u32::MAX as usize) as c_uint;
        if (b.size as usize) < needed {
            return -1;
        }
    }

    // Copy data
    unsafe {
        ptr::copy_nonoverlapping(str, b.content.add(b.use_ as usize), len);
    }
    b.use_ = b.use_.saturating_add(len as c_uint);

    // Null-terminate
    unsafe {
        ptr::write(b.content.add(b.use_ as usize), 0);
    }

    0
}

/// The public `xmlBufferAdd` size guard (upstream rejects allocations beyond
/// 0x80000000 bytes — HOSTILE-ABI C-series).
const PUBLIC_BUFFER_MAX: usize = 0x8000_0000;

/// Cat a null-terminated string to an xmlBuffer.
///
/// # Safety
///
/// - `buf` must be NULL or a valid writable `_xmlBuffer`; `str` must be
///   NULL or a valid null-terminated string whose length is scanned before
///   being appended.
pub(crate) fn buf_cat(buf: *mut _xmlBuffer, str: *const xmlChar) -> c_int {
    if buf.is_null() || str.is_null() {
        return -1;
    }

    // Calculate length of the null-terminated string
    let len = unsafe {
        let mut i: c_uint = 0;
        while *str.add(i as usize) != 0 {
            i += 1;
        }
        i
    };

    buf_add(buf, str, len as c_int)
}

/// Write a single character to an xmlBuffer.
pub(crate) fn buf_ccat(buf: *mut _xmlBuffer, c: xmlChar) -> c_int {
    buf_add(buf, &c as *const xmlChar, 1)
}




// ═══════════════════════════════════════════════════════════════════════════════
// 2. xmlBuf operations (modern replacement)
// ═══════════════════════════════════════════════════════════════════════════════









// ═══════════════════════════════════════════════════════════════════════════════
// 3. Input buffer operations
// ═══════════════════════════════════════════════════════════════════════════════

/// Convert a `c_int` encoding value to an `xmlCharEncoding` enum.
const fn encoding_from_int(enc: c_int) -> xmlCharEncoding {
    match enc {
        -1 => xmlCharEncoding::XML_CHAR_ENCODING_ERROR,
        0 => xmlCharEncoding::XML_CHAR_ENCODING_NONE,
        1 => xmlCharEncoding::XML_CHAR_ENCODING_UTF8,
        2 => xmlCharEncoding::XML_CHAR_ENCODING_UTF16LE,
        3 => xmlCharEncoding::XML_CHAR_ENCODING_UTF16BE,
        4 => xmlCharEncoding::XML_CHAR_ENCODING_UCS4LE,
        5 => xmlCharEncoding::XML_CHAR_ENCODING_UCS4BE,
        6 => xmlCharEncoding::XML_CHAR_ENCODING_EBCDIC,
        7 => xmlCharEncoding::XML_CHAR_ENCODING_UCS4_2143,
        8 => xmlCharEncoding::XML_CHAR_ENCODING_UCS4_3412,
        9 => xmlCharEncoding::XML_CHAR_ENCODING_UCS2,
        10 => xmlCharEncoding::XML_CHAR_ENCODING_8859_1,
        11 => xmlCharEncoding::XML_CHAR_ENCODING_8859_2,
        12 => xmlCharEncoding::XML_CHAR_ENCODING_8859_3,
        13 => xmlCharEncoding::XML_CHAR_ENCODING_8859_4,
        14 => xmlCharEncoding::XML_CHAR_ENCODING_8859_5,
        15 => xmlCharEncoding::XML_CHAR_ENCODING_8859_6,
        16 => xmlCharEncoding::XML_CHAR_ENCODING_8859_7,
        17 => xmlCharEncoding::XML_CHAR_ENCODING_8859_8,
        18 => xmlCharEncoding::XML_CHAR_ENCODING_8859_9,
        19 => xmlCharEncoding::XML_CHAR_ENCODING_2022_JP,
        20 => xmlCharEncoding::XML_CHAR_ENCODING_SHIFT_JIS,
        21 => xmlCharEncoding::XML_CHAR_ENCODING_EUC_JP,
        22 => xmlCharEncoding::XML_CHAR_ENCODING_ASCII,
        _ => xmlCharEncoding::XML_CHAR_ENCODING_ERROR,
    }
}

/// Find an encoding handler for the given encoding integer.
///
/// Returns a pointer to the handler, or NULL if not found or if the
/// encoding is NONE or UTF-8 (which don't need conversion).
fn find_handler_for_encoding(enc: c_int) -> *mut _xmlCharEncodingHandler {
    let enc_enum = encoding_from_int(enc);
    if enc_enum == xmlCharEncoding::XML_CHAR_ENCODING_NONE
        || enc_enum == xmlCharEncoding::XML_CHAR_ENCODING_UTF8
        || enc_enum == xmlCharEncoding::XML_CHAR_ENCODING_ERROR
    {
        return ptr::null_mut();
    }

    // Get the encoding name and create a null-terminated version for lookup
    if let Some(name) = encoding::encoding_name(enc_enum) {
        // Create a null-terminated copy on the stack if small, or heap
        let mut name_nul = name.to_vec();
        name_nul.push(0);
        let handler = encoding::find_encoding_handler(name_nul.as_ptr() as *const xmlChar);
        if !handler.is_null() {
            return handler;
        }
    }

    ptr::null_mut()
}

/// Internal helper: create an _xmlParserInputBuffer struct.
///
/// Allocates the struct and initializes all fields to zero/NULL.
/// The caller is responsible for setting the specific fields.
///
/// # Safety
///
/// - The function takes no caller-provided pointers; it allocates and
///   zero-initializes an `_xmlParserInputBuffer`, checking the allocation
///   for NULL. The caller owns the result and must release it with
///   `input_buffer_free` after populating it.
fn allocate_input_buffer() -> *mut _xmlParserInputBuffer {
    let buf =
        unsafe { xmlMallocImpl(size_of::<_xmlParserInputBuffer>()) as *mut _xmlParserInputBuffer };
    if buf.is_null() {
        return ptr::null_mut();
    }

    unsafe {
        ptr::write(
            buf,
            _xmlParserInputBuffer {
                context: ptr::null_mut(),
                readcallback: None,
                closecallback: None,
                encoder: ptr::null_mut(),
                buffer: ptr::null_mut(),
                raw: ptr::null_mut(),
                compressed: 0,
                error: 0,
                rawconsumed: 0,
            },
        );
    }

    buf
}

/// Create an input buffer from memory.
///
/// The data is copied into the input buffer's internal storage.
/// If `enc` specifies a non-UTF-8 encoding, the data is converted to UTF-8.
///
/// # Safety
///
/// - `buffer` must be NULL or point to `size` readable bytes (non-NULL and
///   `size` positive are required); the data is copied into an internal
///   buffer, so `buffer` need not outlive the call. On failure all partial
///   allocations are freed before returning NULL.
pub(crate) fn input_buffer_create_mem(
    buffer: *const c_char,
    size: c_int,
    enc: c_int,
) -> *mut _xmlParserInputBuffer {
    if buffer.is_null() || size <= 0 {
        return ptr::null_mut();
    }
    input_buffer_create_mem_sz(buffer, size as usize, enc)
}

/// `input_buffer_create_mem` with the length as a `usize`.
///
/// `xmlParserInputBufferCreateMem`/`...Static` take a `c_int` length, but the
/// input layer also materializes whole FILES, which may exceed `INT_MAX`. The
/// oracle streams those through `xmlBuf`; the candidate's materializing path
/// keeps the exact length here instead of truncating it (which turned a
/// 2.3 GiB file into a negative `c_int`, a NULL buffer and a spurious
/// "failed to load" warning).
///
/// # Safety
///
/// - `buffer` must point to at least `size` readable bytes, or be NULL.
pub(crate) fn input_buffer_create_mem_sz(
    buffer: *const c_char,
    size: usize,
    enc: c_int,
) -> *mut _xmlParserInputBuffer {
    if buffer.is_null() || size == 0 || size > u32::MAX as usize {
        return ptr::null_mut();
    }

    let buf = allocate_input_buffer();
    if buf.is_null() {
        return ptr::null_mut();
    }

    // Create the raw buffer containing the input data. The capacity is
    // `size + 1` so the append below never has to grow (the NUL terminator
    // needs one byte past the content) — growing a 2 GiB buffer would double
    // it to 4 GiB for a single byte.
    let raw_buf = buf_create_sized(size.saturating_add(1));
    if raw_buf.is_null() {
        unsafe { xmlFreeImpl(buf as *mut c_void) };
        return ptr::null_mut();
    }

    // Copy data into the raw buffer
    buf_add_sz(raw_buf, buffer as *const xmlChar, size);

    // Check if encoding conversion is needed
    let handler = find_handler_for_encoding(enc);
    if !handler.is_null() {
        // Encoding conversion needed
        // Create the output (UTF-8) buffer
        let out_buf = buf_create_sized(size.saturating_mul(3).max(MIN_BUFFER_SIZE as usize));
        if out_buf.is_null() {
            buf_free(raw_buf);
            unsafe { xmlFreeImpl(buf as *mut c_void) };
            return ptr::null_mut();
        }

        // Convert raw data to UTF-8
        let written = encoding::char_enc_in(handler, out_buf, raw_buf);
        if written < 0 {
            buf_free(raw_buf);
            buf_free(out_buf);
            unsafe { xmlFreeImpl(buf as *mut c_void) };
            return ptr::null_mut();
        }

        unsafe {
            (*buf).encoder = handler as *mut c_void;
            (*buf).buffer = out_buf as *mut c_void;
            (*buf).raw = raw_buf as *mut c_void;
        }
    } else {
        // No encoding conversion needed — data is (or will be treated as) UTF-8
        unsafe {
            (*buf).buffer = raw_buf as *mut c_void;
            (*buf).raw = raw_buf as *mut c_void;
        }
    }

    buf
}

/// Create an input buffer with EMPTY (zero-length) content.
///
/// A zero-length loader result is a VALID input upstream — the parse then
/// reports "Document is empty" (php://memory and 0-byte files reach this
/// path through the php streams loader / external-entity-loader chains).
/// `input_buffer_create_mem` refuses `size <= 0`, so the resource-loading
/// code builds empty inputs through this constructor instead.
pub(crate) fn input_buffer_create_empty() -> *mut _xmlParserInputBuffer {
    let buf = allocate_input_buffer();
    if buf.is_null() {
        return ptr::null_mut();
    }
    let raw = buf_create(1);
    if raw.is_null() {
        unsafe { xmlFreeImpl(buf as *mut c_void) };
        return ptr::null_mut();
    }
    unsafe {
        (*buf).buffer = raw as *mut c_void;
        (*buf).raw = raw as *mut c_void;
    }
    buf
}

// ── File I/O callbacks ──────────────────────────────────────────────────────

/// True for a cleartext `http://` URL (scheme is case-insensitive).
pub(crate) fn is_http_url(url: &str) -> bool {
    url.len() >= 7 && url.as_bytes()[..7].eq_ignore_ascii_case(b"http://")
}



/// Create an input buffer from a file.
///
/// Opens the file, reads its contents into memory, and creates a memory-based
/// input buffer. The file is closed after reading.
///
/// # Safety
///
/// - `filename` must be NULL or a valid null-terminated C string naming a
///   readable file; the file is opened, read, and closed within the call,
///   and the data is copied into the returned buffer.
pub(crate) fn input_buffer_create_file(
    filename: *const c_char,
    enc: c_int,
) -> *mut _xmlParserInputBuffer {
    if filename.is_null() {
        return ptr::null_mut();
    }
    // Get filename as a Rust string
    let filename_str = unsafe {
        match CStr::from_ptr(filename).to_str() {
            Ok(s) => s,
            Err(_) => return ptr::null_mut(),
        }
    };

    // UPSTREAM-PARITY (xmlIO.c xmlParserInputBufferCreateFilename -> the
    // default input-callback table's xmlIOHTTPMatch/xmlIOHTTPOpen): a
    // cleartext `http://` URL is fetched over the network and buffered in
    // memory. Without this the URL fell through to `open(2)` and failed
    // with ENOENT.
    if is_http_url(filename_str) {
        return match http::fetch(filename_str) {
            Ok(data) if data.is_empty() => input_buffer_create_empty(),
            Ok(data) => {
                input_buffer_create_mem(data.as_ptr() as *const c_char, data.len() as c_int, enc)
            }
            Err(_) => ptr::null_mut(),
        };
    }

    // UPSTREAM-PARITY (xmlIO.c xmlFdOpen -> xmlConvertUriToPath): a `file:` URI
    // is converted to a local path (percent-unescaped) before opening. lxml's
    // `resolve_filename` document loader hands us `file:///…` URLs, which a
    // bare `open()` cannot reach.
    let path_bytes = crate::libxml2::xml::uri::convert_uri_to_path(filename_str.as_bytes())
        .unwrap_or_else(|| filename_str.as_bytes().to_vec());
    let path_c = match std::ffi::CString::new(path_bytes) {
        Ok(c) => c,
        Err(_) => return ptr::null_mut(),
    };

    // Open the file
    let fd = unsafe { libc::open(path_c.as_ptr(), libc::O_RDONLY) };

    if fd < 0 {
        return ptr::null_mut();
    }

    // Stat the file to get its size
    let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };
    let stat_ret = unsafe { libc::stat(path_c.as_ptr(), &mut stat_buf) };

    let file_size = if stat_ret == 0 {
        stat_buf.st_size as usize
    } else {
        // Fall back to reading in chunks
        0
    };

    // Read the file contents.
    //
    // Upstream streams the file through the parser (never materializing it),
    // which is what lets the oracle parse multi-gigabyte inputs. The candidate
    // materializes, so the read must be exact and must not truncate the length
    // to `c_int`: a 1 MiB chunk loop with a pre-sized `Vec` avoids both the
    // `read(fd, _, 0)` early-EOF bug of the previous revision (which doubled
    // the buffer but left the read length behind) and the needless growth when
    // the file is exactly the stat() size.
    const CHUNK: usize = 1 << 20;
    let mut data: Vec<u8> = Vec::with_capacity(file_size);
    let mut chunk = [0u8; CHUNK];

    loop {
        let ret = unsafe { libc::read(fd, chunk.as_mut_ptr() as *mut c_void, CHUNK) };

        if ret < 0 {
            // Error
            unsafe { libc::close(fd) };
            return ptr::null_mut();
        }

        if ret == 0 {
            // EOF
            break;
        }

        data.extend_from_slice(&chunk[..ret as usize]);

        // The materializing path stores the input in an `_xmlBuffer`, whose
        // `use_`/`size` fields are 32-bit. Refuse anything larger instead of
        // wrapping (upstream's `size_t`-sized `xmlBuf` has no such ceiling).
        if data.len() > u32::MAX as usize {
            unsafe { libc::close(fd) };
            return ptr::null_mut();
        }
    }

    unsafe { libc::close(fd) };

    if data.is_empty() {
        // UPSTREAM-PARITY (xmlIO.c xmlFileOpen): an empty file opens; the
        // parser then reports the empty document.
        return input_buffer_create_empty();
    }

    // Create a memory-based input buffer from the data. The length is passed
    // as a `usize` — a materialized file can exceed `INT_MAX` (osm-007 is
    // 2.3 GiB), and truncating it to `c_int` produced a NULL buffer.
    input_buffer_create_mem_sz(data.as_ptr() as *const c_char, data.len(), enc)
}



/// Free an input buffer.
///
/// Calls the close callback if one is set, frees all internal buffers,
/// then frees the input buffer struct itself.
///
/// # Safety
///
/// - `buf` must be NULL or a pointer returned by one of the
///   `input_buffer_create_*` functions; the close callback (if any) is
///   invoked with the stored context, the internal buffers are freed, and
///   the struct is freed, leaving `buf` dangling.
pub(crate) fn input_buffer_free(buf: *mut _xmlParserInputBuffer) {
    if buf.is_null() {
        return;
    }

    unsafe {
        // Call the close callback if one is set
        if let Some(close_cb) = (*buf).closecallback {
            close_cb((*buf).context);
        }

        // Free the raw buffer
        if !(*buf).raw.is_null() {
            buf_free((*buf).raw as *mut _xmlBuffer);
        }

        // Free the (converted) buffer if different from raw
        if !(*buf).buffer.is_null() && (*buf).buffer != (*buf).raw {
            buf_free((*buf).buffer as *mut _xmlBuffer);
        }

        // Note: the encoder is owned by the encoding module, not by us.
        // We do NOT free it here.

        xmlFreeImpl(buf as *mut c_void);
    }
}



/// Update input buffer encoding.
///
/// Sets the encoder for an input buffer. The handler must already be
/// properly initialized.
///
/// # Safety
///
/// - `buf` must be NULL or a valid `_xmlParserInputBuffer`; `handler` may
///   be NULL or a valid initialized `_xmlCharEncodingHandler` that outlives
///   the buffer (it is stored, not owned).
pub(crate) fn input_buffer_set_encoder(
    buf: *mut _xmlParserInputBuffer,
    handler: *mut _xmlCharEncodingHandler,
) {
    if buf.is_null() {
        return;
    }

    unsafe {
        (*buf).encoder = handler as *mut c_void;
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// 4. Output buffer operations
// ═══════════════════════════════════════════════════════════════════════════════

/// Write callback for file descriptor-based output.
unsafe extern "C" fn file_write_callback(
    context: *mut c_void,
    buffer: *const c_char,
    len: c_int,
) -> c_int {
    if context.is_null() || len < 0 || (len > 0 && buffer.is_null()) {
        return -1;
    }
    // UPSTREAM-PARITY (xmlIO.c xmlFileWrite): a zero-length write is a
    // success (returns 0). xmlOutputBufferFlush invokes the callback
    // unconditionally, including with an empty buffer at close time, so
    // treating len == 0 as an error made xmlOutputBufferClose return -1 for
    // any output large enough to have been flushed during writing
    // (lxml's test_write_file_url: SerialisationError -1).
    if len == 0 {
        return 0;
    }

    let fd = context as c_int;
    let ret = libc::write(fd, buffer as *const c_void, len as usize);
    if ret < 0 {
        return -1;
    }
    ret as c_int
}

/// Close callback for file descriptor-based output.
unsafe extern "C" fn file_close_output_callback(context: *mut c_void) -> c_int {
    if context.is_null() {
        return -1;
    }

    let fd = context as c_int;
    libc::close(fd)
}

/// Write callback for buffer-based output (writes into an xmlBuffer).
unsafe extern "C" fn buffer_write_callback(
    context: *mut c_void,
    buffer: *const c_char,
    len: c_int,
) -> c_int {
    // UPSTREAM-PARITY (xmlIO.c xmlBufferWrite): the callback reports the
    // byte count written on success (NOT xmlBufferAdd's 0), and surfaces
    // xmlBufferAdd errors as -XML_ERR_NO_MEMORY. The oracle's
    // xmlOutputBufferFlush therefore returns len for buffer-based output.
    let ret = buf_add(context as *mut _xmlBuffer, buffer as *const xmlChar, len);
    if ret != 0 {
        return -crate::libxml2::abi::types::XML_ERR_NO_MEMORY;
    }
    len
}

/// Internal helper: create an _xmlOutputBuffer struct.
///
/// Allocates the struct and initializes all fields to zero/NULL.
///
/// # Safety
///
/// - The function takes no caller-provided pointers; it allocates and
///   zero-initializes an `_xmlOutputBuffer`, checking the allocation for
///   NULL. The caller owns the result and must release it with
///   `output_buffer_close` after populating it.
fn allocate_output_buffer() -> *mut _xmlOutputBuffer {
    let buf = unsafe { xmlMallocImpl(size_of::<_xmlOutputBuffer>()) as *mut _xmlOutputBuffer };
    if buf.is_null() {
        return ptr::null_mut();
    }

    unsafe {
        ptr::write(
            buf,
            _xmlOutputBuffer {
                context: ptr::null_mut(),
                writecallback: None,
                closecallback: None,
                encoder: ptr::null_mut(),
                buffer: ptr::null_mut(),
                conv: ptr::null_mut(),
                written: 0,
                error: 0,
            },
        );
    }

    buf
}

/// Create an output buffer for a filename, honoring a registered default
/// create-filename callback (upstream `xmlOutputBufferCreateFilename`).
///
/// # UPSTREAM-PARITY
///
/// xmlIO.c 2.15:
///
/// ```c
/// xmlOutputBufferPtr
/// xmlOutputBufferCreateFilename(const char *URI,
///                               xmlCharEncodingHandler *encoder,
///                               int compression) {
///     if ((xmlOutputBufferCreateFilenameValue)) {
///         return xmlOutputBufferCreateFilenameValue(URI, encoder, compression);
///     }
///     return __xmlOutputBufferCreateFilename(URI, encoder, compression);
/// }
/// ```
///
/// The callback installed by `xmlOutputBufferCreateFilenameDefault` (per
/// thread) is consulted first and its result returned verbatim — no fallback
/// when it fails. PHP installs `php_libxml_output_buffer_create_filename` at
/// request init, so EVERY filename open (writer `openUri`, dom save-to-file,
/// `htmlSaveFileFormat`, …) is routed through the PHP streams layer, which
/// opens a `PHP_STREAM_FLAG_NO_FCLOSE` php stream (SP-14.3.6 W6: bug71536's
/// `php://memory` and bug79029's manual-`fclose` warnings both hinge on this).
///
/// # Safety
///
/// - `URI` must be NULL or a valid null-terminated C string; `encoder` may
///   be NULL or a valid handler that outlives the buffer. A registered
///   callback receives the same three arguments upstream would pass it.
pub(crate) fn output_buffer_create_filename_routed(
    URI: *const c_char,
    encoder: crate::libxml2::abi::structs::xmlCharEncodingHandlerPtr,
    compression: c_int,
) -> *mut _xmlOutputBuffer {
    // Slot read through the R-000177 cross-DSO bridge: the whole-archive
    // facade copies must observe the output-loader php registers via the
    // core DSO's exported xmlOutputBufferCreateFilenameDefault (upstream:
    // one core DSO, registration visible to every output open).
    if let Some(func) =
        crate::libxml2::xml::globals::get_output_buffer_create_filename_value_cross_dso()
    {
        // SAFETY: URI/encoder carry the same validity contract as the export
        // `xmlOutputBufferCreateFilename`; the callback is the consumer's own
        // registered function (upstream calls it with these exact arguments).
        return unsafe { func(URI, encoder, compression) };
    }
    output_buffer_create_filename(URI, encoder, compression)
}

/// Create an output buffer for a filename.
///
/// Opens the file for writing and sets up write/close callbacks.
/// If `compression` is nonzero, future versions may support compression.
///
/// # Safety
///
/// - `URI` must be NULL or a valid null-terminated C string naming a
///   writable file path; the file is created or truncated within the call.
///   `encoder` may be NULL or a valid handler that outlives the buffer.
pub(crate) fn output_buffer_create_filename(
    URI: *const c_char,
    encoder: *mut _xmlCharEncodingHandler,
    _compression: c_int,
) -> *mut _xmlOutputBuffer {
    if URI.is_null() {
        return ptr::null_mut();
    }

    let path_str = unsafe {
        match CStr::from_ptr(URI).to_str() {
            Ok(s) => s,
            Err(_) => return ptr::null_mut(),
        }
    };

    // UPSTREAM-PARITY (xmlIO.c xmlOutputBufferCreateFilename): the name is a
    // URL. A `file://` scheme (and any authority such as `localhost`) is
    // stripped and the remaining path is percent-decoded once. lxml depends on
    // both halves: it escapes `%` to `%25` in a plain filename before calling,
    // and passes `file://` URLs unescaped (test_write_filename_special_percent,
    // test_write_file_url).
    let decoded_storage;
    let path_str: &str = {
        let rest = if path_str.len() >= 7 && path_str[..7].eq_ignore_ascii_case("file://") {
            let after = &path_str[7..];
            match after.find('/') {
                Some(p) => &after[p..],
                None => after,
            }
        } else {
            path_str
        };
        decoded_storage = url_unescape_path(rest);
        decoded_storage.as_str()
    };

    let path_c = std::ffi::CString::new(path_str).unwrap_or_default();

    // Upstream xmlOutputDefaultOpen (xmlIO.c): filename "-" means stdout
    // (dup(STDOUT_FILENO)); tree2.c and other upstream consumers dump to
    // stdout through xmlSaveFormatFileEnc("-", ...) (Phase-12
    // EXTERNAL-CONSUMERS court).
    if path_str == "-" {
        let fd = unsafe { libc::dup(libc::STDOUT_FILENO) };
        if fd < 0 {
            return ptr::null_mut();
        }
        let obuf = allocate_output_buffer();
        if obuf.is_null() {
            unsafe { libc::close(fd) };
            return ptr::null_mut();
        }
        let buf = buf_create(DEFAULT_BUFFER_SIZE as c_int);
        if buf.is_null() {
            unsafe {
                libc::close(fd);
                xmlFreeImpl(obuf as *mut c_void);
            }
            return ptr::null_mut();
        }
        let conv_buf = buf_create(DEFAULT_BUFFER_SIZE as c_int);
        if conv_buf.is_null() {
            unsafe {
                libc::close(fd);
                buf_free(buf);
                xmlFreeImpl(obuf as *mut c_void);
            }
            return ptr::null_mut();
        }
        unsafe {
            (*obuf).context = fd as *mut c_void;
            (*obuf).writecallback = Some(file_write_callback as xmlOutputWriteCallback);
            (*obuf).closecallback = Some(file_close_output_callback as xmlOutputCloseCallback);
            (*obuf).encoder = encoder as *mut c_void;
            (*obuf).buffer = buf as *mut c_void;
            (*obuf).conv = conv_buf as *mut c_void;
            (*obuf).written = 0;
            (*obuf).error = 0;
        }
        return obuf;
    }

    // Open file for writing (create/truncate)
    let fd = unsafe {
        libc::open(
            path_c.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
            0o644,
        )
    };

    if fd < 0 {
        return ptr::null_mut();
    }

    let obuf = allocate_output_buffer();
    if obuf.is_null() {
        unsafe { libc::close(fd) };
        return ptr::null_mut();
    }

    let buf = buf_create(DEFAULT_BUFFER_SIZE as c_int);
    if buf.is_null() {
        unsafe {
            libc::close(fd);
            xmlFreeImpl(obuf as *mut c_void);
        }
        return ptr::null_mut();
    }

    let conv_buf = buf_create(DEFAULT_BUFFER_SIZE as c_int);
    if conv_buf.is_null() {
        unsafe {
            libc::close(fd);
            buf_free(buf);
            xmlFreeImpl(obuf as *mut c_void);
        }
        return ptr::null_mut();
    }

    unsafe {
        (*obuf).context = fd as *mut c_void;
        (*obuf).writecallback = Some(file_write_callback as xmlOutputWriteCallback);
        (*obuf).closecallback = Some(file_close_output_callback as xmlOutputCloseCallback);
        (*obuf).encoder = encoder as *mut c_void;
        (*obuf).buffer = buf as *mut c_void;
        (*obuf).conv = conv_buf as *mut c_void;
        (*obuf).written = 0;
        (*obuf).error = 0;
    }

    obuf
}

/// Percent-decode a URL-escaped path (upstream `xmlURIUnescapeString`).
///
/// `%XX` sequences with valid hex digits are decoded; a `%` that does not
/// introduce a valid escape is passed through unchanged.
fn url_unescape_path(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hi = (b[i + 1] as char).to_digit(16);
            let lo = (b[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}


/// Create an output buffer from I/O callbacks.
///
/// # Safety
///
/// - `iowrite` and `ioclose` may be NULL or valid callbacks; `ioctx` is an
///   opaque context passed verbatim to them and must be valid for what the
///   callbacks expect; the callbacks run later, so `ioctx` must outlive the
///   buffer. `encoder` may be NULL or a valid handler that outlives the
///   buffer.
pub(crate) fn output_buffer_create_io(
    iowrite: Option<xmlOutputWriteCallback>,
    ioclose: Option<xmlOutputCloseCallback>,
    ioctx: *mut c_void,
    encoder: *mut _xmlCharEncodingHandler,
) -> *mut _xmlOutputBuffer {
    let obuf = allocate_output_buffer();
    if obuf.is_null() {
        return ptr::null_mut();
    }

    let buf = buf_create(DEFAULT_BUFFER_SIZE as c_int);
    if buf.is_null() {
        unsafe { xmlFreeImpl(obuf as *mut c_void) };
        return ptr::null_mut();
    }

    let conv_buf = buf_create(DEFAULT_BUFFER_SIZE as c_int);
    if conv_buf.is_null() {
        unsafe {
            buf_free(buf);
            xmlFreeImpl(obuf as *mut c_void);
        }
        return ptr::null_mut();
    }

    unsafe {
        (*obuf).context = ioctx;
        (*obuf).writecallback = iowrite;
        (*obuf).closecallback = ioclose;
        (*obuf).encoder = encoder as *mut c_void;
        (*obuf).buffer = buf as *mut c_void;
        (*obuf).conv = conv_buf as *mut c_void;
        (*obuf).written = 0;
        (*obuf).error = 0;
    }

    obuf
}

/// Create an output buffer from a pre-existing xmlBuffer.
///
/// Writes to the output buffer will be appended to the given `_xmlBuffer`.
///
/// # Safety
///
/// - `target_buf` must be non-NULL and a valid writable `_xmlBuffer` that
///   outlives the returned output buffer (writes are appended to it through
///   the buffer write callback). `encoder` may be NULL or a valid handler
///   that outlives the buffer.
pub(crate) fn output_buffer_create_buffer(
    target_buf: *mut _xmlBuffer,
    encoder: *mut _xmlCharEncodingHandler,
) -> *mut _xmlOutputBuffer {
    if target_buf.is_null() {
        return ptr::null_mut();
    }

    let obuf = allocate_output_buffer();
    if obuf.is_null() {
        return ptr::null_mut();
    }

    // Internal buffer for buffering writes before flush
    let internal_buf = buf_create(DEFAULT_BUFFER_SIZE as c_int);
    if internal_buf.is_null() {
        unsafe { xmlFreeImpl(obuf as *mut c_void) };
        return ptr::null_mut();
    }

    // Conversion buffer (used when encoder is present)
    let conv_buf = buf_create(DEFAULT_BUFFER_SIZE as c_int);
    if conv_buf.is_null() {
        unsafe {
            buf_free(internal_buf);
            xmlFreeImpl(obuf as *mut c_void);
        }
        return ptr::null_mut();
    }

    unsafe {
        (*obuf).context = target_buf as *mut c_void;
        (*obuf).writecallback = Some(buffer_write_callback as xmlOutputWriteCallback);
        (*obuf).closecallback = None;
        (*obuf).encoder = encoder as *mut c_void;
        (*obuf).buffer = internal_buf as *mut c_void;
        (*obuf).conv = conv_buf as *mut c_void;
        (*obuf).written = 0;
        (*obuf).error = 0;
    }

    obuf
}

/// Flush an output buffer.
///
/// Encodes the buffered data (if an encoder is set) and writes it via the
/// write callback. Resets the internal buffer after writing.
///
/// UPSTREAM-PARITY (xmlIO.c xmlOutputBufferFlush): the write callback is
/// invoked UNCONDITIONALLY whenever one is installed — even when the buffer
/// is empty (use == 0, so the callback receives len 0). PHP's libxml
/// wrapper relies on this: `php_libxml_write_smart_str` → `smart_str_appendl`
/// allocates the smart_str buffer on the len-0 call, so `smart_str_extract`
/// returns a regular heap-allocated empty string. Without the empty
/// invocation PHP's dump helpers return the interned `zend_empty_string`,
/// which `RETURN_NEW_STR` later "frees" (crash: `_efree` on an interned
/// string — saveXML(XML_SAVE_NO_DECL) on an empty doc, saveXML of an empty
/// node/fragment, bug79968).
///
/// Returns the number of bytes written, or -1 on error.
///
/// # Safety
///
/// - `out` must be NULL or a valid `_xmlOutputBuffer` whose `buffer`, `conv`
///   (when an encoder is set) and write callback are valid; the write
///   callback is invoked with the stored context and buffer content.
pub(crate) fn output_buffer_flush(out: *mut _xmlOutputBuffer) -> c_int {
    if out.is_null() {
        return -1;
    }

    let ob = unsafe { &mut *out };

    if ob.error != 0 {
        return -1;
    }

    let buf = ob.buffer as *mut _xmlBuffer;
    if buf.is_null() {
        return 0;
    }

    let b = unsafe { &*buf };

    // UPSTREAM-PARITY (xmlIO.c xmlOutputBufferFlush): the encoding
    // conversion runs FIRST, independent of the I/O callback — buffer-based
    // consumers (lxml's _tostring reads `c_buffer.conv` after
    // xmlOutputBufferFlush) observe the CONVERTED bytes even when no write
    // callback is installed.
    let conv = ob.conv as *mut _xmlBuffer;
    if !ob.encoder.is_null() {
        let handler = ob.encoder as *mut _xmlCharEncodingHandler;
        if conv.is_null() {
            ob.error = 1;
            return -1;
        }

        // Ensure conv buffer is empty before converting
        buf_empty(conv);

        // UPSTREAM-PARITY (xmlIO.c xmlCharEncOutput / xmlwriter.c
        // xmlTextWriterStartDocument): the encoder's initialization call writes
        // the BOM before any converted data. Do it once per output buffer.
        let bom = unsafe { encoder_bom(handler) };
        if !bom.is_empty() && OUTPUT_BOM_EMITTED.lock().insert(out as usize) {
            buf_add(conv as *mut _xmlBuffer, bom.as_ptr(), bom.len() as c_int);
        }

        let ret = encoding::char_enc_out(handler, conv, buf);
        if ret < 0 {
            ob.error = 1;
            return -1;
        }
        // UPSTREAM-PARITY (xmlIO.c xmlOutputBufferFlush): the conversion
        // CONSUMES the source buffer (xmlCharEncOutput shrinks out->buffer by
        // the input it converted). `char_enc_out` only reads, so the source
        // is drained here.
        buf_empty(buf);
    }

    let write_cb = match ob.writecallback {
        Some(cb) => cb,
        None => {
            // UPSTREAM-PARITY (xmlIO.c xmlOutputBufferFlush): with no I/O
            // callback the buffered data simply STAYS in buffer/conv — the
            // caller reads it via xmlBufContent/xmlBufUse (lxml
            // serialization reads the buffer after flushing). The pre-fix
            // implementation cleared the buffer here, so `ET.tostring`
            // returned an empty string (Phase 14 lxml serialization court).
            return 0;
        }
    };

    // UPSTREAM-PARITY (xmlIO.c xmlOutputBufferFlush): the write callback is
    // invoked UNCONDITIONALLY whenever one is installed — even when the
    // buffer is empty (the callback then receives len 0). PHP's libxml
    // wrapper depends on this: `php_libxml_write_smart_str` →
    // `smart_str_appendl` allocates the smart_str buffer on a len-0 call, so
    // `smart_str_extract` returns a regular heap empty string. Without the
    // empty invocation PHP's dump helpers return the interned
    // `zend_empty_string`, which `RETURN_NEW_STR` later "frees" (crash:
    // `_efree` on an interned string — saveXML(XML_SAVE_NO_DECL) on an
    // empty doc, saveXML of an empty node/fragment, bug79968).
    let (src, src_use) = if !ob.encoder.is_null() {
        let conv_b = unsafe { &*conv };
        (conv_b.content, conv_b.use_ as c_int)
    } else {
        (b.content, b.use_ as c_int)
    };
    let src_ptr = if src.is_null() {
        c"".as_ptr() as *const xmlChar
    } else {
        src
    };
    let written = unsafe { write_cb(ob.context, src_ptr as *const c_char, src_use) };

    if written < 0 {
        ob.error = 1;
        return -1;
    }

    ob.written = ob.written.saturating_add(written);
    if written > 0 {
        // The callback consumed the source (upstream xmlBufShrink by ret).
        if !ob.encoder.is_null() {
            buf_empty(conv);
        } else {
            buf_empty(buf);
        }
    }

    written
}

/// Forget any emitted BOM marker for `out` so the next flush with a newly
/// installed encoder emits one (an output buffer can be reused).
///
/// # Safety
///
/// - `out` must be NULL or a valid `_xmlOutputBuffer` pointer.
pub(crate) fn output_buffer_reset_bom(out: *mut _xmlOutputBuffer) {
    if !out.is_null() {
        OUTPUT_BOM_EMITTED.lock().remove(&(out as usize));
    }
}

/// Free an output buffer.
///
/// Flushes any pending data, calls the close callback if set,
/// frees all internal buffers, then frees the output buffer struct.
///
/// # Safety
///
/// - `out` must be NULL or a pointer returned by one of the
///   `output_buffer_create_*` functions; pending data is flushed, the close
///   callback (if any) runs with the stored context, internal buffers are
///   freed, and the struct is freed, leaving `out` dangling.
pub(crate) fn output_buffer_close(out: *mut _xmlOutputBuffer) -> c_int {
    if out.is_null() {
        return -1;
    }

    let ob = unsafe { &mut *out };

    // Flush any pending data
    if ob.writecallback.is_some() {
        output_buffer_flush(out);
    }

    // Drop the BOM-emitted marker for this buffer (the address may be reused).
    OUTPUT_BOM_EMITTED.lock().remove(&(out as usize));

    // UPSTREAM-PARITY (xmlIO.c xmlOutputBufferClose, 2.9.14): the result is
    // the total `written` over the buffer's life, or the close callback's
    // failure, or -1 after a write error. ext/dom's C14NFile returns it.
    let mut err_rc = 0;
    if let Some(close_cb) = ob.closecallback {
        err_rc = unsafe { close_cb(ob.context) };
    }
    let written = ob.written;
    if ob.error != 0 {
        err_rc = -1;
    }

    // Free internal buffers
    if !ob.buffer.is_null() {
        buf_free(ob.buffer as *mut _xmlBuffer);
    }
    if !ob.conv.is_null() {
        buf_free(ob.conv as *mut _xmlBuffer);
    }

    // Note: encoder is owned by the caller/encoding module, not by us

    unsafe { xmlFreeImpl(out as *mut c_void) };

    if err_rc == 0 {
        written
    } else {
        err_rc
    }
}

/// Write to an output buffer.
///
/// The data is appended to the internal buffer; when a write callback is
/// installed and the buffered size reaches the upstream threshold
/// (`MINLEN` = 256), the buffered data is pushed through the callback.
///
/// # UPSTREAM-PARITY
///
/// Upstream 2.15 `xmlOutputBufferWrite` returns the number of bytes written
/// to the I/O channel **in this call** — 0 when the data merely landed in
/// the internal buffer (observable on the system DSO; verified by the
/// SAVE-001 differential court). With no write callback, `len` is returned.
///
/// Returns the bytes written through the callback (possibly 0), or -1 on error.
///
/// # Safety
///
/// - `out` must be NULL or a valid `_xmlOutputBuffer`; `data` must be NULL
///   or point to at least `len` readable bytes; `len` must be non-negative
///   (0 is a legal no-op returning 0 — xmlIO.c xmlOutputBufferWrite;
///   php's W3C DOM-Parsing serializer sends len-0 chunk writes when a run
///   starts with a character needing escaping). The data is copied into the
///   internal buffer before any flush.
pub(crate) fn output_buffer_write(
    out: *mut _xmlOutputBuffer,
    len: c_int,
    data: *const c_char,
) -> c_int {
    if out.is_null() || data.is_null() || len < 0 {
        return -1;
    }
    if len == 0 {
        return 0;
    }

    let ob = unsafe { &mut *out };

    if ob.error != 0 {
        return -1;
    }

    let buf = ob.buffer as *mut _xmlBuffer;
    if buf.is_null() {
        return -1;
    }

    let ret = buf_add(buf, data as *const xmlChar, len);
    if ret < 0 {
        ob.error = 1;
        return -1;
    }

    if ob.writecallback.is_none() {
        return len; // no I/O channel: upstream returns len
    }

    // Push buffered data through the callback once it reaches the upstream
    // MINLEN threshold; otherwise the write is only buffered and upstream
    // reports 0 bytes written in this call.
    let b = unsafe { &*buf };
    if b.use_ < MIN_BUFFER_SIZE {
        return 0;
    }
    output_buffer_flush(out)
}


/// Write a single character to an output buffer.
pub(crate) fn output_buffer_write_char(out: *mut _xmlOutputBuffer, c: c_char) -> c_int {
    output_buffer_write(out, 1, &c as *const c_char)
}

/// Get the content of an output buffer's internal buffer.
///
/// Returns a pointer to the internal buffer's content, or NULL on error.
///
/// # Safety
///
/// - `out` must be NULL or a valid `_xmlOutputBuffer`; the returned pointer
///   aliases the internal buffer's content and is valid until the buffer is
///   modified, flushed, or closed.
pub(crate) fn output_buffer_get_content(out: *mut _xmlOutputBuffer) -> *const xmlChar {
    if out.is_null() {
        return ptr::null();
    }

    let ob = unsafe { &*out };
    let buf = ob.buffer as *mut _xmlBuffer;
    if buf.is_null() {
        return ptr::null();
    }

    buf_content(buf)
}

/// Get the number of bytes currently buffered (upstream xmlOutputBufferGetSize:
/// `size_t`, 0 on NULL/error — 11.1-Z.3 signature court).
///
/// # Safety
///
/// - `out` must be NULL or a valid `_xmlOutputBuffer`; only the internal
///   buffer's used length is read.
pub(crate) fn output_buffer_get_size(out: *mut _xmlOutputBuffer) -> usize {
    if out.is_null() {
        return 0;
    }
    let ob = unsafe { &*out };
    let buf = ob.buffer as *mut _xmlBuffer;
    if buf.is_null() {
        return 0;
    }
    buf_length(buf) as usize
}

/// Allocate an output buffer with no I/O target (upstream xmlAllocOutputBuffer):
/// a fresh internal buffer and no write/close callbacks.
///
/// # Safety
///
/// - `_encoder` may be NULL or a valid handler; the function allocates an
///   `_xmlOutputBuffer` with a fresh internal buffer and no I/O callbacks,
///   checking allocations for NULL.
pub(crate) fn output_buffer_create(
    encoder: *mut crate::libxml2::abi::structs::_xmlCharEncodingHandler,
) -> *mut _xmlOutputBuffer {
    let obuf = allocate_output_buffer();
    if obuf.is_null() {
        return ptr::null_mut();
    }
    let buf = buf_create(-1);
    if buf.is_null() {
        unsafe { xmlFreeImpl(obuf as *mut c_void) };
        return ptr::null_mut();
    }
    // UPSTREAM-PARITY (xmlIO.c xmlAllocOutputBuffer): a conversion buffer is
    // allocated whenever an encoder is installed — xmlOutputBufferFlush
    // converts buffer -> conv and buffer-based consumers (lxml's
    // _tostring) read the converted bytes from conv.
    let conv = if encoder.is_null() {
        ptr::null_mut()
    } else {
        buf_create(-1)
    };
    if !encoder.is_null() && conv.is_null() {
        unsafe { xmlFreeImpl(buf as *mut c_void) };
        unsafe { xmlFreeImpl(obuf as *mut c_void) };
        return ptr::null_mut();
    }
    unsafe {
        (*obuf).buffer = buf as *mut c_void;
        (*obuf).conv = conv as *mut c_void;
        (*obuf).encoder = encoder as *mut c_void;
    }
    obuf
}





// ═══════════════════════════════════════════════════════════════════════════════
// 5. I/O helper functions
// ═══════════════════════════════════════════════════════════════════════════════





// ═══════════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════════

