// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
// The file formats (database header, freelist, pointer map, write-ahead log)
// follow SQLite's `fileformat2.html`, which its authors dedicated to the
// public domain.
//! The files under the engine. The engine keeps every database in WAL mode
//! and reads and writes its files through [`DiskIo`], which leaves on disk
//! what `SQLite` leaves there:
//!
//! * The header says WAL mode only when a connection asked for that mode; the
//!   engine is shown 2 in bytes 18 and 19 all the same, so opening a database
//!   does not write to it, whether the engine can use it or not.
//! * The log is made when the first thing is written to it.
//! * A file is synced only when it changed since its last sync. An emptied
//!   log is not synced: what a crash could bring back of it is in the
//!   database file, which was synced before. `PRAGMA synchronous = OFF` leaves
//!   the syncs out here ([`FileState::leave_syncs`]), not in the engine.
//! * A database with `auto_vacuum` on becomes an ordinary one before it is
//!   first written to ([`PointerMap`]): the engine does not keep the pointer
//!   map, and `SQLite` takes a file with a wrong one for damaged.
//! * The rollback journal of a process that died while it wrote to the file is
//!   rolled back first ([`roll_back`]), as `SQLite` does: the engine does not
//!   look for one, and the next `SQLite` would put the old pages it holds
//!   over what the engine wrote.
//! * A file that is emptied while it is open, or has another one copied over
//!   it, is read again from the next statement on ([`FileState::replaced`]).
//! * A file that is empty when it is opened gets its first page with the first
//!   write, unless another process was faster ([`FileState::made`]).

use crate::ffi::{match_log_mode, shared_wal_lock_kind, sibling};
use std::borrow::Cow;
use std::cell::Cell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use turso_core as tc;
use turso_core::io::clock::{MonotonicInstant, WallClockInstant};
use turso_core::io::{
    Buffer, Clock, Completion, File, FileSyncType, OpenFlags, SharedWalLockKind,
    SharedWalMappedRegion, IO,
};
use turso_core::LimboError;

/// The first 16 bytes of every database file.
pub(crate) const DB_MAGIC: &[u8; 16] = b"SQLite format 3\0";

thread_local! {
    /// The address of the [`FileState`] whose files aren't synced now, or 0.
    static UNSYNCED: Cell<usize> = const { Cell::new(0) };
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why a file cannot be used now.
#[derive(Debug)]
#[allow(dead_code)] // see `mod wal`
pub(crate) enum Refusal {
    Lock(crate::locks::LockError),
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
    /// The file has fewer pages than its header says.
    Damaged,
    /// What a database in WAL mode has beside it cannot be opened.
    CannotOpen,
    Engine(Box<LimboError>),
}

impl crate::locks::Busy for Refusal {
    fn busy(&self) -> bool {
        matches!(self, Refusal::Lock(crate::locks::LockError::Busy))
    }
}

impl From<crate::locks::LockError> for Refusal {
    fn from(e: crate::locks::LockError) -> Self {
        Refusal::Lock(e)
    }
}

impl From<std::io::Error> for Refusal {
    fn from(e: std::io::Error) -> Self {
        if e.raw_os_error() == Some(libc::ELOOP) {
            // A link, which is not followed ([`journal::beside`]).
            return Refusal::CannotOpen;
        }
        Refusal::Lock(crate::locks::LockError::Io(e))
    }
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
/// and [`FileState::convert`] makes the file that before the first write.
struct PointerMap {
    /// What `PRAGMA auto_vacuum` answers: 1 (full) or 2 (incremental).
    mode: u8,
    page: usize,
    /// The number of pages of the database.
    count: u32,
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
            page: page as usize,
            count,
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

/// `walChecksumBytes()` over big-endian words.
fn checksum(mut sum: [u32; 2], bytes: &[u8]) -> [u32; 2] {
    for pair in bytes.as_chunks::<8>().0 {
        sum[0] = sum[0].wrapping_add(number(pair, 0)).wrapping_add(sum[1]);
        sum[1] = sum[1].wrapping_add(number(pair, 4)).wrapping_add(sum[0]);
    }
    sum
}

/// A write-ahead log with one transaction: `pages` of a database that has
/// `count` pages after it.
fn log_of(pages: &[(u32, Vec<u8>)], page: usize, count: u32, salt: [u8; 8]) -> Vec<u8> {
    let page = u32::try_from(page).unwrap_or(0);
    let mut log = Vec::new();
    // The magic number of big-endian checksums, and the format's version.
    for word in [0x377f_0683, 3_007_000, page, 0] {
        log.extend(u32::to_be_bytes(word));
    }
    log.extend(salt);
    let mut sum = checksum([0, 0], &log);
    log.extend(sum.map(u32::to_be_bytes).concat());
    for (i, (number, image)) in pages.iter().enumerate() {
        let commit = if i + 1 == pages.len() { count } else { 0 };
        let head = [number.to_be_bytes(), commit.to_be_bytes()].concat();
        sum = checksum(checksum(sum, &head), image);
        log.extend(head);
        log.extend(salt);
        log.extend(sum.map(u32::to_be_bytes).concat());
        log.extend(image);
    }
    log
}

/// Waits for `c`, which the platform's files complete at once.
fn finished(c: &Completion) -> tc::Result<()> {
    match c.get_error() {
        Some(e) => Err(e.into()),
        None if c.finished() => Ok(()),
        None => Err(LimboError::InternalError("the file did not answer".into())),
    }
}

/// Up to `len` bytes of `file` from `pos` on.
fn read_at(file: &dyn File, pos: u64, len: usize) -> tc::Result<Vec<u8>> {
    let buffer = Arc::new(Buffer::new(vec![0; len]));
    let got = Arc::new(Mutex::new(0));
    let seen = Arc::clone(&got);
    let c = Completion::new_read(Arc::clone(&buffer), move |r| {
        if let Ok((_, n)) = r {
            *lock(&seen) = usize::try_from(n).unwrap_or(0);
        }
        None
    });
    finished(&file.pread(pos, c)?)?;
    let got = (*lock(&got)).min(len);
    Ok(buffer.as_slice()[..got].to_vec())
}

fn write_at(file: &dyn File, pos: u64, bytes: Vec<u8>) -> tc::Result<()> {
    let c = Completion::new_write(|_| {});
    finished(&file.pwrite(pos, Arc::new(Buffer::new(bytes)), c)?)
}

fn sync_now(file: &dyn File) -> tc::Result<()> {
    finished(&file.sync(Completion::new_sync(|_| {}), FileSyncType::Fsync)?)
}

/// The byte of a database file (`SHARED_FIRST`) that every process of `SQLite`
/// locks to read it, and alone to write to it.
const SHARED: u64 = 0x4000_0002;

/// A lock on [`SHARED`], until it is dropped.
struct Held<'a>(&'a dyn File);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let _ = self
            .0
            .shared_wal_unlock_byte(SHARED, shared_wal_lock_kind());
    }
}

thread_local! {
    /// Set while the engine takes over the first page of another process.
    static TAKING_OVER: Cell<bool> = const { Cell::new(false) };
}

/// Runs `begin`, by which the engine puts the first page it made up into the
/// file, without that page: the file has one from another process.
pub(crate) fn taking_over<T>(begin: impl FnOnce() -> T) -> T {
    struct Before(bool);
    impl Drop for Before {
        fn drop(&mut self) {
            TAKING_OVER.set(self.0);
        }
    }
    let _before = Before(TAKING_OVER.replace(true));
    begin()
}

/// What is known of an open database file.
#[derive(Default)]
pub(crate) struct FileState {
    /// Set while the file was always empty as far as the engine knows: it made
    /// up a first page then, which its first write is to put into the file.
    new: AtomicBool,
    /// The file's name, and whether this process has it for itself.
    name: Mutex<(PathBuf, bool)>,
    /// Whether it is in WAL mode, for its header.
    wal: AtomicBool,
    /// Whether the database file was written to since its change counter
    /// went up.
    written: AtomicBool,
    /// The change counter [`Self::raise_counter`] wrote: the engine's first
    /// page keeps the old one.
    counter: Mutex<Option<u32>>,
    /// Whether there is something to tidy up when it is closed.
    touched: AtomicBool,
    /// Whether a connection has had it open that may write to it: those that
    /// may not leave it as it is.
    writable: AtomicBool,
    /// Whether this process made or wrote the log, as a connection that only
    /// reads does by `BEGIN IMMEDIATE`: it goes with the last one then.
    logged: AtomicBool,
    /// Set while the file still has the pointer map the engine is not shown.
    mapped: AtomicBool,
    map: Mutex<Option<PointerMap>>,
    /// The header the engine last read or wrote.
    header: Mutex<Option<[u8; 100]>>,
    /// What [`version_of`] said of the file when this process last read or
    /// wrote its header.
    version: Mutex<[u8; 16]>,
    /// Whether the engine is shown an empty database for an emptied file.
    blank: AtomicBool,
    /// The lowest schema cookie the engine is shown.
    cookie: AtomicU32,
    /// Whether freed B-tree cells and freelist pages are overwritten with zeros.
    secure_delete: AtomicBool,
    /// The page size `VACUUM` is to give the file, or 0: the engine cannot
    /// change it while the file is open ([`Exchange`]).
    next_page_size: AtomicU32,
    /// The database in such pages, if it can't be made when the file is closed.
    next_image: Mutex<Option<NextImage>>,
    /// Live database file handles across connections to this file.
    db: Mutex<Vec<Weak<dyn File>>>,
    /// Own descriptors of the file ([`data_of`]) across live connections.
    data: Mutex<Vec<Weak<std::fs::File>>>,
    /// Live log file handles across connections, and whether something was left
    /// in the log after a commit.
    log: Mutex<Vec<Weak<LogFile>>>,
    log_left: AtomicBool,
    /// How often somebody else's change was found: a connection that has seen
    /// fewer has pages from before it.
    changes: AtomicU32,
}

impl std::fmt::Debug for FileState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileState").finish_non_exhaustive()
    }
}

