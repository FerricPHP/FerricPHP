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
//!   database file, which was synced before.
//! * The rollback journal of a process that died while it wrote to the file is
//!   rolled back first ([`roll_back`]), as `SQLite` does: the engine does not
//!   look for one, and the next `SQLite` would put the old pages it holds
//!   over what the engine wrote.

use crate::ffi::{match_log_mode, sibling};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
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

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The big-endian number at `at` (0 past the end).
fn number(bytes: &[u8], at: usize) -> u32 {
    bytes
        .get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0, u32::from_be_bytes)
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

/// What is known of an open database file.
#[derive(Default)]
pub(crate) struct FileState {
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
    db: Mutex<Option<Weak<dyn File>>>,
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
        Arc::new(state)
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
    }

    pub fn written(&self) -> bool {
        self.written.load(Ordering::Relaxed)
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
        let counter = number(&header, 24).wrapping_add(1);
        write_at(&*db, 24, counter.to_be_bytes().to_vec())?;
        *lock(&self.counter) = Some(counter);
        self.written.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn file(&self) -> Option<Arc<dyn File>> {
        lock(&self.db).as_ref().and_then(Weak::upgrade)
    }

    /// Takes note of the database file the engine opened.
    fn opened(&self, file: &Arc<dyn File>, path: &str) -> tc::Result<()> {
        roll_back(&**file, Path::new(path))?;
        *lock(&self.db) = Some(Arc::downgrade(file));
        Ok(())
    }

    /// Makes `bytes`, read from the database file at `pos`, what the engine
    /// is shown.
    fn shown(pos: u64, bytes: &mut [u8]) {
        if pos == 0 && bytes.len() >= 20 && bytes.starts_with(DB_MAGIC) && bytes[18..20] == [1, 1] {
            bytes[18..20].copy_from_slice(&[2, 2]);
        }
    }

    /// `buffer` as it is written to the database file at `pos`.
    fn stored(&self, pos: u64, buffer: Arc<Buffer>) -> Arc<Buffer> {
        let bytes = buffer.as_slice();
        if pos != 0 || bytes.len() < 100 || !bytes.starts_with(DB_MAGIC) {
            return buffer;
        }
        let mut bytes = bytes.to_vec();
        if !self.wal.load(Ordering::Relaxed) && bytes[18..20] == [2, 2] {
            bytes[18..20].copy_from_slice(&[1, 1]);
        }
        if let Some(counter) = *lock(&self.counter) {
            bytes[24..28].copy_from_slice(&counter.to_be_bytes());
        }
        Arc::new(Buffer::new(bytes))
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
            // `pager_cksum()`
            let sum = (1..page.div_ceil(200))
                .map(|i| u32::from(image[page - 200 * i]))
                .fold(nonce, u32::wrapping_add);
            if n == 0 || sum != number(&journal, record + 4 + page) {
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

/// The platform's files, with the database at `path` and its log as the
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
            };
            if Path::new(path).exists() {
                log.file()?;
                log.frames.store(true, Ordering::Release);
                // What another process left in it may not be synced.
                log.changed.store(true, Ordering::Release);
            }
            return Ok(Arc::new(log));
        }
        let inner = self.inner.open_file(path, flags, direct)?;
        if path != self.path {
            return Ok(inner);
        }
        if !ours {
            // It cannot be rolled back, and is not to be read without.
            return match hot_journal(Path::new(path)) {
                Some(_) => Err(LimboError::ReadOnly),
                None => Ok(inner),
            };
        }
        self.state.opened(&inner, path)?;
        Ok(Arc::new(DbFile {
            inner,
            data: data_of(path),
            state: Arc::clone(&self.state),
            changed: AtomicBool::new(false),
        }))
    }

    fn remove_file(&self, path: &str) -> tc::Result<()> {
        self.inner.remove_file(path)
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

/// The database file.
struct DbFile {
    inner: Arc<dyn File>,
    data: Option<std::fs::File>,
    state: Arc<FileState>,
    /// Whether it was written to since it was last synced.
    changed: AtomicBool,
}

impl DbFile {
    fn writes(&self) {
        self.state.written.store(true, Ordering::Relaxed);
        self.state.touch();
        self.changed.store(true, Ordering::Release);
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
        if pos != 0 {
            return self.inner.pread(pos, c);
        }
        let reader = c.clone();
        let read = Completion::new_read(c.as_read().buf_arc(), move |result| {
            match result {
                Ok((buffer, n)) => {
                    let len = usize::try_from(n).unwrap_or(0).min(buffer.len());
                    FileState::shown(pos, &mut buffer.as_mut_slice()[..len]);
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
        self.writes();
        self.inner.pwrite(pos, self.state.stored(pos, buffer), c)
    }

    fn pwritev(
        &self,
        pos: u64,
        mut buffers: Vec<Arc<Buffer>>,
        c: Completion,
    ) -> tc::Result<Completion> {
        self.writes();
        if let Some(first) = buffers.first_mut() {
            *first = self.state.stored(pos, Arc::clone(first));
        }
        self.inner.pwritev(pos, buffers, c)
    }

    /// The engine syncs the file when what is committed is in it: another
    /// process is to read it again then, also when this one does not live to
    /// close it.
    fn sync(&self, c: Completion, kind: FileSyncType) -> tc::Result<Completion> {
        self.state.raise_counter()?;
        sync_changed(&*self.inner, self.data.as_ref(), &self.changed, c, kind)
    }

    fn size(&self) -> tc::Result<u64> {
        self.inner.size()
    }

    fn truncate(&self, len: u64, c: Completion) -> tc::Result<Completion> {
        self.writes();
        self.inner.truncate(len, c)
    }

    fn has_hole(&self, pos: usize, len: usize) -> tc::Result<bool> {
        self.inner.has_hole(pos, len)
    }

    fn punch_hole(&self, pos: usize, len: usize) -> tc::Result<()> {
        self.writes();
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
}

impl LogFile {
    fn file(&self) -> tc::Result<&Arc<dyn File>> {
        if let Some(file) = self.file.get() {
            return Ok(file);
        }
        let fresh = !Path::new(&self.path).exists();
        let file = self.io.open_file(&self.path, self.flags, false)?;
        self.fresh.store(fresh, Ordering::Release);
        self.state.touch();
        if let Some(db) = self.path.strip_suffix("-wal") {
            match_log_mode(Path::new(db));
        }
        Ok(self.file.get_or_init(|| file))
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
        let file = self.file()?;
        if pos >= LOG_HEADER {
            self.frames.store(true, Ordering::Release);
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
        if let Some(file) = self.file.get() {
            return file.pread(pos, c);
        }
        c.complete(0);
        Ok(c)
    }

    fn pwrite(&self, pos: u64, buffer: Arc<Buffer>, c: Completion) -> tc::Result<Completion> {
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
        match self.file.get() {
            // A new header is synced before the frames, so that a crash
            // cannot leave them under the old one. A log that never had
            // frames has nothing an old header could bring back: its header
            // is synced with the first ones, which count only with it.
            Some(_) if !self.frames.load(Ordering::Acquire) => {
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
        self.file.get().map_or(Ok(0), |f| f.size())
    }

    fn truncate(&self, len: u64, c: Completion) -> tc::Result<Completion> {
        if let Some(file) = self.file.get() {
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
