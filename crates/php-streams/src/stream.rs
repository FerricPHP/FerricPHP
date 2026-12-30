// Derived from php-src main/streams/streams.c. Similarity metric to original: 24%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Borrowed code from:
//            Rasmus Lerdorf <rasmus@lerdorf.on.ca>
//            Jim Winstead <jimw@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The core stream object (`php_stream`, `main/streams/streams.c`).
//!
//! A [`Stream`] owns a [`StreamOps`] implementation (the C `php_stream_ops`
//! plus its `abstract` data) and the generic machinery around it: the read
//! buffer with chunk-size semantics, position tracking, EOF state, and the
//! read/write filter chains. PHP writes through: there is no write buffer.

use std::any::Any;
use std::fmt;
use std::os::fd::RawFd;

use crate::context::ContextRef;
use crate::diag::{self, Severity, StreamErrorCode};
use crate::filter::{
    Brigade, Bucket, ChainKind, FilterChain, FilterEnv, FilterFlags, FilterId, FilterSink,
    FilterStatus, Seekable, StreamFilter,
};
use crate::stat::StatBuf;
use crate::sys::ByteBuf;
use crate::util::find_byte;
use crate::value::Value;

/// Converts a byte count to a stream offset (saturating).
fn to_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Default read chunk size (`CHUNK_SIZE`).
pub const CHUNK_SIZE: usize = 8192;

/// `SEEK_SET`.
pub const SEEK_SET: i32 = 0;
/// `SEEK_CUR`.
pub const SEEK_CUR: i32 = 1;
/// `SEEK_END`.
pub const SEEK_END: i32 = 2;

/// `PHP_STREAM_OPTION_RETURN_OK`.
pub const OPT_OK: i64 = 0;
/// `PHP_STREAM_OPTION_RETURN_ERR`.
pub const OPT_ERR: i64 = -1;
/// `PHP_STREAM_OPTION_RETURN_NOTIMPL`.
pub const OPT_NOTIMPL: i64 = -2;

/// Stream flags (`PHP_STREAM_FLAG_*`).
pub mod flags {
    /// Not seekable.
    pub const NO_SEEK: u32 = 0x1;
    /// Unbuffered reads.
    pub const NO_BUFFER: u32 = 0x2;
    /// `auto_detect_line_endings`: detect EOL on first line.
    pub const DETECT_EOL: u32 = 0x4;
    /// Mac (`\r`) line endings detected.
    pub const EOL_MAC: u32 = 0x8;
    /// Avoid blocking reads.
    pub const AVOID_BLOCKING: u32 = 0x10;
    /// Do not close the underlying handle.
    pub const NO_CLOSE: u32 = 0x20;
    /// Directory stream.
    pub const IS_DIR: u32 = 0x40;
    /// `fclose()` is not allowed (stream in use by a callback).
    pub const NO_FCLOSE: u32 = 0x80;
    /// Suppress read/write errors.
    pub const SUPPRESS_ERRORS: u32 = 0x100;
    /// Data was written since the last flush.
    pub const WAS_WRITTEN: u32 = 0x8000_0000;
}

/// Options passed to [`StreamOps::set_option`] (`PHP_STREAM_OPTION_*`).
#[derive(Debug)]
pub enum StreamOption<'a> {
    /// `PHP_STREAM_OPTION_BLOCKING`.
    Blocking(bool),
    /// `PHP_STREAM_OPTION_READ_TIMEOUT` (seconds, microseconds).
    ReadTimeout(i64, i64),
    /// `PHP_STREAM_OPTION_READ_BUFFER` (mode, size).
    ReadBuffer(BufferMode, Option<usize>),
    /// `PHP_STREAM_OPTION_WRITE_BUFFER` (mode, size).
    WriteBuffer(BufferMode, Option<usize>),
    /// `PHP_STREAM_OPTION_SET_CHUNK_SIZE`.
    ChunkSize(usize),
    /// `PHP_STREAM_OPTION_LOCKING` with an `flock()` operation (0 = query).
    Locking(i32),
    /// `PHP_STREAM_OPTION_LOCKING` with `PHP_STREAM_LOCK_SUPPORTED`.
    LockSupported,
    /// `PHP_STREAM_OPTION_CHECK_LIVENESS`.
    CheckLiveness,
    /// `PHP_STREAM_TRUNCATE_SUPPORTED`.
    TruncateSupported,
    /// `PHP_STREAM_TRUNCATE_SET_SIZE`.
    TruncateSetSize(i64),
    /// `PHP_STREAM_SYNC_SUPPORTED`.
    SyncSupported,
    /// `PHP_STREAM_SYNC_FSYNC` / `FDSYNC` (data only).
    Sync(bool),
    /// `PHP_STREAM_OPTION_META_DATA_API`: append entries.
    MetaData(&'a mut Vec<(String, Value)>),
}

/// `PHP_STREAM_BUFFER_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferMode {
    /// `PHP_STREAM_BUFFER_NONE`.
    None,
    /// `PHP_STREAM_BUFFER_LINE`.
    Line,
    /// `PHP_STREAM_BUFFER_FULL`.
    Full,
}

/// Cast targets (`PHP_STREAM_AS_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastAs {
    /// `PHP_STREAM_AS_STDIO`.
    Stdio,
    /// `PHP_STREAM_AS_FD`.
    Fd,
    /// `PHP_STREAM_AS_SOCKETD`.
    SocketFd,
    /// `PHP_STREAM_AS_FD_FOR_SELECT`.
    FdForSelect,
}

/// An operation failure (`-1` in C).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpFailed;

impl fmt::Display for OpFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("stream operation failed")
    }
}

impl std::error::Error for OpFailed {}

/// The per-stream state an ops implementation may read or change.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // mirrors php_stream's flag bits
pub struct StreamState {
    /// Unique stream id.
    pub id: u64,
    /// EOF flag (`stream->eof`).
    pub eof: bool,
    /// Fatal filter error flag.
    pub fatal_error: bool,
    /// `PHP_STREAM_FLAG_*`.
    pub flags: u32,
    /// The wrapper label used in error reports (`"stream"` when none), as
    /// its index in [`LABELS`].
    label: u8,
    /// The stream was opened through a wrapper (`stream->wrapper`).
    has_wrapper: bool,
    /// The wrapper's `is_url`.
    is_url: bool,
    /// The wrapper is the plain files wrapper (enables greedy reads).
    is_plain_files: bool,
    /// `stream->has_buffered_data`: data was already returned by the
    /// running `read()` before this low-level read (socket ops then avoid
    /// blocking).
    pub has_buffered_data: bool,
    /// `errno` of the last failed operation that PHP inspects afterwards
    /// (e.g. `EWOULDBLOCK` after a failed non-blocking `flock()`).
    pub last_errno: i32,
}

/// The wrapper labels streams were opened with, by index (a stream keeps
/// one byte for its `wrapper->wops->label`); index 0 is `"stream"`.
static LABELS: [std::sync::OnceLock<&'static str>; 256] =
    [const { std::sync::OnceLock::new() }; 256];
/// How many of [`LABELS`] are taken.
static LABELS_LEN: std::sync::Mutex<usize> = std::sync::Mutex::new(1);

/// The index of wrapper label `label` in [`LABELS`].
fn label_index(label: &'static str) -> u8 {
    if label == "stream" {
        return 0;
    }
    // Labels are taken in order and never change: read them unlocked,
    // first by the literal's address (a wrapper passes the same literal on
    // every open), then by their bytes.
    for (i, l) in LABELS.iter().enumerate().skip(1) {
        match l.get() {
            Some(l) if std::ptr::eq(*l, label) => return u8::try_from(i).unwrap_or(0),
            Some(_) => {}
            None => break,
        }
    }
    for (i, l) in LABELS.iter().enumerate().skip(1) {
        match l.get() {
            Some(l) if std::ptr::eq(*l, label) || *l == label => {
                return u8::try_from(i).unwrap_or(0);
            }
            Some(_) => {}
            None => break,
        }
    }
    let mut len = LABELS_LEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let found = LABELS[1..*len]
        .iter()
        .position(|l| l.get().is_some_and(|l| *l == label));
    let i = found.map_or_else(
        || {
            if *len == LABELS.len() {
                return 0;
            }
            let _ = LABELS[*len].set(label);
            *len += 1;
            *len - 1
        },
        |i| i + 1,
    );
    u8::try_from(i).unwrap_or(0)
}

impl StreamState {
    /// The state of a new stream: no wrapper, the given flags.
    pub fn new(id: u64, flags: u32) -> Self {
        StreamState {
            id,
            eof: false,
            fatal_error: false,
            flags,
            label: 0,
            has_wrapper: false,
            is_url: false,
            is_plain_files: false,
            has_buffered_data: false,
            last_errno: 0,
        }
    }

    /// The wrapper label used in error reports (`"stream"` when none).
    pub fn wrapper_label(&self) -> &'static str {
        if self.label == 0 {
            return "stream";
        }
        LABELS[usize::from(self.label)]
            .get()
            .copied()
            .unwrap_or("stream")
    }

    /// Reports a stream error (`php_stream_error`).
    pub fn error(
        &self,
        severity: Severity,
        code: StreamErrorCode,
        terminating: bool,
        msg: impl Into<Vec<u8>>,
    ) {
        diag::stream_error(severity, self.wrapper_label(), code, terminating, msg);
    }

    /// `php_stream_warn`.
    pub fn warn(&self, code: StreamErrorCode, msg: impl Into<Vec<u8>>) {
        self.error(Severity::Warning, code, true, msg);
    }

    /// `php_stream_warn_nt`.
    pub fn warn_nt(&self, code: StreamErrorCode, msg: impl Into<Vec<u8>>) {
        self.error(Severity::Warning, code, false, msg);
    }

    /// `php_stream_notice`.
    pub fn notice(&self, code: StreamErrorCode, msg: impl Into<Vec<u8>>) {
        self.error(Severity::Notice, code, false, msg);
    }

    /// A socket write's failure (`php_sockop_write()` in
    /// `main/streams/xp_socket.c)`: "Send of %zu bytes failed with errno=%d
    /// %s", unless the stream suppresses errors.
    pub fn send_failed(&self, count: usize, errno: i32) {
        if self.flags & flags::SUPPRESS_ERRORS == 0 {
            self.warn(
                StreamErrorCode::NetworkSendFailed,
                format!(
                    "Send of {count} bytes failed with errno={errno} {}",
                    crate::sys::strerror(errno)
                ),
            );
        }
    }
}

/// The operations of a stream implementation (`php_stream_ops`).
pub trait StreamOps: fmt::Debug + Any {
    /// The ops label shown as `stream_type` (`"STDIO"`, `"MEMORY"`, …).
    fn label(&self) -> &'static str;

    /// Whether the ops run no PHP code and no other stream's operation:
    /// plain files, memory and temp streams (not a user wrapper's, not
    /// `php://output`'s, whose writes go through the output layer).
    fn runs_no_php(&self) -> bool {
        false
    }

    /// Whether the ops write to file descriptor 1 or 2 (a plain stream on
    /// the process' standard output or error), whose writes must follow
    /// the output the VM has buffered.
    fn writes_std_output(&self) -> bool {
        false
    }

    /// Reads into `buf`. `Ok(0)` means no data (EOF or would block); set
    /// `st.eof` at end of file.
    fn read(&mut self, st: &mut StreamState, buf: &mut [u8]) -> Result<usize, OpFailed>;

    /// [`read`](Self::read) of up to `n` bytes appended to `out`, which has
    /// room for them. Plain files read straight into it.
    fn read_into(
        &mut self,
        st: &mut StreamState,
        out: &mut dyn ByteBuf,
        n: usize,
    ) -> Result<usize, OpFailed> {
        let mut buf = vec![0u8; n];
        let got = self.read(st, &mut buf)?;
        out.push(&buf[..got]);
        Ok(got)
    }

    /// Whether the stream has a write operation at all.
    fn can_write(&self) -> bool {
        true
    }

    /// Writes `buf`, returning the number of bytes written.
    fn write(&mut self, _st: &mut StreamState, _buf: &[u8]) -> Result<usize, OpFailed> {
        Err(OpFailed)
    }

    /// Closes the stream; returns the close result (0 on success; `pclose`
    /// status for process pipes).
    fn close(&mut self, _st: &mut StreamState, _preserve_handle: bool) -> i32 {
        0
    }

    /// Flushes; returns 0 on success.
    fn flush(&mut self, _st: &mut StreamState) -> i32 {
        0
    }

    /// Whether the ops have a seek operation.
    fn can_seek(&self) -> bool {
        false
    }

    /// Seeks; on success stores the new offset in `newpos` and returns true.
    /// Implementations may store into `newpos` on failure too (memory
    /// streams store `-1`, which PHP then reports through `ftell()`).
    fn seek(
        &mut self,
        _st: &mut StreamState,
        _offset: i64,
        _whence: i32,
        _newpos: &mut i64,
    ) -> bool {
        false
    }

    /// Stats the open stream.
    fn stat(&mut self, _st: &mut StreamState) -> Option<StatBuf> {
        None
    }

