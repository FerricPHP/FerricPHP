// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
// The file formats (database header, freelist, pointer map, write-ahead log)
// follow SQLite's `fileformat2.html`, and what is looked at before a file is
// read its src/pager.c (`sqlite3PagerSharedLock()`), which their authors
// dedicated to the public domain.
//! The files under the engine. The engine keeps every database in WAL mode
//! and reads and writes its files through [`DiskIo`], which leaves on disk
//! what `SQLite` leaves there, and shares the file with other processes as
//! `SQLite` does:
//!
//! * The engine's log is in memory ([`LogFile`]). The write that ends a
//!   transaction there puts it into the database file, with a rollback journal
//!   ([`crate::journal`]) and the file locked ([`crate::locks`]). The file
//!   has every committed page then, so what the engine itself writes to it
//!   from its log is left out.
//! * The header says WAL mode only when a connection asked for that mode; the
//!   engine is shown 2 in bytes 18 and 19 all the same, so opening a database
//!   does not write to it, whether the engine can use it or not.
//! * A database with `auto_vacuum` on becomes an ordinary one with the first
//!   transaction ([`PointerMap`]): the engine does not keep the pointer map,
//!   and `SQLite` takes a file with a wrong one for damaged.
//! * The transactions of a database in WAL mode go into its log on disk, which
//!   other programs use at the same time ([`crate::wal`]). The engine reads
//!   the database file as if that log were in it. What it reads stays the same
//!   for as long as the connection reads.
//! * Every connection has an engine of its own ([`FileState::number`]): two in
//!   one process keep out of each other's way as two processes do, and as in
//!   `SQLite`. Only databases in memory that attach the same file share one,
//!   as the engine finds that by its file, and all connections where the
//!   system has no locks of open files ([`crate::locks::of_open_files`]): in
//!   WebAssembly, on other systems than Linux, and on Linux before 3.15.
//!   There a file that gets pages of another size has a new engine, to which
//!   its connections come one by one ([`FileState::renewed`]).
//! * The rollback journal of a process that died while it wrote to the file
//!   is rolled back before the file is read ([`FileState::look`]).
//! * A file that somebody else wrote to, that was emptied, or that has another
//!   one copied over it, is read again from the next statement on.

use crate::ffi::sibling;
use crate::files::{read_all, read_some, write_at};
use crate::journal::{self, Keep, Pages, Safety};
use crate::locks::{wait, FileLock, Hold, LockError};
use crate::rawtext::DbEncoding;
use crate::wal::{Mode, SharedLog};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File as Disk;
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use turso_core as tc;
use turso_core::io::clock::{MonotonicInstant, WallClockInstant};
use turso_core::io::{Buffer, Clock, Completion, File, FileId, FileSyncType, OpenFlags, IO};
use turso_core::LimboError;

/// The first 16 bytes of every database file.
pub(crate) const DB_MAGIC: &[u8; 16] = b"SQLite format 3\0";