impl FileState {
    pub fn new(wal: bool) -> Arc<Self> {
        let state = FileState::default();
        state.wal.store(wal, Ordering::Relaxed);
        state.secure_delete.store(true, Ordering::Relaxed);
        Arc::new(state)
    }

    /// Leaves out the syncs of the files of `state` on this thread from now on,
    /// and of no others. Returns what [`Self::restore_syncs`] is given then.
    pub fn leave_syncs(state: Option<&FileState>) -> usize {
        UNSYNCED.replace(state.map_or(0, |s| std::ptr::from_ref(s) as usize))
    }

    pub fn restore_syncs(before: usize) {
        UNSYNCED.set(before);
    }

    pub fn syncs(&self) -> bool {
        UNSYNCED.get() != std::ptr::from_ref(self) as usize
    }

    pub fn set_secure_delete(&self, on: bool) {
        self.secure_delete.store(on, Ordering::Relaxed);
    }

    pub fn secure_delete(&self) -> bool {
        self.secure_delete.load(Ordering::Relaxed)
    }

    pub fn set_next_page_size(&self, size: u32, image: Option<NextImage>) {
        self.next_page_size.store(size, Ordering::Relaxed);
        *lock(&self.next_image) = image;
    }

    /// The database in pages of that size, if it was made in time and the
    /// `file` still has what it had then.
    pub fn next_image(&self, file: &[u8]) -> Option<Vec<u8>> {
        let image = lock(&self.next_image).take()?;
        (image.of == hash_of(file)).then_some(image.new)
    }

    pub fn next_page_size(&self) -> u32 {
        self.next_page_size.load(Ordering::Relaxed)
    }

    pub fn is_wal(&self) -> bool {
        self.wal.load(Ordering::Relaxed)
    }

    /// Notes the mode a `journal_mode` pragma set.
    pub fn set_wal(&self, wal: bool) {
        self.wal.store(wal, Ordering::Relaxed);
        self.touch();
    }

    /// Notes that the file is to be left as `SQLite` leaves it.
    pub fn touch(&self) {
        self.touched.store(true, Ordering::Relaxed);
    }

    pub fn touched(&self) -> bool {
        self.touched.load(Ordering::Relaxed)
            && !self.new.load(Ordering::Relaxed)
            && (self.may_write() || self.logged.load(Ordering::Relaxed))
    }

    /// Notes that a connection opens it that may write to it.
    pub fn set_writable(&self) {
        self.writable.store(true, Ordering::Relaxed);
    }

    pub fn may_write(&self) -> bool {
        self.writable.load(Ordering::Relaxed)
    }

    pub fn written(&self) -> bool {
        self.written.load(Ordering::Relaxed)
    }

    pub fn is_blank(&self) -> bool {
        self.blank.load(Ordering::Relaxed)
    }

    /// Reads the current on-disk change counter (header bytes 24..28), or 0 if
    /// unreadable. Used by `PRAGMA data_version` to detect cross-process writes.
    pub fn change_counter(&self) -> u32 {
        let Some(db) = self.file() else {
            return 0;
        };
        read_at(&*db, 24, 4)
            .ok()
            .filter(|b| b.len() == 4)
            .map_or(0, |b| number(&b, 0))
    }

    /// Updates our cached version snapshot from the current file header (used
    /// after our own checkpoint so we don't mistake our own write for another
    /// process replacing the file).
    pub fn refresh_version(&self) {
        let Some(db) = self.file() else {
            return;
        };
        if let Ok(now) = read_at(&*db, 0, 100) {
            *lock(&self.version) = version_of(&now);
        }
    }

    /// What `PRAGMA auto_vacuum` answers.
    pub fn auto_vacuum(&self) -> u8 {
        lock(&self.map).as_ref().map_or(0, |m| m.mode)
    }

