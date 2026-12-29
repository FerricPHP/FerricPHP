// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
// Follows SQLite 3.45.1 src/pager.c (`writeJournalHdr()`, `syncJournal()`,
// `pager_playback()`, `hasHotJournal()`) and `fileformat2.html`, whose authors
// dedicated them to the public domain.
//! Transactions as `SQLite` puts them into a database file: the pages it had
//! go into a rollback journal beside it first, so that whoever opens the file
//! after a crash finds all of a transaction or nothing of it.
//!
//! Everything here is called with the file locked for the caller alone.

use crate::disk::number;
use crate::ffi::sibling;
use crate::files::{read_some, remove, set_len, sync_directory, sync_file, write_at};
use std::fs::{File, Metadata};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The first 8 bytes of a journal's headers (`aJournalMagic`).
const MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];

/// The space a journal's header takes: a write of so many bytes does not
/// damage what is next to it when the power fails (`Pager.sectorSize`).
const SECTOR: usize = 512;

/// What becomes of the journal (`PAGER_JOURNALMODE_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// It is deleted at the end.
    Delete,
    /// It stays, with zeros for a header.
    Persist,
    /// It stays, empty.
    Truncate,
    /// It is never written: a crash damages the file.
    Memory,
}

/// How safe a transaction is to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Safety {
    pub keep: Keep,
    /// `PRAGMA synchronous`: 0 (off) to 3 (extra).
    pub sync: u8,
}

/// The pages of a transaction, by number.
pub(crate) trait Pages {
    fn numbers(&self) -> Vec<u32>;
    /// Adds the page to the end of `to`. When that fails, part of it may be
    /// there.
    fn add_image(&self, number: u32, to: &mut Vec<u8>) -> io::Result<()>;

    /// The page as the database file has it, where that is known: it was read
    /// since the file was locked.
    fn old(&self, _number: u32) -> Option<&[u8]> {
        None
    }
}

/// The page at the lock bytes, which is never used (`PAGER_SJ_PGNO`).
pub(crate) fn lock_page(page: usize) -> u32 {
    u32::try_from(0x4000_0000 / page + 1).unwrap_or(0)
}

/// `pager_cksum()`
fn sum_of(nonce: u32, image: &[u8]) -> u32 {
    (1..image.len().div_ceil(200))
        .map(|i| u32::from(image[image.len() - 200 * i]))
        .fold(nonce, u32::wrapping_add)
}

fn offset(number: u32, page: usize) -> u64 {
    u64::from(number - 1) * page as u64
}

/// As much of the page `number` as the file has, and zeros.
fn read_page(file: &File, number: u32, page: usize) -> io::Result<Vec<u8>> {
    let mut image = vec![0; page];
    read_page_to(file, number, &mut image)?;
    Ok(image)
}

/// [`read_page`] into `image`, whatever that has.
fn read_page_to(file: &File, number: u32, image: &mut [u8]) -> io::Result<()> {
    let n = read_some(file, offset(number, image.len()), image)?;
    image[n..].fill(0);
    Ok(())
}

fn journal_of(path: &Path) -> PathBuf {
    sibling(path, "-journal")
}

/// Why a transaction failed, and whether the file is proven to be `as_before`.
/// Else it may have part of the transaction, with a hot journal, or all of it:
/// nothing that is known of the file counts any more (`pager_error()`).
#[derive(Debug)]
pub(crate) struct Failed {
    pub why: io::Error,
    pub as_before: bool,
}

/// Puts `new` into the database `file` at `path`, which has `count` pages of
/// `page` bytes after it.
pub(crate) fn commit(
    file: &File,
    path: &Path,
    page: usize,
    count: u32,
    new: &dyn Pages,
    safety: Safety,
) -> Result<(), Failed> {
    let untouched = |why| Failed {
        why,
        as_before: true,
    };
    let database = file.metadata().map_err(untouched)?;
    let old = u32::try_from(database.len().div_ceil(page as u64))
        .map_err(|_| untouched(io::ErrorKind::FileTooLarge.into()))?;
    let mut numbers = new.numbers();
    numbers.retain(|n| *n != lock_page(page) && *n <= count);
    // The pages that are overwritten, and those that are cut off.
    let mut saved: Vec<u32> = numbers.iter().copied().filter(|n| *n <= old).collect();
    saved.extend((count + 1..=old).filter(|n| *n != lock_page(page)));
    let write = || {
        let mut image = Vec::with_capacity(page);
        for n in &numbers {
            image.clear();
            new.add_image(*n, &mut image)?;
            write_at(file, offset(*n, page), &image)?;
        }
        // No page beyond that was written.
        let len = u64::from(count) * page as u64;
        if database.len() != len {
            set_len(file, len)?;
        }
        Ok(())
    };
    guarded(
        (file, path, &database),
        page,
        (old, &saved),
        new,
        safety,
        &write,
    )
}