    /// Sets an option; returns `OPT_OK`, `OPT_ERR`, `OPT_NOTIMPL` or an
    /// option-specific value.
    fn set_option(&mut self, _st: &mut StreamState, _opt: &mut StreamOption<'_>) -> i64 {
        OPT_NOTIMPL
    }

    /// Casts to a file descriptor. `report_errors` is false for capability
    /// checks.
    fn cast(
        &mut self,
        _st: &mut StreamState,
        _kind: CastAs,
        _report_errors: bool,
    ) -> Option<RawFd> {
        None
    }

    /// `PHP_STREAM_AS_FD_FOR_COPY`: the descriptor a kernel copy may read
    /// or write in the stream's place, with its kind, or `None` (the copy
    /// goes through the stream).
    fn cast_for_copy(&self) -> Option<crate::io::IoFd> {
        None
    }

    /// Reads the next directory entry (directory streams only).
    fn readdir(&mut self, _st: &mut StreamState) -> Option<Vec<u8>> {
        None
    }

    /// `php_stream_dirent.d_type` of the entry `readdir` returned last
    /// as far as it tells a directory (`Some(true)`) from a regular file
    /// (`Some(false)`); `None` (`DT_UNKNOWN`) where the wrapper does not say.
    fn entry_is_dir(&self) -> Option<bool> {
        None
    }

    /// Whether this is a user-space stream (`PHP_STREAM_IS_USERSPACE`).
    fn is_userspace(&self) -> bool {
        false
    }

    /// Downcasting support.
    fn as_any(&self) -> &dyn Any;

    /// Mutable downcasting support.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// Describes the wrapper a stream was opened through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrapperInfo {
    /// The wrapper ops label (`wrapper_type` in the meta data).
    pub label: &'static str,
    /// `is_url`.
    pub is_url: bool,
    /// Whether this is the plain files wrapper (enables greedy reads).
    pub is_plain_files: bool,
}

/// Called with the stream id when a stream is closed, before its handle is
/// released (`php_io_poll_stream_notify_close()`), while some stream has
/// poll watchers ([`set_closes_watched`]).
pub type CloseHook = fn(u64);

/// Takes the next resource number for a new stream.
pub type ResourceNumberHook = fn() -> i64;

thread_local! {
    static NEXT_STREAM_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
    static CLOSE_HOOK: std::cell::Cell<Option<CloseHook>> = const { std::cell::Cell::new(None) };
    /// Whether some stream has poll watchers: `_php_stream_free()` calls
    /// the close hook only for a stream with `poll_watchers`.
    static CLOSES_WATCHED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static RESOURCE_NUMBER_HOOK: std::cell::Cell<Option<ResourceNumberHook>> = const { std::cell::Cell::new(None) };
    /// The buffer [`Stream::copy_to_mem`] reads a bounded length into
    /// (taken while in use: a nested read makes its own).
    static COPY_SCRATCH: std::cell::Cell<Vec<u8>> = const { std::cell::Cell::new(Vec::new()) };
    /// Reusable 8 KiB read chunk for filtered streams (`fill_read_buffer` /
    /// `copy_to`), taken while in use so nested stream reads stay re-entrant.
    static FILTER_CHUNK: std::cell::Cell<Vec<u8>> = const { std::cell::Cell::new(Vec::new()) };
    /// Reusable 64 KiB output buffer for single-filter direct writes.
    static WRITE_FILTER_SCRATCH: std::cell::Cell<Vec<u8>> =
        const { std::cell::Cell::new(Vec::new()) };
    /// Read buffers of closed streams for the next streams
    /// ([`take_pooled_readbuf`]).
    static READBUF_POOL: std::cell::RefCell<ReadBufPool> =
        const { std::cell::RefCell::new(ReadBufPool::new()) };
}

/// How many read buffers a thread keeps for its next streams.
const READBUF_POOL_CAP: usize = 8;

/// The idle read buffers of a thread, each [`CHUNK_SIZE`] bytes: a stream's
/// first read takes one without zeroing it.
///
/// An idle buffer is left out of `memory_get_usage()`, as C freed it with its
/// stream; a buffer in a stream is an ordinary counted block. So the figures,
/// and where `memory_limit` stops a script, are those without a pool.
struct ReadBufPool {
    slots: [Option<Box<[u8]>>; READBUF_POOL_CAP],
    len: usize,
}

impl ReadBufPool {
    const fn new() -> Self {
        Self {
            slots: [const { None }; READBUF_POOL_CAP],
            len: 0,
        }
    }

    fn pop(&mut self) -> Option<Box<[u8]>> {
        self.len = self.len.checked_sub(1)?;
        self.slots[self.len].take()
    }

    /// Keeps `buf`, or gives it back when the pool is full.
    fn push(&mut self, buf: Box<[u8]>) -> Result<(), Box<[u8]>> {
        let Some(slot) = self.slots.get_mut(self.len) else {
            return Err(buf);
        };
        *slot = Some(buf);
        self.len += 1;
        Ok(())
    }
}

/// A pooled read buffer, counted from here on. The caller checked
/// `memory_limit` for its [`CHUNK_SIZE`] bytes.
///
/// It still holds what the stream before read: only
/// `readbuf[readpos..writepos]`, which the stream wrote itself, is ever read.
fn take_pooled_readbuf() -> Option<Box<[u8]>> {
    // An observer hears of every block of the heap: no pool then.
    if php_memlimit::is_observing_heap() {
        return None;
    }
    let buf = READBUF_POOL
        .try_with(|p| p.try_borrow_mut().ok()?.pop())
        .ok()
        .flatten()?;
    // Counts it: a counted block of its size that goes uncounted.
    let counted = std::hint::black_box(Vec::<u8>::with_capacity(CHUNK_SIZE));
    php_memlimit::persistent(|| drop(counted));
    Some(buf)
}

/// Frees a stream's read buffer: into the pool, uncounted, if it is one the
/// pool takes.
fn release_readbuf(readbuf: &mut Box<[u8]>) {
    let buf = std::mem::take(readbuf);
    // (Uncounting it takes a block of its size for a moment, which must not
    // be what hits `memory_limit`.)
    if buf.len() != CHUNK_SIZE
        || php_memlimit::is_observing_heap()
        || php_memlimit::is_pending()
        || !php_memlimit::would_fit(CHUNK_SIZE)
    {
        return;
    }
    let kept = READBUF_POOL.try_with(|p| match p.try_borrow_mut() {
        Ok(mut pool) => pool.push(buf).is_ok(),
        Err(_) => false,
    });
    if kept == Ok(true) {
        // Uncounts it: an uncounted block of its size that is freed counted.
        let uncounted =
            php_memlimit::persistent(|| std::hint::black_box(Vec::<u8>::with_capacity(CHUNK_SIZE)));
        drop(uncounted);
    }
}

/// Reusable scratch buffer capacity for single-filter direct writes (64 KiB so
/// both 32 KiB deflate and 64 KiB inflate direct steps fit without growing).
const WRITE_FILTER_SCRATCH_LEN: usize = 0x1_0000;

/// RAII guard for a thread-local persistent scratch buffer (`COPY_SCRATCH`,
/// `FILTER_CHUNK`, `WRITE_FILTER_SCRATCH`). Allocated inside
/// `php_memlimit::persistent` so it never perturbs `memory_get_usage()`.
struct ScratchBuf {
    slot: &'static std::thread::LocalKey<std::cell::Cell<Vec<u8>>>,
    buf: Vec<u8>,
}

impl ScratchBuf {
    fn take(
        slot: &'static std::thread::LocalKey<std::cell::Cell<Vec<u8>>>,
        min_len: usize,
    ) -> Self {
        let mut buf = slot.with(std::cell::Cell::take);
        if buf.len() < min_len {
            let old = std::mem::take(&mut buf);
            buf = php_memlimit::persistent(|| {
                drop(old);
                vec![0u8; min_len]
            });
        }
        Self { slot, buf }
    }
}

impl Drop for ScratchBuf {
    fn drop(&mut self) {
        let buf = std::mem::take(&mut self.buf);
        self.slot.with(|c| {
            let prev = c.take();
            if prev.capacity() > buf.capacity() {
                c.set(prev);
                php_memlimit::persistent(|| drop(buf));
            } else {
                c.set(buf);
                php_memlimit::persistent(|| drop(prev));
            }
        });
    }
}

fn is_socket_label(label: &str) -> bool {
    label.ends_with("_socket") || label.ends_with("/ssl")
}

fn compact_parts(readbuf: &mut [u8], readpos: &mut usize, writepos: &mut usize) {
    if *writepos > *readpos {
        readbuf.copy_within(*readpos..*writepos, 0);
    }
    *writepos -= *readpos;
    *readpos = 0;
}

/// Grows `readbuf` by at least `by` bytes, trying doubling first when
/// `memory_limit` allows it and falling back to exact `old_len + by` so tight
/// `memory_limit` cases behave identically to exact growth.
///
/// The usual first chunk comes from the thread's idle buffers if there is one
/// ([`take_pooled_readbuf`]).
fn grow_readbuf_parts(readbuf: &mut Box<[u8]>, by: usize) -> bool {
    let old_len = readbuf.len();
    let Some(exact) = old_len.checked_add(by) else {
        return false;
    };
    let doubled = old_len.saturating_mul(2).max(exact);
    let new_len =
        if doubled > exact && !php_memlimit::is_pending() && php_memlimit::would_fit(doubled) {
            doubled
        } else if php_memlimit::try_reserve(exact).is_ok() {
            exact
        } else {
            return false;
        };
    if old_len == 0 && new_len == CHUNK_SIZE {
        if let Some(buf) = take_pooled_readbuf() {
            *readbuf = buf;
            return true;
        }
    }
    let mut v = std::mem::take(readbuf).into_vec();
    v.reserve_exact(new_len - old_len);
    v.resize(new_len, 0);
    *readbuf = v.into_boxed_slice();
    true
}

/// The `php_stream_read()`s that `php_stream_copy_to_mem()` would make. A
/// filter's fatal error fails the one it happens in: what earlier ones
/// returned is the result, what this one had put into the read buffer stays
/// there (`feof()` is `false` then).
struct CopyReads {
    /// `buflen`: the size of the result buffer.
    buflen: usize,
    chunk_size: usize,
    /// See [`StreamData::greedy`].
    greedy: bool,
    /// Bytes the finished reads returned.
    len: usize,
    /// `didread` of the running read.
    did: usize,
    /// `size` of the running read: what it may still return.
    size: usize,
    /// Bytes in the read buffer, not yet returned.
    filled: usize,
}

impl CopyReads {
    /// Ends the running read and starts the next, which returns the buffered
    /// bytes first.
    fn next(&mut self, buffered: usize) {
        self.filled = buffered;
        loop {
            self.len += self.did;
            if self.len + CHUNK_SIZE / 4 >= self.buflen {
                self.buflen += CHUNK_SIZE;
            }
            self.did = 0;
            self.size = self.buflen - self.len;
            self.take();
            if self.size > 0 {
                break;
            }
        }
    }

    /// Returns what the read buffer has, as far as there is room.
    fn take(&mut self) {
        let n = self.filled.min(self.size);
        self.filled -= n;
        self.size -= n;
        self.did += n;
    }

    /// The filter put `n` bytes into the read buffer, which is full enough
    /// (`php_stream_fill_read_buffer()` returns) from `size` or `chunk_size`
    /// bytes on.
    fn produced(&mut self, n: usize) {
        self.filled += n;
        if self.filled >= self.size.min(self.chunk_size) {
            self.take();
            if self.size == 0 || !self.greedy {
                self.next(self.filled);
            }
        }
    }
}

/// [`FilterSink`] writing straight into `StreamData`'s `readbuf`.
struct ReadBufSink<'a> {
    readbuf: &'a mut Box<[u8]>,
    readpos: &'a mut usize,
    writepos: &'a mut usize,
}

impl FilterSink for ReadBufSink<'_> {
    fn reserve_spare(&mut self, min: usize) -> Option<&mut [u8]> {
        if *self.readpos == *self.writepos {
            *self.readpos = 0;
            *self.writepos = 0;
        } else if *self.readpos > 0 && self.readbuf.len() - *self.writepos < min {
            compact_parts(self.readbuf, self.readpos, self.writepos);
        }
        let avail = self.readbuf.len() - *self.writepos;
        if avail < min && !grow_readbuf_parts(self.readbuf, min - avail) {
            return None;
        }
        Some(&mut self.readbuf[*self.writepos..])
    }

    fn commit(&mut self, n: usize) {
        *self.writepos += n;
    }

    fn len(&self) -> usize {
        *self.writepos - *self.readpos
    }

    fn rollback(&mut self, saved: usize) {
        *self.writepos = *self.readpos + saved;
    }
}

/// Disjoint borrow of `StreamData`'s write-buffer fields so a write filter's
/// [`FilterSink`] can flush straight to the underlying ops without conflicting
/// with `&mut self.write_filters`.
struct WriteTarget<'a> {
    ops: &'a mut dyn StreamOps,
    state: &'a mut StreamState,
    position: &'a mut i64,
    readpos: &'a mut usize,
    writepos: &'a mut usize,
    chunk_size: usize,
    context: Option<&'a ContextRef>,
}