    /// Raises the change counter of the file (header offset 24) if it was
    /// written to. A process that has the file open keeps the pages it read
    /// unless the counter went up or there is a log: so it goes up before
    /// the log is emptied.
    fn raise_counter(&self) -> tc::Result<()> {
        let (true, Some(db)) = (self.written(), self.file()) else {
            return Ok(());
        };
        let header = read_at(&*db, 0, 100)?;
        if header.len() < 100 || !header.starts_with(DB_MAGIC) {
            return Ok(());
        }
        if version_of(&header) != *lock(&self.version) {
            self.found_change();
        }
        let counter = number(&header, 24).wrapping_add(1);
        write_at(&*db, 24, counter.to_be_bytes().to_vec())?;
        *lock(&self.counter) = Some(counter);
        lock(&self.version)[..4].copy_from_slice(&counter.to_be_bytes());
        self.written.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn push_weak<T: ?Sized>(list: &Mutex<Vec<Weak<T>>>, item: &Arc<T>) {
        let mut guard = lock(list);
        guard.retain(|w| w.strong_count() > 0);
        guard.push(Arc::downgrade(item));
    }

    fn live_weak<T: ?Sized>(list: &Mutex<Vec<Weak<T>>>) -> Option<Arc<T>> {
        let mut guard = lock(list);
        while let Some(weak) = guard.last() {
            if let Some(arc) = weak.upgrade() {
                return Some(arc);
            }
            guard.pop();
        }
        None
    }

    fn file(&self) -> Option<Arc<dyn File>> {
        Self::live_weak(&self.db)
    }

    /// Whether the file has another version than this process knows: somebody
    /// else wrote to it. Not in WAL mode, where the log says that.
    pub fn changed(&self) -> bool {
        !self.wal.load(Ordering::Relaxed)
            && self
                .version_now()
                .is_some_and(|now| now != *lock(&self.version))
    }

    /// [`version_of`] the file as it is. Each run of a statement asks for it, so
    /// it goes past the engine's files where there is a descriptor for that.
    fn version_now(&self) -> Option<[u8; 16]> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            let data = Self::live_weak(&self.data);
            if let Some(data) = data {
                let mut now = [0; 16];
                let whole = data.read_at(&mut now, 24).ok()? == now.len();
                return Some(if whole { now } else { [0; 16] });
            }
        }
        let header = read_at(&*self.file()?, 0, 40).ok()?;
        Some(version_of(&header))
    }

    pub fn log_is_left(&self) -> bool {
        self.log_left.load(Ordering::Relaxed)
    }

    pub fn leave_log(&self, left: bool) {
        self.log_left.store(left, Ordering::Relaxed);
    }

    /// Empties the file of the log, all of whose frames are in the database file,
    /// and which the engine is about to begin anew: the caller has its write
    /// lock. Answers whether it is empty. It isn't touched while `SQLite` has it
    /// open, whose index of the log would point to nothing.
    pub fn cut_log(&self) -> tc::Result<bool> {
        let Some(log) = Self::live_weak(&self.log) else {
            return Ok(false);
        };
        let path = log.path.strip_suffix("-wal").unwrap_or(&log.path);
        if Path::new(&format!("{path}-shm")).exists() {
            return Ok(false);
        }
        finished(&log.truncate(0, Completion::new_trunc(|_| {}))?)?;
        Ok(true)
    }

    /// How often somebody else's change was found ([`Self::replaced`]).
    pub fn changes(&self) -> u32 {
        self.changes.load(Ordering::Relaxed)
    }

    fn found_change(&self) {
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    /// Whether something else than the engine wrote to the file since this
    /// was last asked: it was emptied, or another one copied over it. As
    /// `sqlite3PagerSharedLock()` finds out, by the header's bytes 24 to 39.
    /// The engine has to forget the pages it knows then.
    pub fn replaced(&self) -> tc::Result<bool> {
        let (Some(known), Some(db)) = (*lock(&self.header), self.file()) else {
            return Ok(false);
        };
        if self.wal.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let now = read_at(&*db, 0, 100)?;
        if version_of(&now) == *lock(&self.version) {
            return Ok(false);
        }
        let alike = now.len() == 100
            && now.starts_with(DB_MAGIC)
            && now[16..18] == known[16..18]
            && now[20] == known[20];
        if !alike && !now.is_empty() {
            // The engine cannot change its page size.
            return Err(LimboError::Corrupt("another file".into()));
        }
        let map = PointerMap::of(&now, db.size()?);
        self.mapped.store(map.is_some(), Ordering::Relaxed);
        *lock(&self.map) = map;
        self.blank.store(now.is_empty(), Ordering::Relaxed);
        // The engine keeps the schema with the highest cookie.
        let cookie = number(&known, 40).wrapping_add(1);
        self.cookie.store(cookie, Ordering::Relaxed);
        *lock(&self.version) = version_of(&now);
        self.found_change();
        Ok(true)
    }

    /// Says whether the engine found the file empty.
    pub fn set_new(&self, new: bool) {
        self.new.store(new, Ordering::Relaxed);
    }

    /// Whether another process made a database in the `new` file.
    pub fn overtaken(&self) -> bool {
        self.new.load(Ordering::Relaxed)
            && self
                .file()
                .is_some_and(|db| db.size().is_ok_and(|size| size > 0))
    }

    /// Locks a `new` file: `alone` to write to it, else to read it. The error is
    /// [`LimboError::Busy`] when another process is in the way, or died and left
    /// a journal: the next one to open the file rolls that back.
    fn hold<'a>(&self, db: &'a dyn File, alone: bool) -> tc::Result<Option<Held<'a>>> {
        let (path, ours) = lock(&self.name).clone();
        if ours {
            return Ok(None);
        }
        let held = match db.shared_wal_try_lock_byte(SHARED, alone, shared_wal_lock_kind()) {
            Ok(true) => Some(Held(db)),
            Ok(false) => return Err(LimboError::Busy),
            // There are no such locks here.
            Err(_) => None,
        };
        match hot_journal(&path) {
            Some(_) => Err(LimboError::Busy),
            None => Ok(held),
        }
    }

    /// Whether another process made a database in the `new` file, which the
    /// engine can take over: it goes on with the empty one it made up, with
    /// pages of `size` bytes, and would write that over the other one.
    pub fn made(&self, size: u32) -> tc::Result<bool> {
        let Some(db) = self.file() else {
            return Ok(false);
        };
        if db.size()? == 0 {
            return Ok(false);
        }
        let _held = self.hold(&*db, false)?;
        let header = read_at(&*db, 0, 512)?;
        if header.is_empty() {
            return Ok(false);
        }
        let Some(page) = page_size(&header) else {
            return Err(LimboError::NotADB);
        };
        let mapped = PointerMap::of(&header, db.size()?).is_some();
        if mapped || header[20] != 0 || u32::try_from(page) != Ok(size) {
            // As in `replaced()`. Opened anew it can be used.
            return Err(LimboError::Corrupt("another file".into()));
        }
        *lock(&self.version) = version_of(&header);
        if header[18..20] == [2, 2] {
            self.wal.store(true, Ordering::Relaxed);
        }
        Ok(true)
    }

    /// Fills `bytes`, the start of the first page, with that of an empty
    /// database like the one there was.
    fn empty_page(&self, bytes: &mut [u8]) {
        let Some(mut header) = *lock(&self.header) else {
            return;
        };
        // The free pages, the map's root, `user_version`, `incremental` and
        // the application's id.
        for zero in [32..40, 52..56, 60..72] {
            header[zero].fill(0);
        }
        header[28..32].copy_from_slice(&1u32.to_be_bytes());
        header[40..44].copy_from_slice(&self.cookie.load(Ordering::Relaxed).to_be_bytes());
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

    /// Takes note of the database file the engine opened.
    fn opened(&self, file: &Arc<dyn File>, path: &str, locked: bool) -> tc::Result<()> {
        if hot_journal(Path::new(path)).is_some() {
            // The process that writes it may be alive: then it has a lock.
            if !cfg!(target_arch = "wasm32") {
                file.lock_file(true)?;
            }
            let done = roll_back(&**file, Path::new(path));
            if !locked && !cfg!(target_arch = "wasm32") {
                file.unlock_file()?;
            }
            done?;
        }
        Self::push_weak(&self.db, file);
        *lock(&self.name) = (PathBuf::from(path), locked);
        if self.mapped.load(Ordering::Relaxed) {
            return Ok(());
        }
        let header = read_at(&**file, 0, 100)?;
        let known = std::mem::replace(&mut *lock(&self.version), version_of(&header));
        if known != version_of(&header) {
            self.found_change();
        }
        let map = PointerMap::of(&header, file.size()?);
        if map.is_some() && has_log(Path::new(path)) {
            // The log may hold another first page ([`needs_recovery`]).
            return Err(LimboError::InternalError("log not recovered".into()));
        }
        self.mapped.store(map.is_some(), Ordering::Relaxed);
        *lock(&self.map) = map;
        Ok(())
    }

    /// Takes note of the database file the engine opened only to read it, unless
    /// it has it open to write too.
    fn opened_to_read(&self, file: &Arc<dyn File>) -> tc::Result<()> {
        let had = self.file().is_some();
        Self::push_weak(&self.db, file);
        if !had {
            let header = read_at(&**file, 0, 100)?;
            *lock(&self.version) = version_of(&header);
            self.note(&header);
        }
        Ok(())
    }

    /// Makes `bytes`, read from the database file at `pos`, what the engine
    /// is shown.
    fn shown(&self, pos: u64, bytes: &mut [u8]) {
        if pos == 0 && bytes.len() >= 20 && bytes.starts_with(DB_MAGIC) && bytes[18..20] == [1, 1] {
            bytes[18..20].copy_from_slice(&[2, 2]);
        }
        if let Some(map) = lock(&self.map).as_ref() {
            map.apply(pos, bytes);
        }
        if pos == 0 && bytes.len() >= 44 && bytes.starts_with(DB_MAGIC) {
            let disk_counter = number(bytes, 24);
            let mut counter = lock(&self.counter);
            if counter.is_some_and(|c| disk_counter > c) {
                *counter = Some(disk_counter);
            }
            drop(counter);
            let cookie = self.cookie.load(Ordering::Relaxed);
            if number(bytes, 40) < cookie {
                bytes[40..44].copy_from_slice(&cookie.to_be_bytes());
            }
            self.note(bytes);
        }
        if bytes.len() >= 512 && bytes.len().is_power_of_two() {
            let hdr_off = if pos == 0 { 100 } else { 0 };
            crate::rawtext::transcode_btree_page(bytes, hdr_off, self.reserved(), true);
        }
    }

    /// The bytes at the end of a page that aren't the B-tree's.
    fn reserved(&self) -> u8 {
        lock(&self.header).map_or(0, |header| header[20])
    }

    fn note(&self, page: &[u8]) {
        if let Some(header) = page.first_chunk() {
            *lock(&self.header) = Some(*header);
        }
    }

    /// `buffer` as it is written to the database file at `pos`.
    fn stored(&self, pos: u64, buffer: Arc<Buffer>) -> Arc<Buffer> {
        let bytes = buffer.as_slice();
        let is_page1 = pos == 0 && bytes.len() >= 100 && bytes.starts_with(DB_MAGIC);
        let has_pua = bytes.len() >= 512
            && bytes.len().is_power_of_two()
            && crate::rawtext::has_sentinel_bytes(bytes);
        if !is_page1 && !has_pua {
            return buffer;
        }
        if is_page1 {
            self.note(bytes);
        }
        let mut out = bytes.to_vec();
        if is_page1 {
            if !self.wal.load(Ordering::Relaxed) && out[18..20] == [2, 2] {
                out[18..20].copy_from_slice(&[1, 1]);
            }
            if let Some(counter) = *lock(&self.counter) {
                if counter > number(&out, 24) {
                    out[24..28].copy_from_slice(&counter.to_be_bytes());
                }
            }
            *lock(&self.version) = version_of(&out);
        }
        if has_pua {
            let hdr_off = if pos == 0 { 100 } else { 0 };
            crate::rawtext::transcode_btree_page(&mut out, hdr_off, self.reserved(), false);
        }
        Arc::new(Buffer::new(out))
    }

    /// Makes the file the ordinary database the engine is shown, before the
    /// engine writes to its empty `log`. It is one transaction in that log,
    /// so whoever opens the file after a crash finds all of it or nothing.
    fn convert(&self, log: &dyn File) -> tc::Result<()> {
        if !self.mapped.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut slot = lock(&self.map);
        let Some(map) = slot.as_ref() else {
            return Ok(());
        };
        let Some(db) = self.file() else {
            return Err(LimboError::InternalError("no database file".into()));
        };
        let at = |n: u32| u64::from(n - 1) * map.page as u64;
        let mut pages: Vec<(u32, Vec<u8>)> = Vec::with_capacity(map.pages.len() + 1);
        for n in &map.pages {
            let mut image = vec![0; map.page];
            map.apply(at(*n), &mut image);
            pages.push((*n, image));
        }
        let mut first = read_at(&*db, 0, map.page)?;
        if first.len() < map.page {
            return Err(LimboError::InternalError("short first page".into()));
        }
        map.apply(0, &mut first);
        let counter = number(&first, 24).wrapping_add(1).to_be_bytes();
        first[24..28].copy_from_slice(&counter);
        first[28..32].copy_from_slice(&map.count.to_be_bytes());
        first[92..96].copy_from_slice(&counter);
        pages.push((1, first));
        let salt = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() ^ (u64::from(d.subsec_nanos()) << 32));
        write_at(
            log,
            0,
            log_of(&pages, map.page, map.count, salt.to_be_bytes()),
        )?;
        sync_now(log)?;
        *lock(&self.version) = pages.last().map_or([0; 16], |(_, p)| version_of(p));
        for (n, image) in pages {
            write_at(&*db, at(n), image)?;
        }
        sync_now(&*db)?;
        finished(&log.truncate(0, Completion::new_trunc(|_| {}))?)?;
        self.written.store(true, Ordering::Relaxed);
        self.touch();
        *slot = None;
        self.mapped.store(false, Ordering::Relaxed);
        Ok(())
    }
}

/// The first 8 bytes of a rollback journal's headers (`aJournalMagic`).
const JOURNAL_MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];

/// The journal beside the database at `path`, if it was not finished
/// (`hasHotJournal()`: the process that ends a transaction deletes, empties
/// or zeroes it).
fn hot_journal(path: &Path) -> Option<Vec<u8>> {
    let journal = std::fs::read(sibling(path, "-journal")).ok()?;
    journal.first().is_some_and(|b| *b != 0).then_some(journal)
}

/// Whether the database at `path` can't be read before a journal is rolled
/// back.
pub(crate) fn has_hot_journal(path: &Path) -> bool {
    hot_journal(path).is_some()
}

/// `pager_playback()` for the locked database `file` at `path`: the pages its
/// hot journal holds go back, up to the first record that was not written
/// whole, and the file gets the size it had.
fn roll_back(file: &dyn File, path: &Path) -> tc::Result<()> {
    let Some(journal) = hot_journal(path) else {
        return Ok(());
    };
    if journal.ends_with(&JOURNAL_MAGIC) {
        // It names the journal of a transaction over several databases.
        return Err(LimboError::InternalError("super-journal".into()));
    }
    let done = || {
        std::fs::remove_file(sibling(path, "-journal"))
            .map_err(|e| LimboError::InternalError(e.to_string()))
    };
    if file.size()? == 0 {
        // A database that was deleted and made anew: not its journal.
        return done();
    }
    let mut at = 0;
    let mut size = None;
    'headers: while journal.get(at..at + 8) == Some(&JOURNAL_MAGIC[..]) {
        let [count, nonce, pages, sector, page] =
            [8, 12, 16, 20, 24].map(|o| number(&journal, at + o));
        if size.is_none() {
            if page < 512 || sector < 32 {
                break;
            }
            let bytes = u64::from(pages) * u64::from(page);
            finished(&file.truncate(bytes, Completion::new_trunc(|_| {}))?)?;
            size = Some((page as usize, sector as usize, pages));
        }
        let Some((page, sector, pages)) = size else {
            break;
        };
        let mut record = at + sector;
        // -1: as many as there are (`SQLITE_IOCAP_SAFE_APPEND`).
        let mut left = count;
        while left > 0 && record + page + 8 <= journal.len() {
            let n = number(&journal, record);
            let image = &journal[record + 4..record + 4 + page];
            if n == 0 || page_sum(image, nonce) != number(&journal, record + 4 + page) {
                break 'headers;
            }
            if n <= pages {
                let pos = u64::from(n - 1) * page as u64;
                write_at(file, pos, image.to_vec())?;
            }
            record += page + 8;
            left -= 1;
        }
        // The next header starts at a sector.
        at = record.next_multiple_of(sector);
    }
    sync_now(file)?;
    done()
}