thread_local! {
    static BLIND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it is there, this thread is shown an empty database for any file: the
/// engine reads the file when it opens it, also when it is locked.
pub(crate) struct Blind(());

impl Blind {
    pub fn new() -> Self {
        BLIND.set(true);
        Blind(())
    }

    pub fn is() -> bool {
        BLIND.get()
    }
}

impl Drop for Blind {
    fn drop(&mut self) {
        BLIND.set(false);
    }
}

thread_local! {
    static ATTACHED: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// While it is there, the engine finds the database of the file with this
/// number ([`FileState::number`]) under whatever name it opens.
pub(crate) struct Attached(());

impl Attached {
    pub fn new(number: Option<u64>) -> Self {
        ATTACHED.set(number);
        Attached(())
    }
}

impl Drop for Attached {
    fn drop(&mut self) {
        ATTACHED.set(None);
    }
}

/// How the engine tells the database of the file with this number from all
/// others. No device has this number.
fn engine_id(number: u64) -> FileId {
    FileId {
        dev: u64::MAX,
        ino: number,
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The big-endian number at `at` (0 past the end).
pub(crate) fn number(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u32::from_be_bytes)
}

/// The change counter, the page count and the freelist of a header: what
/// `SQLite` tells a changed file by (`dbFileVers`). Zeros without one.
fn version_of(header: &[u8]) -> [u8; 16] {
    let bytes = header.get(24..40).and_then(|b| b.first_chunk());
    bytes.copied().unwrap_or_default()
}

/// The pointer map of an `auto_vacuum` database: the pages that say, for each
/// other page, what it is and which page points to it. The engine is shown
/// the same database without the setting, with these pages on the freelist,
/// and the first transaction makes the file that ([`FileState::commit`]).
struct PointerMap {
    /// What `PRAGMA auto_vacuum` answers: 1 (full) or 2 (incremental).
    mode: u8,
    /// The map's pages.
    pages: Vec<u32>,
    /// What differs from the file, by offset.
    changes: Vec<(u64, Vec<u8>)>,
}

impl PointerMap {
    /// The map of the database of `len` bytes with this header, if it has one.
    fn of(header: &[u8], len: u64) -> Option<PointerMap> {
        if header.len() < 100 || !header.starts_with(DB_MAGIC) || number(header, 52) == 0 {
            return None;
        }
        let page = match u16::from_be_bytes([header[16], header[17]]) {
            1 => 65536,
            n => u32::from(n),
        };
        if page < 512 {
            return None;
        }
        // The page count is valid for the change counter it was written with.
        let count = match number(header, 28) {
            n if n > 0 && number(header, 24) == number(header, 92) => n,
            _ => u32::try_from(len / u64::from(page)).ok()?,
        };
        let entries = (page - u32::from(header[20])) / 5;
        // The page at 1 GiB is never used (`PENDING_BYTE_PAGE`).
        let pending = 0x4000_0000 / page + 1;
        let pages: Vec<u32> = (2..=count)
            .step_by(entries as usize + 1)
            .map(|p| if p == pending { p + 1 } else { p })
            .filter(|p| *p <= count)
            .collect();
        let at = |p: u32| u64::from(p - 1) * u64::from(page);
        // Each page of the map is a freelist trunk without leaves; the last
        // one leads to the freelist there was.
        let free = u32::try_from(pages.len()).ok()? + number(header, 36);
        let first = pages.first().copied().unwrap_or(number(header, 32));
        let mut changes = vec![
            (32, [first.to_be_bytes(), free.to_be_bytes()].concat()),
            (52, vec![0; 4]),
            (64, vec![0; 4]),
        ];
        for (i, p) in pages.iter().enumerate() {
            let next = pages.get(i + 1).copied().unwrap_or(number(header, 32));
            changes.push((at(*p), [next.to_be_bytes(), [0; 4]].concat()));
        }
        Some(PointerMap {
            mode: if number(header, 64) == 0 { 1 } else { 2 },
            pages,
            changes,
        })
    }

    /// Makes `bytes`, read at `pos`, what the engine is shown.
    fn apply(&self, pos: u64, bytes: &mut [u8]) {
        let end = pos + bytes.len() as u64;
        let from = self.changes.partition_point(|(at, _)| at + 8 <= pos);
        for (at, new) in self.changes[from..].iter().take_while(|(at, _)| *at < end) {
            for (i, b) in new.iter().enumerate() {
                let slot = (at + i as u64)
                    .checked_sub(pos)
                    .and_then(|o| usize::try_from(o).ok())
                    .and_then(|o| bytes.get_mut(o));
                if let Some(slot) = slot {
                    *slot = *b;
                }
            }
        }
    }
}

/// The size of the log's header, and of a frame's.
const LOG_HEADER: u64 = 32;
const FRAME_HEADER: usize = 24;

/// How much of a log is kept in memory.
const LOG_IN_MEMORY: u64 = 4 << 20;

/// How much of a log stays when nobody reads. Then the engine keeps the pages
/// it has in memory too.
const LOG_KEPT: u64 = 1 << 18;

/// So many pages of [`Known::newer`] are kept without a look at the log.
const FEW_PAGES: usize = 256;

/// The bytes of the engine's log: in memory, and those of a long transaction
/// in a file that has no name any more.
enum Bytes {
    Memory(Vec<u8>),
    File(Disk, u64),
}

impl Default for Bytes {
    fn default() -> Self {
        Bytes::Memory(Vec::new())
    }
}

impl Bytes {
    fn len(&self) -> u64 {
        match self {
            Bytes::Memory(bytes) => bytes.len() as u64,
            Bytes::File(_, len) => *len,
        }
    }

    /// Reads into `to` from `pos` on; how much there was.
    fn read(&self, pos: u64, to: &mut [u8]) -> io::Result<usize> {
        let left = usize::try_from(self.len().saturating_sub(pos)).unwrap_or(usize::MAX);
        let n = left.min(to.len());
        if n > 0 {
            match self {
                Bytes::Memory(bytes) => {
                    let pos = usize::try_from(pos).unwrap_or(usize::MAX);
                    to[..n].copy_from_slice(&bytes[pos..pos + n]);
                }
                Bytes::File(file, _) => read_all(file, pos, &mut to[..n])?,
            }
        }
        Ok(n)
    }

    /// Adds the `len` bytes from `pos` on, all of which are there, to `to`.
    fn add_to(&self, pos: u64, len: usize, to: &mut Vec<u8>) -> io::Result<()> {
        let bytes = match self {
            Bytes::Memory(bytes) => bytes,
            Bytes::File(file, _) => {
                let start = to.len();
                to.resize(start + len, 0);
                return read_all(file, pos, &mut to[start..]);
            }
        };
        let pos = usize::try_from(pos).unwrap_or(usize::MAX);
        let there = bytes.get(pos..).and_then(|bytes| bytes.get(..len));
        to.extend_from_slice(there.ok_or(io::ErrorKind::UnexpectedEof)?);
        Ok(())
    }

    fn write(&mut self, pos: u64, from: &[u8]) -> io::Result<()> {
        let end = pos + from.len() as u64;
        if matches!(self, Bytes::Memory(_)) && end > LOG_IN_MEMORY {
            self.go_on_in(&std::env::temp_dir())?;
        }
        match self {
            Bytes::Memory(bytes) => {
                let pos = usize::try_from(pos).unwrap_or(usize::MAX);
                if bytes.len() < pos {
                    bytes.resize(pos, 0);
                }
                // Nearly always all of it is new.
                let there = from.len().min(bytes.len() - pos);
                let (over, new) = from.split_at(there);
                bytes[pos..pos + there].copy_from_slice(over);
                bytes.extend_from_slice(new);
            }
            Bytes::File(file, len) => {
                write_at(file, pos, from)?;
                *len = end.max(*len);
            }
        }
        Ok(())
    }

    /// Moves them into a file in `dir`. When that fails, they stay where they
    /// are.
    fn go_on_in(&mut self, dir: &Path) -> io::Result<()> {
        let file = nameless_file(dir)?;
        let mut part = vec![0; 1 << 16];
        let mut at = 0;
        loop {
            let n = self.read(at, &mut part)?;
            if n == 0 {
                break;
            }
            write_at(&file, at, &part[..n])?;
            at += n as u64;
        }
        *self = Bytes::File(file, at);
        Ok(())
    }

    fn cut(&mut self, len: u64) -> io::Result<()> {
        if len == 0 {
            match self {
                // It gets as long again.
                Bytes::Memory(bytes) if bytes.capacity() as u64 <= 3 * LOG_KEPT => bytes.clear(),
                _ => *self = Bytes::default(),
            }
        }
        match self {
            Bytes::Memory(bytes) => bytes.truncate(usize::try_from(len).unwrap_or(usize::MAX)),
            Bytes::File(file, size) => {
                file.set_len(len)?;
                *size = len;
            }
        }
        Ok(())
    }
}

/// A file in `dir` for this process alone, gone when it is closed.
fn nameless_file(dir: &Path) -> io::Result<Disk> {
    let mut options = Disk::options();
    options.read(true).write(true).mode(0o600);
    #[cfg(target_os = "linux")]
    if let Ok(file) = options.clone().custom_flags(libc::O_TMPFILE).open(dir) {
        return Ok(file);
    }
    // Not every file system can do that.
    let name = crate::ffi::temp_database_path();
    let path = dir.join(name.file_name().unwrap_or(name.as_os_str()));
    let file = options.create_new(true).open(&path)?;
    std::fs::remove_file(path)?;
    Ok(file)
}

/// The files the transaction of one connection writes. The first of them is not
/// written before all of them can be (`vdbeCommit()`).
pub(crate) type Together = Arc<Mutex<Vec<Arc<FileState>>>>;

/// How the connection that writes wants it.
#[derive(Debug, Clone)]
pub(crate) struct Writer {
    /// How long it waits for readers (`PRAGMA busy_timeout`).
    pub limit: Duration,
    pub safety: Safety,
    /// After how many frames the log is moved into the file
    /// (`PRAGMA wal_autocheckpoint`).
    pub long: u32,
    pub with: Together,
    /// How many of [`FileState::changes`] are its own.
    pub own: Arc<AtomicU64>,
}

/// Why a file cannot be used now.
#[derive(Debug)]
pub(crate) enum Refusal {
    Lock(LockError),
    /// A journal has to be rolled back, and the file cannot be written.
    ReadOnly,
    /// No journal can be made in its directory.
    Directory,
    /// The file was removed, or has another name now.
    Moved,
    /// Another file is there now, which the engine cannot go on with.
    Other,
    /// The file is no database.
    NotADatabase,
    /// Its text is in UTF-16, which the engine does not read or write.
    Encoding(DbEncoding),
    /// The file has fewer pages than its header says.
    Damaged,
    /// What a database in WAL mode has beside it cannot be opened.
    CannotOpen,
    Engine(Box<LimboError>),
}

impl crate::locks::Busy for Refusal {
    fn busy(&self) -> bool {
        matches!(self, Refusal::Lock(LockError::Busy))
    }
}

impl From<LockError> for Refusal {
    fn from(e: LockError) -> Self {
        Refusal::Lock(e)
    }
}

impl From<io::Error> for Refusal {
    fn from(e: io::Error) -> Self {
        if e.raw_os_error() == Some(libc::ELOOP) {
            // A link, which is not followed ([`journal::beside`]).
            return Refusal::CannotOpen;
        }
        Refusal::Lock(LockError::Io(e))
    }
}

/// A page of [`Known::newer`]. A long transaction has more of them than there
/// is memory, and the log on disk has them.
enum Newer {
    Frame(u32),
    /// One of the first few, or another one than the log has.
    Image(Vec<u8>),
}

/// What is known of the database file.
#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
struct Known {
    /// Whether it is in WAL mode, for its header.
    wal: bool,
    map: Option<PointerMap>,
    /// What `PRAGMA auto_vacuum` answered before the setting went with the
    /// first transaction: this connection goes on as if it were there.
    had_mode: u8,
    /// The header the engine last read or wrote.
    header: Option<[u8; 100]>,
    /// What [`version_of`] said of the file when this process last read or
    /// wrote its header, and its schema cookie.
    version: [u8; 16],
    cookie: u32,
    /// The lowest schema cookie the engine is shown.
    least: u32,
    /// Whether the engine is shown an empty database for an emptied file.
    blank: bool,
    /// The first page of a new database, which has no file yet.
    first: Option<Vec<u8>>,
    /// The log of a database in WAL mode, while this process has it open.
    shared: Option<SharedLog>,
    /// The state of the log the parent of this process had read.
    of_parent: Option<crate::wal::Header>,
    /// The pages the engine has written "to the file" from its log and that are
    /// newer than what is read of a database in WAL mode.
    newer: BTreeMap<u32, Newer>,
    /// The engine's log, and how much of it is in the file.
    log: Bytes,
    applied: u64,
    /// Whether the log still has pages of a file that was changed since.
    stale: bool,
    /// Goes up when the engine has to read the file again.
    generation: u64,
    /// How often anybody changed the file.
    changes: u64,
    writer: Option<Writer>,
    /// Why the last transaction did not get into the file.
    failed: Option<Refusal>,
    /// Whether the transaction that is open has made its journal.
    journal: bool,
    /// Whether a statement of it has begun to write.
    begun: bool,
}

impl Known {
    /// Counts a change of the one that writes.
    fn changed(&mut self) {
        self.changes += 1;
        if let Some(writer) = &self.writer {
            writer.own.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Fills `to` with what [`Self::newer`] has at `pos` of the file.
    fn read_newer(&self, pos: u64, to: &mut [u8]) -> io::Result<Option<usize>> {
        let log = self.shared.as_ref().filter(|_| !self.newer.is_empty());
        let Some((log, page)) = log.and_then(|log| Some((log, log.ahead()?))) else {
            return Ok(None);
        };
        let number = u32::try_from(pos / page as u64 + 1).map_err(io::Error::other)?;
        let from = usize::try_from(pos % page as u64).map_err(io::Error::other)?;
        let n = to.len().min(page - from);
        match self.newer.get(&number) {
            None => return Ok(None),
            Some(Newer::Frame(frame)) => log.read_frame(*frame, from, &mut to[..n])?,
            Some(Newer::Image(image)) => to[..n].copy_from_slice(&image[from..from + n]),
        }
        Ok(Some(n))
    }
}

/// An open database file.
pub(crate) struct FileState {
    path: PathBuf,
    /// The file and its lock.
    lock: Arc<FileLock>,
    writable: bool,
    /// Whether a connection has read it that may write to it, too.
    tidies: AtomicBool,
    /// Whether the file is this connection's alone, without a name for others.
    private: bool,
    /// The number of this use of the file, unless the engine knows it by the
    /// file: it has one database for all that have the same.
    number: Option<u64>,
    /// Whether the connections of this process share it, and the engine.
    shared: bool,
    /// Set when another one has taken its place ([`Self::renewed`]).
    over: AtomicBool,
    /// Held while the first of this process to read finds out what others did
    /// to the file.
    gate: Mutex<()>,
    /// Set while the file still has the pointer map the engine is not shown.
    mapped: AtomicBool,
    known: Mutex<Known>,
    /// Whether the file was read: until then the engine is shown an empty one.
    read: AtomicBool,
    /// Whether there is a log to be read with the file (`Known::shared`).
    logged: AtomicBool,
    /// How many connections of this process have used the database in WAL mode:
    /// `SQLite` does not leave the mode while there are others.
    in_wal: AtomicUsize,
    /// Whether the connection has the file for writing by another state
    /// ([`Self::cover`]).
    covered: AtomicBool,
    /// How many of them read the file as it is ([`Self::count_loose`]).
    loose: AtomicUsize,
    /// Whether the engine tried to read the file without the lock.
    unlocked: AtomicBool,
    /// Whether something went wrong when the file was written: when nobody of
    /// this process reads any more, it is read again as if somebody else had
    /// changed it, whatever it has.
    doubt: AtomicBool,
    /// The error after which the file may have another state than the one that
    /// is read, all of a transaction or part of it, or 0. Nobody reads on in it
    /// then, nor writes, until all have let go of the file (`PAGER_ERROR`).
    lost: AtomicI32,
    /// `PRAGMA synchronous` as it is now ([`Self::set_sync`]).
    sync: AtomicU8,
    /// `PRAGMA secure_delete`: what is deleted is overwritten with zeros in the
    /// pages that are written, and (1) the pages that become free are, too.
    secure_delete: AtomicU8,
}

impl std::fmt::Debug for FileState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileState").finish_non_exhaustive()
    }
}

/// Reads a SQLite varint (up to 9 bytes) at `data[pos..]`, returning `(value, bytes_consumed)`.
fn read_varint(data: &[u8], pos: usize) -> Option<(u64, usize)> {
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

/// Overwrites `bytes` with zeros. Returns whether one of them was something else,
/// which hardly any is: every page of every commit comes here.
fn clear(bytes: &mut [u8]) -> bool {
    // No way out at the first one that is: so many are looked at in one step.
    let other = bytes.iter().fold(0, |all, &b| all | b) != 0;
    if other {
        bytes.fill(0);
    }
    other
}

/// Overwrites all free/deleted bytes in a SQLite B-tree page (`unallocated`
/// region, freeblock payloads, and fragmented gaps between leaf-table cells)
/// with zeros while preserving every live cell and freeblock header.
/// Returns `true` if any byte was modified.
fn zero_btree_page_free(page: &mut [u8], hdr_off: usize, usable_size: usize) -> bool {
    if usable_size > page.len() || usable_size < hdr_off + 12 {
        return false;
    }
    let page_type = page[hdr_off];
    let hdr_len = match page_type {
        0x0a | 0x0d => 8,
        0x02 | 0x05 => 12,
        _ => return false,
    };
    let first_fb = u16::from_be_bytes([page[hdr_off + 1], page[hdr_off + 2]]) as usize;
    let cell_count = u16::from_be_bytes([page[hdr_off + 3], page[hdr_off + 4]]) as usize;
    let content_start = match u16::from_be_bytes([page[hdr_off + 5], page[hdr_off + 6]]) {
        0 => 65536,
        n => n as usize,
    };
    let ptr_start = hdr_off + hdr_len;
    let ptr_end = ptr_start + cell_count * 2;
    if ptr_end > content_start || content_start > usable_size {
        return false;
    }
    // Validate cell pointers and freeblock chain before mutating anything.
    for i in 0..cell_count {
        let p = u16::from_be_bytes([page[ptr_start + i * 2], page[ptr_start + i * 2 + 1]]) as usize;
        if p < content_start || p >= usable_size {
            return false;
        }
    }
    let mut freeblocks: Vec<(usize, usize)> = Vec::new();
    let mut fb = first_fb;
    while fb != 0 {
        if fb < content_start || fb + 4 > usable_size {
            return false;
        }
        let next = u16::from_be_bytes([page[fb], page[fb + 1]]) as usize;
        let size = u16::from_be_bytes([page[fb + 2], page[fb + 3]]) as usize;
        if size < 4 || fb + size > usable_size || (next != 0 && next < fb + size) {
            return false;
        }
        freeblocks.push((fb, size));
        fb = next;
    }
    let mut changed = clear(&mut page[ptr_end..content_start]);
    for &(fb, size) in &freeblocks {
        changed |= clear(&mut page[fb + 4..fb + size]);
    }
    // For leaf table pages (0x0d), also zero any fragmented free bytes
    // between live cells inside `content_start..usable_size`. The header says
    // how many there are.
    if page_type == 0x0d && usable_size >= 40 && page[hdr_off + 7] != 0 {
        let mut live = vec![false; usable_size];
        let max_local = usable_size - 35;
        let min_local = ((usable_size - 12) * 32 / 255).saturating_sub(23);
        let mut valid_cells = true;
        for i in 0..cell_count {
            let p =
                u16::from_be_bytes([page[ptr_start + i * 2], page[ptr_start + i * 2 + 1]]) as usize;
            let Some((payload_len, n1)) = read_varint(page, p) else {
                valid_cells = false;
                break;
            };
            let Some((_, n2)) = read_varint(page, p + n1) else {
                valid_cells = false;
                break;
            };
            let p_usize = usize::try_from(payload_len).unwrap_or(usize::MAX);
            let (local, ovfl) = if p_usize <= max_local {
                (p_usize, 0)
            } else {
                let k = min_local + ((p_usize - min_local) % (usable_size - 4));
                (if k <= max_local { k } else { min_local }, 4)
            };
            let end = p.saturating_add(n1 + n2 + local + ovfl);
            if end > usable_size {
                valid_cells = false;
                break;
            }
            live[p..end].fill(true);
        }
        if valid_cells {
            for &(fb, _) in &freeblocks {
                live[fb..fb + 4].fill(true);
            }
            for i in content_start..usable_size {
                if !live[i] && page[i] != 0 {
                    page[i] = 0;
                    changed = true;
                }
            }
        }
    }
    changed
}

/// A transaction of the engine's log, as it goes into the file.
struct Transaction<'a> {
    log: &'a Bytes,
    page: usize,
    /// Where the pages are in the log.
    at: BTreeMap<u32, u64>,
    /// The pages that are not there, or not as the file has them.
    own: BTreeMap<u32, Vec<u8>>,
    /// The first page as the file has it, if it was read with the file locked.
    old: Option<Vec<u8>>,
    /// How many bytes at the end of a page the database does not use.
    reserved: u8,
    /// Whether what is deleted is to be overwritten.
    wiped: bool,
}

/// Makes the file at `path`, which the engine wrote by itself for a
/// `VACUUM INTO`, what is stored: it is not in WAL mode, and has nothing of what
/// the engine moved from page to page where a page is free.
pub(crate) fn finish_copy(path: &Path) -> io::Result<()> {
    let file = std::fs::File::options().read(true).write(true).open(path)?;
    let mut page = vec![0; 100];
    let n = read_some(&file, 0, &mut page)?;
    let Some(size) = page_size(&page[..n]) else {
        // The copy of a database without a page.
        return Ok(());
    };
    let usable = size - usize::from(page[20]);
    page.resize(size, 0);
    let mut pos = 0;
    let mut changed = false;
    while read_some(&file, pos, &mut page)? == size {
        let before = page.clone();
        if pos == 0 && page[18..20] == [2, 2] {
            page[18..20].fill(1);
        }
        zero_btree_page_free(&mut page, if pos == 0 { 100 } else { 0 }, usable);
        if page != before {
            write_at(&file, pos, &page)?;
            changed = true;
        }
        pos += size as u64;
    }
    if changed {
        file.sync_data()?;
    }
    Ok(())
}

/// The size of the pages of the database that starts with `header`.
pub(crate) fn page_size(header: &[u8]) -> Option<usize> {
    if header.len() < 100 || !header.starts_with(DB_MAGIC) {
        return None;
    }
    match u16::from_be_bytes([header[16], header[17]]) {
        1 => Some(65536),
        n if n >= 512 && n.is_power_of_two() => Some(usize::from(n)),
        _ => None,
    }
}

impl Transaction<'_> {
    /// Adds the page as the engine wrote it to `to`.
    fn add_shown_image(&self, number: u32, to: &mut Vec<u8>) -> io::Result<()> {
        if let Some(image) = self.own.get(&number) {
            to.extend_from_slice(image);
            return Ok(());
        }
        let at = self.at.get(&number).ok_or(io::ErrorKind::NotFound)?;
        self.log.add_to(*at, self.page, to)
    }
}

impl Pages for Transaction<'_> {
    fn numbers(&self) -> Vec<u32> {
        let mut all: Vec<u32> = self.at.keys().chain(self.own.keys()).copied().collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    fn add_image(&self, number: u32, to: &mut Vec<u8>) -> io::Result<()> {
        let start = to.len();
        self.add_shown_image(number, to)?;
        if self.wiped {
            let header = if number == 1 { 100 } else { 0 };
            let usable = self.page.saturating_sub(usize::from(self.reserved));
            zero_btree_page_free(&mut to[start..], header, usable);
        }
        Ok(())
    }

    fn old(&self, number: u32) -> Option<&[u8]> {
        self.old.as_deref().filter(|_| number == 1)
    }
}

/// Makes `page`, the first one of a database of `count` pages, what `SQLite`
/// writes: its change counter goes up from that of the file (`before`, see
/// [`version_of`]), which is how others see that they have to read the file
/// again, and the page count
/// and the version of the library are valid for that counter
/// (`pager_write_changecounter()`). The read and write versions (bytes 18 and
/// 19) are 2 in WAL mode and else 1. The suggested cache size (48) is 0, which
/// `SQLite` reads as its default of -2000, where the engine writes -2000. The
/// format of the schema (44) and the encoding (56) are 0 until the first table
/// is made (`sqlite3StartTable()`).
fn seal(page: &mut [u8], before: &[u8], count: u32, wal: bool) {
    if page.len() < 100 {
        return;
    }
    let counter = number(before, 0).wrapping_add(1).to_be_bytes();
    if matches!(page[18..20], [1 | 2, 1 | 2]) {
        page[18..20].fill(if wal { 2 } else { 1 });
    }
    page[24..28].copy_from_slice(&counter);
    page[28..32].copy_from_slice(&count.to_be_bytes());
    if page[48..52] == (-2000i32).to_be_bytes() {
        page[48..52].fill(0);
    }
    // A leaf without cells, and no change of the schema yet.
    if number(page, 40) == 0 && page.get(100..105) == Some(&[0x0d, 0, 0, 0, 0]) {
        page[44..48].fill(0);
        page[56..60].fill(0);
    }
    page[92..96].copy_from_slice(&counter);
    page[96..100].copy_from_slice(&crate::ffi::libversion_number().to_be_bytes());
}

/// A whole database as a transaction: the size of its pages, and all of them.
struct Whole<'a>(usize, &'a [u8]);

impl Pages for Whole<'_> {
    fn numbers(&self) -> Vec<u32> {
        (1..).take(self.1.len() / self.0).collect()
    }

    fn add_image(&self, number: u32, to: &mut Vec<u8>) -> io::Result<()> {
        let mut pages = self.1.chunks_exact(self.0);
        let page = pages.nth((number - 1) as usize);
        to.extend_from_slice(page.ok_or(io::ErrorKind::NotFound)?);
        Ok(())
    }
}