impl WriteTarget<'_> {
    fn write_buffer(&mut self, mut buf: &[u8]) -> Result<usize, OpFailed> {
        if self.ops.can_seek()
            && self.state.flags & flags::NO_SEEK == 0
            && *self.readpos != *self.writepos
        {
            *self.readpos = 0;
            *self.writepos = 0;
            let mut pos = *self.position;
            self.ops
                .seek(self.state, *self.position, SEEK_SET, &mut pos);
            *self.position = pos;
        }
        let chunk = if self.ops.is_userspace() {
            self.chunk_size
        } else {
            buf.len()
        };
        let mut didwrite = 0usize;
        while !buf.is_empty() {
            let n = buf.len().min(chunk.max(1));
            let old_eof = self.state.eof;
            let r = self.ops.write(self.state, &buf[..n]);
            if let Ok(w) = r {
                if w > 0 && self.context.is_some() && is_socket_label(self.ops.label()) {
                    crate::context::notify_progress_increment(
                        self.context,
                        u64::try_from(w).unwrap_or(u64::MAX),
                        0,
                    );
                }
            }
            if old_eof != self.state.eof {
                crate::context::notify_completed(self.context);
            }
            match r {
                Ok(w) if w > 0 => {
                    buf = &buf[w..];
                    didwrite += w;
                    *self.position += to_i64(w);
                }
                other => {
                    if didwrite == 0 {
                        return other;
                    }
                    return Ok(didwrite);
                }
            }
        }
        Ok(didwrite)
    }
}

/// [`FilterSink`] backed by `WRITE_FILTER_SCRATCH` for single-filter direct
/// writes, flushing chunks straight to `target` when full on non-PHP ops.
struct WriteScratchSink<'a> {
    target: WriteTarget<'a>,
    scratch: ScratchBuf,
    overflow: Option<Vec<u8>>,
    len: usize,
    flush_on_full: bool,
    write_err: bool,
}

impl WriteScratchSink<'_> {
    fn flush_pending(&mut self) {
        if self.len == 0 {
            return;
        }
        let data = match self.overflow.as_deref() {
            Some(ov) => &ov[..self.len],
            None => &self.scratch.buf[..self.len],
        };
        if self.target.write_buffer(data).is_err() {
            self.write_err = true;
        }
        self.len = 0;
    }
}

impl FilterSink for WriteScratchSink<'_> {
    fn reserve_spare(&mut self, min: usize) -> Option<&mut [u8]> {
        if let Some(ref mut ov) = self.overflow {
            let avail = ov.len() - self.len;
            if avail < min {
                let need = min - avail;
                if !crate::util::reserve_more(ov, need) {
                    return None;
                }
                let cap = ov.capacity();
                ov.resize(cap, 0);
            }
            return Some(&mut ov[self.len..]);
        }
        if self.scratch.buf.len() - self.len < min {
            if self.flush_on_full {
                if self.len > 0 {
                    if self
                        .target
                        .write_buffer(&self.scratch.buf[..self.len])
                        .is_err()
                    {
                        self.write_err = true;
                    }
                    self.len = 0;
                }
                if self.scratch.buf.len() < min {
                    let old = std::mem::take(&mut self.scratch.buf);
                    self.scratch.buf = php_memlimit::persistent(|| {
                        drop(old);
                        vec![0u8; min]
                    });
                }
            } else {
                let need = self.len.checked_add(min)?;
                let mut ov = Vec::new();
                if !crate::util::reserve_more(&mut ov, need) {
                    return None;
                }
                ov.extend_from_slice(&self.scratch.buf[..self.len]);
                let cap = ov.capacity();
                ov.resize(cap, 0);
                let ov = self.overflow.insert(ov);
                return Some(&mut ov[self.len..]);
            }
        }
        Some(&mut self.scratch.buf[self.len..])
    }

    fn commit(&mut self, n: usize) {
        self.len += n;
    }

    fn len(&self) -> usize {
        self.len
    }

    fn rollback(&mut self, saved: usize) {
        self.len = saved.min(self.len);
    }
}

/// Installs the hook that numbers new streams. `php_stream_alloc()`
/// registers every stream as a resource, also one a function opens for
/// itself and closes before it returns (`file_get_contents()`, `copy()`,
/// `scandir()`), so each takes a `Resource id #N` when it is allocated.
pub fn set_resource_number_hook(hook: Option<ResourceNumberHook>) {
    RESOURCE_NUMBER_HOOK.with(|h| h.set(hook));
}

/// Installs the stream close hook.
pub fn set_close_hook(hook: Option<CloseHook>) {
    CLOSE_HOOK.with(|h| h.set(hook));
}

/// Records whether some stream has poll watchers (`stream->poll_watchers`
/// of any stream): only then do closes call the close hook.
pub fn set_closes_watched(on: bool) {
    CLOSES_WATCHED.with(|w| w.set(on));
}

/// The close hook, while some stream has poll watchers. Both slots are
/// `Cell`s without destructors: they stay readable while thread-locals
/// that own streams are destroyed.
#[inline]
fn watched_close_hook() -> Option<CloseHook> {
    if CLOSES_WATCHED.with(std::cell::Cell::get) {
        CLOSE_HOOK.with(std::cell::Cell::get)
    } else {
        None
    }
}

fn fresh_id() -> u64 {
    NEXT_STREAM_ID.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
}

/// A PHP stream: its data lives in one heap block, as `php_stream_alloc()`
/// emallocs a `php_stream` that every layer then passes by pointer, so
/// moving a stream from its wrapper's opener to its resource copies a
/// pointer, not the whole stream. It dereferences to its [`StreamData`].
pub struct Stream(Box<StreamData>);

impl std::ops::Deref for Stream {
    type Target = StreamData;

    #[inline]
    fn deref(&self) -> &StreamData {
        &self.0
    }
}

impl std::ops::DerefMut for Stream {
    #[inline]
    fn deref_mut(&mut self) -> &mut StreamData {
        &mut self.0
    }
}

/// The data of a [`Stream`] (`php_stream`).
pub struct StreamData {
    ops: Box<dyn StreamOps>,
    /// Ops-visible state (eof, flags, …).
    pub state: StreamState,
    /// The open mode string.
    pub mode: StreamMode,
    /// The path the stream was opened with (`uri`).
    pub orig_path: Option<OrigPath>,
    /// The attached context.
    pub context: Option<ContextRef>,
    /// Logical position (`stream->position`).
    pub position: i64,
    /// Read chunk size.
    pub chunk_size: usize,
    readbuf: Box<[u8]>,
    readpos: usize,
    writepos: usize,
    /// The read filter chain.
    pub read_filters: FilterChain,
    /// The write filter chain.
    pub write_filters: FilterChain,
    closed: bool,
    /// Last lock operation applied (`flock()` bookkeeping).
    pub lock_flag: i32,
    /// Whether the stream was opened for `include` (`fclose()` refuses it).
    pub is_include: bool,
    /// The ops live outside the Zend heap, as the `DIR` of a plain
    /// directory stream (`stream->abstract`, which libc allocates) does.
    ops_outside_heap: bool,
    /// `stream->wrapperdata` set by a built-in wrapper (the `http://`
    /// response headers).
    pub wrapper_data: Option<Box<Value>>,
    /// `stream->wrapperdata` of a user-space wrapper's stream: its wrapper
    /// object, which the binding keeps here, inline, as C keeps the zval in
    /// the `php_stream`.
    pub wrapper_object: Option<php_runtime::Value>,
    /// The resource number taken when the stream was allocated (0 when no
    /// numbering hook is installed).
    resource_number: i64,
    /// `wrapper->wops->stream_closer`, run once after the stream's own
    /// close (the `ftp://` wrapper reads the transfer result from its
    /// control connection and sends `QUIT`).
    closer: Option<Box<Box<dyn FnOnce()>>>,
}

/// `stream->mode`: the open mode, kept in the stream as C's `char
/// mode[16]` is (at most 15 bytes, as `strlcpy` leaves them).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct StreamMode {
    bytes: [u8; 15],
    len: u8,
}

impl StreamMode {
    /// The mode `mode`, cut to 15 bytes at a character boundary.
    pub fn new(mode: &str) -> Self {
        let mut end = mode.len().min(15);
        while !mode.is_char_boundary(end) {
            end -= 1;
        }
        let mut bytes = [0; 15];
        bytes[..end].copy_from_slice(&mode.as_bytes()[..end]);
        StreamMode {
            bytes,
            len: u8::try_from(end).unwrap_or(15),
        }
    }

    /// The mode as a string.
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}

impl std::ops::Deref for StreamMode {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl From<&str> for StreamMode {
    fn from(mode: &str) -> Self {
        StreamMode::new(mode)
    }
}

impl PartialEq<str> for StreamMode {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for StreamMode {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl fmt::Debug for StreamMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for StreamMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A stream another stream owns (`enclosing_stream`, the memory or file
/// stream inside a `php://temp`). C allocates every `php_stream` whole, in
/// its 256 bin; a stream's [`StreamData`] takes bin 192, and the block
/// beside it takes the other 64, as the cell of a stream with a resource
/// of its own does (php-ext-streams keeps `res` and `ctx` there).
pub struct InnerStream(Box<InnerBlock>);

/// C's `sizeof(php_stream)` (240) in its `zend_mm` bin.
const PHP_STREAM_BIN: usize = 256;

/// The `zend_mm` bin of a [`StreamData`] block.
pub const STREAM_DATA_BIN: usize = 192;

#[repr(C)]
struct InnerBlock {
    stream: Stream,
    beside: [u64; (PHP_STREAM_BIN - STREAM_DATA_BIN - std::mem::size_of::<Stream>()) / 8],
}

impl InnerStream {
    /// Encloses `stream`.
    pub fn new(stream: Stream) -> Self {
        InnerStream(Box::new(InnerBlock {
            stream,
            beside: [0; (PHP_STREAM_BIN - STREAM_DATA_BIN - std::mem::size_of::<Stream>()) / 8],
        }))
    }
}

impl std::ops::Deref for InnerStream {
    type Target = Stream;

    fn deref(&self) -> &Stream {
        &self.0.stream
    }
}

impl std::ops::DerefMut for InnerStream {
    fn deref_mut(&mut self) -> &mut Stream {
        &mut self.0.stream
    }
}

impl fmt::Debug for InnerStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0.stream, f)
    }
}

/// `stream->orig_path`: the path as `estrndup` copies it, with its NUL.
#[derive(Clone, PartialEq, Eq)]
pub struct OrigPath(Box<[u8]>);

impl OrigPath {
    /// A copy of `path`.
    pub fn new(path: &[u8]) -> Self {
        let mut v = Vec::with_capacity(path.len() + 1);
        v.extend_from_slice(path);
        v.push(0);
        OrigPath(v.into_boxed_slice())
    }
}

impl std::ops::Deref for OrigPath {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0[..self.0.len() - 1]
    }
}

impl From<&[u8]> for OrigPath {
    fn from(path: &[u8]) -> Self {
        OrigPath::new(path)
    }
}

impl From<Vec<u8>> for OrigPath {
    fn from(path: Vec<u8>) -> Self {
        OrigPath::new(&path)
    }
}

impl fmt::Debug for OrigPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", String::from_utf8_lossy(self))
    }
}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Debug for StreamData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stream")
            .field("id", &self.state.id)
            .field("ops", &self.ops.label())
            .field("mode", &self.mode)
            .field("position", &self.position)
            .field("eof", &self.state.eof)
            .finish_non_exhaustive()
    }
}

/// The result of `stream_get_meta_data()`, in PHP's key order.
pub type MetaData = Vec<(String, Value)>;

impl Stream {
    /// `php_stream_alloc()`.
    pub fn new(ops: Box<dyn StreamOps>, mode: &str) -> Self {
        let number = RESOURCE_NUMBER_HOOK
            .with(std::cell::Cell::get)
            .map_or(0, |f| f());
        Self::alloc(ops, mode, number)
    }

    /// The resource number a stream made now would take, for a read that
    /// makes none ([`crate::plain::read_whole`]).
    pub(crate) fn skip_number() {
        if let Some(f) = RESOURCE_NUMBER_HOOK.with(std::cell::Cell::get) {
            f();
        }
    }

    /// `php_stream_alloc()` of a stream that takes the place of one
    /// allocated for it first (a transport that connects or accepts
    /// through a plain socket stream, then wraps its descriptor): it keeps
    /// that stream's resource `number` instead of taking one, as php-src
    /// allocates a single stream.
    pub fn new_numbered(ops: Box<dyn StreamOps>, mode: &str, number: Option<i64>) -> Self {
        match number {
            Some(n) => Self::alloc(ops, mode, n),
            None => Self::new(ops, mode),
        }
    }

    fn alloc(ops: Box<dyn StreamOps>, mode: &str, resource_number: i64) -> Self {
        let detect = crate::state::with_settings(|s| s.auto_detect_line_endings);
        Stream(Box::new(StreamData {
            ops,
            state: StreamState::new(fresh_id(), if detect { flags::DETECT_EOL } else { 0 }),
            mode: StreamMode::new(mode),
            orig_path: None,
            context: None,
            position: 0,
            chunk_size: CHUNK_SIZE,
            readbuf: Box::default(),
            readpos: 0,
            writepos: 0,
            read_filters: FilterChain::default(),
            write_filters: FilterChain::default(),
            closed: false,
            lock_flag: 0,
            is_include: false,
            ops_outside_heap: false,
            wrapper_data: None,
            wrapper_object: None,
            resource_number,
            closer: None,
        }))
    }