/// The page size in the header of the database file `image`, if it is one.
pub(crate) fn page_size(image: &[u8]) -> Option<usize> {
    if image.len() < 512 || !image.starts_with(DB_MAGIC) {
        return None;
    }
    Some(match u16::from_be_bytes([image[16], image[17]]) {
        1 => 65536,
        n => usize::from(n).max(512),
    })
}

/// What the database file `image` has without the versions and the counters of
/// its header, which may be set when nothing else changes.
fn content(image: &[u8]) -> [&[u8]; 3] {
    [20..24, 28..92, 100..image.len()].map(|part| image.get(part).unwrap_or_default())
}

fn hash_of(image: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    content(image).hash(&mut hash);
    hash.finish()
}

/// Brings the pages of `image`, which the engine wrote past [`DiskIo`], to what
/// a file has.
fn to_file(image: &mut [u8], size: usize) {
    let reserved = crate::rawtext::reserved_bytes(image).unwrap_or(0);
    for (n, page) in image.chunks_exact_mut(size).enumerate() {
        let hdr_off = if n == 0 { 100 } else { 0 };
        crate::rawtext::transcode_btree_page(page, hdr_off, reserved, false);
    }
}

/// [`to_file`] for the database at `path`, the one of a `VACUUM INTO`.
pub(crate) fn file_to_file(path: &Path) -> std::io::Result<()> {
    let mut file = std::fs::File::options().read(true).write(true).open(path)?;
    let mut first = Vec::new();
    Read::by_ref(&mut file).take(512).read_to_end(&mut first)?;
    let Some(size) = page_size(&first) else {
        return Ok(());
    };
    let reserved = first[20];
    let mut page = vec![0; size];
    for at in (0..file.metadata()?.len()).step_by(size) {
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut page)?;
        let hdr_off = if at == 0 { 100 } else { 0 };
        if crate::rawtext::transcode_btree_page(&mut page, hdr_off, reserved, false) {
            file.seek(SeekFrom::Start(at))?;
            file.write_all(&page)?;
        }
    }
    Ok(())
}

/// A database in pages of another size, made by `VACUUM` for the last close.
pub(crate) struct NextImage {
    new: Vec<u8>,
    /// The [`hash_of`] the file `VACUUM` left.
    of: u64,
}

impl NextImage {
    /// `new` is what is in `now`, the image `VACUUM` writes to the file.
    pub fn new(new: Vec<u8>, mut now: Vec<u8>) -> Option<Self> {
        let size = page_size(&now)?;
        to_file(&mut now, size);
        let of = hash_of(&now);
        Some(NextImage { new, of })
    }
}

/// A database file and the one that replaces it: the same database in pages of
/// another size.
pub(crate) struct Exchange {
    old: Vec<u8>,
    new: Vec<u8>,
    sync: bool,
}

impl Exchange {
    /// `old` is what the file has, `new` what `VACUUM INTO` made of it.
    pub fn new(old: Vec<u8>, mut new: Vec<u8>, sync: bool) -> Option<Self> {
        page_size(&old)?;
        let size = page_size(&new)?;
        to_file(&mut new, size);
        // Whoever has pages of the old file reads them and the schema again.
        for at in [24, 40] {
            let next = number(&old, at).wrapping_add(1).to_be_bytes();
            new[at..at + 4].copy_from_slice(&next);
        }
        new.copy_within(24..28, 92);
        Some(Exchange { old, new, sync })
    }

    /// Writes the new file over the old one at `path`, unless somebody uses it
    /// or wrote to it: then it stays as it is.
    pub fn write(&self, path: &Path) -> tc::Result<bool> {
        self.write_while(path, &mut || true)
    }

    /// [`Self::write`] in a process that ends before the write for which `alive`
    /// is false.
    pub fn write_while(&self, path: &Path, alive: &mut dyn FnMut() -> bool) -> tc::Result<bool> {
        let io = tc::PlatformIO::new()?;
        let file = io.open_file(&path.to_string_lossy(), OpenFlags::NoLock, false)?;
        // `SQLite` sees this lock, and so does whoever opens the file.
        if !cfg!(target_arch = "wasm32") {
            file.lock_file(true)?;
        }
        let len = usize::try_from(file.size()?).unwrap_or(0);
        if len != self.old.len() || hot_journal(path).is_some() {
            return Ok(false);
        }
        let now = read_at(&*file, 0, len)?;
        if content(&now) != content(&self.old) {
            return Ok(false);
        }
        let name = sibling(path, "-journal");
        let journal = self.journal(path, &name, &now, alive).inspect_err(|_| {
            // Nothing was written to the database yet.
            if alive() {
                let _ = std::fs::remove_file(&name);
            }
        })?;
        let written = self.replace(&*file, alive);
        if let Err(e) = written {
            if alive() {
                roll_back(&*file, path)?;
            }
            return Err(e);
        }
        drop(journal);
        step(alive)?;
        std::fs::remove_file(&name).map_err(failed)?;
        Ok(true)
    }

    /// Writes the rollback journal of the file `now` at `path`, as `SQLite` does:
    /// how many pages there are is in its header only when they are synced.
    fn journal(
        &self,
        path: &Path,
        name: &Path,
        now: &[u8],
        alive: &mut dyn FnMut() -> bool,
    ) -> tc::Result<std::fs::File> {
        use std::io::{Seek, SeekFrom, Write};
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        const SECTOR: usize = 512;
        let size = page_size(now).ok_or_else(|| LimboError::Corrupt("no page size".into()))?;
        let mode = std::fs::metadata(path).map_err(failed)?.mode();
        step(alive)?;
        let _ = std::fs::remove_file(name);
        let mut journal = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode & 0o777)
            .open(name)
            .map_err(failed)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |t| t.subsec_nanos());
        let short = |n: usize| u32::try_from(n).unwrap_or(0).to_be_bytes();
        let count = now.len() / size;
        let mut out = JOURNAL_MAGIC.to_vec();
        for field in [
            [0; 4],
            nonce.to_be_bytes(),
            short(count),
            short(SECTOR),
            short(size),
        ] {
            out.extend_from_slice(&field);
        }
        out.resize(SECTOR, 0);
        for (n, page) in now.chunks_exact(size).enumerate() {
            out.extend_from_slice(&short(n + 1));
            out.extend_from_slice(page);
            out.extend_from_slice(&page_sum(page, nonce).to_be_bytes());
            if out.len() > 1 << 20 {
                step(alive)?;
                journal.write_all(&out).map_err(failed)?;
                out.clear();
            }
        }
        step(alive)?;
        journal.write_all(&out).map_err(failed)?;
        let sync = |f: &std::fs::File| if self.sync { f.sync_all() } else { Ok(()) };
        step(alive)?;
        sync(&journal).map_err(failed)?;
        // Its name too. As in `unixSync()`, not every system can.
        if let Some(dir) = path.parent() {
            let _ = std::fs::File::open(dir).and_then(|d| sync(&d));
        }
        step(alive)?;
        journal
            .seek(SeekFrom::Start(8))
            .and_then(|_| journal.write_all(&short(count)))
            .and_then(|()| sync(&journal))
            .map_err(failed)?;
        Ok(journal)
    }

    /// Writes the new file, whose old pages the journal has.
    fn replace(&self, file: &dyn File, alive: &mut dyn FnMut() -> bool) -> tc::Result<()> {
        const PART: usize = 1 << 20;
        for (n, part) in self.new.chunks(PART).enumerate() {
            step(alive)?;
            write_at(file, (n * PART) as u64, part.to_vec())?;
        }
        if self.new.len() < self.old.len() {
            step(alive)?;
            let end = Completion::new_trunc(|_| {});
            finished(&file.truncate(self.new.len() as u64, end)?)?;
        }
        step(alive)?;
        if self.sync {
            sync_now(file)?;
        }
        Ok(())
    }
}

fn failed(e: impl std::fmt::Display) -> LimboError {
    LimboError::InternalError(e.to_string())
}

/// An error when the process is not `alive` any more ([`Exchange::write_while`]).
fn step(alive: &mut dyn FnMut() -> bool) -> tc::Result<()> {
    if alive() {
        Ok(())
    } else {
        Err(LimboError::InternalError("the process has ended".into()))
    }
}

/// `pager_cksum()`
fn page_sum(page: &[u8], nonce: u32) -> u32 {
    (1..page.len().div_ceil(200))
        .map(|i| u32::from(page[page.len() - 200 * i]))
        .fold(nonce, u32::wrapping_add)
}

/// Whether the database file at `path` has a log with something in it.
fn has_log(path: &Path) -> bool {
    std::fs::metadata(sibling(path, "-wal")).is_ok_and(|m| m.len() > 0)
}