/// Puts the database `new` in the place of the one in `file` at `path`, which
/// has pages of `page` bytes, for pages of another size: the journal has all of
/// the old ones.
pub(crate) fn replace(
    file: &File,
    path: &Path,
    page: usize,
    new: &[u8],
    safety: Safety,
) -> Result<(), Failed> {
    const PART: usize = 1 << 16;
    let untouched = |why| Failed {
        why,
        as_before: true,
    };
    let database = file.metadata().map_err(untouched)?;
    let old = u32::try_from(database.len().div_ceil(page as u64))
        .map_err(|_| untouched(io::ErrorKind::FileTooLarge.into()))?;
    let saved: Vec<u32> = (1..=old).filter(|n| *n != lock_page(page)).collect();
    let write = || {
        for (n, part) in new.chunks(PART).enumerate() {
            write_at(file, (n * PART) as u64, part)?;
        }
        if database.len() > new.len() as u64 {
            set_len(file, new.len() as u64)?;
        }
        Ok(())
    };
    guarded(
        (file, path, &database),
        page,
        (old, &saved),
        &NoPages,
        safety,
        &write,
    )
}

/// A transaction that writes no pages of the size the file has.
struct NoPages;

impl Pages for NoPages {
    fn numbers(&self) -> Vec<u32> {
        Vec::new()
    }

    fn add_image(&self, _: u32, _: &mut Vec<u8>) -> io::Result<()> {
        Err(io::ErrorKind::NotFound.into())
    }
}

/// Has `write` change the database `file`, of which the pages `saved` are kept
/// in the journal until that is done.
fn guarded(
    (file, path, database): (&File, &Path, &Metadata),
    page: usize,
    (old, saved): (u32, &[u32]),
    new: &dyn Pages,
    safety: Safety,
    write: &dyn Fn() -> io::Result<()>,
) -> Result<(), Failed> {
    let untouched = |why| Failed {
        why,
        as_before: true,
    };
    let mut kept = Vec::new();
    if safety.keep == Keep::Memory {
        for n in saved {
            kept.push((*n, read_page(file, *n, page).map_err(untouched)?));
        }
    } else if let Err(why) = write_journal(file, path, database, page, (old, saved), new, safety) {
        let name = journal_of(path);
        if !name.is_symlink() {
            let _ = remove(&name);
        }
        let as_before = matches!(is_hot(path), Ok(false));
        return Err(Failed { why, as_before });
    }
    let run = || {
        write()?;
        if safety.sync > 0 {
            sync_file(file)?;
        }
        finish_journal(path, safety)
    };
    let undo = || {
        if safety.keep == Keep::Memory {
            // As far as it goes: nobody can do it later.
            let mut back = set_len(file, u64::from(old) * page as u64).is_ok();
            for (n, image) in &kept {
                back &= write_at(file, offset(*n, page), image).is_ok();
            }
            return Ok(back);
        }
        // A journal that is not hot any more was finished, and the transaction
        // is in the file. If this fails, whoever reads the file next tries it
        // again.
        Ok::<_, io::Error>(is_hot(path)? && roll_back(file, path).is_ok() && !is_hot(path)?)
    };
    run().map_err(|why| Failed {
        why,
        as_before: undo().unwrap_or(false),
    })
}

/// How a file beside a database is opened. As `unixOpen()` does, not where it
/// is a link: whoever made that may not write to the file it leads to.
pub(crate) fn beside() -> std::fs::OpenOptions {
    let mut options = File::options();
    options.read(true).custom_flags(libc::O_NOFOLLOW);
    options
}