    /// A stream whose `ops` were allocated outside the Zend heap
    /// ([`crate::sys::persistent_if`]), as libc allocates a directory
    /// stream's `DIR`: they are freed there too.
    pub(crate) fn new_outside_heap(ops: Box<dyn StreamOps>, mode: &str) -> Self {
        let mut s = Stream::new(ops, mode);
        s.ops_outside_heap = true;
        s
    }
}

impl StreamData {
    /// The stream id (used for `Value::Stream`, user filter `$this->stream`).
    pub fn id(&self) -> u64 {
        self.state.id
    }

    /// The resource number this stream took when it was allocated.
    #[must_use]
    pub fn resource_number(&self) -> Option<i64> {
        (self.resource_number > 0).then_some(self.resource_number)
    }

    /// Gives this stream the number an inner stream allocated before it
    /// took, for a stream C allocates before its inner one.
    pub(crate) fn take_number_of(&mut self, inner: &StreamData) {
        if inner.resource_number > 0 {
            self.resource_number = inner.resource_number;
        }
    }

    /// Installs the wrapper's `stream_closer`, run after the stream's own
    /// close (`php_stream_free()` calls it once the ops are closed).
    pub fn set_wrapper_closer(&mut self, closer: Box<dyn FnOnce()>) {
        self.closer = Some(Box::new(closer));
    }

    /// Sets the wrapper the stream was opened with.
    pub fn set_wrapper(&mut self, wrapper: WrapperInfo) {
        self.state.label = label_index(wrapper.label);
        self.state.has_wrapper = true;
        self.state.is_url = wrapper.is_url;
        self.state.is_plain_files = wrapper.is_plain_files;
    }

    /// The wrapper the stream was opened with.
    pub fn wrapper(&self) -> Option<WrapperInfo> {
        self.state.has_wrapper.then(|| WrapperInfo {
            label: self.state.wrapper_label(),
            is_url: self.state.is_url,
            is_plain_files: self.state.is_plain_files,
        })
    }