/// Whether the log of the `auto_vacuum` database at `path` has to go into
/// the file before [`DiskIo`] can open it. For a file this process has not
/// open: closing a file gives up the process's locks on it.
pub(crate) fn needs_recovery(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0; 100];
    has_log(path)
        && std::fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut header))
            .is_ok()
        && PointerMap::of(&header, 0).is_some()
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
    let mut changed = false;
    for b in &mut page[ptr_end..content_start] {
        if *b != 0 {
            *b = 0;
            changed = true;
        }
    }
    for &(fb, size) in &freeblocks {
        for b in &mut page[fb + 4..fb + size] {
            if *b != 0 {
                *b = 0;
                changed = true;
            }
        }
    }
    // For leaf table pages (0x0d), also zero any fragmented free bytes
    // between live cells inside `content_start..usable_size`.
    if page_type == 0x0d && usable_size >= 40 {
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

/// Overwrites freed bytes on freelist pages and live B-tree pages of the
/// checkpointed SQLite database file `path` with zeros (`PRAGMA secure_delete`).
pub(crate) fn secure_zero_file(path: &Path, roots: &[u32]) {
    use std::collections::{HashSet, VecDeque};
    use std::os::unix::fs::FileExt;

    let Ok(f) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
    else {
        return;
    };
    let mut h = [0u8; 100];
    if f.read_exact_at(&mut h, 0).is_err() || !h.starts_with(DB_MAGIC) {
        return;
    }
    let page_size = match u16::from_be_bytes([h[16], h[17]]) {
        1 => 65536usize,
        n if n >= 512 => usize::from(n),
        _ => return,
    };
    let reserved = usize::from(h[20]);
    if reserved >= page_size {
        return;
    }
    let usable_size = page_size - reserved;
    let file_len = f.metadata().map_or(0, |m| m.len());
    let max_pages = u32::try_from(file_len / page_size as u64).unwrap_or(0);
    if max_pages == 0 {
        return;
    }
    let offset_of = |p: u32| u64::from(p - 1) * page_size as u64;
    let zeros = vec![0u8; page_size];

    // 1. Walk freelist trunks & zero all freelist leaf pages and unused trunk slots.
    let mut freelist_pages = HashSet::new();
    let mut trunk = number(&h, 32);
    let mut buf = vec![0u8; page_size];
    while trunk >= 1 && trunk <= max_pages && freelist_pages.insert(trunk) {
        if f.read_exact_at(&mut buf, offset_of(trunk)).is_err() {
            break;
        }
        let next = number(&buf, 0);
        let max_leaves = (page_size - 8) / 4;
        let n_leaves = (number(&buf, 4) as usize).min(max_leaves);
        for i in 0..n_leaves {
            let leaf = number(&buf, 8 + i * 4);
            if leaf >= 1 && leaf <= max_pages && freelist_pages.insert(leaf) {
                let _ = f.write_all_at(&zeros, offset_of(leaf));
            }
        }
        let tail_start = 8 + n_leaves * 4;
        if buf[tail_start..].iter().any(|&b| b != 0) {
            buf[tail_start..].fill(0);
            let _ = f.write_all_at(&buf, offset_of(trunk));
        }
        trunk = next;
    }

    // 2. Walk reachable B-tree pages from page 1 and all table/index roots.
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(1u32);
    for &r in roots {
        if r >= 1 && r <= max_pages {
            queue.push_back(r);
        }
    }
    while let Some(p) = queue.pop_front() {
        if p == 0 || p > max_pages || freelist_pages.contains(&p) || !visited.insert(p) {
            continue;
        }
        if f.read_exact_at(&mut buf, offset_of(p)).is_err() {
            continue;
        }
        let hdr_off = if p == 1 { 100 } else { 0 };
        let page_type = buf[hdr_off];
        if matches!(page_type, 0x02 | 0x05) && usable_size >= hdr_off + 12 {
            let right_child = number(&buf, hdr_off + 8);
            if right_child >= 1 && right_child <= max_pages {
                queue.push_back(right_child);
            }
            let cell_count = u16::from_be_bytes([buf[hdr_off + 3], buf[hdr_off + 4]]) as usize;
            let ptr_start = hdr_off + 12;
            if ptr_start + cell_count * 2 <= usable_size {
                for i in 0..cell_count {
                    let cell_off =
                        u16::from_be_bytes([buf[ptr_start + i * 2], buf[ptr_start + i * 2 + 1]])
                            as usize;
                    if cell_off + 4 <= usable_size {
                        let child = number(&buf, cell_off);
                        if child >= 1 && child <= max_pages {
                            queue.push_back(child);
                        }
                    }
                }
            }
        }
        if zero_btree_page_free(&mut buf, hdr_off, usable_size) {
            let _ = f.write_all_at(&buf, offset_of(p));
        }
    }
}

/// Deterministic path for the engine's shared-WAL coordination file (`.tshm`),
/// kept in temp space and keyed by the database file's `(st_dev, st_ino)` so
/// no `-tshm` sidecar is ever created alongside the database file while all
/// processes opening the same inode share the same coordination file.
pub(crate) fn tshm_path(db_path: &Path) -> Option<PathBuf> {
    if cfg!(target_arch = "wasm32") {
        // Single-process WASM (Emscripten MEMFS) has no shared `mmap` or cross-process WAL.
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(db_path).ok()?;
        let tmp = Path::new("/tmp");
        let base = if tmp.is_dir() {
            tmp.to_path_buf()
        } else {
            std::env::temp_dir()
        };
        Some(base.join(format!(
            "ferricphp-sqlite-{}-{}.tshm",
            meta.dev(),
            meta.ino()
        )))
    }
    #[cfg(not(unix))]
    {
        Some(sibling(db_path, "-tshm"))
    }
}

/// Whether whoever made the `.tshm` file may write to the database, too: `/tmp`
/// is open to all, and what is in this file decides where the engine reads.
#[cfg(unix)]
fn is_trusted(tshm: &std::fs::Metadata, db: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    let by_owner = tshm.uid() == 0 || tshm.uid() == db.uid();
    // Only a member can give a file to a group.
    let by_group = db.mode() & 0o020 != 0 && tshm.gid() == db.gid();
    tshm.is_file() && (by_owner || by_group || db.mode() & 0o002 != 0)
}

/// Makes the `.tshm` file with the database's owner and permissions, as `SQLite`
/// makes its `-shm` (`unixOpenSharedMemory()`): whoever may write to the
/// database may use it. Nobody sees it without them.
#[cfg(unix)]
fn make_tshm(tshm: &Path, db: &std::fs::Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::{fchown, MetadataExt, OpenOptionsExt, PermissionsExt};
    static MADE: AtomicU32 = AtomicU32::new(0);
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    let new = tshm.with_extension(format!("{}-{n}", std::process::id()));
    let mut options = std::fs::File::options();
    let file = options
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)?;
    // The first is for root alone.
    let grouped = fchown(&file, Some(db.uid()), Some(db.gid()))
        .or_else(|_| fchown(&file, None, Some(db.gid())));
    let mode = (db.mode() & if grouped.is_ok() { 0o666 } else { 0o606 }) | 0o600;
    let made = file
        .set_permissions(std::fs::Permissions::from_mode(mode))
        .and_then(|()| std::fs::hard_link(&new, tshm));
    let _ = std::fs::remove_file(&new);
    made
}

/// Opens the `.tshm` file `tshm` of the database `db`, or makes it.
pub(crate) fn open_tshm(io: &tc::PlatformIO, tshm: &str, db: &Path) -> tc::Result<Arc<dyn File>> {
    #[cfg(unix)]
    if let Ok(db) = std::fs::metadata(db) {
        for _ in 0..2 {
            match std::fs::symlink_metadata(tshm) {
                Ok(there) => {
                    if !is_trusted(&there, &db) {
                        return Err(LimboError::CompletionError(tc::CompletionError::IOError(
                            std::io::ErrorKind::PermissionDenied,
                            "open",
                        )));
                    }
                    // Linux doesn't open another user's file in `/tmp` with
                    // `O_CREAT` (`fs.protected_regular`).
                    let opened = io.open_file(tshm, OpenFlags::NoLock, false);
                    if opened.is_ok() {
                        return opened;
                    }
                }
                Err(_) => {}
            }
            // Another process may have made it since.
            let _ = make_tshm(Path::new(tshm), &db);
        }
        if let Ok(there) = std::fs::symlink_metadata(tshm) {
            if !is_trusted(&there, &db) {
                return Err(LimboError::CompletionError(tc::CompletionError::IOError(
                    std::io::ErrorKind::PermissionDenied,
                    "open",
                )));
            }
        }
    }
    io.open_shared_wal_file(tshm)
}

/// The platform's files, with the database at `path` and its log as the
/// module says.
pub(crate) struct DiskIo {
    inner: Arc<tc::PlatformIO>,
    path: String,
    tshm: Option<String>,
    state: Arc<FileState>,
}

impl DiskIo {
    pub fn new(path: &str, state: &Arc<FileState>) -> tc::Result<Self> {
        let tshm = tshm_path(Path::new(path)).map(|p| p.to_string_lossy().into_owned());
        Ok(DiskIo {
            inner: Arc::new(tc::PlatformIO::new()?),
            path: path.to_string(),
            tshm,
            state: Arc::clone(state),
        })
    }

    fn map_tshm<'a>(&'a self, path: &'a str) -> Cow<'a, str> {
        let Some(db) = path.strip_suffix("-tshm") else {
            return Cow::Borrowed(path);
        };
        if db == self.path {
            if let Some(mapped) = &self.tshm {
                return Cow::Borrowed(mapped.as_str());
            }
        }
        if let Some(mapped) = tshm_path(Path::new(db)) {
            return Cow::Owned(mapped.to_string_lossy().into_owned());
        }
        Cow::Borrowed(path)
    }
}

/// The name of the VFS an `ATTACH` to a database in memory asks for: a
/// [`DiskIo`] without a main database.
const OTHERS: &str = "ferric-files";