/// Gives `file`, which is beside a database, to the owner of the database when
/// root opens it (`robustFchown()`): the owner could not write to it, and so not
/// to the database.
pub(crate) fn give_to_owner(file: &File, database: &Metadata) {
    // SAFETY: `geteuid()` takes nothing, changes nothing and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        let _ = std::os::unix::fs::fchown(file, Some(database.uid()), Some(database.gid()));
    }
}

/// Opens the journal of the `database` at `path`, empty.
fn open_journal(path: &Path, database: &Metadata) -> io::Result<File> {
    let mode = database.permissions().mode() & 0o777;
    let journal = beside()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(mode)
        .open(journal_of(path))?;
    let there = journal.metadata()?;
    if there.len() > 0 {
        journal.set_len(0)?;
    } else if there.permissions().mode() & 0o777 != mode {
        // The umask is not for it: the database file has what is wanted
        // (`robust_open()`).
        let _ = journal.set_permissions(std::fs::Permissions::from_mode(mode));
    }
    give_to_owner(&journal, database);
    Ok(journal)
}

/// Makes the journal of a transaction that is not at its end yet.
pub(crate) fn begin(file: &File, path: &Path) -> io::Result<()> {
    open_journal(path, &file.metadata()?).map(|_| ())
}

/// Writes the journal of the transaction `new`: the pages `saved` of the `old`
/// ones the file has.
fn write_journal(
    file: &File,
    path: &Path,
    database: &Metadata,
    page: usize,
    (old, saved): (u32, &[u32]),
    new: &dyn Pages,
    safety: Safety,
) -> io::Result<()> {
    let journal = open_journal(path, database)?;
    // Until the pages are on the disk, the header does not begin with the
    // magic number: nobody rolls half a journal back.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() ^ std::process::id().rotate_left(16));
    let records = u32::try_from(saved.len()).map_err(|_| io::ErrorKind::FileTooLarge)?;
    let mut start = MAGIC.to_vec();
    start.extend(records.to_be_bytes());
    let mut header = vec![0; start.len()];
    #[allow(clippy::cast_possible_truncation)] // at most 65536
    for word in [nonce, old, SECTOR as u32, page as u32] {
        header.extend(word.to_be_bytes());
    }
    header.resize(SECTOR, 0);
    let all = SECTOR + saved.len() * (page + 8);
    let mut out = io::BufWriter::with_capacity(all.min(1 << 16), &journal);
    out.write_all(&header)?;
    let mut read = Vec::new();
    for n in saved {
        let image = if let Some(image) = new.old(*n).filter(|image| image.len() == page) {
            image
        } else {
            read.resize(page, 0);
            read_page_to(file, *n, &mut read)?;
            &read
        };
        out.write_all(&n.to_be_bytes())?;
        out.write_all(image)?;
        out.write_all(&sum_of(nonce, image).to_be_bytes())?;
    }
    out.flush()?;
    drop(out);
    // Whoever made a journal that was there may not have synced the directory:
    // each transaction does (`UNIXFILE_DIRSYNC`).
    let mut named = false;
    let mut sync = || -> io::Result<()> {
        sync_file(&journal)?;
        if !std::mem::replace(&mut named, true) {
            sync_directory(path);
        }
        Ok(())
    };
    if safety.sync > 1 {
        sync()?;
    }
    write_at(&journal, 0, &start)?;
    if safety.sync > 0 {
        sync()?;
    }
    Ok(())
}

/// The transaction is in the file: its journal must not be rolled back any
/// more (`pager_end_transaction()`).
fn finish_journal(path: &Path, safety: Safety) -> io::Result<()> {
    let name = journal_of(path);
    match safety.keep {
        Keep::Memory => return Ok(()),
        Keep::Delete => {
            remove(&name)?;
            if safety.sync > 2 {
                sync_directory(path);
            }
            return Ok(());
        }
        Keep::Truncate | Keep::Persist => {}
    }
    let journal = beside().write(true).open(&name)?;
    if safety.keep == Keep::Truncate {
        set_len(&journal, 0)?;
    } else {
        // `zeroJournalHdr()`
        write_at(&journal, 0, &[0; 28])?;
    }
    if safety.sync > u8::from(safety.keep == Keep::Truncate) {
        sync_file(&journal)?;
    }
    Ok(())
}