    /// The ops label (`stream_type`).
    pub fn ops_label(&self) -> &'static str {
        self.ops.label()
    }

    /// [`StreamOps::runs_no_php`] of the stream's ops.
    pub fn ops_run_no_php(&self) -> bool {
        self.ops.runs_no_php()
    }

    /// [`StreamOps::writes_std_output`] of the stream's ops.
    pub fn ops_write_std_output(&self) -> bool {
        self.ops.writes_std_output()
    }

    /// Access to the ops implementation.
    pub fn ops(&self) -> &dyn StreamOps {
        &*self.ops
    }

    /// Mutable access to the ops implementation.
    pub fn ops_mut(&mut self) -> &mut dyn StreamOps {
        &mut *self.ops
    }

    /// Downcasts the ops implementation.
    pub fn ops_as<T: StreamOps>(&self) -> Option<&T> {
        self.ops.as_any().downcast_ref::<T>()
    }

    /// Mutably downcasts the ops implementation.
    pub fn ops_as_mut<T: StreamOps>(&mut self) -> Option<&mut T> {
        self.ops.as_any_mut().downcast_mut::<T>()
    }

    /// Whether a flag is set.
    pub fn has_flag(&self, flag: u32) -> bool {
        self.state.flags & flag != 0
    }

    /// Sets flags.
    pub fn add_flags(&mut self, flag: u32) {
        self.state.flags |= flag;
    }

    /// Clears flags.
    pub fn clear_flags(&mut self, flag: u32) {
        self.state.flags &= !flag;
    }

    /// Whether the stream was closed.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Number of buffered unread bytes (`unread_bytes`).
    pub fn unread_bytes(&self) -> usize {
        self.writepos - self.readpos
    }

    /// Whether the stream is seekable (`seekable` meta data).
    pub fn is_seekable(&self) -> bool {
        self.ops.can_seek() && !self.has_flag(flags::NO_SEEK)
    }

    /// Whether any filter is attached (`php_stream_is_filtered`).
    pub fn is_filtered(&self) -> bool {
        !self.read_filters.is_empty() || !self.write_filters.is_empty()
    }

    /// Whether the read loop may be greedy (plain files, memory, temp).
    fn greedy(&self) -> bool {
        self.state.is_plain_files || matches!(self.ops.label(), "MEMORY" | "TEMP")
    }

    fn filter_env(&self, chain: ChainKind) -> FilterEnv {
        FilterEnv {
            stream_id: self.state.id,
            position: self.position,
            chain,
            seek_request: None,
            eof: self.state.eof,
        }
    }

    fn apply_filter_requests(&mut self, env: &FilterEnv) {
        if let Some(pos) = env.seek_request {
            self.seek(pos, SEEK_SET);
        }
    }

    #[inline]
    fn reset_if_empty(&mut self) {
        if self.readpos == self.writepos {
            self.readpos = 0;
            self.writepos = 0;
        }
    }

    fn compact(&mut self) {
        compact_parts(&mut self.readbuf, &mut self.readpos, &mut self.writepos);
    }

    /// Copies a filtered bucket into the read buffer, growing under
    /// `memory_limit`: `false`, nothing copied, when that does not fit.
    fn append_to_readbuf(&mut self, data: &[u8]) -> bool {
        self.reset_if_empty();
        if !self.readbuf.is_empty() && self.readbuf.len() - self.writepos < data.len() {
            self.compact();
        }
        if self.readbuf.len() - self.writepos < data.len() && !self.grow_readbuf(data.len()) {
            return false;
        }
        self.readbuf[self.writepos..self.writepos + data.len()].copy_from_slice(data);
        self.writepos += data.len();
        true
    }

    /// Grows `readbuf` by at least `by` bytes (doubling when `memory_limit`
    /// allows, falling back to exact `by`): `false`, the buffer unchanged,
    /// when that does not fit.
    fn grow_readbuf(&mut self, by: usize) -> bool {
        grow_readbuf_parts(&mut self.readbuf, by)
    }

    /// Passes a read chain's output into the read buffer; when it stops
    /// fitting, the buckets left are dropped (`php_stream_bucket_delref()`).
    fn append_buckets(&mut self, out: Brigade) {
        let total: usize = out
            .iter()
            .fold(0usize, |acc, b| acc.saturating_add(b.data.len()));
        if total == 0 {
            return;
        }
        self.reset_if_empty();
        if !self.readbuf.is_empty() && self.readbuf.len() - self.writepos < total {
            self.compact();
        }
        let avail = self.readbuf.len() - self.writepos;
        if avail >= total
            || (php_memlimit::would_fit(self.readbuf.len().saturating_add(total - avail))
                && self.grow_readbuf(total - avail))
        {
            for b in out {
                let n = b.data.len();
                self.readbuf[self.writepos..self.writepos + n].copy_from_slice(&b.data);
                self.writepos += n;
            }
            return;
        }
        for b in out {
            if !self.append_to_readbuf(&b.data) {
                break;
            }
        }
    }

    fn fill_read_buffer_filtered(&mut self, size: usize) -> Result<(), OpFailed> {
        let to_read_now = size.min(self.chunk_size);
        if self.state.eof || self.writepos - self.readpos >= to_read_now {
            return Ok(());
        }
        let mut scratch = if self.chunk_size <= CHUNK_SIZE {
            Some(ScratchBuf::take(&FILTER_CHUNK, CHUNK_SIZE))
        } else {
            None
        };
        let mut large_chunk = Vec::new();
        let chunk: &mut [u8] = if let Some(s) = scratch.as_mut() {
            &mut s.buf[..self.chunk_size]
        } else {
            if !crate::util::reserve_more(&mut large_chunk, self.chunk_size) {
                return Err(OpFailed);
            }
            large_chunk.resize(self.chunk_size, 0);
            &mut large_chunk
        };
        while !self.state.eof && self.writepos - self.readpos < to_read_now {
            let justread = self.ops.read(&mut self.state, chunk);
            if let Ok(n) = justread {
                self.note_progress(n);
            }
            let (input_slice, flags) = match justread {
                Err(_) if self.writepos == self.readpos => return Err(OpFailed),
                Ok(n) if n > 0 => (
                    &chunk[..n],
                    if self.state.eof {
                        FilterFlags::FlushClose
                    } else {
                        FilterFlags::Normal
                    },
                ),
                _ => (
                    &chunk[..0],
                    if self.state.eof {
                        FilterFlags::FlushClose
                    } else {
                        FilterFlags::FlushInc
                    },
                ),
            };
            let mut env = self.filter_env(ChainKind::Read);
            let sid = env.stream_id;
            let direct_status = if let Some(f) = self.read_filters.single_mut() {
                let mut sink = ReadBufSink {
                    readbuf: &mut self.readbuf,
                    readpos: &mut self.readpos,
                    writepos: &mut self.writepos,
                };
                let saved = sink.len();
                let r = crate::diag::applying_chain(sid, || {
                    f.filter_direct(&mut env, input_slice, &mut sink, None, flags)
                });
                if matches!(r, Some(st) if st != FilterStatus::PassOn) {
                    sink.rollback(saved);
                }
                r
            } else {
                None
            };
            let status = if let Some(st) = direct_status {
                st
            } else {
                let mut input = Brigade::new();
                if !input_slice.is_empty() {
                    input.push_back(Bucket::new(input_slice));
                }
                let (st, out) = self.read_filters.run(0, &mut env, input, None, flags);
                if st == FilterStatus::PassOn {
                    self.append_buckets(out);
                }
                st
            };
            match status {
                FilterStatus::PassOn | FilterStatus::FeedMe => {}
                FilterStatus::ErrFatal => {
                    self.state.eof = true;
                    self.state.fatal_error = true;
                    crate::context::notify_completed(self.context.as_ref());
                    return Err(OpFailed);
                }
            }
            self.apply_filter_requests(&env);
            if !matches!(justread, Ok(n) if n > 0) {
                break;
            }
        }
        Ok(())
    }

    /// `php_stream_fill_read_buffer()`.
    pub fn fill_read_buffer(&mut self, size: usize) -> Result<(), OpFailed> {
        if !self.read_filters.is_empty() {
            return self.fill_read_buffer_filtered(size);
        }
        if self.writepos - self.readpos < size {
            self.reset_if_empty();
            if !self.readbuf.is_empty() && self.readbuf.len() - self.writepos < self.chunk_size {
                self.compact();
            }
            // The buffer grows by a whole chunk, exactly (a huge chunk size
            // can exceed memory_limit).
            if self.readbuf.len() - self.writepos < self.chunk_size
                && !self.grow_readbuf(self.chunk_size)
            {
                return Err(OpFailed);
            }
            let wp = self.writepos;
            let old_eof = self.state.eof;
            let r = self.ops.read(&mut self.state, &mut self.readbuf[wp..]);
            if let Ok(n) = r {
                self.writepos += n;
                self.note_progress(n);
            }
            if old_eof != self.state.eof {
                crate::context::notify_completed(self.context.as_ref());
            }
            r?;
        }
        Ok(())
    }

    /// Whether the ops are a socket (`xp_socket` / `xp_ssl`), whose reads
    /// and writes advance the context's progress notifications.
    fn is_socket(&self) -> bool {
        is_socket_label(self.ops.label())
    }

    /// `php_stream_notify_progress_increment()` after socket I/O.
    fn note_progress(&self, n: usize) {
        if n > 0 && self.context.is_some() && self.is_socket() {
            crate::context::notify_progress_increment(
                self.context.as_ref(),
                u64::try_from(n).unwrap_or(u64::MAX),
                0,
            );
        }
    }

    /// Whether a buffered read of `size` bytes on an empty read buffer may
    /// read whole `chunk_size` multiples straight from `StdioOps` without
    /// staging through `readbuf` (preserving `unread_bytes`, `feof`, and
    /// `Read of 8192 bytes failed` notices on non-readable/directory fds).
    fn can_direct_stdio_read(&self, size: usize) -> bool {
        self.read_filters.is_empty()
            && self.chunk_size > 1
            && size >= self.chunk_size
            && self.mode.contains(['r', '+'])
            && self
                .ops_as::<crate::plain::StdioOps>()
                .is_some_and(crate::plain::StdioOps::is_regular_file)
    }

    /// `php_stream_read()`: returns the number of bytes read; `Err` when
    /// nothing could be read because of an error.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, OpFailed> {
        let mut size = buf.len();
        let mut off = 0usize;
        let mut didread = 0usize;
        while size > 0 {
            if self.writepos > self.readpos {
                let toread = (self.writepos - self.readpos).min(size);
                buf[off..off + toread]
                    .copy_from_slice(&self.readbuf[self.readpos..self.readpos + toread]);
                self.readpos += toread;
                self.reset_if_empty();
                size -= toread;
                self.state.has_buffered_data = true;
                off += toread;
                didread += toread;
            }
            if size == 0 {
                break;
            }
            let toread;
            if self.read_filters.is_empty()
                && (self.has_flag(flags::NO_BUFFER) || self.chunk_size == 1)
            {
                match self.ops.read(&mut self.state, &mut buf[off..off + size]) {
                    Ok(n) => {
                        self.note_progress(n);
                        toread = n;
                    }
                    Err(e) => {
                        if didread == 0 {
                            return Err(e);
                        }
                        break;
                    }
                }
            } else if self.can_direct_stdio_read(size) {
                let direct = size - (size % self.chunk_size);
                let old_eof = self.state.eof;
                let r = self.ops.read(&mut self.state, &mut buf[off..off + direct]);
                if old_eof != self.state.eof {
                    crate::context::notify_completed(self.context.as_ref());
                }
                match r {
                    Ok(n) => {
                        self.note_progress(n);
                        toread = n;
                    }
                    Err(e) => {
                        if didread == 0 {
                            return Err(e);
                        }
                        break;
                    }
                }
            } else {
                if self.fill_read_buffer(size).is_err() {
                    if didread == 0 {
                        return Err(OpFailed);
                    }
                    break;
                }
                toread = (self.writepos - self.readpos).min(size);
                if toread > 0 {
                    buf[off..off + toread]
                        .copy_from_slice(&self.readbuf[self.readpos..self.readpos + toread]);
                    self.readpos += toread;
                    self.reset_if_empty();
                }
            }
            if toread > 0 {
                didread += toread;
                off += toread;
                size -= toread;
                self.state.has_buffered_data = true;
            } else {
                break;
            }
            if !self.greedy() {
                break;
            }
        }
        if didread > 0 {
            self.position += to_i64(didread);
            self.state.has_buffered_data = false;
        }
        Ok(didread)
    }

    /// Like [`read`](Self::read), appending up to `len` bytes directly into
    /// `out` without allocating or zero-filling an intermediate `Vec<u8>`.
    #[allow(clippy::too_many_lines)]
    pub fn read_into_buf(&mut self, len: usize, out: &mut dyn ByteBuf) -> Result<usize, OpFailed> {
        let mut size = len;
        let mut didread = 0usize;
        while size > 0 {
            if self.writepos > self.readpos {
                let toread = (self.writepos - self.readpos).min(size);
                if !out.reserve(toread) {
                    return if didread == 0 {
                        Err(OpFailed)
                    } else {
                        Ok(didread)
                    };
                }
                out.push(&self.readbuf[self.readpos..self.readpos + toread]);
                self.readpos += toread;
                self.reset_if_empty();
                size -= toread;
                self.state.has_buffered_data = true;
                didread += toread;
            }
            if size == 0 {
                break;
            }
            let toread;
            if self.read_filters.is_empty()
                && (self.has_flag(flags::NO_BUFFER) || self.chunk_size == 1)
            {
                let r = if matches!(self.ops.label(), "STDIO" | "MEMORY") {
                    if !out.reserve(size) {
                        return if didread == 0 {
                            Err(OpFailed)
                        } else {
                            Ok(didread)
                        };
                    }
                    self.ops.read_into(&mut self.state, out, size)
                } else {
                    crate::sys::read_with_bytebuf(out, size, |buf| {
                        self.ops.read(&mut self.state, buf)
                    })
                };
                match r {
                    Ok(n) => {
                        self.note_progress(n);
                        toread = n;
                    }
                    Err(e) => {
                        if didread == 0 {
                            return Err(e);
                        }
                        break;
                    }
                }
            } else if self.can_direct_stdio_read(size) {
                let direct = size - (size % self.chunk_size);
                if !out.reserve(direct) {
                    return if didread == 0 {
                        Err(OpFailed)
                    } else {
                        Ok(didread)
                    };
                }
                let old_eof = self.state.eof;
                let r = self.ops.read_into(&mut self.state, out, direct);
                if old_eof != self.state.eof {
                    crate::context::notify_completed(self.context.as_ref());
                }
                match r {
                    Ok(n) => {
                        self.note_progress(n);
                        toread = n;
                    }
                    Err(e) => {
                        if didread == 0 {
                            return Err(e);
                        }
                        break;
                    }
                }
            } else {
                if self.fill_read_buffer(size).is_err() {
                    if didread == 0 {
                        return Err(OpFailed);
                    }
                    break;
                }
                toread = (self.writepos - self.readpos).min(size);
                if toread > 0 {
                    if !out.reserve(toread) {
                        return if didread == 0 {
                            Err(OpFailed)
                        } else {
                            Ok(didread)
                        };
                    }
                    out.push(&self.readbuf[self.readpos..self.readpos + toread]);
                    self.readpos += toread;
                    self.reset_if_empty();
                }
            }
            if toread > 0 {
                didread += toread;
                size -= toread;
                self.state.has_buffered_data = true;
            } else {
                break;
            }
            if !self.greedy() {
                break;
            }
        }
        if didread > 0 {
            self.position += to_i64(didread);
            self.state.has_buffered_data = false;
        }
        Ok(didread)
    }

    /// `php_stream_read_to_str()`: one read of up to `len` bytes.
    pub fn read_vec(&mut self, len: usize) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; len];
        let n = self.read(&mut buf).ok()?;
        buf.truncate(n);
        Some(buf)
    }

    /// `php_stream_eof()`.
    pub fn eof(&mut self) -> bool {
        if self.writepos > self.readpos {
            return false;
        }
        if !self.state.eof && self.set_option(&mut StreamOption::CheckLiveness) == OPT_ERR {
            self.state.eof = true;
        }
        self.state.eof
    }

    /// `php_stream_getc()`.
    pub fn getc(&mut self) -> Option<u8> {
        let mut b = [0u8; 1];
        match self.read(&mut b) {
            Ok(1) => Some(b[0]),
            _ => None,
        }
    }

    fn locate_eol(&mut self) -> Option<usize> {
        let avail = &self.readbuf[self.readpos..self.writepos];
        if self.has_flag(flags::DETECT_EOL) {
            let cr = find_byte(avail, b'\r');
            let lf = find_byte(avail, b'\n');
            if let Some(cr) = cr {
                if lf != Some(cr + 1) && lf.is_none_or(|lf| lf >= cr) {
                    self.state.flags ^= flags::DETECT_EOL;
                    self.state.flags |= flags::EOL_MAC;
                    return Some(cr);
                }
            }
            if lf.is_some() {
                self.state.flags ^= flags::DETECT_EOL;
                return lf;
            }
            None
        } else if self.has_flag(flags::EOL_MAC) {
            find_byte(avail, b'\r')
        } else {
            find_byte(avail, b'\n')
        }
    }

    /// The loop of `_php_stream_get_line()`, appending to `out`: `false` when a
    /// filter failed for good.
    fn get_line_loop(&mut self, mut maxlen: Option<usize>, out: &mut dyn ByteBuf) -> bool {
        loop {
            let avail = self.writepos - self.readpos;
            if avail > 0 {
                let mut done = false;
                let mut cpysz = if let Some(eol) = self.locate_eol() {
                    done = true;
                    eol + 1
                } else {
                    avail
                };
                if let Some(m) = maxlen {
                    if cpysz >= m - 1 {
                        cpysz = m - 1;
                        done = true;
                    }
                } else if php_memlimit::is_pending() {
                    // Grow mode: a line without EOL can be as long as the
                    // stream. Stop once memory_limit is reached
                    // (`ZEND_HAS_OOM()`); the VM raises the fatal after
                    // the call.
                    break;
                }
                if cpysz > 0 {
                    if !out.reserve(cpysz) {
                        break;
                    }
                    out.push(&self.readbuf[self.readpos..self.readpos + cpysz]);
                    self.position += to_i64(cpysz);
                    self.readpos += cpysz;
                    self.reset_if_empty();
                    if let Some(m) = maxlen.as_mut() {
                        *m -= cpysz;
                    }
                }
                if done {
                    break;
                }
            } else if self.state.eof {
                break;
            } else {
                let toread = match maxlen {
                    None => self.chunk_size,
                    Some(m) => (m - 1).min(self.chunk_size),
                };
                if self.fill_read_buffer(toread).is_err() && self.state.fatal_error {
                    return false;
                }
                if self.writepos == self.readpos {
                    break;
                }
            }
        }
        true
    }

    /// [`get_line`](Self::get_line) without a `Vec` of the line: `single` gets
    /// a line that lies whole in the read buffer (most do) where it is, and
    /// `finish` one that spans reads, collected in `make_buf()`.
    ///
    /// The stream's state (position, EOF, the end of line detected) moves
    /// exactly as in [`get_line`](Self::get_line).
    pub fn get_line_with<B: ByteBuf, R>(
        &mut self,
        maxlen: Option<usize>,
        single: impl FnOnce(&[u8]) -> R,
        make_buf: impl FnOnce() -> B,
        finish: impl FnOnce(B) -> R,
    ) -> Option<R> {
        if maxlen == Some(0) {
            return None;
        }
        if self.writepos == self.readpos {
            if self.state.eof {
                return None;
            }
            let toread = maxlen.map_or(self.chunk_size, |m| (m - 1).min(self.chunk_size));
            if self.fill_read_buffer(toread).is_err() && self.state.fatal_error {
                return None;
            }
            if self.writepos == self.readpos {
                return None;
            }
        }
        let eol = self.locate_eol();
        let mut done = eol.is_some();
        let mut cpysz = eol.map_or(self.writepos - self.readpos, |eol| eol + 1);
        if let Some(m) = maxlen {
            if cpysz >= m - 1 {
                cpysz = m - 1;
                done = true;
            }
            if cpysz == 0 {
                return None;
            }
        } else if php_memlimit::is_pending() || php_memlimit::try_reserve(cpysz).is_err() {
            return None;
        }
        if done || self.state.eof {
            let start = self.readpos;
            self.position += to_i64(cpysz);
            self.readpos += cpysz;
            let line = single(&self.readbuf[start..start + cpysz]);
            self.reset_if_empty();
            return Some(line);
        }
        let mut out = make_buf();
        let whole = self.get_line_loop(maxlen, &mut out);
        (whole && !out.is_empty()).then(|| finish(out))
    }

    /// `php_stream_get_line()`: `fgets()`. `maxlen` is the C buffer size
    /// (`fgets($fp, $length)` passes `$length`, so at most `maxlen - 1`
    /// bytes are returned); `None` reads a whole line.
    pub fn get_line(&mut self, maxlen: Option<usize>) -> Option<Vec<u8>> {
        self.get_line_with(maxlen, <[u8]>::to_vec, Vec::new, |line| line)
    }

    fn search_delim(&self, maxlen: usize, skiplen: usize, delim: &[u8]) -> Option<usize> {
        let seek_len = (self.writepos - self.readpos).min(maxlen);
        if seek_len <= skiplen {
            return None;
        }
        let hay = &self.readbuf[self.readpos + skiplen..self.readpos + seek_len];
        crate::util::find_bytes(hay, delim).map(|p| p + skiplen)
    }

    /// `php_stream_get_record()`, `stream_get_line()`: appends the record to
    /// `out`; `false` when there is none (an empty record is one).
    pub fn get_record_into(&mut self, maxlen: usize, delim: &[u8], out: &mut dyn ByteBuf) -> bool {
        if maxlen == 0 {
            return false;
        }
        let has_delim = !delim.is_empty();
        let mut found = if has_delim {
            self.search_delim(maxlen, 0, delim)
        } else {
            None
        };
        let mut buffered_len = self.writepos - self.readpos;
        while found.is_none() && buffered_len < maxlen {
            let to_read_now = (maxlen - buffered_len).min(self.chunk_size);
            if self.fill_read_buffer(buffered_len + to_read_now).is_err() && self.state.fatal_error
            {
                return false;
            }
            let just_read = (self.writepos - self.readpos) - buffered_len;
            if just_read == 0 {
                break;
            }
            if has_delim {
                let skip = buffered_len.saturating_sub(delim.len() - 1);
                found = self.search_delim(maxlen, skip, delim);
                if found.is_some() {
                    break;
                }
            }
            buffered_len += just_read;
        }
        let buffered = self.writepos - self.readpos;
        let tent = if let Some(f) = found {
            f
        } else if !has_delim && buffered >= maxlen {
            maxlen
        } else if (buffered < maxlen && !self.state.eof) || (buffered == 0 && self.state.eof) {
            return false;
        } else {
            buffered.min(maxlen)
        };
        if tent > 0 {
            if !out.reserve(tent) {
                return false;
            }
            out.push(&self.readbuf[self.readpos..self.readpos + tent]);
            self.readpos += tent;
            self.position += to_i64(tent);
            self.state.has_buffered_data = false;
        }
        if found.is_some() {
            self.readpos += delim.len();
            self.position += to_i64(delim.len());
        }
        self.reset_if_empty();
        true
    }

    /// [`get_record_into`](Self::get_record_into) a `Vec`.
    pub fn get_record(&mut self, maxlen: usize, delim: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        self.get_record_into(maxlen, delim, &mut out).then_some(out)
    }

    fn write_buffer(&mut self, buf: &[u8]) -> Result<usize, OpFailed> {
        let mut target = WriteTarget {
            ops: &mut *self.ops,
            state: &mut self.state,
            position: &mut self.position,
            readpos: &mut self.readpos,
            writepos: &mut self.writepos,
            chunk_size: self.chunk_size,
            context: self.context.as_ref(),
        };
        target.write_buffer(buf)
    }

    fn write_filtered(
        &mut self,
        buf: Option<&[u8]>,
        flags: FilterFlags,
    ) -> Result<usize, OpFailed> {
        let mut consumed = 0usize;
        let mut env = self.filter_env(ChainKind::Write);
        let sid = env.stream_id;
        let direct = if let Some(f) = self.write_filters.single_mut() {
            let flush_on_full = self.ops.runs_no_php() && f.label() == "zlib.deflate";
            let mut sink = WriteScratchSink {
                target: WriteTarget {
                    ops: &mut *self.ops,
                    state: &mut self.state,
                    position: &mut self.position,
                    readpos: &mut self.readpos,
                    writepos: &mut self.writepos,
                    chunk_size: self.chunk_size,
                    context: self.context.as_ref(),
                },
                scratch: ScratchBuf::take(&WRITE_FILTER_SCRATCH, WRITE_FILTER_SCRATCH_LEN),
                overflow: None,
                len: 0,
                flush_on_full,
                write_err: false,
            };
            let input_slice = buf.unwrap_or(&[]);
            let r = crate::diag::applying_chain(sid, || {
                f.filter_direct(&mut env, input_slice, &mut sink, Some(&mut consumed), flags)
            });
            r.map(|status| match status {
                FilterStatus::PassOn => {
                    sink.flush_pending();
                    if sink.write_err {
                        Err(OpFailed)
                    } else {
                        Ok(consumed)
                    }
                }
                FilterStatus::ErrFatal => Err(OpFailed),
                FilterStatus::FeedMe => Ok(consumed),
            })
        } else {
            None
        };
        let result = if let Some(r) = direct {
            r
        } else {
            let mut input = Brigade::new();
            if let Some(b) = buf {
                input.push_back(Bucket::new(b));
            }
            let (status, out) =
                self.write_filters
                    .run(0, &mut env, input, Some(&mut consumed), flags);
            let mut r = Ok(consumed);
            match status {
                FilterStatus::PassOn => {
                    for b in out {
                        if self.write_buffer(&b.data).is_err() {
                            r = Err(OpFailed);
                        }
                    }
                }
                FilterStatus::ErrFatal => r = Err(OpFailed),
                FilterStatus::FeedMe => {}
            }
            r
        };
        self.apply_filter_requests(&env);
        result
    }

    /// `php_stream_write()`. Emits "Stream is not writable" for read-only
    /// ops.
    pub fn write(&mut self, buf: &[u8]) -> Result<usize, OpFailed> {
        if buf.is_empty() {
            return Ok(0);
        }
        if !self.ops.can_write() {
            self.state
                .notice(StreamErrorCode::NotWritable, "Stream is not writable");
            return Err(OpFailed);
        }
        let r = if self.write_filters.is_empty() {
            self.write_buffer(buf)
        } else {
            self.write_filtered(Some(buf), FilterFlags::Normal)
        };
        if !matches!(r, Ok(0)) {
            self.state.flags |= flags::WAS_WRITTEN;
        }
        r
    }

    /// `php_stream_puts()`.
    pub fn puts(&mut self, s: &[u8]) -> bool {
        !s.is_empty()
            && matches!(self.write(s), Ok(n) if n > 0)
            && matches!(self.write(b"\n"), Ok(n) if n > 0)
    }

    fn flush_ex(&mut self, closing: bool) -> i32 {
        if !self.write_filters.is_empty() && self.ops.can_write() {
            let _ = self.write_filtered(
                None,
                if closing {
                    FilterFlags::FlushClose
                } else {
                    FilterFlags::FlushInc
                },
            );
        }
        self.state.flags &= !flags::WAS_WRITTEN;
        self.ops.flush(&mut self.state)
    }

    /// `php_stream_flush()`; returns 0 on success.
    pub fn flush(&mut self) -> i32 {
        self.flush_ex(false)
    }

    /// `php_stream_tell()`.
    pub fn tell(&self) -> i64 {
        self.position
    }

    fn filters_seekable(chain: &FilterChain, start: bool, kind: ChainKind) -> bool {
        for f in chain.iter() {
            let s = match kind {
                ChainKind::Read => f.filter.read_seekable(),
                ChainKind::Write => f.filter.write_seekable(),
            };
            if s == Seekable::Never {
                diag::warning(format!(
                    "Stream filter {} is never seekable",
                    f.filter.label()
                ));
                return false;
            }
            if !start && s == Seekable::Start {
                diag::warning(format!(
                    "Stream filter {} is seekable only to start position",
                    f.filter.label()
                ));
                return false;
            }
        }
        true
    }

    fn filters_seek(&mut self, start: bool, offset: i64, whence: i32) -> bool {
        for kind in [ChainKind::Write, ChainKind::Read] {
            let mut env = self.filter_env(kind);
            let chain = match kind {
                ChainKind::Read => &mut self.read_filters,
                ChainKind::Write => &mut self.write_filters,
            };
            for f in chain.iter_mut() {
                let s = match kind {
                    ChainKind::Read => f.filter.read_seekable(),
                    ChainKind::Write => f.filter.write_seekable(),
                };
                if ((s == Seekable::Start && start) || s == Seekable::Check)
                    && !f.filter.seek(&mut env, offset, whence)
                {
                    diag::warning(format!(
                        "Stream filter seeking for {} failed",
                        f.filter.label()
                    ));
                    return false;
                }
            }
        }
        true
    }

    /// `php_stream_seek()`; returns 0 on success, -1 on failure.
    pub fn seek(&mut self, offset: i64, whence: i32) -> i32 {
        let mut offset = offset;
        let mut whence = whence;
        let start = whence == SEEK_SET && offset == 0;
        if !self.write_filters.is_empty() {
            self.flush();
            if !Self::filters_seekable(&self.write_filters, start, ChainKind::Write) {
                return -1;
            }
        }
        if !self.read_filters.is_empty()
            && !Self::filters_seekable(&self.read_filters, start, ChainKind::Read)
        {
            return -1;
        }
        let avail = to_i64(self.writepos - self.readpos);
        if !self.has_flag(flags::NO_BUFFER) {
            match whence {
                SEEK_CUR if offset > 0 && offset <= avail => {
                    self.readpos += usize::try_from(offset).unwrap_or(0);
                    self.reset_if_empty();
                    self.position += offset;
                    self.state.eof = false;
                    self.state.fatal_error = false;
                    return if self.filters_seek(start, offset, whence) {
                        0
                    } else {
                        -1
                    };
                }
                SEEK_SET if offset > self.position && offset <= self.position + avail => {
                    self.readpos += usize::try_from(offset - self.position).unwrap_or(0);
                    self.reset_if_empty();
                    self.position = offset;
                    self.state.eof = false;
                    self.state.fatal_error = false;
                    return if self.filters_seek(start, offset, whence) {
                        0
                    } else {
                        -1
                    };
                }
                _ => {}
            }
        }
        if self.ops.can_seek() && !self.has_flag(flags::NO_SEEK) {
            match whence {
                SEEK_CUR => {
                    offset = self.position.saturating_add(offset);
                    whence = SEEK_SET;
                    if offset < 0 {
                        return -1;
                    }
                }
                SEEK_SET if offset < 0 => return -1,
                _ => {}
            }
            let mut pos = self.position;
            let ok = self.ops.seek(&mut self.state, offset, whence, &mut pos);
            self.position = pos;
            if !self.has_flag(flags::NO_SEEK) || ok {
                if ok {
                    self.state.eof = false;
                    self.state.fatal_error = false;
                }
                self.readpos = 0;
                self.writepos = 0;
                let ret = if ok { 0 } else { -1 };
                return if self.filters_seek(start, offset, whence) {
                    ret
                } else {
                    -1
                };
            }
        }
        if whence == SEEK_CUR && offset >= 0 {
            let mut tmp = [0u8; 1024];
            while offset > 0 {
                let n = usize::try_from(offset).unwrap_or(usize::MAX).min(tmp.len());
                match self.read(&mut tmp[..n]) {
                    Ok(r) if r > 0 => offset -= to_i64(r),
                    _ => return -1,
                }
            }
            self.state.eof = false;
            self.state.fatal_error = false;
            return 0;
        }
        self.state.warn(
            StreamErrorCode::SeekNotSupported,
            "Stream does not support seeking",
        );
        -1
    }

    /// Calls the ops' seek directly (no buffer handling), returning the
    /// new offset on success.
    pub fn raw_seek(&mut self, offset: i64, whence: i32) -> Option<i64> {
        let mut p = self.position;
        self.ops
            .seek(&mut self.state, offset, whence, &mut p)
            .then_some(p)
    }

    /// `php_stream_rewind()`.
    pub fn rewind(&mut self) -> i32 {
        self.seek(0, SEEK_SET)
    }

    /// `php_stream_set_option()`.
    pub fn set_option(&mut self, opt: &mut StreamOption<'_>) -> i64 {
        let ret = self.ops.set_option(&mut self.state, opt);
        if ret == OPT_NOTIMPL {
            match opt {
                StreamOption::ChunkSize(size) => {
                    let old = i64::try_from(self.chunk_size.min(i32::MAX as usize)).unwrap_or(0);
                    self.chunk_size = *size;
                    return old;
                }
                StreamOption::ReadBuffer(mode, _) => {
                    if *mode == BufferMode::None {
                        self.state.flags |= flags::NO_BUFFER;
                    } else {
                        self.state.flags &= !flags::NO_BUFFER;
                    }
                    return OPT_OK;
                }
                _ => {}
            }
        }
        ret
    }

    /// `php_stream_set_chunk_size()`: returns the previous chunk size.
    pub fn set_chunk_size(&mut self, size: usize) -> i64 {
        self.set_option(&mut StreamOption::ChunkSize(size))
    }

    /// `php_stream_truncate_supported()`.
    pub fn truncate_supported(&mut self) -> bool {
        self.set_option(&mut StreamOption::TruncateSupported) == OPT_OK
    }

    /// `php_stream_truncate_set_size()`; returns 0 on success.
    pub fn truncate(&mut self, size: i64) -> i64 {
        self.set_option(&mut StreamOption::TruncateSetSize(size))
    }

    /// `php_stream_supports_lock()`.
    pub fn supports_lock(&mut self) -> bool {
        self.set_option(&mut StreamOption::LockSupported) == OPT_OK
    }

    /// `php_stream_lock()`; returns 0 on success.
    pub fn lock(&mut self, op: i32) -> i64 {
        self.set_option(&mut StreamOption::Locking(op))
    }

    /// `php_stream_sync()`.
    pub fn sync(&mut self, data_only: bool) -> i64 {
        self.set_option(&mut StreamOption::Sync(data_only))
    }

    /// `php_stream_sync_supported()`.
    pub fn sync_supported(&mut self) -> bool {
        self.set_option(&mut StreamOption::SyncSupported) == OPT_OK
    }

    /// `php_stream_stat()`.
    pub fn stat(&mut self) -> Option<StatBuf> {
        self.ops.stat(&mut self.state)
    }

    /// Casts to a file descriptor (`php_stream_cast`). With
    /// `report_errors` false this is a capability check.
    pub fn cast(&mut self, kind: CastAs, report_errors: bool) -> Option<RawFd> {
        self.cast_ex(kind, report_errors, report_errors)
    }

    /// `php_stream_cast(stream, kind, &fd, 0)`: a real cast (a user
    /// stream's `stream_cast()` is called, and reports its absence;
    /// `php://temp` moves to a file) whose own failure is not reported.
    pub fn cast_unreported(&mut self, kind: CastAs) -> Option<RawFd> {
        self.cast_ex(kind, false, true)
    }

    /// `_php_stream_cast()`: `show_err` is its last argument, `real` says
    /// whether it was given somewhere to put the result (`ret != NULL`).
    fn cast_ex(&mut self, kind: CastAs, show_err: bool, real: bool) -> Option<RawFd> {
        // `_php_stream_cast()`: "synchronize our buffer (if possible)", so
        // the descriptor is at the stream's position with nothing buffered.
        if kind != CastAs::FdForSelect {
            self.flush();
            if self.ops.can_seek() && !self.has_flag(flags::NO_SEEK) {
                let mut dummy = self.position;
                self.ops
                    .seek(&mut self.state, self.position, SEEK_SET, &mut dummy);
                self.readpos = 0;
                self.writepos = 0;
            }
        }
        // `PHP_STREAM_AS_STDIO`: only an unfiltered plain file is asked
        // for its own `FILE`. Any other stream becomes one through
        // `fopencookie()`, which cannot fail for the stream's sake: the
        // caller makes that `FILE` (no descriptor, and nothing to report).
        if kind == CastAs::Stdio && (self.ops.label() != "STDIO" || self.is_filtered()) {
            return None;
        }
        if self.is_filtered() && kind != CastAs::FdForSelect {
            if show_err {
                diag::warning("Cannot cast a filtered stream on this system");
            }
            return None;
        }
        let r = self.ops.cast(&mut self.state, kind, real);
        match r {
            Some(_) => {
                let unread = self.writepos - self.readpos;
                if real && unread > 0 && kind != CastAs::FdForSelect {
                    self.state.warn_nt(
                        StreamErrorCode::BufferedDataLost,
                        format!("{unread} bytes of buffered data lost during stream conversion!"),
                    );
                }
            }
            None if show_err => {
                let name = match kind {
                    CastAs::Stdio => "STDIO FILE*",
                    CastAs::Fd => "File Descriptor",
                    CastAs::SocketFd => "Socket Descriptor",
                    CastAs::FdForSelect => "select()able descriptor",
                };
                self.state.warn(
                    StreamErrorCode::CastNotSupported,
                    format!(
                        "Cannot represent a stream of type {} as a {name}",
                        self.ops.label()
                    ),
                );
            }
            None => {}
        }
        r
    }

    /// `stream_isatty()` / `posix_isatty()` on the stream.
    pub fn isatty(&mut self) -> bool {
        self.any_fd().is_some_and(crate::sys::isatty)
    }

    /// `php_stream_can_cast()`: whether the stream can be cast to `kind`,
    /// asked without the buffer sync a real cast makes.
    pub fn can_cast(&mut self, kind: CastAs) -> bool {
        if self.is_filtered() && kind != CastAs::FdForSelect {
            return false;
        }
        self.ops.cast(&mut self.state, kind, false).is_some()
    }

    /// The descriptor `stream_isatty()` and `posix_isatty()` use: a
    /// `select()`able one if the stream can give one, else a plain one,
    /// each kind tried with [`Stream::can_cast`] first, so a stream that
    /// cannot be cast is neither flushed nor repositioned.
    pub fn any_fd(&mut self) -> Option<RawFd> {
        if self.can_cast(CastAs::FdForSelect) {
            self.cast(CastAs::FdForSelect, false)
        } else if self.can_cast(CastAs::Fd) {
            self.cast(CastAs::Fd, false)
        } else {
            None
        }
    }

    /// Reads the next directory entry (`php_stream_readdir`).
    pub fn readdir(&mut self) -> Option<Vec<u8>> {
        self.ops.readdir(&mut self.state)
    }

    /// Whether the entry [`Stream::readdir`] returned last is a directory
    /// (`Some(false)`: a regular file), where reading it said.
    pub fn entry_is_dir(&self) -> Option<bool> {
        self.ops.entry_is_dir()
    }

    /// Whether a user wrapper made the stream: its operations run PHP code.
    #[must_use]
    pub fn is_userspace(&self) -> bool {
        self.ops.is_userspace()
    }

    /// `rewinddir()`.
    pub fn rewinddir(&mut self) -> i32 {
        let mut pos = 0;
        if self.ops.seek(&mut self.state, 0, SEEK_SET, &mut pos) {
            self.position = 0;
            0
        } else {
            -1
        }
    }

    /// `_php_stream_passthru()`: copies the rest of the stream to `out`;
    /// returns the number of bytes passed (or `Err` when the first read
    /// failed).
    pub fn passthru(&mut self, out: &mut dyn FnMut(&[u8])) -> Result<usize, OpFailed> {
        let mut buf = vec![0u8; 8192];
        let mut count = 0;
        loop {
            match self.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    out(&buf[..n]);
                    count += n;
                }
                Err(e) => {
                    if count == 0 {
                        return Err(e);
                    }
                    break;
                }
            }
        }
        Ok(count)
    }

    /// `_php_stream_copy_to_mem()`: reads up to `maxlen` bytes (`None` for
    /// everything). Returns `None` when nothing was read (PHP returns an
    /// empty string in that case at the call sites).
    pub fn copy_to_mem(&mut self, maxlen: Option<usize>) -> Option<Vec<u8>> {
        let mut result = Vec::new();
        self.copy_to(maxlen, &mut result).then_some(result)
    }

    /// Unbounded `copy_to` with a single read filter: streams raw chunks from
    /// `FILTER_CHUNK` straight through `filter_direct` into `out` (bypassing
    /// `readbuf`, `Brigade`, and `COPY_SCRATCH`). Returns `Some(ok)` when the
    /// direct path handled the stream, or `None` if the filter does not
    /// implement `filter_direct` (with the first chunk already run via the
    /// brigade chain into `self.readbuf`).
    #[allow(clippy::too_many_lines)]
    fn copy_to_direct_filter(
        &mut self,
        out: &mut dyn ByteBuf,
        len: &mut usize,
        size: Option<i64>,
    ) -> Option<bool> {
        let mut reads = CopyReads {
            buflen: size.map_or(0, |n| {
                usize::try_from(n.saturating_sub(self.position)).unwrap_or(0)
            }) + CHUNK_SIZE,
            chunk_size: self.chunk_size,
            greedy: self.greedy(),
            len: 0,
            did: 0,
            size: 0,
            filled: 0,
        };
        reads.next(self.writepos - self.readpos);
        if self.writepos > self.readpos {
            let avail = self.writepos - self.readpos;
            if !out.reserve(avail) {
                return Some(false);
            }
            out.push(&self.readbuf[self.readpos..self.writepos]);
            self.readpos = 0;
            self.writepos = 0;
            self.position += to_i64(avail);
            *len += avail;
        }
        if self.state.eof {
            return Some(*len > 0);
        }
        let mut scratch = if self.chunk_size <= CHUNK_SIZE {
            Some(ScratchBuf::take(&FILTER_CHUNK, CHUNK_SIZE))
        } else {
            None
        };
        let mut large_chunk = Vec::new();
        let chunk: &mut [u8] = if let Some(s) = scratch.as_mut() {
            &mut s.buf[..self.chunk_size]
        } else {
            if !crate::util::reserve_more(&mut large_chunk, self.chunk_size) {
                return Some(false);
            }
            large_chunk.resize(self.chunk_size, 0);
            &mut large_chunk
        };
        while !self.state.eof {
            let justread = self.ops.read(&mut self.state, chunk);
            if let Ok(n) = justread {
                self.note_progress(n);
            }
            let (input_slice, flags) = match justread {
                Err(_) => break,
                Ok(n) if n > 0 => (
                    &chunk[..n],
                    if self.state.eof {
                        FilterFlags::FlushClose
                    } else {
                        FilterFlags::Normal
                    },
                ),
                _ => (
                    &chunk[..0],
                    if self.state.eof {
                        FilterFlags::FlushClose
                    } else {
                        FilterFlags::FlushInc
                    },
                ),
            };
            let mut env = self.filter_env(ChainKind::Read);
            let sid = env.stream_id;
            let saved = out.len();
            let direct_status = if let Some(f) = self.read_filters.single_mut() {
                let mut sink = crate::sys::ByteBufSink::new(out);
                let r = crate::diag::applying_chain(sid, || {
                    f.filter_direct(&mut env, input_slice, &mut sink, None, flags)
                });
                if matches!(r, Some(st) if st != FilterStatus::PassOn) {
                    sink.rollback(saved);
                }
                r
            } else {
                None
            };
            let Some(status) = direct_status else {
                let mut input = Brigade::new();
                if !input_slice.is_empty() {
                    input.push_back(Bucket::new(input_slice));
                }
                let (st, out_brigade) = self.read_filters.run(0, &mut env, input, None, flags);
                match st {
                    FilterStatus::PassOn => self.append_buckets(out_brigade),
                    FilterStatus::FeedMe => {}
                    FilterStatus::ErrFatal => {
                        self.state.eof = true;
                        self.state.fatal_error = true;
                        crate::context::notify_completed(self.context.as_ref());
                        return Some(*len > 0);
                    }
                }
                self.apply_filter_requests(&env);
                // The rest of the read this chunk began, which leaves its data
                // in the read buffer when it fails.
                return match self.fill_read_buffer_filtered(reads.size) {
                    Ok(()) => None,
                    Err(OpFailed) => Some(*len > 0),
                };
            };
            match status {
                FilterStatus::PassOn => {
                    let produced = out.len() - saved;
                    *len += produced;
                    self.position += to_i64(produced);
                    if php_memlimit::is_pending() {
                        return Some(false);
                    }
                    reads.produced(produced);
                }
                FilterStatus::FeedMe => {
                    if php_memlimit::is_pending() {
                        return Some(false);
                    }
                }
                FilterStatus::ErrFatal => {
                    self.state.eof = true;
                    self.state.fatal_error = true;
                    crate::context::notify_completed(self.context.as_ref());
                    // What the failed read had so far stays in the read
                    // buffer.
                    let kept = reads.filled;
                    if kept > 0 {
                        let tail = out.take_tail(kept);
                        let mut back = Brigade::new();
                        back.push_back(Bucket::new(tail));
                        self.append_buckets(back);
                        *len -= kept;
                        self.position -= to_i64(kept);
                    }
                    break;
                }
            }
            self.apply_filter_requests(&env);
            if !matches!(justread, Ok(n) if n > 0) {
                break;
            }
        }
        self.state.has_buffered_data = false;
        Some(*len > 0)
    }

    /// [`copy_to_mem`](Self::copy_to_mem) into the empty `out`; `false`
    /// when nothing was read.
    #[allow(clippy::too_many_lines)]
    pub fn copy_to(&mut self, maxlen: Option<usize>, out: &mut dyn ByteBuf) -> bool {
        if maxlen == Some(0) {
            return true;
        }
        if let Some(max) = maxlen.filter(|m| *m < 4 * CHUNK_SIZE) {
            let mut len = 0;
            if self.writepos > self.readpos {
                let ahead = (self.writepos - self.readpos).min(max);
                if !out.reserve(ahead) {
                    return false;
                }
                out.push(&self.readbuf[self.readpos..self.readpos + ahead]);
                self.readpos += ahead;
                self.reset_if_empty();
                self.position += to_i64(ahead);
                len = ahead;
                if len == max {
                    return true;
                }
            }
            // Read into a buffer kept for the purpose, then copied at the
            // length read: a zeroed one of `max` bytes per call
            // (`file_get_contents($f, false, null, 0, 8192)` for every
            // plugin header WordPress reads) cost ~8,500 instructions.
            let mut scratch = ScratchBuf::take(&COPY_SCRATCH, 4 * CHUNK_SIZE);
            let mut got = 0;
            let rem = max - len;
            while got < rem && !self.eof() {
                match self.read(&mut scratch.buf[got..rem]) {
                    Ok(n) if n > 0 => got += n,
                    _ => break,
                }
            }
            if got > 0 {
                if !out.reserve(got) {
                    return false;
                }
                out.push(&scratch.buf[..got]);
                len += got;
            }
            return len > 0;
        }
        // "Avoid many reallocs by allocating a good-sized chunk to begin
        // with, if we can": the stream's size (`php_stream_stat`; a user
        // wrapper's `stream_stat()` runs, and one without that method is
        // told so, "... is not implemented!") from the position on is read
        // straight into the result. php-src's buffer has a chunk more, so
        // that the read meeting the end returns 0; here a small probe does
        // that, the chunk never filled with zeros first. A file that has
        // more than its size said, and any other stream, reads chunk by
        // chunk.
        let stat = self.stat();
        // (Only a plain file without read filters: other streams' reads are
        // seen, by a user wrapper's `stream_read()`, and keep php-src's
        // sizes.)
        let plain = self.ops.label() == "STDIO" && self.read_filters.is_empty();
        let known = match stat {
            Some(sb) if plain && sb.size > 0 => {
                usize::try_from((sb.size - self.position).max(0)).unwrap_or(0)
            }
            _ => 0,
        };
        let first = maxlen.map_or(known, |m| m.min(known));
        let mut len = 0;
        if first > 0 {
            // (php-src's size, which the memory_limit message names.)
            if !out.reserve(first + CHUNK_SIZE) {
                // memory_limit: the result buffer cannot be had.
                return false;
            }
            // What was read ahead first, then the file itself.
            let ahead = (self.writepos - self.readpos).min(first);
            if ahead > 0 {
                out.push(&self.readbuf[self.readpos..self.readpos + ahead]);
                self.readpos += ahead;
                self.reset_if_empty();
                len = ahead;
            }
            // (The size of the read is seen where it fails: a directory's
            // "Read of N bytes failed".)
            let room = if maxlen.is_none() {
                first + CHUNK_SIZE
            } else {
                first
            };
            while len < first {
                match self.ops.read_into(&mut self.state, out, room - len) {
                    Ok(n) if n > 0 => len += n,
                    _ => break,
                }
            }
            self.position += to_i64(len);
            self.state.has_buffered_data = false;
            if len < first || maxlen == Some(len) {
                return len > 0;
            }
            let mut probe = [0u8; 64];
            let want = maxlen.map_or(probe.len(), |m| (m - len).min(probe.len()));
            match self.read(&mut probe[..want]) {
                Ok(n) if n > 0 => {
                    out.push(&probe[..n]);
                    len += n;
                }
                _ => return true,
            }
        }
        if maxlen.is_none() && self.read_filters.len() == 1 {
            if let Some(ok) =
                self.copy_to_direct_filter(out, &mut len, stat.map(|sb| sb.size).filter(|n| *n > 0))
            {
                return ok;
            }
        }
        // (The buffer kept for the purpose, as above.)
        let mut scratch = ScratchBuf::take(&COPY_SCRATCH, 4 * CHUNK_SIZE);
        loop {
            if self.writepos > self.readpos {
                let avail = self.writepos - self.readpos;
                let take = match maxlen {
                    Some(m) => avail.min(m - len),
                    None => avail,
                };
                if take == 0 {
                    break;
                }
                if !out.reserve(take) {
                    return false;
                }
                out.push(&self.readbuf[self.readpos..self.readpos + take]);
                self.readpos += take;
                self.reset_if_empty();
                self.position += to_i64(take);
                len += take;
                if maxlen == Some(len) {
                    break;
                }
                continue;
            }
            let want = match maxlen {
                Some(m) => (m - len).min(CHUNK_SIZE),
                None => CHUNK_SIZE,
            };
            if want == 0 {
                break;
            }
            match self.read(&mut scratch.buf[..want]) {
                Ok(n) if n > 0 => {
                    if !out.reserve(n) {
                        // memory_limit: the result buffer cannot grow.
                        return false;
                    }
                    out.push(&scratch.buf[..n]);
                    len += n;
                }
                _ => break,
            }
        }
        len > 0
    }

    /// Attaches a filter. Appending to the read chain winds any buffered
    /// data through it (`php_stream_filter_append_ex`); on failure the
    /// filter is detached again and `None` returned.
    pub fn append_filter(
        &mut self,
        kind: ChainKind,
        filter: Box<dyn StreamFilter>,
    ) -> Option<FilterId> {
        match kind {
            ChainKind::Write => Some(self.write_filters.push_back(filter)),
            ChainKind::Read => {
                let id = self.read_filters.push_back(filter);
                if self.writepos > self.readpos {
                    let data = self.readbuf[self.readpos..self.writepos].to_vec();
                    let mut env = self.filter_env(ChainKind::Read);
                    let mut consumed = 0usize;
                    let mut input = Brigade::new();
                    input.push_back(Bucket::new(data));
                    let mut out = Brigade::new();
                    let f = self
                        .read_filters
                        .last_mut()
                        .expect("the filter just appended");
                    let sid = env.stream_id;
                    let mut status = crate::diag::applying_chain(sid, || {
                        f.filter(
                            &mut env,
                            &mut input,
                            &mut out,
                            Some(&mut consumed),
                            FilterFlags::Normal,
                        )
                    });
                    if self.readpos + consumed > self.writepos {
                        status = FilterStatus::ErrFatal;
                    }
                    match status {
                        FilterStatus::ErrFatal => {
                            self.state.warn(
                                StreamErrorCode::FilterFailed,
                                "Filter failed to process pre-buffered data",
                            );
                            if let Some(mut f) = self.read_filters.remove(id) {
                                f.close();
                            }
                            return None;
                        }
                        FilterStatus::FeedMe => {
                            self.readpos = 0;
                            self.writepos = 0;
                        }
                        FilterStatus::PassOn => {
                            self.readpos = 0;
                            self.writepos = 0;
                            self.append_buckets(out);
                        }
                    }
                }
                Some(id)
            }
        }
    }

    /// Prepends a filter (`php_stream_filter_prepend`).
    pub fn prepend_filter(&mut self, kind: ChainKind, filter: Box<dyn StreamFilter>) -> FilterId {
        match kind {
            ChainKind::Read => self.read_filters.push_front(filter),
            ChainKind::Write => self.write_filters.push_front(filter),
        }
    }

    /// Which chain a filter is on.
    pub fn filter_chain_of(&self, id: FilterId) -> Option<ChainKind> {
        if self.read_filters.position(id).is_some() {
            Some(ChainKind::Read)
        } else if self.write_filters.position(id).is_some() {
            Some(ChainKind::Write)
        } else {
            None
        }
    }

    /// `php_stream_filter_flush()` from the filter `id` onwards.
    pub fn flush_filter(&mut self, id: FilterId, finish: bool) -> bool {
        let Some(kind) = self.filter_chain_of(id) else {
            return false;
        };
        let flags = if finish {
            FilterFlags::FlushClose
        } else {
            FilterFlags::FlushInc
        };
        let mut env = self.filter_env(kind);
        let chain = match kind {
            ChainKind::Read => &mut self.read_filters,
            ChainKind::Write => &mut self.write_filters,
        };
        let Some(start) = chain.position(id) else {
            return false;
        };
        let mut inp = Brigade::new();
        let mut fl = flags;
        for f in chain.iter_mut().skip(start) {
            let mut out = Brigade::new();
            match f.filter.filter(&mut env, &mut inp, &mut out, None, fl) {
                FilterStatus::FeedMe => return true,
                FilterStatus::ErrFatal => return false,
                FilterStatus::PassOn => {}
            }
            inp = out;
            fl = FilterFlags::Normal;
        }
        let total: usize = inp.iter().map(|b| b.data.len()).sum();
        if total == 0 {
            return true;
        }
        match kind {
            ChainKind::Read => {
                if self.readpos > 0 {
                    self.compact();
                }
                self.append_buckets(inp);
            }
            ChainKind::Write => {
                for b in inp {
                    if let Ok(n) = self.ops.write(&mut self.state, &b.data) {
                        self.position += to_i64(n);
                    }
                }
            }
        }
        self.apply_filter_requests(&env);
        true
    }

    /// `stream_filter_remove()`: flushes the filter (finishing) and removes
    /// it. Returns false when the flush failed (PHP warns "Unable to flush
    /// filter, not removing" in the VM glue) or the filter is unknown.
    pub fn remove_filter(&mut self, id: FilterId) -> bool {
        if !self.flush_filter(id, true) {
            return false;
        }
        let removed = self
            .read_filters
            .remove(id)
            .or_else(|| self.write_filters.remove(id));
        match removed {
            Some(mut f) => {
                f.close();
                true
            }
            None => false,
        }
    }

    /// `php_stream_filter_remove(filter, 1)`: detaches the filter and calls
    /// its destructor, without flushing it first (C callers flush with
    /// [`Stream::flush_filter`] beforehand when they need to). False when
    /// the filter is unknown.
    pub fn free_filter(&mut self, id: FilterId) -> bool {
        let removed = self
            .read_filters
            .remove(id)
            .or_else(|| self.write_filters.remove(id));
        match removed {
            Some(mut f) => {
                f.close();
                true
            }
            None => false,
        }
    }

    /// Builds `stream_get_meta_data()`. `wrapper_data` is VM-side (the
    /// user-space wrapper object, see [`crate::user::UserStreamOps::object`]);
    /// when present the VM inserts it immediately before `wrapper_type`.
    pub fn meta_data(&mut self) -> MetaData {
        let mut out = Vec::new();
        if self.set_option(&mut StreamOption::MetaData(&mut out)) != OPT_OK {
            out.clear();
            out.push(("timed_out".into(), Value::Bool(false)));
            out.push(("blocked".into(), Value::Bool(true)));
            let eof = self.eof();
            out.push(("eof".into(), Value::Bool(eof)));
        }
        if let Some(d) = &self.wrapper_data {
            out.push(("wrapper_data".into(), Value::clone(d)));
        }
        if let Some(w) = &self.wrapper() {
            out.push(("wrapper_type".into(), Value::str(w.label)));
        }
        out.push(("stream_type".into(), Value::str(self.ops.label())));
        out.push(("mode".into(), Value::str(self.mode.as_bytes())));
        out.push((
            "unread_bytes".into(),
            Value::Int(to_i64(self.writepos - self.readpos)),
        ));
        out.push(("seekable".into(), Value::Bool(self.is_seekable())));
        if let Some(p) = &self.orig_path {
            out.push(("uri".into(), Value::Str(p.to_vec())));
        }
        out
    }

    /// `php_stream_free()` with `PHP_STREAM_FREE_CLOSE`: flushes (closing
    /// the write filters), closes the ops, and destroys the filters.
    /// Returns the close result (0 on success). Idempotent.
    pub fn close(&mut self) -> i32 {
        self.close_ex(false)
    }

    /// Closes, optionally preserving the underlying handle.
    pub fn close_ex(&mut self, preserve_handle: bool) -> i32 {
        self.close_ex_then(preserve_handle, &mut || {})
    }

    /// [`Stream::close_ex`] with `after_flush` run between the closing
    /// flush and the rest of the close: `_php_stream_free()` flushes (a
    /// user filter's last call, which may use `$this->stream`) before it
    /// closes the resource (`zend_list_close()`).
    pub fn close_ex_then(&mut self, preserve_handle: bool, after_flush: &mut dyn FnMut()) -> i32 {
        if self.closed {
            return 0;
        }
        self.closed = true;
        let preserve = preserve_handle || self.has_flag(flags::NO_CLOSE);
        let flush_result = if self.has_flag(flags::WAS_WRITTEN) || !self.write_filters.is_empty() {
            self.flush_ex(true)
        } else {
            0
        };
        after_flush();
        if let Some(hook) = watched_close_hook() {
            hook(self.state.id);
        }
        let mut ret = self.ops.close(&mut self.state, preserve);
        if ret == 0 {
            ret = flush_result;
        }
        if !self.read_filters.is_empty() {
            for mut f in self.read_filters.take_all() {
                f.filter.close();
            }
        }
        if !self.write_filters.is_empty() {
            for mut f in self.write_filters.take_all() {
                f.filter.close();
            }
        }
        release_readbuf(&mut self.readbuf);
        self.readpos = 0;
        self.writepos = 0;
        if let Some(closer) = self.closer.take() {
            closer();
        }
        ret
    }
}