/// The file name of an `ATTACH`, given in full, for a connection whose main
/// database is in memory. The engine opens the file past [`DiskIo`] then, but
/// for a URI that names a VFS. A name of no file, or with a VFS, stays.
pub(crate) fn name_for_memory(full: &str) -> tc::Result<String> {
    static KNOWN: Mutex<bool> = Mutex::new(false);
    let uri = full.strip_prefix("file:");
    let stays = match uri {
        None => full.is_empty() || full == ":memory:",
        Some(uri) => {
            uri.is_empty()
                || uri.starts_with(['?', '#', ':'])
                || uri.contains("mode=memory")
                || uri.contains("vfs=")
        }
    };
    if stays {
        return Ok(full.to_string());
    }
    let mut known = lock(&KNOWN);
    if !*known {
        let others = DiskIo::new("", &FileState::new(false))?;
        tc::io::register_io(OTHERS, Arc::new(others))?;
        *known = true;
    }
    if uri.is_some() {
        let name = full.split('#').next().unwrap_or(full);
        let and = if name.contains('?') { '&' } else { '?' };
        return Ok(format!("{name}{and}vfs={OTHERS}"));
    }
    let path = full
        .replace('%', "%25")
        .replace('?', "%3f")
        .replace('#', "%23");
    Ok(format!("file:{path}?vfs={OTHERS}"))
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
        if path.ends_with("-tshm") {
            let mapped = self.map_tshm(path);
            return self.inner.open_file(&mapped, flags, direct);
        }
        let ours = !flags.contains(OpenFlags::ReadOnly);
        if ours && path.strip_suffix("-wal") == Some(self.path.as_str()) {
            let log = LogFile {
                io: Arc::clone(&self.inner),
                path: path.to_string(),
                flags,
                state: Arc::clone(&self.state),
                file: OnceLock::new(),
                data: OnceLock::new(),
                changed: AtomicBool::new(false),
                fresh: AtomicBool::new(false),
                frames: AtomicBool::new(false),
                header: Mutex::default(),
            };
            if Path::new(path).exists() {
                log.file()?;
                log.frames.store(true, Ordering::Release);
                // What another process left in it may not be synced.
                log.changed.store(true, Ordering::Release);
            }
            let log = Arc::new(log);
            FileState::push_weak(&self.state.log, &log);
            return Ok(log);
        }
        let inner = self.inner.open_file(path, flags, direct)?;
        if path != self.path {
            // The engine asks for databases like this, not for logs and what it
            // sorts, which hold no pages in their places.
            return Ok(if direct {
                Arc::new(RawTextFile::new(inner))
            } else {
                inner
            });
        }
        if !ours {
            // It cannot be rolled back, and is not to be read without.
            return match hot_journal(Path::new(path)) {
                Some(_) => Err(LimboError::ReadOnly),
                None => {
                    let file: Arc<dyn File> = Arc::new(RawTextFile::new(inner));
                    self.state.opened_to_read(&file)?;
                    Ok(file)
                }
            };
        }
        self.state
            .opened(&inner, path, !flags.contains(OpenFlags::NoLock))?;
        let data = data_of(path).map(Arc::new);
        if let Some(ref d) = data {
            FileState::push_weak(&self.state.data, d);
        }
        Ok(Arc::new(DbFile {
            inner,
            data,
            state: Arc::clone(&self.state),
            changed: AtomicBool::new(false),
        }))
    }

    fn open_shared_wal_file(&self, path: &str) -> tc::Result<Arc<dyn File>> {
        let mapped = self.map_tshm(path);
        let inner = match path.strip_suffix("-tshm") {
            Some(db) => open_tshm(&self.inner, &mapped, Path::new(db))?,
            None => self.inner.open_shared_wal_file(&mapped)?,
        };
        Ok(Arc::new(SharedFile {
            inner,
            state: Arc::clone(&self.state),
        }))
    }

    fn remove_file(&self, path: &str) -> tc::Result<()> {
        let mapped = self.map_tshm(path);
        self.inner.remove_file(&mapped)
    }

    fn supports_shared_wal_coordination(&self) -> bool {
        self.inner.supports_shared_wal_coordination()
    }

    fn step(&self) -> tc::Result<()> {
        self.inner.step()
    }
}

/// A descriptor of our own to sync the file at `path` by: `SQLite` calls
/// `fdatasync()`, where the engine's files call `fsync()`, which waits for
/// the file's times too. It has to be closed with the engine's one: closing
/// any descriptor of a file gives up the process's locks on it.
fn data_of(path: &str) -> Option<std::fs::File> {
    if cfg!(target_os = "linux") {
        std::fs::File::open(path).ok()
    } else {
        None
    }
}

/// Syncs `file` (by `data`, if there is one) if it `changed` since it was
/// last synced.
fn sync_changed(
    file: &dyn File,
    data: Option<&std::fs::File>,
    changed: &AtomicBool,
    c: Completion,
    kind: FileSyncType,
) -> tc::Result<Completion> {
    if !changed.swap(false, Ordering::AcqRel) {
        c.complete(0);
        return Ok(c);
    }
    let done = match data {
        Some(data) => data
            .sync_data()
            .map_err(|e| LimboError::InternalError(format!("sync: {e}")))
            .map(|()| {
                c.complete(0);
                c
            }),
        None => file.sync(c, kind),
    };
    done.inspect_err(|_| changed.store(true, Ordering::Release))
}

/// What the processes share of the log.
struct SharedFile {
    inner: Arc<dyn File>,
    state: Arc<FileState>,
}

impl File for SharedFile {
    fn lock_file(&self, exclusive: bool) -> tc::Result<()> {
        self.inner.lock_file(exclusive)
    }

    fn unlock_file(&self) -> tc::Result<()> {
        self.inner.unlock_file()
    }

    fn pread(&self, pos: u64, c: Completion) -> tc::Result<Completion> {
        self.inner.pread(pos, c)
    }

    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, c: Completion) -> tc::Result<Completion> {
        self.inner.pwrite(pos, buffer, c)
    }

    fn sync(&self, c: Completion, kind: FileSyncType) -> tc::Result<Completion> {
        if self.state.syncs() {
            return self.inner.sync(c, kind);
        }
        c.complete(0);
        Ok(c)
    }

    fn size(&self) -> tc::Result<u64> {
        self.inner.size()
    }

    fn truncate(&self, len: u64, c: Completion) -> tc::Result<Completion> {
        self.inner.truncate(len, c)
    }

    fn shared_wal_lock_byte(
        &self,
        offset: u64,
        exclusive: bool,
        kind: SharedWalLockKind,
    ) -> tc::Result<()> {
        self.inner.shared_wal_lock_byte(offset, exclusive, kind)
    }

    fn shared_wal_try_lock_byte(
        &self,
        offset: u64,
        exclusive: bool,
        kind: SharedWalLockKind,
    ) -> tc::Result<bool> {
        self.inner.shared_wal_try_lock_byte(offset, exclusive, kind)
    }

    fn shared_wal_probe_exclusive_byte(
        &self,
        offset: u64,
        kind: SharedWalLockKind,
    ) -> tc::Result<bool> {
        self.inner.shared_wal_probe_exclusive_byte(offset, kind)
    }

    fn shared_wal_probe_exclusive_while_shared_byte(
        &self,
        offset: u64,
        kind: SharedWalLockKind,
    ) -> tc::Result<bool> {
        self.inner
            .shared_wal_probe_exclusive_while_shared_byte(offset, kind)
    }

    fn shared_wal_unlock_byte(&self, offset: u64, kind: SharedWalLockKind) -> tc::Result<()> {
        self.inner.shared_wal_unlock_byte(offset, kind)
    }

    fn shared_wal_set_len(&self, len: u64) -> tc::Result<()> {
        self.inner.shared_wal_set_len(len)
    }

    fn shared_wal_map(
        &self,
        offset: u64,
        len: usize,
    ) -> tc::Result<Box<dyn SharedWalMappedRegion>> {
        self.inner.shared_wal_map(offset, len)
    }
}

/// A database that is not the main one, or can't be written to: the engine is
/// shown its texts in the form of [`crate::rawtext`], and the file gets them as
/// `SQLite` has them.
struct RawTextFile {
    inner: Arc<dyn File>,
    /// [`crate::rawtext::reserved_bytes`] of the first page, which the engine
    /// reads or writes before any other.
    reserved: Arc<AtomicU8>,
}

impl RawTextFile {
    fn new(inner: Arc<dyn File>) -> Self {
        RawTextFile {
            inner,
            reserved: Arc::default(),
        }
    }

    /// `buffer` as it is written at `pos`.
    fn stored(&self, pos: u64, buffer: Arc<Buffer>) -> Arc<Buffer> {
        let bytes = buffer.as_slice();
        let reserved = reserved_at(&self.reserved, pos, bytes);
        if !crate::rawtext::has_sentinel_bytes(bytes) {
            return buffer;
        }
        let mut out = bytes.to_vec();
        let hdr_off = if pos == 0 { 100 } else { 0 };
        crate::rawtext::transcode_btree_page(&mut out, hdr_off, reserved, false);
        Arc::new(Buffer::new(out))
    }
}

/// What is `known` of the bytes at the end of a page after the page `bytes` at
/// `pos` was seen.
fn reserved_at(known: &AtomicU8, pos: u64, bytes: &[u8]) -> u8 {
    if let Some(reserved) = crate::rawtext::reserved_bytes(bytes).filter(|_| pos == 0) {
        known.store(reserved, Ordering::Relaxed);
    }
    known.load(Ordering::Relaxed)
}

impl File for RawTextFile {
    fn lock_file(&self, exclusive: bool) -> tc::Result<()> {
        self.inner.lock_file(exclusive)
    }

    fn unlock_file(&self) -> tc::Result<()> {
        self.inner.unlock_file()
    }