/// Whether there is a journal beside the database at `path` that was not
/// finished: the process that ends a transaction deletes, empties or zeroes
/// it. That process may still be at it (`hasHotJournal()`).
pub(crate) fn is_hot(path: &Path) -> io::Result<bool> {
    let mut first = [0];
    match beside().open(journal_of(path)) {
        Ok(journal) => Ok(read_some(&journal, 0, &mut first)? == 1 && first != [0]),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        // A link is not followed; the one to roll it back sees what to do.
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => Ok(journal_of(path).exists()),
        Err(e) => Err(e),
    }
}

/// The name of the super-journal at the end of the `journal`, which has `len`
/// bytes (`readSuperJournal()`): a transaction over several databases has one
/// until it is in all of them.
fn super_journal(journal: &File, len: u64) -> io::Result<Option<PathBuf>> {
    use std::os::unix::ffi::OsStrExt;
    /// `MAX_PATHNAME`
    const LONGEST: usize = 512;
    let mut end = [0; 16];
    let Some(at) = len.checked_sub(end.len() as u64) else {
        return Ok(None);
    };
    let whole = read_some(journal, at, &mut end)? == end.len() && end.ends_with(&MAGIC);
    let mut name = vec![0; (number(&end, 0) as usize).min(LONGEST + 1)];
    let at = at.checked_sub(name.len() as u64);
    let (Some(at), true) = (at, whole && (1..=LONGEST).contains(&name.len())) else {
        return Ok(None);
    };
    read_some(journal, at, &mut name)?;
    let sum = name.iter().map(|b| u32::from(*b)).sum::<u32>();
    Ok((sum == number(&end, 4)).then(|| std::ffi::OsStr::from_bytes(&name).into()))
}