impl FileState {
    /// Opens the database file at `path`, to read only when it cannot be
    /// written: without a name for others when it is `private`, for one
    /// connection or to be `shared` by those of this process.
    pub fn open(path: &str, private: bool, shared: bool) -> io::Result<Arc<Self>> {
        // The program may go to another directory.
        let name = std::fs::canonicalize(path)?;
        let open = |writable: bool| {
            let name = name.clone();
            // No link any more.
            move || crate::journal::beside().write(writable).open(&name)
        };
        let (file, writable) = match open(true)() {
            Ok(file) => (file, true),
            Err(_) => (open(false)()?, false),
        };
        let lock = Arc::new(FileLock::new(file, Box::new(open(writable))));
        let number = (!shared).then(Self::next_number);
        let state = Self::new(lock, name, writable, private, number);
        Ok(Arc::new(FileState { shared, ..state }))
    }

    fn next_number() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    /// The same file, whose pages have got another size, for a new engine: the
    /// one there is has pages of one size. Who shares this state is told to
    /// open the file again ([`Refusal::Other`]) and then shares the new one.
    /// The lock stays the same, as this process has one for all of them.
    pub fn renewed(&self) -> Arc<Self> {
        let (lock, path) = (Arc::clone(&self.lock), self.path.clone());
        let number = Some(Self::next_number());
        let new = Self::new(lock, path, self.writable, self.private, number);
        self.told(&new);
        self.over.store(true, Ordering::Relaxed);
        Arc::new(FileState {
            shared: self.shared,
            ..new
        })
    }