    fn pread(&self, pos: u64, c: Completion) -> tc::Result<Completion> {
        let reader = c.clone();
        let known = Arc::clone(&self.reserved);
        let read = Completion::new_read(c.as_read().buf_arc(), move |result| {
            match result {
                Ok((buffer, n)) => {
                    let len = usize::try_from(n).unwrap_or(0).min(buffer.len());
                    let slice = &mut buffer.as_mut_slice()[..len];
                    let reserved = reserved_at(&known, pos, slice);
                    let hdr_off = if pos == 0 { 100 } else { 0 };
                    crate::rawtext::transcode_btree_page(slice, hdr_off, reserved, true);
                    reader.complete(n);
                }
                Err(e) => reader.error(e),
            }
            None
        });
        drop(self.inner.pread(pos, read)?);
        Ok(c)
    }

    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, c: Completion) -> tc::Result<Completion> {
        self.inner.pwrite(pos, self.stored(pos, buffer), c)
    }

    fn pwritev(
        &self,
        pos: u64,
        buffers: Vec<Arc<Buffer>>,
        c: Completion,
    ) -> tc::Result<Completion> {
        let mut at = pos;
        let stored = |buffer: Arc<Buffer>| {
            let page = at;
            at += buffer.len() as u64;
            self.stored(page, buffer)
        };
        let buffers = buffers.into_iter().map(stored).collect();
        self.inner.pwritev(pos, buffers, c)
    }

    fn sync(&self, c: Completion, kind: FileSyncType) -> tc::Result<Completion> {
        self.inner.sync(c, kind)
    }

    fn size(&self) -> tc::Result<u64> {
        self.inner.size()
    }

    fn truncate(&self, len: u64, c: Completion) -> tc::Result<Completion> {
        self.inner.truncate(len, c)
    }

    fn has_hole(&self, pos: usize, len: usize) -> tc::Result<bool> {
        self.inner.has_hole(pos, len)
    }

    fn punch_hole(&self, pos: usize, len: usize) -> tc::Result<()> {
        self.inner.punch_hole(pos, len)
    }

    fn shared_wal_lock_byte(
        &self,
        offset: u64,
        exclusive: bool,
        kind: SharedWalLockKind,
    ) -> tc::Result<()> {
        self.inner.shared_wal_lock_byte(offset, exclusive, kind)
    }

    fn shared_wal_try_lock_byte(
        &self,
        offset: u64,
        exclusive: bool,
        kind: SharedWalLockKind,
    ) -> tc::Result<bool> {
        self.inner.shared_wal_try_lock_byte(offset, exclusive, kind)
    }

    fn shared_wal_unlock_byte(&self, offset: u64, kind: SharedWalLockKind) -> tc::Result<()> {
        self.inner.shared_wal_unlock_byte(offset, kind)
    }

    fn shared_wal_set_len(&self, len: u64) -> tc::Result<()> {
        self.inner.shared_wal_set_len(len)
    }

    fn shared_wal_map(
        &self,
        offset: u64,
        len: usize,
    ) -> tc::Result<Box<dyn SharedWalMappedRegion>> {
        self.inner.shared_wal_map(offset, len)
    }
}

/// The database file.
struct DbFile {
    inner: Arc<dyn File>,
    data: Option<Arc<std::fs::File>>,
    state: Arc<FileState>,
    /// Whether it was written to since it was last synced.
    changed: AtomicBool,
}

impl DbFile {
    /// Notes a write. The engine writes to its log first, which converts the
    /// file; to write pages of the database it was shown would damage it.
    fn writes(&self) -> tc::Result<()> {
        if self.state.mapped.load(Ordering::Relaxed) {
            return Err(LimboError::InternalError("write past the log".into()));
        }
        self.state.written.store(true, Ordering::Relaxed);
        self.state.blank.store(false, Ordering::Relaxed);
        self.state.touch();
        self.changed.store(true, Ordering::Release);
        Ok(())
    }

    /// Writes the first page of a file that was empty when it was opened. When
    /// another process has made a database in it since, nothing is written:
    /// [`LimboError::BusySnapshot`] says that what the engine knows of the file
    /// is out of date ([`FileState::made`]).
    fn begin(&self, page: Arc<Buffer>, c: Completion) -> tc::Result<Completion> {
        let _held = self.state.hold(&*self.inner, true)?;
        if self.inner.size()? != 0 {
            return Err(LimboError::BusySnapshot);
        }
        self.writes()?;
        let done = self.inner.pwrite(0, self.state.stored(0, page), c)?;
        self.state.set_new(false);
        Ok(done)
    }
}

impl File for DbFile {
    fn lock_file(&self, exclusive: bool) -> tc::Result<()> {
        self.inner.lock_file(exclusive)
    }

    fn unlock_file(&self) -> tc::Result<()> {
        self.inner.unlock_file()
    }

    fn pread(&self, pos: u64, c: Completion) -> tc::Result<Completion> {
        let state = Arc::clone(&self.state);
        let reader = c.clone();
        let read = Completion::new_read(c.as_read().buf_arc(), move |result| {
            match result {
                Ok((buffer, n)) => {
                    let len = usize::try_from(n).unwrap_or(0).min(buffer.len());
                    if len == 0 && pos == 0 && state.blank.load(Ordering::Relaxed) {
                        state.empty_page(buffer.as_mut_slice());
                        reader.complete(i32::try_from(buffer.len()).unwrap_or(0));
                        return None;
                    }
                    state.shown(pos, &mut buffer.as_mut_slice()[..len]);
                    reader.complete(n);
                }
                Err(e) => reader.error(e),
            }
            None
        });
        drop(self.inner.pread(pos, read)?);
        Ok(c)
    }

    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, c: Completion) -> tc::Result<Completion> {
        if pos == 0 && self.state.new.load(Ordering::Relaxed) {
            if !TAKING_OVER.get() {
                return self.begin(buffer, c);
            }
            self.state.set_new(false);
            c.complete(i32::try_from(buffer.len()).unwrap_or(0));
            return Ok(c);
        }
        self.writes()?;
        self.inner.pwrite(pos, self.state.stored(pos, buffer), c)
    }

    fn pwritev(
        &self,
        pos: u64,
        mut buffers: Vec<Arc<Buffer>>,
        c: Completion,
    ) -> tc::Result<Completion> {
        self.writes()?;
        // A page each, one beside the other.
        let mut at = pos;
        for buffer in &mut buffers {
            let page = at;
            at += buffer.len() as u64;
            *buffer = self.state.stored(page, Arc::clone(buffer));
        }
        self.inner.pwritev(pos, buffers, c)
    }

    /// The engine syncs the file when what is committed is in it: another
    /// process is to read it again then, also when this one does not live to
    /// close it.
    fn sync(&self, c: Completion, kind: FileSyncType) -> tc::Result<Completion> {
        self.state.raise_counter()?;
        if !self.state.syncs() {
            c.complete(0);
            return Ok(c);
        }
        sync_changed(&*self.inner, self.data.as_deref(), &self.changed, c, kind)
    }

    fn size(&self) -> tc::Result<u64> {
        self.inner.size()
    }

    /// No database has 0 pages but the one the engine makes up for an empty
    /// file: that one is to be left alone, it may have got a real one since.
    fn truncate(&self, len: u64, c: Completion) -> tc::Result<Completion> {
        if len == 0 {
            c.complete(0);
            return Ok(c);
        }
        self.writes()?;
        self.inner.truncate(len, c)
    }

    fn has_hole(&self, pos: usize, len: usize) -> tc::Result<bool> {
        self.inner.has_hole(pos, len)
    }

    fn punch_hole(&self, pos: usize, len: usize) -> tc::Result<()> {
        self.writes()?;
        self.inner.punch_hole(pos, len)
    }

    fn shared_wal_lock_byte(
        &self,
        offset: u64,
        exclusive: bool,
        kind: SharedWalLockKind,
    ) -> tc::Result<()> {
        self.inner.shared_wal_lock_byte(offset, exclusive, kind)
    }

    fn shared_wal_try_lock_byte(
        &self,
        offset: u64,
        exclusive: bool,
        kind: SharedWalLockKind,
    ) -> tc::Result<bool> {
        self.inner.shared_wal_try_lock_byte(offset, exclusive, kind)
    }

    fn shared_wal_unlock_byte(&self, offset: u64, kind: SharedWalLockKind) -> tc::Result<()> {
        self.inner.shared_wal_unlock_byte(offset, kind)
    }

    fn shared_wal_set_len(&self, len: u64) -> tc::Result<()> {
        self.inner.shared_wal_set_len(len)
    }

    fn shared_wal_map(
        &self,
        offset: u64,
        len: usize,
    ) -> tc::Result<Box<dyn SharedWalMappedRegion>> {
        self.inner.shared_wal_map(offset, len)
    }
}

/// The size of the log's header.
const LOG_HEADER: u64 = 32;

/// The write-ahead log. Its file is opened when there is one, and else made
/// by the first write; until then it is empty.
struct LogFile {
    io: Arc<tc::PlatformIO>,
    path: String,
    flags: OpenFlags,
    state: Arc<FileState>,
    file: OnceLock<Arc<dyn File>>,
    data: OnceLock<Option<std::fs::File>>,
    /// Whether it was written to since it was last synced.
    changed: AtomicBool,
    /// Whether it was made and its directory not synced since.
    fresh: AtomicBool,
    /// Whether it had more than its header since it was made.
    frames: AtomicBool,
    /// The header of an empty log, until there is a frame: the engine writes it
    /// also when it has nothing to commit, and `SQLite` takes a log that isn't
    /// empty for WAL mode.
    header: Mutex<Option<Arc<Buffer>>>,
}

impl LogFile {
    fn file(&self) -> tc::Result<&Arc<dyn File>> {
        if let Some(file) = self.file.get() {
            return Ok(file);
        }
        let fresh = !Path::new(&self.path).exists();
        let file = self
            .io
            .open_file(&self.path, self.flags, false)
            .map_err(|e| match e {
                LimboError::CompletionError(tc::CompletionError::IOError(
                    std::io::ErrorKind::PermissionDenied,
                    _,
                )) => LimboError::ReadOnly,
                other => other,
            })?;
        self.fresh.store(fresh, Ordering::Release);
        if fresh {
            self.state.logged.store(true, Ordering::Relaxed);
        } else {
            self.frames.store(true, Ordering::Release);
            self.changed.store(true, Ordering::Release);
        }
        self.state.touch();
        if let Some(db) = self.path.strip_suffix("-wal") {
            match_log_mode(Path::new(db));
        }
        Ok(self.file.get_or_init(|| file))
    }

    /// Returns the opened log file, lazily opening it if another process created
    /// the `-wal` file since this process opened the database.
    fn existing(&self) -> tc::Result<Option<&Arc<dyn File>>> {
        if let Some(file) = self.file.get() {
            return Ok(Some(file));
        }
        if Path::new(&self.path).exists() {
            return Ok(Some(self.file()?));
        }
        Ok(None)
    }