/// Puts the pages the hot journal of the database `file` at `path` holds back,
/// up to the first record that was not written whole, and gives the file the
/// size it had (`pager_playback()`). It goes through the journal record by
/// record: there may be more of it than memory.
pub(crate) fn roll_back(file: &File, path: &Path) -> io::Result<()> {
    let name = journal_of(path);
    // A database that was deleted and made anew: not its journal.
    let other = file.metadata()?.len() == 0;
    if other {
        return match remove(&name) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let journal = match beside().open(&name) {
        Ok(journal) => journal,
        // Another process was faster.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let len = journal.metadata()?.len();
    // Without its super-journal the transaction was finished.
    let finished = super_journal(&journal, len)?.is_some_and(|s| !s.exists());
    if finished || !is_hot(path)? {
        return remove(&name);
    }
    // The process that died may not have synced it.
    sync_file(&journal)?;
    let mut header = [0; 28];
    let mut record = Vec::new();
    let mut at = 0;
    let mut size = None;
    'headers: while read_some(&journal, at, &mut header)? == header.len()
        && header.starts_with(&MAGIC)
    {
        let [count, nonce, pages, sector, page] = [8, 12, 16, 20, 24].map(|o| number(&header, o));
        if size.is_none() {
            // `readJournalHdr()`
            let valid = |n: u32, least| n.is_power_of_two() && (least..=65536).contains(&n);
            if !valid(page, 512) || !valid(sector, 32) {
                break;
            }
            set_len(file, u64::from(pages) * u64::from(page))?;
            record.resize(page as usize + 8, 0);
            size = Some((page as usize, u64::from(sector), pages));
        }
        let Some((page, sector, pages)) = size else {
            break;
        };
        at += sector;
        // -1: as many as there are (`SQLITE_IOCAP_SAFE_APPEND`).
        for _ in 0..count {
            if read_some(&journal, at, &mut record)? < record.len() {
                break;
            }
            let n = number(&record, 0);
            let image = &record[4..4 + page];
            if n == 0 || n == lock_page(page) || sum_of(nonce, image) != number(&record, 4 + page) {
                break 'headers;
            }
            if n <= pages {
                write_at(file, offset(n, page), image)?;
            }
            at += record.len() as u64;
        }
        // The next header starts at a sector.
        at = at.next_multiple_of(sector);
    }
    sync_file(file)?;
    remove(&name)
}

/// Whether the database at `path` has a log with something in it.
pub(crate) fn has_log(path: &Path) -> bool {
    std::fs::metadata(sibling(path, "-wal")).is_ok_and(|m| m.len() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::faults;
    use std::os::unix::fs::FileExt;

    const FULL: Safety = Safety {
        keep: Keep::Delete,
        sync: 2,
    };

    /// Pages filled with a byte; the one with 0 cannot be read.
    struct Filled(Vec<(u32, u8)>);

    impl Pages for Filled {
        fn numbers(&self) -> Vec<u32> {
            self.0.iter().map(|(n, _)| *n).collect()
        }

        fn add_image(&self, number: u32, to: &mut Vec<u8>) -> io::Result<()> {
            let page = self.0.iter().find(|(n, _)| *n == number);
            match page {
                Some((_, b)) if *b > 0 => {
                    to.extend([*b; 512]);
                    Ok(())
                }
                _ => Err(io::ErrorKind::InvalidData.into()),
            }
        }
    }

    fn database(name: &str, pages: &[u8]) -> (PathBuf, File) {
        let path =
            std::env::temp_dir().join(format!("ferric-journal-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(journal_of(&path));
        let bytes: Vec<u8> = pages.iter().flat_map(|b| [*b; 512]).collect();
        std::fs::write(&path, bytes).expect("a file");
        let file = File::options().read(true).write(true).open(&path);
        (path, file.expect("open"))
    }

    fn first_bytes(path: &Path) -> Vec<u8> {
        let bytes = std::fs::read(path).expect("read");
        bytes.chunks(512).map(|page| page[0]).collect()
    }

    /// The journal of a transaction that came no further.
    fn left(file: &File, path: &Path, old: u32, saved: &[u32]) -> io::Result<()> {
        let database = file.metadata()?;
        write_journal(
            file,
            path,
            &database,
            512,
            (old, saved),
            &Filled(Vec::new()),
            FULL,
        )
    }

    #[test]
    fn a_transaction_is_in_the_file_or_not() {
        for keep in [Keep::Delete, Keep::Persist, Keep::Truncate, Keep::Memory] {
            for sync in 0..=3 {
                let safety = Safety { keep, sync };
                let (path, file) = database("commit", &[1, 2, 3]);
                let new = Filled(vec![(2, 9), (4, 8)]);
                commit(&file, &path, 512, 4, &new, safety).expect("committed");
                assert_eq!(first_bytes(&path), [1, 9, 3, 8]);
                assert!(!is_hot(&path).expect("asked"));
                // Fewer pages.
                commit(&file, &path, 512, 2, &Filled(vec![(1, 7)]), safety).expect("committed");
                assert_eq!(first_bytes(&path), [7, 9]);
                // The second page cannot be had when the first is written.
                let broken = Filled(vec![(1, 5), (3, 0)]);
                assert!(commit(&file, &path, 512, 3, &broken, safety).is_err());
                assert_eq!(first_bytes(&path), [7, 9]);
                assert!(!is_hot(&path).expect("asked"));
                assert!(!journal_of(&path).exists(), "{keep:?} {sync}");
            }
        }
    }

    /// Without its name a journal does not come back after a power failure, and
    /// the file keeps half a transaction.
    #[test]
    fn the_name_of_a_journal_is_on_the_disk_before_the_file_is_written() {
        for (sync, names) in [(0, 0), (1, 1), (2, 1)] {
            let (path, file) = database("named", &[1, 2]);
            let safety = Safety {
                keep: Keep::Persist,
                sync,
            };
            // One that another process made without a sync.
            std::fs::write(journal_of(&path), [0; 512]).expect("a journal");
            let before = faults::NAMES.get();
            begin(&file, &path).expect("made");
            commit(&file, &path, 512, 2, &Filled(vec![(1, 9)]), safety).expect("committed");
            assert_eq!(faults::NAMES.get() - before, names);
        }
    }

    /// Only root can give a file away: there is nothing to see where somebody
    /// else runs the tests.
    #[test]
    fn what_root_makes_beside_a_database_is_its_owners() {
        let (path, file) = database("owner", &[1, 2]);
        // SAFETY: as in `give_to_owner()`.
        if unsafe { libc::geteuid() } == 0 {
            std::os::unix::fs::fchown(&file, Some(65534), Some(65534)).expect("given");
        }
        let owner = |name: PathBuf| {
            let there = std::fs::metadata(name).expect("there");
            (there.uid(), there.gid())
        };
        begin(&file, &path).expect("made");
        let log = crate::wal::SharedLog::open(&path).expect("open");
        for suffix in ["-journal", "-wal", "-shm"] {
            assert_eq!(
                owner(sibling(&path, suffix)),
                owner(path.clone()),
                "{suffix}"
            );
            std::fs::remove_file(sibling(&path, suffix)).expect("removed");
        }
        drop(log);
    }

    #[test]
    fn a_journal_that_was_left_is_rolled_back() {
        let (path, file) = database("hot", &[1, 2, 3, 4]);
        left(&file, &path, 4, &[1, 3, 4]).expect("a journal");
        assert!(is_hot(&path).expect("asked"));
        file.write_all_at(&[9; 512], 0).expect("written");
        file.set_len(1024).expect("cut");
        roll_back(&file, &path).expect("rolled back");
        assert_eq!(first_bytes(&path), [1, 2, 3, 4]);
        assert!(!is_hot(&path).expect("asked"));
        // A new database goes back to nothing.
        let (path, file) = database("hot-new", &[]);
        left(&file, &path, 0, &[]).expect("a journal");
        file.write_all_at(&[9; 512], 0).expect("written");
        roll_back(&file, &path).expect("rolled back");
        assert_eq!(first_bytes(&path), [] as [u8; 0]);
    }

    /// `SQLite` begins a new part of the journal each time its cache is full:
    /// a header, and the pages it had to put into the file.
    #[test]
    fn a_journal_of_several_parts_is_rolled_back_up_to_the_broken_one() {
        let (path, file) = database("parts", &[1, 2, 3, 4]);
        let mut parts = Vec::new();
        for (n, count) in [(1, 1), (2, 1), (3, u32::MAX)] {
            left(&file, &path, 4, &[n]).expect("a journal");
            let mut part = std::fs::read(journal_of(&path)).expect("read");
            part[8..12].copy_from_slice(&count.to_be_bytes());
            part.resize(part.len().next_multiple_of(SECTOR), 0);
            parts.push(part);
        }
        for (broken, left) in [(None, [1, 2, 3, 9]), (Some(1), [1, 9, 9, 9])] {
            let mut journal = parts.clone();
            if let Some(broken) = broken {
                journal[broken][SECTOR + 4 + 312] ^= 1;
            }
            std::fs::write(journal_of(&path), journal.concat()).expect("written");
            file.write_all_at(&[9; 2048], 0).expect("written");
            roll_back(&file, &path).expect("rolled back");
            assert_eq!(first_bytes(&path), left);
            assert!(!journal_of(&path).exists());
        }
    }

    #[test]
    fn a_journal_without_its_super_journal_is_finished() {
        let (path, file) = database("super", &[1]);
        left(&file, &path, 1, &[1]).expect("a journal");
        file.write_all_at(&[9; 512], 0).expect("written");
        let mut journal = std::fs::read(journal_of(&path)).expect("read");
        let name = b"/nowhere/x-mj";
        let sum = name.iter().map(|b| u32::from(*b)).sum::<u32>();
        journal.extend([0, 0x20, 0, 1]);
        journal.extend(name);
        journal.extend([0, 0, 0, 13]);
        journal.extend(sum.to_be_bytes());
        journal.extend(MAGIC);
        std::fs::write(journal_of(&path), &journal).expect("written");
        let there = File::open(journal_of(&path)).expect("open");
        let found = super_journal(&there, journal.len() as u64).expect("read");
        assert_eq!(found, Some("/nowhere/x-mj".into()));
        assert_eq!(super_journal(&there, 700).expect("read"), None);
        roll_back(&file, &path).expect("deleted");
        assert_eq!(first_bytes(&path), [9]);
        assert!(!journal_of(&path).exists());
    }
}