impl Drop for StreamData {
    fn drop(&mut self) {
        // Most streams were closed before they go (`fclose()`).
        if !self.closed {
            self.close();
        }
        release_readbuf(&mut self.readbuf);
        if self.ops_outside_heap {
            let ops = std::mem::replace(&mut self.ops, Box::new(FreedOps));
            crate::sys::persistent_if(true, || drop(ops));
        }
    }
}

/// The ops of a stream whose own ops were freed outside the Zend heap.
#[derive(Debug)]
struct FreedOps;

impl StreamOps for FreedOps {
    fn label(&self) -> &'static str {
        "freed"
    }

    fn read(&mut self, _st: &mut StreamState, _buf: &mut [u8]) -> Result<usize, OpFailed> {
        Err(OpFailed)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// `_php_stream_copy_to_stream_ex()`: copies up to `maxlen` bytes (`None`
/// for all). Returns `(success, bytes_copied)`.
///
/// Between two streams whose descriptors a kernel copy may use
/// ([`StreamOps::cast_for_copy`]), the descriptors are copied directly
/// ([`crate::io::copy`]) and the positions moved by what that copied: the
/// source is not read through the stream, so it is not at EOF afterwards.
pub fn copy_to_stream(src: &mut Stream, dest: &mut Stream, maxlen: Option<usize>) -> (bool, usize) {
    if maxlen == Some(0) {
        return (true, 0);
    }
    if let Some((from, to)) = copy_fds(src, dest) {
        let (ok, copied) = crate::io::copy(&from, &to, maxlen.unwrap_or(crate::io::COPY_ALL));
        src.position += to_i64(copied);
        dest.position += to_i64(copied);
        return (ok, copied);
    }
    copy_fallback(src, dest, maxlen)
}

/// The descriptors `_php_stream_copy_to_stream_ex()` copies in place of
/// `src` and `dest`: neither is user-space, filtered or notified (the
/// descriptors know nothing of those), and both have their read buffers
/// empty, so that their descriptors' offsets are their positions.
fn copy_fds(src: &Stream, dest: &Stream) -> Option<(crate::io::IoFd, crate::io::IoFd)> {
    use crate::io::FdType;
    let direct = |s: &Stream| {
        !s.ops.is_userspace()
            && s.readpos == s.writepos
            && !s.is_filtered()
            && !s.context.as_ref().is_some_and(|c| c.has_notifier())
    };
    if !direct(src) || !direct(dest) {
        return None;
    }
    let from = src.ops.cast_for_copy()?;
    let to = dest.ops.cast_for_copy()?;
    // `copy_file_range()` does not work with `O_APPEND`.
    if from.fd_type == FdType::File
        && to.fd_type == FdType::File
        && crate::mode::parse_fopen_mode(dest.mode.as_str()).is_some_and(|f| f.append)
    {
        return None;
    }
    Some((from, to))
}

/// `php_stream_copy_fallback()`: the copy through the streams' read and
/// write, a chunk at a time.
fn copy_fallback(src: &mut Stream, dest: &mut Stream, maxlen: Option<usize>) -> (bool, usize) {
    let mut buf = [0u8; CHUNK_SIZE];
    let mut haveread = 0usize;
    loop {
        let mut readchunk = buf.len();
        if let Some(m) = maxlen {
            readchunk = readchunk.min(m - haveread);
        }
        let didread = match src.read(&mut buf[..readchunk]) {
            Ok(0) => return (true, haveread),
            Ok(n) => n,
            Err(_) => return (false, haveread),
        };
        haveread += didread;
        let mut towrite = &buf[..didread];
        while !towrite.is_empty() {
            match dest.write(towrite) {
                Ok(n) if n > 0 => towrite = &towrite[n..],
                _ => return (false, haveread - towrite.len()),
            }
        }
        if maxlen == Some(haveread) {
            break;
        }
    }
    (true, haveread)
}

#[cfg(test)]
mod tests;