    /// Syncs the directory of a new log, as `unixSync()` does
    /// (`UNIXFILE_DIRSYNC`): a power failure could take the file's name away
    /// with the transactions in it. As there, not every system can.
    fn sync_name(&self) {
        if !self.fresh.swap(false, Ordering::AcqRel) {
            return;
        }
        let dir = match Path::new(&self.path).parent() {
            Some(dir) if !dir.as_os_str().is_empty() => dir,
            _ => Path::new("."),
        };
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_data());
    }

    /// The file, for a write at `pos`.
    fn written(&self, pos: u64) -> tc::Result<&Arc<dyn File>> {
        self.state.logged.store(true, Ordering::Relaxed);
        let file = self.file()?;
        if pos == 0 {
            // A direct write to offset 0 supersedes any previously buffered header.
            *lock(&self.header) = None;
            if self.state.mapped.load(Ordering::Relaxed) {
                self.sync_name();
                self.state.convert(&**file)?;
                self.frames.store(true, Ordering::Release);
            }
        }
        if pos >= LOG_HEADER {
            self.frames.store(true, Ordering::Release);
            // Behind the first frame there is one already, maybe a newer one.
            let header = lock(&self.header).take().filter(|_| pos == LOG_HEADER);
            if let Some(header) = header {
                let c = Completion::new_write(|_| {});
                finished(&file.pwrite(0, header, c)?)?;
            }
        }
        self.changed.store(true, Ordering::Release);
        Ok(file)
    }
}

impl File for LogFile {
    fn lock_file(&self, exclusive: bool) -> tc::Result<()> {
        self.file()?.lock_file(exclusive)
    }

    fn unlock_file(&self) -> tc::Result<()> {
        self.file.get().map_or(Ok(()), |f| f.unlock_file())
    }

    fn pread(&self, pos: u64, c: Completion) -> tc::Result<Completion> {
        if let Some(file) = self.existing()? {
            return file.pread(pos, c);
        }
        c.complete(0);
        Ok(c)
    }

    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, c: Completion) -> tc::Result<Completion> {
        if pos == 0
            && buffer.len() as u64 == LOG_HEADER
            && !self.state.mapped.load(Ordering::Relaxed)
            && self.size()? == 0
        {
            *lock(&self.header) = Some(buffer);
            c.complete(32);
            return Ok(c);
        }
        self.written(pos)?.pwrite(pos, buffer, c)
    }

    fn pwritev(
        &self,
        pos: u64,
        buffers: Vec<Arc<Buffer>>,
        c: Completion,
    ) -> tc::Result<Completion> {
        self.written(pos)?.pwritev(pos, buffers, c)
    }

    fn sync(&self, c: Completion, kind: FileSyncType) -> tc::Result<Completion> {
        match self.existing()? {
            // A new header is synced before the frames, so that a crash
            // cannot leave them under the old one. A log that never had
            // frames has nothing an old header could bring back: its header
            // is synced with the first ones, which count only with it.
            Some(_) if !(self.frames.load(Ordering::Acquire) && self.state.syncs()) => {
                c.complete(0);
                Ok(c)
            }
            Some(file) if file.size()? > 0 => {
                self.sync_name();
                let data = self.data.get_or_init(|| data_of(&self.path));
                sync_changed(&**file, data.as_ref(), &self.changed, c, kind)
            }
            _ => {
                c.complete(0);
                Ok(c)
            }
        }
    }

    fn size(&self) -> tc::Result<u64> {
        match self.existing()? {
            Some(f) => f.size(),
            None => Ok(0),
        }
    }

    fn truncate(&self, len: u64, c: Completion) -> tc::Result<Completion> {
        if len == 0 {
            *lock(&self.header) = None;
        }
        if let Some(file) = self.existing()? {
            if len == 0 {
                self.state.raise_counter()?;
            }
            self.changed.store(true, Ordering::Release);
            return file.truncate(len, c);
        }
        c.complete(0);
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(page: u16, counter: u32, count: u32, root: u32, free: [u32; 2]) -> Vec<u8> {
        let mut h = vec![0; 100];
        h[..16].copy_from_slice(DB_MAGIC);
        h[16..18].copy_from_slice(&page.to_be_bytes());
        h[18..20].copy_from_slice(&[1, 1]);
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

    /// Another database gets its texts as `SQLite` has them, on each of the
    /// pages that are written at once; a log and what the engine sorts stay as
    /// they are.
    #[test]
    fn texts_are_converted_in_databases_only() {
        let page = |text: &[u8]| {
            let len = text.len() as u8;
            let cell = [&[len + 2, 1, 2, len * 2 + 13], text].concat();
            let at = 512 - cell.len();
            let mut page = vec![0; 512];
            page[..5].copy_from_slice(&[0x0d, 0, 0, 0, 1]);
            page[5..7].copy_from_slice(&(at as u16).to_be_bytes());
            page[8..10].copy_from_slice(&(at as u16).to_be_bytes());
            page[at..].copy_from_slice(&cell);
            page
        };
        let (engine, file) = (page("Z\u{f00fc}ri".as_bytes()), page(b"Z\xfcri"));
        let path = std::env::temp_dir().join(format!("php_sqlite_texts_{}", std::process::id()));
        let io = DiskIo::new("main.db", &FileState::new(false)).expect("io");
        for (direct, stored) in [(true, &file), (false, &engine)] {
            let _ = std::fs::remove_file(&path);
            let name = path.to_string_lossy();
            let open = io.open_file(&name, OpenFlags::Create, direct);
            let open = open.expect("open");
            let pages = vec![Arc::new(Buffer::new(engine.clone())); 3];
            let c = open.pwritev(512, pages, Completion::new_write(|_| {}));
            finished(&c.expect("write")).expect("written");
            let bytes = std::fs::read(&path).expect("read");
            assert_eq!(bytes[512..], stored.repeat(3), "{direct}");
            let shown = read_at(&*open, 1024, 512).expect("read");
            assert_eq!(shown, engine, "{direct}");
        }
        let _ = std::fs::remove_file(&path);
    }
    /// Who may write to the database may use the file by which processes agree on
    /// that, whatever the umask of the one that made it.
    #[test]
    fn the_shared_file_has_the_permissions_of_the_database() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = std::env::temp_dir().join(format!("php_sqlite_tshm_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let (db, tshm) = (dir.join("a.db"), dir.join("a.tshm"));
        std::fs::write(&db, b"").expect("written");
        for mode in [0o666, 0o660, 0o644, 0o600] {
            let set = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&db, set).expect("set");
            let known = std::fs::metadata(&db).expect("there");
            make_tshm(&tshm, &known).expect("made");
            let made = std::fs::symlink_metadata(&tshm).expect("there");
            assert_eq!(made.mode() & 0o777, mode);
            assert!(is_trusted(&made, &known));
            // It stays the one it is, and nothing else is left.
            assert!(make_tshm(&tshm, &known).is_err());
            assert_eq!(std::fs::read_dir(&dir).expect("read").count(), 2);
            std::fs::remove_file(&tshm).expect("removed");
        }
        // An unreadable or read-only database must never leave an unreadable
        // `.tshm` file behind that breaks later inode reuse.
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o200)).expect("set");
        let known = std::fs::metadata(&db).expect("there");
        make_tshm(&tshm, &known).expect("made");
        let made = std::fs::symlink_metadata(&tshm).expect("there");
        assert_eq!(made.mode() & 0o600, 0o600);
        std::fs::remove_file(&tshm).expect("removed");
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o600)).expect("restore");
        // A name somebody else could have put there.
        std::os::unix::fs::symlink(&db, &tshm).expect("linked");
        let link = std::fs::symlink_metadata(&tshm).expect("there");
        assert!(!is_trusted(&link, &std::fs::metadata(&db).expect("there")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pointer_map_becomes_free_pages() {
        // 512 bytes a page: 102 entries, so pages 2, 105 and 208.
        let map = PointerMap::of(&header(512, 7, 210, 3, [9, 4]), 0).expect("a map");
        assert_eq!((map.mode, map.count), (1, 210));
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
        assert_eq!((map.count, map.pages), (50, vec![2]));
        assert!(PointerMap::of(&header(512, 7, 210, 0, [0, 0]), 0).is_none());
    }

    #[test]
    fn an_emptied_file_is_an_empty_database() {
        let state = FileState::new(false);
        let mut page = header(4096, 7, 210, 3, [9, 4]);
        page[20] = 32;
        page[43] = 5;
        state.shown(0, &mut page);
        state.cookie.store(6, Ordering::Relaxed);
        let mut empty = vec![0xff; 4096];
        state.empty_page(&mut empty);
        assert_eq!(empty[..18], page[..18]);
        assert_eq!([number(&empty, 28), number(&empty, 40)], [1, 6]);
        assert_eq!([number(&empty, 32), number(&empty, 36)], [0, 0]);
        assert_eq!(empty[100..108], [0x0d, 0, 0, 0, 0, 0x0f, 0xe0, 0]);
        assert!(empty[108..].iter().all(|b| *b == 0));
        let mut start = [0xff; 100];
        state.empty_page(&mut start);
        assert_eq!(start[..], empty[..100]);
    }

    #[test]
    fn a_log_has_sqlites_checksums() {
        // The header of a log SQLite wrote.
        #[rustfmt::skip]
        let header: [u8; 32] = [
            0x37, 0x7f, 0x06, 0x82, 0x00, 0x2d, 0xe2, 0x18,
            0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
            0xb7, 0x42, 0x2b, 0x6c, 0x39, 0x2a, 0x5e, 0xcc,
            0x40, 0xf6, 0x45, 0xca, 0xc5, 0x2e, 0x47, 0xa8,
        ];
        // Its magic number says that the words summed are little-endian.
        let words = header[..24].as_chunks::<4>().0;
        let turned: Vec<u8> = words.iter().flat_map(|w| w.iter().rev().copied()).collect();
        let sum = checksum([0, 0], &turned);
        assert_eq!(sum, [number(&header, 24), number(&header, 28)]);
    }

    #[test]
    fn the_last_frame_commits() {
        let log = log_of(&[(2, vec![0; 512]), (1, vec![1; 512])], 512, 2, [1; 8]);
        assert_eq!(log.len(), 32 + 2 * (24 + 512));
        let sum = checksum([0, 0], &log[..24]);
        assert_eq!(sum, [number(&log, 24), number(&log, 28)]);
        assert_eq!([number(&log, 32), number(&log, 36)], [2, 0]);
        assert_eq!([number(&log, 568), number(&log, 572)], [1, 2]);
    }
}