    fn new(
        lock: Arc<FileLock>,
        path: PathBuf,
        writable: bool,
        private: bool,
        number: Option<u64>,
    ) -> Self {
        FileState {
            lock,
            path,
            writable,
            tidies: AtomicBool::new(false),
            private,
            number,
            shared: false,
            over: AtomicBool::new(false),
            covered: AtomicBool::new(false),
            gate: Mutex::default(),
            mapped: AtomicBool::new(false),
            known: Mutex::default(),
            read: AtomicBool::new(private),
            logged: AtomicBool::new(false),
            in_wal: AtomicUsize::new(0),
            loose: AtomicUsize::new(0),
            unlocked: AtomicBool::new(false),
            doubt: AtomicBool::new(false),
            lost: AtomicI32::new(0),
            sync: AtomicU8::new(2),
            secure_delete: AtomicU8::new(1),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn number(&self) -> Option<u64> {
        self.number
    }

    /// Notes whether the connection has the same file open once more and may
    /// write to it there. Nobody else does then: this state can be read without
    /// a lock of its own.
    pub fn cover(&self, covered: bool) {
        self.covered.store(covered, Ordering::Relaxed);
    }

    pub fn is_shared(&self) -> bool {
        self.shared
    }

    /// Notes what `PRAGMA secure_delete` was set to.
    pub fn set_secure_delete(&self, level: u8) {
        self.secure_delete.store(level, Ordering::Relaxed);
    }

    /// What [`Self::set_secure_delete`] and [`Self::set_sync`] were told, and
    /// how often the file changed, for `other`, which is the same file.
    pub fn told(&self, other: &Self) {
        let level = self.secure_delete.load(Ordering::Relaxed);
        other.set_secure_delete(level);
        other.set_sync(self.sync_level());
        let changes = self.changes();
        lock(&other.known).changes = changes;
    }

    /// Notes what `PRAGMA synchronous` was set to. It counts when the log is
    /// moved into the file, not when the log was written.
    pub fn set_sync(&self, level: u8) {
        self.sync.store(level, Ordering::Relaxed);
    }

    pub fn sync_level(&self) -> u8 {
        self.sync.load(Ordering::Relaxed)
    }

    fn syncs(&self) -> bool {
        self.sync_level() > 0
    }

    /// Notes that nothing known of the file counts any more, because of `why`.
    fn lose(&self, why: &io::Error) {
        let code = why.raw_os_error().unwrap_or(libc::EIO);
        self.lost.store(code, Ordering::Relaxed);
    }

    /// The error that keeps everybody from reading on or writing, if any.
    fn lost(&self) -> io::Result<()> {
        match self.lost.load(Ordering::Relaxed) {
            0 => Ok(()),
            code => Err(io::Error::from_raw_os_error(code)),
        }
    }

    /// Whether the one with `hold` can go on with what it reads
    /// (`getPageError()`).
    pub fn goes_on(&self, hold: Hold) -> Result<(), Refusal> {
        match self.lost() {
            Err(why) if self.private || self.holds(hold).0 => Err(why.into()),
            _ => Ok(()),
        }
    }

    /// Whether the database is in WAL mode.
    pub fn wal(&self) -> bool {
        lock(&self.known).wal
    }

    /// What `PRAGMA auto_vacuum` answers.
    pub fn auto_vacuum(&self) -> u8 {
        let known = lock(&self.known);
        known.map.as_ref().map_or(known.had_mode, |m| m.mode)
    }

    /// Why the last transaction did not get into the file, once.
    pub fn failure(&self) -> Option<Refusal> {
        lock(&self.known).failed.take()
    }

    /// Notes why a transaction cannot get into the file.
    pub fn fail(&self, why: impl Into<Refusal>) {
        lock(&self.known).failed = Some(why.into());
    }

    /// Whether the file has no page, but maybe the one the engine has made and
    /// not committed.
    pub fn is_blank(&self) -> bool {
        let known = lock(&self.known);
        known.header.is_none() || known.first.is_some()
    }

    /// Whether the engine was refused to read the file, as nobody has the
    /// lock, since this was asked last.
    pub fn was_unlocked(&self) -> bool {
        self.unlocked.swap(false, Ordering::Relaxed)
    }

    /// Whether [`Self::failure`] has something to say.
    pub fn has_failed(&self) -> bool {
        lock(&self.known).failed.is_some()
    }

    /// How often the engine had to read the file again.
    pub fn generation(&self) -> u64 {
        lock(&self.known).generation
    }

    /// How often the file was changed, by whomever, since this process has it
    /// open, and how often a log of it was opened.
    pub fn changes(&self) -> u64 {
        lock(&self.known).changes
    }

    /// How many of [`Self::changes`] somebody who begins to read now does not
    /// count: all but that there is a log.
    pub fn changes_before(&self) -> u64 {
        let known = lock(&self.known);
        known.changes - u64::from(known.shared.is_some())
    }

    /// Whether the engine's log has pages of the file as it was before somebody
    /// else changed it.
    pub fn log_is_stale(&self) -> bool {
        lock(&self.known).stale
    }

    /// Whether there is more in the engine's log than is worth keeping.
    pub fn log_is_long(&self) -> bool {
        lock(&self.known).log.len() > LOG_KEPT
    }

    /// The gate a connection goes through to its first lock.
    pub fn gate(&self) -> MutexGuard<'_, ()> {
        lock(&self.gate)
    }

    /// Whether `hold` reads, and writes.
    pub fn holds(&self, hold: Hold) -> (bool, bool) {
        self.lock.holds(hold)
    }

    /// Lets `hold` read the file, for a connection that may `write` to it or
    /// not. The engine has to read it again when that changes
    /// [`Self::generation`].
    pub fn share(&self, hold: &mut Hold, write: bool) -> Result<(), Refusal> {
        if self.over.load(Ordering::Relaxed) {
            return Err(Refusal::Other);
        }
        if write && self.writable {
            self.tidies.store(true, Ordering::Relaxed);
        }
        if !self.lock.share(hold)? || self.private {
            // Nobody can join who reads what is not there any more.
            return self.lost().map_err(|_| {
                let _ = self.release(hold, false);
                LockError::Busy.into()
            });
        }
        self.look(*hold, write).inspect_err(|_| {
            let _ = self.release(hold, false);
        })
    }

    /// Lets the reading `hold` write, as `writer` says.
    pub fn reserve(self: &Arc<Self>, hold: &mut Hold, writer: Writer) -> Result<(), Refusal> {
        if !self.writable {
            return Err(Refusal::ReadOnly);
        }
        self.lost()?;
        let logged = lock(&self.known).shared.is_some();
        self.lock.reserve(hold, logged)?;
        let begun = lock(&self.known).shared.as_mut().map_or(Ok(()), |log| {
            log.set_long(writer.long);
            log.begin_write()
        });
        if let Err(e) = begun {
            // It waits for nobody with a lock in its hand.
            self.lock.release(hold, true)?;
            return Err(e);
        }
        lock(&writer.with).push(Arc::clone(self));
        lock(&self.known).writer = Some(writer);
        Ok(())
    }

    /// Counts a connection that has used the database in WAL mode, or one less.
    pub fn count_in_wal(&self, more: bool) {
        if more {
            self.in_wal.fetch_add(1, Ordering::Relaxed);
        } else {
            self.in_wal.fetch_sub(1, Ordering::Relaxed);
        }
    }

    pub fn in_wal(&self) -> usize {
        self.in_wal.load(Ordering::Relaxed)
    }

    /// Counts a connection that has a statement running which outlived the
    /// engine's transaction, or one less: the engine does not keep the state
    /// of the database such a statement began with.
    pub fn count_loose(&self, more: bool) {
        if more {
            self.loose.fetch_add(1, Ordering::Relaxed);
        } else {
            self.loose.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// How many connections of this process read.
    pub fn readers(&self) -> usize {
        self.lock.readers()
    }

    /// Keeps everybody else out of the file, for the one that writes. In WAL
    /// mode it is enough that no connection of this process reads that the
    /// engine keeps no state for ([`Self::count_loose`]).
    pub fn exclude(&self) -> Result<(), LockError> {
        if lock(&self.known).shared.is_none() {
            return self.lock.exclude();
        }
        if self.loose.load(Ordering::Relaxed) > 0 && self.readers() > 1 {
            return Err(LockError::Busy);
        }
        Ok(())
    }

    /// Keeps everybody else out in WAL mode too, to leave it.
    pub fn exclude_all(&self) -> Result<(), LockError> {
        self.lock.exclude()
    }

    /// Makes the journal of the transaction that is open, before the first
    /// statement in it that writes (`pager_open_journal()`): whoever looks sees
    /// it, and where none can be made the statement fails, not the `COMMIT`.
    pub fn open_journal(&self) -> Result<(), Refusal> {
        let mut known = lock(&self.known);
        known.begun = known.writer.is_some();
        let kept = |w: &Writer| w.safety.keep != Keep::Memory;
        let kept = known.writer.as_ref().is_some_and(kept);
        if !kept || known.journal || known.wal || self.private {
            return Ok(());
        }
        self.unmoved()?;
        self.lock
            .with_file(|file| journal::begin(file, &self.path))
            .map_err(|e| self.denied(e))?;
        known.journal = true;
        Ok(())
    }

    /// Whether the transaction that is open has come to a statement that writes.
    pub fn has_begun(&self) -> bool {
        lock(&self.known).begun
    }

    /// Whether the file still has its name (`databaseIsUnmoved()`): a
    /// transaction in one that was removed would be lost. An empty one is not
    /// looked at.
    fn unmoved(&self) -> Result<(), Refusal> {
        if self.has_its_name()? || self.lock.file()?.metadata()?.len() == 0 {
            Ok(())
        } else {
            Err(Refusal::Moved)
        }
    }

    fn has_its_name(&self) -> io::Result<bool> {
        let ours = self.lock.id()?;
        Ok(std::fs::metadata(&self.path).is_ok_and(|m| (m.dev(), m.ino()) == ours))
    }

    /// Why a transaction could not be written: `unixOpen()` knows the
    /// directory that cannot be written.
    fn denied(&self, e: io::Error) -> Refusal {
        let journal = sibling(&self.path, "-journal");
        if e.kind() == io::ErrorKind::PermissionDenied && !journal.exists() {
            Refusal::Directory
        } else {
            e.into()
        }
    }

    /// Gives up what `hold` has, or (`keep`) what goes beyond reading.
    pub fn release(&self, hold: &mut Hold, keep: bool) -> Result<(), LockError> {
        if self.holds(*hold).1 {
            let mut known = lock(&self.known);
            let journal = std::mem::take(&mut known.journal);
            known.begun = false;
            let writer = known.writer.take();
            let ended = known.shared.as_mut().map_or(Ok(()), SharedLog::end_write);
            drop(known);
            if let Some(writer) = writer {
                lock(&writer.with).retain(|f| !std::ptr::eq(Arc::as_ptr(f), self));
                if journal && writer.safety.keep == Keep::Delete {
                    // The transaction was rolled back.
                    let _ = std::fs::remove_file(sibling(&self.path, "-journal"));
                }
            }
            ended?;
        }
        // Another connection may begin to read at any time, but takes the log
        // only when this is done.
        let mut known = lock(&self.known);
        let known = &mut *known;
        self.lock.release(hold, keep)?;
        let shared = known.shared.as_mut().filter(|_| !keep);
        if let Some(log) = shared.filter(|_| !self.lock.used()) {
            log.end_read()?;
            known.newer.clear();
            if self.writable && log.is_due() {
                // When it cannot be done now, the next transaction tries it.
                let done = |file: &Arc<Disk>| Ok(log.checkpoint(file, self.syncs()));
                let _ = self.lock.with_file(done);
            }
        }
        Ok(())
    }

    /// What a process does that comes to the file (`sqlite3PagerSharedLock()`,
    /// with `hold` reading): it rolls back the journal of one that died, opens
    /// the log of a database in WAL mode, and looks whether the database is
    /// another than the one it knows, by the header's bytes 24 to 39 or by the
    /// log.
    fn look(&self, hold: Hold, write: bool) -> Result<(), Refusal> {
        let mut known = lock(&self.known);
        if known.shared.as_ref().is_some_and(|log| !log.ours()) {
            // This is a child made by `fork()`.
            known.of_parent = known.shared.as_ref().and_then(SharedLog::seen);
            self.unshare(&mut known);
        }
        let open = known.shared.is_some();
        drop(known);
        if !open && journal::is_hot(&self.path)? && !self.lock.reserved()? {
            if !self.writable || !write {
                return Err(Refusal::ReadOnly);
            }
            self.lock
                .alone(hold, |file| journal::roll_back(file, &self.path))??;
        }
        let doubt = self.doubt.load(Ordering::Relaxed) || self.lost().is_err();
        // As long as the log is open nobody can take it away.
        let there = if open {
            Vec::new()
        } else {
            self.start_of_file()?
        };
        let left = !open && journal::has_log(&self.path);
        if left && there.is_empty() && self.writable {
            // The log of a database that was deleted (`pagerOpenWalIfPresent()`).
            let log = sibling(&self.path, "-wal");
            self.lock.alone(hold, |_| std::fs::remove_file(log))??;
        }
        let wal = there.get(18..20) == Some(&[2, 2]);
        let logged = open || (!there.is_empty() && (wal || left));
        let mut known = lock(&self.known);
        let changed = match &mut known.shared {
            _ if !logged => None,
            Some(log) => Some(log.begin_read()?),
            None => Some(self.open_log(&mut known)?),
        };
        known.newer.clear();
        let same = changed == Some(false) && !doubt;
        if let (true, true, Some(header)) = (same, open, known.header) {
            // Nobody has written since: the first page is the one it was.
            self.sound(&known, &header)?;
            self.read.store(true, Ordering::Relaxed);
            return Ok(());
        }
        let now = if logged {
            self.header_of(&known)?
        } else {
            there
        };
        if !now.is_empty() {
            self.sound(&known, &now)?;
        }
        self.read.store(true, Ordering::Relaxed);
        if now.len() == 100 {
            known.wal = logged;
        }
        let changed = changed.unwrap_or_else(|| version_of(&now) != known.version);
        if changed || doubt || known.header.is_none() {
            self.accept(&mut known, &now)?;
        }
        self.doubt.store(false, Ordering::Relaxed);
        self.lost.store(0, Ordering::Relaxed);
        if let Some(log) = &mut known.shared {
            log.accept();
        }
        Ok(())
    }

    /// Opens the log of a database in WAL mode and begins to read it. True when
    /// the database may be another than the one that is known.
    fn open_log(&self, known: &mut Known) -> Result<bool, Refusal> {
        let log = known.shared.insert(SharedLog::open(&self.path)?);
        self.logged.store(true, Ordering::SeqCst);
        if let Some(seen) = known.of_parent.take() {
            log.known(seen);
        } else {
            // `PRAGMA data_version` counts that (`walIndexReadHdr()`).
            known.changes += 1;
        }
        self.lock.stay(true)?;
        log.begin_read()
    }

    /// Forgets the log.
    fn unshare(&self, known: &mut Known) {
        known.shared = None;
        known.newer.clear();
        self.logged.store(false, Ordering::SeqCst);
    }

    /// What `SQLite` asks of the header of a file that is not empty
    /// (`lockBtree()`), and that its text is not in UTF-16.
    fn sound(&self, known: &Known, header: &[u8]) -> Result<(), Refusal> {
        let page = match header.get(16..18) {
            Some([0, 1]) => 65536,
            Some([high, low]) => u64::from(u16::from_be_bytes([*high, *low])),
            _ => 0,
        };
        let valid = header.len() == 100
            && header.starts_with(DB_MAGIC)
            && header[19] <= 2
            && header[21..24] == [64, 32, 32]
            && page.is_power_of_two()
            && (512..=65536).contains(&page);
        if !valid {
            return Err(Refusal::NotADatabase);
        }
        // The engine looks at it only when it opens a file: one that got its
        // UTF-16 later would be written to in UTF-8.
        let encoding = match number(header, 56) {
            2 => Some(DbEncoding::Utf16le),
            3 => Some(DbEncoding::Utf16be),
            _ => None,
        };
        if let Some(encoding) = encoding {
            return Err(Refusal::Encoding(encoding));
        }
        let there = self.size_of(known)?.div_ceil(page);
        let counted = header[24..28] == header[92..96];
        if counted && u64::from(number(header, 28)) > there {
            return Err(Refusal::Damaged);
        }
        if page - u64::from(header[20]) < 480 {
            return Err(Refusal::NotADatabase);
        }
        Ok(())
    }

    /// Takes the header `now` for that of the file.
    fn accept(&self, known: &mut Known, now: &[u8]) -> Result<(), Refusal> {
        let before = known.header;
        if let Some(before) = before.filter(|_| !now.is_empty()) {
            let alike = now.len() == 100
                && now.starts_with(DB_MAGIC)
                && now[16..18] == before[16..18]
                && now[20] == before[20];
            if !alike {
                // The engine cannot change its page size.
                return Err(Refusal::Other);
            }
        }
        if !now.is_empty() {
            known.first = None;
        }
        let map = PointerMap::of(now, self.size_of(known)?);
        self.mapped.store(map.is_some(), Ordering::Relaxed);
        known.map = map;
        known.version = version_of(now);
        let cookie = number(now, 40);
        if let Some(before) = before {
            known.blank = now.is_empty();
            // The engine keeps the schema with the highest cookie: another
            // schema gets a higher one than it was shown.
            let shown = number(&before, 40);
            known.least = if cookie == known.cookie && !now.is_empty() {
                shown
            } else {
                shown.wrapping_add(1)
            };
        }
        known.cookie = cookie;
        if before.is_some() || !now.is_empty() {
            known.generation += 1;
            known.changes += 1;
            known.stale = known.log.len() > 0;
        }
        Ok(())
    }

    /// The size of the file's pages, if it has any.
    pub fn page_size(&self) -> Option<u32> {
        let header = self.header().ok().filter(|h| h.starts_with(DB_MAGIC))?;
        match u16::from_be_bytes([*header.get(16)?, *header.get(17)?]) {
            1 => Some(65536),
            n => Some(u32::from(n)),
        }
    }

    /// Forgets the first page the engine made: the file has one.
    pub fn made_by_another(&self) {
        let mut known = lock(&self.known);
        known.first = None;
        known.header = None;
    }

    /// The first 100 bytes of the file, or none.
    fn start_of_file(&self) -> io::Result<Vec<u8>> {
        let mut header = vec![0; 100];
        let n = read_some(self.lock.file()?.as_ref(), 0, &mut header)?;
        header.truncate(n);
        Ok(header)
    }

    /// The first 100 bytes of the database that is read, or none.
    fn header(&self) -> io::Result<Vec<u8>> {
        self.header_of(&lock(&self.known))
    }

    fn header_of(&self, known: &Known) -> io::Result<Vec<u8>> {
        let Some(log) = &known.shared else {
            return self.start_of_file();
        };
        let mut header = vec![0; 100];
        let n = log.read(self.lock.file()?.as_ref(), 0, &mut header)?;
        header.truncate(n);
        Ok(header)
    }

    /// The first `len` bytes of the database after the last transaction, or
    /// what there is of them.
    fn newest_first(&self, known: &Known, len: usize) -> io::Result<Vec<u8>> {
        let mut first = vec![0; len];
        let n = match &known.shared {
            Some(log) => log.newest_first(self.lock.file()?.as_ref(), &mut first)?,
            None => read_some(self.lock.file()?.as_ref(), 0, &mut first)?,
        };
        first.truncate(n);
        Ok(first)
    }

    /// The size of the database file with all that is committed.
    fn size_of(&self, known: &Known) -> io::Result<u64> {
        match &known.shared {
            Some(log) => log.size(self.lock.file()?.as_ref()),
            None => Ok(self.lock.file()?.metadata()?.len()),
        }
    }

    /// Moves the log of a database in WAL mode into the file, as `mode` says and
    /// waiting for others at most for `limit`: whether somebody was in the way,
    /// how many frames the log has, and how many of them are in the file; -1
    /// where that is not known (`sqlite3PagerCheckpoint()`).
    pub fn checkpoint(&self, mode: Mode, limit: Duration) -> Result<[i64; 3], Refusal> {
        if lock(&self.known).shared.is_none() {
            return Ok([0, -1, -1]);
        }
        if !self.writable {
            return Err(Refusal::ReadOnly);
        }
        let once = |mode: Mode| -> Result<(), LockError> {
            let mut known = lock(&self.known);
            let Some(log) = &mut known.shared else {
                return Ok(());
            };
            let done = self
                .lock
                .with_file(|file| Ok(log.checkpoint_as(file, mode, self.syncs())));
            done.map_err(LockError::Io)?
        };
        let done = match mode {
            Mode::Passive => once(mode),
            _ => wait(limit, || once(mode)),
        };
        let busy = match done {
            Ok(()) => false,
            Err(LockError::Busy) if mode == Mode::Passive => return Ok([1, -1, -1]),
            Err(LockError::Busy) => {
                // As far as it goes.
                let _ = once(Mode::Passive);
                true
            }
            Err(e) => return Err(e.into()),
        };
        let counts = lock(&self.known).shared.as_ref().map(SharedLog::counts);
        let (frames, moved) = counts.transpose()?.unwrap_or_default();
        Ok([busy.into(), frames.into(), moved.into()])
    }

    /// Moves what the log of a database in WAL mode has into the file and
    /// deletes it, if nobody else has the database open. For the last
    /// connection of this process that is closed. Not when all of them were to
    /// read only: `SQLite` can't lock the file for itself then. Not when the
    /// file has lost its name (`sqlite3PagerClose()`): the log that is there
    /// now is another database's, and may have transactions nobody else has.
    pub fn leave(&self) {
        let _gate = self.gate();
        let mut hold = Hold::default();
        let ours = self.wal() && self.tidies.load(Ordering::Relaxed);
        if ours && self.has_its_name().unwrap_or(false) && self.share(&mut hold, true).is_ok() {
            if let Some(log) = &mut lock(&self.known).shared {
                let _ = self.lock.alone(hold, |file| log.finish(file, self.syncs()));
            }
            let _ = self.release(&mut hold, false);
        }
        self.unshare(&mut lock(&self.known));
        let _ = self.lock.stay(false);
    }

    /// Writes the mode a `journal_mode` pragma sets into the header of the
    /// file, which is locked. False when it has none yet: it gets it with its
    /// first transaction.
    pub fn set_wal(&self, wal: bool, safety: Safety) -> Result<bool, Refusal> {
        self.set_mode(wal, safety)
            .inspect_err(|_| self.lose(&io::ErrorKind::Other.into()))
    }

    fn set_mode(&self, wal: bool, safety: Safety) -> Result<bool, Refusal> {
        let mut known = lock(&self.known);
        if let Some(log) = &mut known.shared {
            let done = self
                .lock
                .with_file(|file| Ok(log.finish(file, safety.sync > 0)))?;
            // When it is not done, whoever reads next opens it again.
            self.unshare(&mut known);
            if !done? {
                return Err(Refusal::Lock(LockError::Busy));
            }
            self.lock.stay(false)?;
        }
        let before = self.start_of_file()?;
        let there = before.len() == 100;
        if there {
            let page = match u16::from_be_bytes([before[16], before[17]]) {
                1 => 65536,
                n => usize::from(n),
            };
            // The file may be longer: `SQLite` cuts it off after a transaction
            // is done, and may die before (`btreePagecount()`).
            let count = match number(&before, 28) {
                n if n > 0 && before[24..28] == before[92..96] => n,
                _ => {
                    let len = self.lock.file()?.metadata()?.len();
                    u32::try_from(len / page as u64).map_err(io::Error::other)?
                }
            };
            let mut first = vec![0; page];
            read_all(self.lock.file()?.as_ref(), 0, &mut first)?;
            seal(&mut first, &version_of(&before), count, wal);
            let version = version_of(&first);
            let own = BTreeMap::from([(1, first)]);
            let pages = Transaction {
                log: &Bytes::default(),
                page,
                at: BTreeMap::new(),
                own,
                old: None,
                reserved: before[20],
                wiped: false,
            };
            self.put(page, count, &pages, safety)?;
            known.version = version;
            known.changed();
        }
        known.wal = wal;
        if wal && there {
            self.take_log(&mut known);
        }
        Ok(there)
    }

    /// Writes a transaction with its journal.
    fn put(&self, page: usize, count: u32, pages: &dyn Pages, safety: Safety) -> io::Result<()> {
        let done = self.lock.with_file(|file| {
            Ok(journal::commit(
                file, &self.path, page, count, pages, safety,
            ))
        })?;
        self.or_lost(done)
    }

    /// The error of a transaction that is not in the file; when the file is not
    /// proven to be as it was before, nothing known of it counts any more.
    fn or_lost(&self, done: Result<(), journal::Failed>) -> io::Result<()> {
        done.map_err(|failed| {
            if !failed.as_before {
                self.lose(&failed.why);
            }
            failed.why
        })
    }

    /// Opens the log of the database this connection has just written in WAL
    /// mode, before anybody else can write to it.
    fn take_log(&self, known: &mut Known) {
        match (self.open_log(known), &mut known.shared) {
            (Ok(_), Some(log)) => log.accept(),
            // Others may write to it from now on.
            _ => self.lose(&io::ErrorKind::Other.into()),
        }
    }

    /// Fills `bytes`, the start of the first page, with that of an empty
    /// database like the one there was.
    fn empty_page(known: &Known, bytes: &mut [u8]) {
        let Some(mut header) = known.header else {
            return;
        };
        // The free pages, the map's root, `user_version`, `incremental` and
        // the application's id.
        for zero in [32..40, 52..56, 60..72] {
            header[zero].fill(0);
        }
        header[28..32].copy_from_slice(&1u32.to_be_bytes());
        header[40..44].copy_from_slice(&known.least.to_be_bytes());
        // A leaf without cells, whose content starts at the end of the page
        // (0: 65536).
        let end = u16::from_be_bytes([header[16], header[17]]);
        let end = if end == 1 { 0 } else { end };
        let end = end.wrapping_sub(u16::from(header[20])).to_be_bytes();
        let page = [&header[..], &[0x0d, 0, 0, 0, 0, end[0], end[1], 0]].concat();
        bytes.fill(0);
        for (to, from) in bytes.iter_mut().zip(page) {
            *to = from;
        }
    }

    /// Makes `bytes`, read from the database file at `pos`, what the engine
    /// is shown.
    fn shown(known: &mut Known, pos: u64, bytes: &mut [u8]) {
        if pos == 0 && bytes.len() >= 20 && bytes.starts_with(DB_MAGIC) && bytes[18..20] == [1, 1] {
            bytes[18..20].copy_from_slice(&[2, 2]);
        }
        if let Some(map) = &known.map {
            map.apply(pos, bytes);
        }
        if pos == 0 && bytes.len() >= 44 && bytes.starts_with(DB_MAGIC) {
            if number(bytes, 40) < known.least {
                bytes[40..44].copy_from_slice(&known.least.to_be_bytes());
            }
            if let Some(header) = bytes.first_chunk() {
                known.header = Some(*header);
            }
        }
    }

    fn read(&self, pos: u64, to: &mut [u8]) -> io::Result<usize> {
        let mut n = 0;
        if BLIND.get() {
            let mut known = lock(&self.known);
            if pos == 0 && known.header.is_some() {
                Self::empty_page(&known, to);
                // Who reads the file next forgets this page first.
                known.generation += 1;
                n = to.len();
            }
            return Ok(n);
        }
        if !self.read.load(Ordering::Relaxed) {
            return Ok(0);
        }
        self.locked()?;
        if !self.logged.load(Ordering::SeqCst) {
            n = read_some(self.lock.file()?.as_ref(), pos, to)?;
            if pos != 0 && !self.mapped.load(Ordering::Relaxed) {
                return Ok(n);
            }
        }
        let mut known = lock(&self.known);
        if let Some(n) = known.read_newer(pos, to)? {
            return Ok(n);
        }
        if let Some(log) = &known.shared {
            n = log.read(self.lock.file()?.as_ref(), pos, to)?;
        }
        if n == 0 && pos == 0 {
            if let Some(first) = &known.first {
                n = first.len().min(to.len());
                to[..n].copy_from_slice(&first[..n]);
            } else if known.blank {
                Self::empty_page(&known, to);
                return Ok(to.len());
            }
        }
        Self::shown(&mut known, pos, &mut to[..n]);
        Ok(n)
    }

    /// Whether what the engine reads now, from the file or from its log, is what
    /// the database has: without the lock somebody else may be writing to it, or
    /// have done so.
    fn locked(&self) -> io::Result<()> {
        self.lost()?;
        if self.private || self.lock.used() || self.covered.load(Ordering::Relaxed) {
            return Ok(());
        }
        self.unlocked.store(true, Ordering::Relaxed);
        Err(io::Error::other("the file is read without a lock"))
    }

    /// Notes what the engine writes to the file from its log, where that is not
    /// what is read there.
    fn written(&self, pos: u64, bytes: &[u8]) {
        if !self.logged.load(Ordering::SeqCst) {
            return;
        }
        let mut known = lock(&self.known);
        let Known { shared, newer, .. } = &mut *known;
        let Some(log) = shared else {
            return;
        };
        let Some(page) = log.ahead() else {
            return;
        };
        let Ok(first) = u32::try_from(pos / page as u64 + 1) else {
            return;
        };
        for (number, image) in (first..).zip(bytes.chunks_exact(page)) {
            let frame = if newer.len() < FEW_PAGES {
                None
            } else {
                log.frame_of(number, image)
            };
            let page = match frame {
                Some(frame) => Newer::Frame(frame),
                None => Newer::Image(image.to_vec()),
            };
            newer.insert(number, page);
        }
    }

    /// Writes `bytes` to the log at `pos`. If they end a transaction, it goes
    /// into the database file, and if it cannot, the write fails, which makes
    /// the engine give the transaction up.
    fn write_log(&self, pos: u64, bytes: &[u8]) -> tc::Result<()> {
        let odd = |what: &str| LimboError::InternalError(format!("log: {what}"));
        self.lost().map_err(failed)?;
        let mut known = lock(&self.known);
        let Some(frames) = pos.checked_sub(LOG_HEADER) else {
            if pos != 0 || bytes.len() as u64 != LOG_HEADER {
                return Err(odd("part of a header"));
            }
            known.log.cut(0).map_err(failed)?;
            known.applied = LOG_HEADER;
            known.stale = false;
            return self.to_log(&mut known, 0, bytes);
        };
        let mut size = [0; 4];
        known.log.read(8, &mut size).map_err(failed)?;
        let page = u32::from_be_bytes(size) as usize;
        let frame = page + FRAME_HEADER;
        if page < 512
            || !frames.is_multiple_of(frame as u64)
            || bytes.is_empty()
            || !bytes.len().is_multiple_of(frame)
        {
            return Err(odd("part of a frame"));
        }
        if (known.writer.is_none() && !self.private) || known.stale {
            return Err(odd("written without a lock"));
        }
        let heads = bytes.chunks_exact(frame).map(|f| number(f, 4));
        let ends: Vec<u32> = heads.filter(|count| *count > 0).collect();
        let count = number(bytes, bytes.len() - frame + 4);
        if ends.len() > usize::from(count > 0) {
            return Err(odd("two transactions at once"));
        }
        if count == 0 {
            return self.to_log(&mut known, pos, bytes);
        }
        if !self.private {
            let writer = known.writer.clone();
            // The readers in the way may be threads of this process.
            drop(known);
            let limit = writer.as_ref().map_or(Duration::ZERO, |w| w.limit);
            let all = writer.map(|w| lock(&w.with).clone()).unwrap_or_default();
            let alone = all
                .iter()
                .filter(|f| !std::ptr::eq(Arc::as_ptr(f), self))
                .try_for_each(|f| wait(limit, || f.exclude()))
                .and_then(|()| wait(limit, || self.exclude()));
            known = lock(&self.known);
            if let Err(e) = alone {
                known.failed = Some(e.into());
                return Err(LimboError::InternalError("database is locked".into()));
            }
        }
        self.to_log(&mut known, pos, bytes)?;
        let end = pos + bytes.len() as u64;
        self.commit(&mut known, page, count, end).map_err(|e| {
            self.doubt.store(true, Ordering::Relaxed);
            let text = format!("{e:?}");
            known.failed = Some(e);
            LimboError::InternalError(text)
        })
    }

    /// Writes `bytes` to the engine's log. A long transaction has it in a file,
    /// among the temporary ones. `SQLite` needs no room there, but some beside
    /// the database: where there is none, or none any more, it goes on there.
    /// An error makes the engine roll the transaction back, as `SQLite` does.
    fn to_log(&self, known: &mut Known, pos: u64, bytes: &[u8]) -> tc::Result<()> {
        let Err(why) = known.log.write(pos, bytes) else {
            return Ok(());
        };
        let beside = match self.path.parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        let device = |m: io::Result<std::fs::Metadata>| m.ok().map(|m| m.dev());
        let tried = match &known.log {
            Bytes::Memory(_) => None,
            Bytes::File(file, _) => device(file.metadata()),
        };
        let other = tried.is_none() || tried != device(beside.metadata());
        if other && known.log.go_on_in(beside).is_ok() && known.log.write(pos, bytes).is_ok() {
            return Ok(());
        }
        let kind = why.kind();
        known.failed = Some(why.into());
        Err(failed(kind.into()))
    }

    /// Overwrites the pages a transaction made free with zeros, and what is
    /// left in those that list them (`freePage2()`). The engine leaves them as
    /// they were. `own` gets them, unless they were free before.
    fn wipe_freed(
        &self,
        known: &Known,
        page: usize,
        count: u32,
        at: &BTreeMap<u32, u64>,
        own: &mut BTreeMap<u32, Vec<u8>>,
    ) -> Result<(), Refusal> {
        let Some(mut trunk) = own
            .get(&1)
            .filter(|_| at.contains_key(&1))
            .map(|p| number(p, 32))
        else {
            return Ok(());
        };
        let listed = |trunk: &[u8]| -> Vec<u32> {
            let most = page / 4 - 2;
            let n = (number(trunk, 4) as usize).min(most);
            (0..n).map(|i| number(trunk, 8 + 4 * i)).collect()
        };
        // The first ones of the old list are those the transaction may have
        // changed.
        let mut before = BTreeSet::new();
        let mut old = vec![0; page];
        let mut next = known.header.map_or(0, |h| number(&h, 32));
        while next > 1 && at.contains_key(&next) && before.insert(next) {
            if self.committed(known, next, &mut old)? < page {
                break;
            }
            before.extend(listed(&old));
            next = number(&old, 0);
        }
        let mut seen = BTreeSet::new();
        while trunk > 1 && trunk <= count && seen.insert(trunk) {
            let Some(at_log) = at.get(&trunk) else {
                break;
            };
            let mut image = vec![0; page];
            known.log.read(*at_log, &mut image)?;
            let leaves = listed(&image);
            image[8 + 4 * leaves.len()..].fill(0);
            for leaf in leaves.into_iter().filter(|n| (2..=count).contains(n)) {
                if at.contains_key(&leaf) || !before.contains(&leaf) {
                    own.insert(leaf, vec![0; page]);
                }
            }
            let next = number(&image, 0);
            own.insert(trunk, image);
            trunk = next;
        }
        Ok(())
    }

    /// Reads the page `number` after the last transaction into `to`, as it is
    /// in the file or its log.
    fn committed(&self, known: &Known, number: u32, to: &mut [u8]) -> io::Result<usize> {
        let pos = u64::from(number - 1) * to.len() as u64;
        match &known.shared {
            Some(log) => log.read(self.lock.file()?.as_ref(), pos, to),
            None => read_some(self.lock.file()?.as_ref(), pos, to),
        }
    }

    /// Puts `new`, the same database as the engine wrote it, in the place of
    /// the one in the file, for the one that writes, and in rollback mode has
    /// the file alone. In pages of the same size it is a transaction like one of
    /// another process: all read the file again. In pages of another size, which
    /// a database in WAL mode does not get, nobody who has the file open can go
    /// on with it ([`Refusal::Other`]).
    pub fn replace(&self, mut new: Vec<u8>, safety: Safety) -> Result<(), Refusal> {
        let before = self.header()?;
        let wal = self.wal();
        let (Some(from), Some(to)) = (page_size(&before), page_size(&new)) else {
            return Err(Refusal::Other);
        };
        let count = u32::try_from(new.len() / to).map_err(io::Error::other)?;
        let cookie = number(&before, 40).wrapping_add(1);
        new[40..44].copy_from_slice(&cookie.to_be_bytes());
        seal(&mut new, &version_of(&before), count, wal);
        let reserved = new[20];
        let wiped = self.secure_delete.load(Ordering::Relaxed) != 0;
        for (n, page) in (0u64..).zip(new.chunks_exact_mut(to)) {
            if wiped {
                let start = if n == 0 { 100 } else { 0 };
                zero_btree_page_free(page, start, to - usize::from(reserved));
            }
        }
        self.unmoved()?;
        let mut known = lock(&self.known);
        if let Some(log) = &mut known.shared {
            log.append(to, count, &Whole(to, &new), safety.sync)?;
            known.changed();
        } else {
            drop(known);
            let write =
                |file: &Arc<Disk>| Ok(journal::replace(file, &self.path, from, &new, safety));
            let done = self.lock.with_file(write)?;
            lock(&self.known).changed();
            self.or_lost(done).map_err(|e| self.denied(e))?;
        }
        // The engine knows nothing of it.
        self.doubt.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Puts what the log has up to `end` and the file does not into the file:
    /// a transaction, after which the database has `count` pages of `page`
    /// bytes.
    fn commit(&self, known: &mut Known, page: usize, count: u32, end: u64) -> Result<(), Refusal> {
        let mut at = BTreeMap::new();
        let mut frame = known.applied.max(LOG_HEADER);
        while frame < end {
            let mut head = [0; 4];
            known.log.read(frame, &mut head)?;
            frame += FRAME_HEADER as u64;
            at.insert(u32::from_be_bytes(head), frame);
            frame += page as u64;
        }
        let mut own = BTreeMap::new();
        // The log gets the first page only when it is another one. Else it is
        // the one that was read or written last: nobody has written since.
        let whole = known.shared.is_none()
            || known.map.is_some()
            || known.first.is_some()
            || known.header.is_none()
            || at.contains_key(&1)
            || number(&known.version, 4) != count;
        let mut new = None;
        let mut old = None;
        if whole {
            let mut first = Vec::with_capacity(page);
            if let Some(at) = at.get(&1) {
                known.log.add_to(*at, page, &mut first)?;
            } else if let Some(new) = &known.first {
                first.clone_from(new);
            } else {
                first = self.newest_first(known, page)?;
                old = known.shared.is_none().then(|| first.clone());
                if let Some(map) = &known.map {
                    map.apply(0, &mut first);
                }
            }
            if first.len() != page || !first.starts_with(DB_MAGIC) {
                return Err(io::Error::from(io::ErrorKind::InvalidData).into());
            }
            let mut shown: Option<[u8; 100]> = first.first_chunk().copied();
            if let Some(shown) = &mut shown {
                // The engine goes on with the cookie it was shown.
                if number(&shown[..], 40) < known.least {
                    shown[40..44].copy_from_slice(&known.least.to_be_bytes());
                }
            }
            seal(&mut first, &known.version, count, known.wal);
            new = Some((shown, version_of(&first), number(&first, 40)));
            own.insert(1, first);
        }
        if let Some(map) = &known.map {
            // The engine took the map's pages for free ones; it wrote some of
            // them, or all.
            for n in map.pages.iter().filter(|n| !at.contains_key(*n)) {
                let mut image = vec![0; page];
                map.apply(u64::from(n - 1) * page as u64, &mut image);
                own.insert(*n, image);
            }
        }
        if self.secure_delete.load(Ordering::Relaxed) == 1 {
            self.wipe_freed(known, page, count, &at, &mut own)?;
        }
        let safety = known.writer.as_ref().map_or(
            Safety {
                keep: Keep::Memory,
                sync: 0,
            },
            |w| w.safety,
        );
        // From here on the journal is that of `journal::commit()`.
        let journal = std::mem::take(&mut known.journal);
        if safety.keep != Keep::Memory && !known.wal && !journal {
            self.unmoved()?;
        }
        let reserved = known.header.map_or(0, |h| h[20]);
        let wiped = self.secure_delete.load(Ordering::Relaxed) != 0;
        let pages = Transaction {
            reserved,
            wiped,
            log: &known.log,
            page,
            at,
            own,
            old,
        };
        if let Some(log) = &mut known.shared {
            log.append(page, count, &pages, safety.sync)?;
        } else {
            self.put(page, count, &pages, safety)
                .map_err(|e| self.denied(e))?;
        }
        if let Some((shown, version, cookie)) = new {
            known.header = shown;
            known.version = version;
            known.cookie = cookie;
        }
        known.changed();
        known.applied = end;
        known.first = None;
        known.blank = false;
        if let Some(map) = known.map.take() {
            known.had_mode = map.mode;
        }
        self.mapped.store(false, Ordering::Relaxed);
        if known.wal && known.shared.is_none() && !self.private {
            // A new database.
            self.take_log(known);
        }
        Ok(())
    }
}

/// An error of the system that makes the engine roll the transaction back, as
/// `SQLite` does (`sqlite3VdbeHalt()`): it may have come in the middle of a
/// statement, and the engine goes on with half of it after one of its own.
#[allow(clippy::needless_pass_by_value)] // for `map_err`
fn failed(e: io::Error) -> LimboError {
    match e.kind() {
        // Nobody has locked the file: the statement runs again.
        io::ErrorKind::Other => LimboError::InternalError(e.to_string()),
        io::ErrorKind::StorageFull => LimboError::DatabaseFull,
        kind => tc::CompletionError::IOError(kind, "read").into(),
    }
}

/// `n` bytes, as a completion counts them.
fn counted(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// The platform's files, with the database of `state` and its log as the
/// module says.
pub(crate) struct DiskIo {
    inner: Arc<tc::PlatformIO>,
    path: String,
    state: Arc<FileState>,
}

impl DiskIo {
    pub fn new(path: &str, state: &Arc<FileState>) -> tc::Result<Self> {
        Ok(DiskIo {
            inner: Arc::new(tc::PlatformIO::new()?),
            path: path.to_string(),
            state: Arc::clone(state),
        })
    }
}

impl Clock for DiskIo {
    fn current_time_monotonic(&self) -> MonotonicInstant {
        self.inner.current_time_monotonic()
    }

    fn current_time_wall_clock(&self) -> WallClockInstant {
        self.inner.current_time_wall_clock()
    }
}

impl IO for DiskIo {
    fn open_file(&self, path: &str, flags: OpenFlags, direct: bool) -> tc::Result<Arc<dyn File>> {
        if ATTACHED.get().is_some() {
            return Ok(Arc::new(NoFile));
        }
        if path == self.path {
            return Ok(Arc::new(DbFile(Arc::clone(&self.state))));
        }
        if path.strip_suffix("-wal") == Some(self.path.as_str()) {
            return Ok(Arc::new(LogFile(Arc::clone(&self.state))));
        }
        self.inner.open_file(path, flags, direct)
    }

    fn remove_file(&self, path: &str) -> tc::Result<()> {
        self.inner.remove_file(path)
    }

    fn file_id(&self, path: &str) -> tc::Result<FileId> {
        let own = self.state.number.filter(|_| path == self.path);
        match ATTACHED.get().or(own) {
            Some(number) => Ok(engine_id(number)),
            None => self.inner.file_id(path),
        }
    }

    fn step(&self) -> tc::Result<()> {
        self.inner.step()
    }
}

/// What the engine opens for a file it attaches, before it finds that it has
/// the database ([`Attached`]). It would lock the file itself. It does not use
/// it; if it did, that has to fail.
struct NoFile;

impl NoFile {
    fn error<T>() -> tc::Result<T> {
        Err(failed(io::Error::other(
            "the attached database is not open",
        )))
    }
}

impl File for NoFile {
    fn lock_file(&self, _: bool) -> tc::Result<()> {
        Self::error()
    }

    fn unlock_file(&self) -> tc::Result<()> {
        Self::error()
    }

    fn pread(&self, _: u64, _: Completion) -> tc::Result<Completion> {
        Self::error()
    }

    fn pwrite(&self, _: u64, _: Arc<Buffer>, _: Completion) -> tc::Result<Completion> {
        Self::error()
    }

    fn sync(&self, _: Completion, _: FileSyncType) -> tc::Result<Completion> {
        Self::error()
    }

    fn size(&self) -> tc::Result<u64> {
        Self::error()
    }

    fn truncate(&self, _: u64, _: Completion) -> tc::Result<Completion> {
        Self::error()
    }
}

/// The database file. The locks on it are the connections'.
struct DbFile(Arc<FileState>);

impl File for DbFile {
    fn lock_file(&self, _: bool) -> tc::Result<()> {
        Ok(())
    }

    fn unlock_file(&self) -> tc::Result<()> {
        Ok(())
    }

    fn pread(&self, pos: u64, c: Completion) -> tc::Result<Completion> {
        let buffer = c.as_read().buf_arc();
        let n = self.0.read(pos, buffer.as_mut_slice()).map_err(failed)?;
        c.complete(counted(n));
        Ok(c)
    }

    /// The file has what is committed. The engine writes only the first page
    /// of a new database here before its log.
    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, c: Completion) -> tc::Result<Completion> {
        let mut known = lock(&self.0.known);
        if pos == 0 && known.header.is_none() {
            known.first = Some(buffer.as_slice().to_vec());
            known.header = buffer.as_slice().first_chunk().copied();
        }
        drop(known);
        self.0.written(pos, buffer.as_slice());
        c.complete(counted(buffer.len()));
        Ok(c)
    }

    fn pwritev(
        &self,
        mut pos: u64,
        buffers: Vec<Arc<Buffer>>,
        c: Completion,
    ) -> tc::Result<Completion> {
        for buffer in &buffers {
            self.0.written(pos, buffer.as_slice());
            pos += buffer.len() as u64;
        }
        c.complete(counted(buffers.iter().map(|b| b.len()).sum()));
        Ok(c)
    }

    fn sync(&self, c: Completion, _: FileSyncType) -> tc::Result<Completion> {
        c.complete(0);
        Ok(c)
    }

    fn size(&self) -> tc::Result<u64> {
        let known = lock(&self.0.known);
        let len = if self.0.read.load(Ordering::Relaxed) {
            self.0.size_of(&known).map_err(failed)?
        } else {
            0
        };
        let first = known.first.as_ref().map_or(0, Vec::len);
        Ok(len.max(first as u64))
    }

    fn truncate(&self, _: u64, c: Completion) -> tc::Result<Completion> {
        c.complete(0);
        Ok(c)
    }
}

/// The engine's write-ahead log.
struct LogFile(Arc<FileState>);

impl File for LogFile {
    fn lock_file(&self, _: bool) -> tc::Result<()> {
        Ok(())
    }

    fn unlock_file(&self) -> tc::Result<()> {
        Ok(())
    }

    fn pread(&self, pos: u64, c: Completion) -> tc::Result<Completion> {
        // A connection that opens the database reads it again for its first
        // statement.
        if !BLIND.get() {
            self.0.locked().map_err(failed)?;
        }
        let buffer = c.as_read().buf_arc();
        let read = lock(&self.0.known).log.read(pos, buffer.as_mut_slice());
        c.complete(counted(read.map_err(failed)?));
        Ok(c)
    }

    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, c: Completion) -> tc::Result<Completion> {
        self.0.write_log(pos, buffer.as_slice())?;
        c.complete(counted(buffer.len()));
        Ok(c)
    }

    fn pwritev(
        &self,
        pos: u64,
        buffers: Vec<Arc<Buffer>>,
        c: Completion,
    ) -> tc::Result<Completion> {
        if let [buffer] = &buffers[..] {
            return self.pwrite(pos, Arc::clone(buffer), c);
        }
        let bytes: Vec<&[u8]> = buffers.iter().map(|b| b.as_slice()).collect();
        let bytes = bytes.concat();
        self.0.write_log(pos, &bytes)?;
        c.complete(counted(bytes.len()));
        Ok(c)
    }

    /// What is committed is in the database file, and synced there.
    fn sync(&self, c: Completion, _: FileSyncType) -> tc::Result<Completion> {
        c.complete(0);
        Ok(c)
    }

    fn size(&self) -> tc::Result<u64> {
        Ok(lock(&self.0.known).log.len())
    }

    fn truncate(&self, len: u64, c: Completion) -> tc::Result<Completion> {
        let mut known = lock(&self.0.known);
        known.log.cut(len).map_err(failed)?;
        known.applied = known.applied.min(len.max(LOG_HEADER));
        known.stale &= len > 0;
        drop(known);
        c.complete(0);
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::faults;

    fn header(page: u16, counter: u32, count: u32, root: u32, free: [u32; 2]) -> Vec<u8> {
        let mut h = vec![0; 100];
        h[..16].copy_from_slice(DB_MAGIC);
        h[16..18].copy_from_slice(&page.to_be_bytes());
        h[18..20].copy_from_slice(&[1, 1]);
        h[21..24].copy_from_slice(&[64, 32, 32]);
        for (at, n) in [
            (24, counter),
            (28, count),
            (32, free[0]),
            (36, free[1]),
            (52, root),
            (92, counter),
        ] {
            h[at..at + 4].copy_from_slice(&n.to_be_bytes());
        }
        h
    }

    /// A leaf page of a table with the row numbers and texts of `rows`, each cell
    /// `gap` bytes before the one after it, and 0xaa where no cell is.
    fn leaf(rows: &[(u8, &[u8])], gap: usize) -> (Vec<u8>, Vec<std::ops::Range<usize>>) {
        let (mut page, mut at, mut cells) = (vec![0xaa; 512], 512, Vec::new());
        for (i, (rowid, text)) in rows.iter().enumerate() {
            let serial = u8::try_from(text.len() * 2 + 13).expect("a short text");
            let size = u8::try_from(text.len() + 2).expect("a short text");
            let cell = [&[size, *rowid, 2, serial], *text].concat();
            at -= cell.len() + if i == 0 { 0 } else { gap };
            page[at..at + cell.len()].copy_from_slice(&cell);
            page[8 + 2 * i..][..2].copy_from_slice(&u16::try_from(at).expect("512").to_be_bytes());
            cells.push(at..at + cell.len());
        }
        let [high, low] = u16::try_from(at).expect("512").to_be_bytes();
        let count = u8::try_from(rows.len()).expect("few rows");
        let gaps = u8::try_from(gap * (rows.len() - 1)).expect("few bytes");
        page[..8].copy_from_slice(&[0x0d, 0, 0, 0, count, high, low, gaps]);
        (page, cells)
    }

    #[test]
    fn nothing_of_what_was_deleted_stays_in_a_page() {
        let rows: [(u8, &[u8]); 3] = [(1, b"first"), (2, b"the second"), (3, b"3")];
        for gap in [0, 1, 3] {
            let (before, cells) = leaf(&rows, gap);
            let mut page = before.clone();
            assert!(zero_btree_page_free(&mut page, 0, 512), "gap {gap}");
            for (i, (&now, &then)) in page.iter().zip(&before).enumerate() {
                let used = i < 14 || cells.iter().any(|c| c.contains(&i));
                assert_eq!(now, if used { then } else { 0 }, "gap {gap}, byte {i}");
            }
            assert!(!zero_btree_page_free(&mut page, 0, 512), "gap {gap}, again");
        }
        // The second cell is deleted: its place is a freeblock, whose own four
        // bytes stay.
        let (mut page, cells) = leaf(&rows, 0);
        zero_btree_page_free(&mut page, 0, 512);
        let free = cells[1].clone();
        let size = u8::try_from(free.len()).expect("a short cell");
        page[free.start..free.start + 4].copy_from_slice(&[0, 0, 0, size]);
        page.copy_within(12..14, 10);
        page[12..14].fill(0);
        page[1..3].copy_from_slice(&u16::try_from(free.start).expect("512").to_be_bytes());
        page[4] = 2;
        let mut wiped = page.clone();
        assert!(zero_btree_page_free(&mut wiped, 0, 512));
        page[free.start + 4..free.end].fill(0);
        assert_eq!(wiped, page);
    }

    #[test]
    fn a_pointer_map_becomes_free_pages() {
        // 512 bytes a page: 102 entries, so pages 2, 105 and 208.
        let map = PointerMap::of(&header(512, 7, 210, 3, [9, 4]), 0).expect("a map");
        assert_eq!(map.mode, 1);
        assert_eq!(map.pages, [2, 105, 208]);
        let mut first = header(512, 7, 210, 3, [9, 4]);
        map.apply(0, &mut first);
        assert_eq!([number(&first, 32), number(&first, 36)], [2, 7]);
        assert_eq!([number(&first, 52), number(&first, 64)], [0, 0]);
        assert_eq!(number(&first, 28), 210);
        let mut page = vec![0xff; 512];
        map.apply(207 * 512, &mut page);
        assert_eq!([number(&page, 0), number(&page, 4)], [9, 0]);
        let mut other = vec![0xff; 512];
        map.apply(3 * 512, &mut other);
        assert!(other.iter().all(|b| *b == 0xff));
    }

    #[test]
    fn a_page_count_of_another_change_is_not_used() {
        let mut h = header(512, 7, 210, 3, [0, 0]);
        h[92] = 1;
        let map = PointerMap::of(&h, 512 * 50).expect("a map");
        assert_eq!(map.pages, [2]);
        assert!(PointerMap::of(&header(512, 7, 210, 0, [0, 0]), 0).is_none());
    }

    #[test]
    fn an_emptied_file_is_an_empty_database() {
        let mut known = Known::default();
        let mut page = header(4096, 7, 210, 3, [9, 4]);
        page[20] = 32;
        page[43] = 5;
        FileState::shown(&mut known, 0, &mut page);
        known.least = 6;
        let mut empty = vec![0xff; 4096];
        FileState::empty_page(&known, &mut empty);
        assert_eq!(empty[..18], page[..18]);
        assert_eq!([number(&empty, 28), number(&empty, 40)], [1, 6]);
        assert_eq!([number(&empty, 32), number(&empty, 36)], [0, 0]);
        assert_eq!(empty[100..108], [0x0d, 0, 0, 0, 0, 0x0f, 0xe0, 0]);
        assert!(empty[108..].iter().all(|b| *b == 0));
        let mut start = [0xff; 100];
        FileState::empty_page(&known, &mut start);
        assert_eq!(start[..], empty[..100]);
    }

    /// The header of the file the engine left (C's a.db differs from it in
    /// bytes 18, 19, 27, 48 to 51 and 92 to 99).
    #[test]
    fn the_header_is_made_sqlite_s() {
        let mut h = header(4096, 1, 2, 0, [0, 0]);
        h[18..20].fill(2);
        h[48..52].copy_from_slice(&(-2000i32).to_be_bytes());
        h[92..100].copy_from_slice(&[0, 46, 126, 120, 0, 46, 126, 120]);
        let before = header(4096, 8, 2, 0, [0, 0]);
        let mut w = h.clone();
        seal(&mut h, &version_of(&before), 3, false);
        assert_eq!(h[18..20], [1, 1]);
        assert_eq!([number(&h, 24), number(&h, 28)], [9, 3]);
        assert_eq!([number(&h, 48), number(&h, 92)], [0, 9]);
        assert_eq!(h[96..100], crate::ffi::libversion_number().to_be_bytes());
        // A new file, and WAL mode.
        seal(&mut w, &[], 1, true);
        assert_eq!(w[18..20], [2, 2]);
        assert_eq!([number(&w, 24), number(&w, 92)], [1, 1]);
        // One without tables, as `sqlite3BtreeSetVersion()` leaves it.
        let mut page = header(4096, 0, 1, 0, [0, 0]);
        page.resize(4096, 0);
        page[40..48].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 4]);
        page[56..60].copy_from_slice(&1u32.to_be_bytes());
        page[100] = 0x0d;
        let mut used = page.clone();
        used[104] = 1;
        for (page, left) in [(&mut page, [0, 0]), (&mut used, [4, 1])] {
            seal(page, &[], 1, true);
            assert_eq!([number(page, 44), number(page, 56)], left);
        }
    }

    #[test]
    fn a_long_log_goes_on_in_a_file() {
        let mut log = Bytes::default();
        let part = vec![7; 1 << 20];
        for i in 0..6 {
            log.write(i << 20, &part).expect("written");
        }
        log.write(5, &[1, 2, 3]).expect("written");
        assert!(matches!(log, Bytes::File(..)));
        assert_eq!(log.len(), 6 << 20);
        let mut four = [0; 4];
        assert_eq!(log.read(4, &mut four).expect("read"), 4);
        assert_eq!(four, [7, 1, 2, 3]);
        assert_eq!(log.read((6 << 20) - 1, &mut four).expect("read"), 1);
        assert_eq!(log.read(9 << 20, &mut four).expect("read"), 0);
        log.cut(6).expect("cut");
        assert_eq!(log.len(), 6);
        log.cut(0).expect("cut");
        assert!(matches!(log, Bytes::Memory(_)));
    }

    /// No room among the temporary files, and then none beside the database.
    #[test]
    fn a_long_transaction_goes_on_beside_the_database_or_is_refused() {
        let path = two_pages("long-log", false);
        let state = opened(&path);
        let mut hold = Hold::default();
        state.share(&mut hold, true).expect("shared");
        state.reserve(&mut hold, writer(0)).expect("reserved");
        let mut log = vec![0; 32];
        log[8..12].copy_from_slice(&512u32.to_be_bytes());
        state.write_log(0, &log).expect("a header");
        let part = frame(2, 0, &[3; 512]).repeat(2000);
        let mut at = 32;
        let mut add = |many| {
            let (done, _) = faults::with_writes(0, many, || state.write_log(at, &part));
            at += if done.is_ok() { part.len() as u64 } else { 0 };
            done
        };
        for many in [0, 0, 0, 1] {
            add(many).expect("written");
        }
        let start = 32 + 536 * 2000 * 3 + 24;
        let mut page = [0; 512];
        lock(&state.known).log.read(start, &mut page).expect("read");
        assert_eq!(page, [3; 512]);
        let refused = add(2).expect_err("no room");
        assert!(matches!(refused, LimboError::CompletionError(_)));
        assert!(matches!(
            state.failure(),
            Some(Refusal::Lock(LockError::Io(_)))
        ));
        state.release(&mut hold, false).expect("released");
        assert_eq!(std::fs::read(&path).expect("read")[512], 2);
    }

    /// A frame of the engine's log.
    fn frame(page: u32, count: u32, image: &[u8]) -> Vec<u8> {
        let head = [page.to_be_bytes(), count.to_be_bytes()].concat();
        [&head[..], &[0; 16], image].concat()
    }

    #[test]
    fn a_transaction_goes_into_the_file_when_nobody_reads() {
        let path = std::env::temp_dir().join(format!("ferric-disk-{}", std::process::id()));
        let mut first = header(512, 7, 2, 0, [0, 0]);
        first.resize(512, 0);
        std::fs::write(&path, [&first[..], &[2; 512]].concat()).expect("a file");
        let name = path.to_str().expect("a name");
        let open = || FileState::open(name, false, false).expect("open");
        let (ours, theirs) = (open(), open());
        let [mut writer, mut reader] = [Hold::default(); 2];
        let safety = Safety {
            keep: Keep::Delete,
            sync: 0,
        };
        let limit = Duration::ZERO;
        ours.share(&mut writer, true).expect("shared");
        theirs.share(&mut reader, true).expect("shared");
        let begun = theirs.generation();
        let mut log = vec![0; 32];
        log[8..12].copy_from_slice(&512u32.to_be_bytes());
        ours.write_log(0, &log).expect("a header");
        // Nobody writes without the lock.
        assert!(ours.write_log(32, &frame(2, 0, &[3; 512])).is_err());
        let with = Together::default();
        let own = Arc::default();
        let wants = Writer {
            limit,
            safety,
            long: crate::wal::LONG,
            with,
            own,
        };
        ours.reserve(&mut writer, wants).expect("reserved");
        ours.write_log(32, &frame(2, 0, &[3; 512])).expect("a page");
        let last = [frame(2, 0, &[4; 512]), frame(3, 3, &[5; 512])].concat();
        if cfg!(target_os = "linux") {
            assert!(ours.write_log(568, &last).is_err());
            assert!(matches!(
                ours.failure(),
                Some(Refusal::Lock(LockError::Busy))
            ));
            assert_eq!(std::fs::read(&path).expect("read")[512], 2);
        }
        theirs.release(&mut reader, false).expect("released");
        ours.write_log(568, &last).expect("committed");
        ours.release(&mut writer, false).expect("released");
        let bytes = std::fs::read(&path).expect("read");
        assert_eq!((bytes.len(), bytes[512], bytes[1024]), (1536, 4, 5));
        assert_eq!([number(&bytes, 24), number(&bytes, 28)], [8, 3]);
        // The other one sees that it has to read the file again.
        let mut page = [0; 512];
        theirs.share(&mut reader, true).expect("shared");
        theirs.read(0, &mut page).expect("read");
        assert_eq!(theirs.generation(), begun + 1);
        assert_eq!(page[18..20], [2, 2]);
        let _ = std::fs::remove_file(path);
    }

    /// A database of two pages of 512 bytes, in WAL mode or not.
    fn two_pages(name: &str, wal: bool) -> PathBuf {
        let path = std::env::temp_dir().join(format!("ferric-disk-{}-{name}", std::process::id()));
        for suffix in ["-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(sibling(&path, suffix));
        }
        let mut first = header(512, 7, 2, 0, [0, 0]);
        first[18..20].fill(if wal { 2 } else { 1 });
        first.resize(512, 0);
        std::fs::write(&path, [&first[..], &[2; 512]].concat()).expect("a file");
        path
    }

    fn opened(path: &Path) -> Arc<FileState> {
        FileState::open(path.to_str().expect("a name"), false, false).expect("open")
    }

    /// A signal breaks a read off, and the system gives a part of it.
    #[test]
    fn a_read_that_is_broken_off_goes_on() {
        for wal in [false, true] {
            let path = two_pages(if wal { "short-wal" } else { "short" }, wal);
            let state = opened(&path);
            let mut hold = Hold::default();
            let mut page = [0; 512];
            faults::with_short_reads(|| {
                state.share(&mut hold, true).expect("shared");
                assert_eq!(state.read(512, &mut page).expect("read"), 512);
                assert_eq!(state.header().expect("read").len(), 100);
            });
            assert_eq!((page, state.wal()), ([2; 512], wal));
            state.release(&mut hold, false).expect("released");
            state.leave();
        }
    }

    #[test]
    fn who_has_a_file_without_a_name_leaves_the_log_of_the_new_one() {
        let path = two_pages("replaced", true);
        let old = opened(&path);
        let mut hold = Hold::default();
        old.share(&mut hold, true).expect("shared");
        old.release(&mut hold, false).expect("released");
        let new = two_pages("new", true);
        for suffix in ["-wal", "-shm"] {
            std::fs::remove_file(sibling(&path, suffix)).expect("removed");
        }
        std::fs::rename(new, &path).expect("renamed");
        std::fs::write(sibling(&path, "-wal"), b"transactions").expect("written");
        old.leave();
        assert!(sibling(&path, "-wal").exists());
    }

    fn writer(sync: u8) -> Writer {
        Writer {
            limit: Duration::ZERO,
            safety: Safety {
                keep: Keep::Delete,
                sync,
            },
            long: crate::wal::LONG,
            with: Together::default(),
            own: Arc::default(),
        }
    }

    /// Writes a transaction as the engine does: two pages of three.
    fn transact(state: &Arc<FileState>, hold: &mut Hold, sync: u8) -> tc::Result<()> {
        let mut log = vec![0; 32];
        log[8..12].copy_from_slice(&512u32.to_be_bytes());
        state.write_log(0, &log)?;
        state.reserve(hold, writer(sync)).expect("reserved");
        let both = [frame(2, 0, &[4; 512]), frame(3, 3, &[5; 512])].concat();
        state.write_log(32, &both)
    }

    /// The device fails while a transaction is written and while it is rolled
    /// back. The connection reads on only where nothing has changed.
    #[test]
    fn who_reads_on_after_a_failure_finds_all_or_nothing() {
        let mut lost = 0;
        for first in 0.. {
            let path = two_pages("broken", false);
            let state = opened(&path);
            let mut hold = Hold::default();
            state.share(&mut hold, true).expect("shared");
            let (done, hit) = faults::with_writes(first, 3, || transact(&state, &mut hold, 0));
            assert_eq!(done.is_err(), hit);
            state.release(&mut hold, true).expect("released");
            let mut page = [0; 512];
            if state.goes_on(hold).is_err() {
                lost += 1;
                // Nor can it write a journal in the place of the hot one, or
                // somebody else of this process join it.
                assert!(state.read(512, &mut page).is_err());
                assert!(state.reserve(&mut hold, writer(0)).is_err());
                let mut other = Hold::default();
                let joined = state.share(&mut other, true);
                assert!(matches!(joined, Err(Refusal::Lock(LockError::Busy))));
                state.release(&mut hold, false).expect("released");
                let before = state.generation();
                state.share(&mut hold, true).expect("shared");
                assert!(state.generation() > before);
            }
            state.read(512, &mut page).expect("read");
            assert_eq!(page, [if hit { 2 } else { 4 }; 512], "{first}");
            state.reserve(&mut hold, writer(0)).expect("reserved");
            assert!(!journal::is_hot(&path).expect("asked"));
            state.release(&mut hold, false).expect("released");
            assert_eq!(std::fs::read(&path).expect("read")[512], page[0]);
            if !hit {
                break;
            }
        }
        assert!(lost > 0);
    }

    /// `SQLite` died before it cut the file off.
    #[test]
    fn the_mode_of_a_file_that_is_too_long_is_set() {
        let path = two_pages("long", false);
        let mut bytes = std::fs::read(&path).expect("read");
        bytes.extend([7; 1024]);
        std::fs::write(&path, bytes).expect("written");
        let state = opened(&path);
        let mut hold = Hold::default();
        state.share(&mut hold, true).expect("shared");
        state.reserve(&mut hold, writer(0)).expect("reserved");
        state.exclude_all().expect("alone");
        assert!(state.set_wal(true, writer(0).safety).expect("set"));
        let bytes = std::fs::read(&path).expect("read");
        assert_eq!((number(&bytes, 28), bytes[18]), (2, 2));
        state.release(&mut hold, false).expect("released");
        state.leave();
    }

    /// The log was written without a sync, but the file is not to be without
    /// one any more when the log goes into it.
    #[test]
    fn a_checkpoint_syncs_as_the_connection_wants_it_now() {
        for (level, syncs) in [(0, 0), (1, 2)] {
            let path = two_pages("syncs", true);
            let state = opened(&path);
            let mut hold = Hold::default();
            state.share(&mut hold, true).expect("shared");
            transact(&state, &mut hold, 0).expect("committed");
            state.release(&mut hold, false).expect("released");
            let before = faults::SYNCS.get();
            state.set_sync(level);
            state.leave();
            assert_eq!(faults::SYNCS.get() - before, syncs, "{level}");
            assert_eq!(std::fs::read(&path).expect("read").len(), 1536);
        }
    }

    #[test]
    fn the_pages_of_a_long_transaction_are_read_from_the_log() {
        let path = two_pages("many", true);
        let state = opened(&path);
        let mut hold = Hold::default();
        state.share(&mut hold, true).expect("shared");
        let mut log = vec![0; 32];
        log[8..12].copy_from_slice(&512u32.to_be_bytes());
        state.write_log(0, &log).expect("a header");
        state.reserve(&mut hold, writer(0)).expect("reserved");
        let fill = |n: u32| [(n % 251) as u8; 512];
        let frames = (2..=600).map(|n| frame(n, if n == 600 { n } else { 0 }, &fill(n)));
        state
            .write_log(32, &frames.collect::<Vec<_>>().concat())
            .expect("committed");
        // The engine moves its log "into the file", with one page the log on
        // disk has not.
        let images = (2..=600).map(|n| if n == 500 { [255; 512] } else { fill(n) });
        state.written(512, &images.collect::<Vec<_>>().concat());
        let kept = |n: &Newer| matches!(n, Newer::Image(_));
        let kept = lock(&state.known)
            .newer
            .values()
            .filter(|n| kept(n))
            .count();
        assert_eq!(kept, FEW_PAGES + 1);
        for n in 2..=600 {
            let mut page = [0; 512];
            let pos = u64::from(n - 1) * 512;
            assert_eq!(state.read(pos, &mut page).expect("read"), 512);
            assert_eq!(page, if n == 500 { [255; 512] } else { fill(n) }, "{n}");
        }
        state.release(&mut hold, false).expect("released");
        state.leave();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_transaction_goes_into_the_log_beside_readers() {
        let path = std::env::temp_dir().join(format!("ferric-disk-wal-{}", std::process::id()));
        let mut first = header(512, 7, 2, 0, [0, 0]);
        first[18..20].fill(2);
        first.resize(512, 0);
        std::fs::write(&path, [&first[..], &[2; 512]].concat()).expect("a file");
        let name = path.to_str().expect("a name");
        let open = || FileState::open(name, false, false).expect("open");
        let (ours, theirs) = (open(), open());
        let [mut writer, mut reader] = [Hold::default(); 2];
        let wants = || Writer {
            limit: Duration::ZERO,
            safety: Safety {
                keep: Keep::Delete,
                sync: 1,
            },
            long: crate::wal::LONG,
            with: Together::default(),
            own: Arc::default(),
        };
        let second = |state: &FileState| {
            let mut page = [0; 512];
            state.read(512, &mut page).expect("read");
            page[0]
        };
        ours.share(&mut writer, true).expect("shared");
        theirs.share(&mut reader, true).expect("shared");
        let mut log = vec![0; 32];
        log[8..12].copy_from_slice(&512u32.to_be_bytes());
        ours.write_log(0, &log).expect("a header");
        ours.reserve(&mut writer, wants()).expect("reserved");
        let taken = theirs.reserve(&mut reader, wants());
        assert!(matches!(taken, Err(Refusal::Lock(LockError::Busy))));
        let both = [frame(2, 0, &[4; 512]), frame(3, 3, &[5; 512])].concat();
        ours.write_log(32, &both).expect("committed");
        // The engine moves its log "to the file" while somebody reads.
        assert_eq!((second(&ours), second(&theirs)), (2, 2));
        ours.written(512, &[4; 512]);
        assert_eq!((second(&ours), second(&theirs)), (4, 2));
        ours.release(&mut writer, false).expect("released");
        assert_eq!(std::fs::read(&path).expect("read").len(), 1024);
        // What it knows is old: it cannot write, whatever the lock says.
        let begun = (ours.generation(), theirs.generation());
        assert!(theirs.reserve(&mut reader, wants()).is_err());
        theirs.release(&mut reader, false).expect("released");
        theirs.share(&mut reader, true).expect("shared");
        theirs.reserve(&mut reader, wants()).expect("reserved");
        ours.share(&mut writer, true).expect("shared");
        assert_eq!((second(&ours), second(&theirs)), (4, 4));
        let now = (ours.generation(), theirs.generation());
        assert_eq!(now, (begun.0, begun.1 + 1));
        assert_eq!(
            [24, 28].map(|at| number(&theirs.header().expect("read"), at)),
            [8, 3]
        );
        theirs.release(&mut reader, false).expect("released");
        ours.release(&mut writer, false).expect("released");
        // The last one takes the log away.
        ours.leave();
        assert!(sibling(&path, "-wal").exists());
        theirs.leave();
        assert!(!sibling(&path, "-wal").exists() && !sibling(&path, "-shm").exists());
        let bytes = std::fs::read(&path).expect("read");
        assert_eq!((bytes.len(), bytes[512], bytes[1024]), (1536, 4, 5));
        let _ = std::fs::remove_file(path);
    }
}
