// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
// Follows SQLite 3.45.1 src/os_unix.c (`seekAndRead()`, `unixSync()`), whose
// authors dedicated it to the public domain.
//! What the journal, the log and the database file have in common: how they
//! are read, written and synced. A test can let the calls fail
//! ([`faults`]).

use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::Path;

/// Fills `to` from `pos` on, as far as the file goes. The system may give less
/// than there is, and a signal may break the call off.
pub(crate) fn read_some(file: &File, pos: u64, to: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < to.len() {
        match read_at(file, &mut to[n..], pos + n as u64) {
            Ok(0) => break,
            Ok(more) => n += more,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Fills all of `to` from `pos` on.
pub(crate) fn read_all(file: &File, pos: u64, to: &mut [u8]) -> io::Result<()> {
    if read_some(file, pos, to)? < to.len() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

fn read_at(file: &File, to: &mut [u8], pos: u64) -> io::Result<usize> {
    #[cfg(test)]
    faults::CALLS.with(|n| n.set((n.get().0 + 1, n.get().1)));
    #[cfg(test)]
    let to = faults::reading(to)?;
    file.read_at(to, pos)
}

/// Writes all of `bytes` at `pos`.
pub(crate) fn write_at(file: &File, pos: u64, bytes: &[u8]) -> io::Result<()> {
    #[cfg(test)]
    faults::CALLS.with(|n| n.set((n.get().0, n.get().1 + 1)));
    #[cfg(test)]
    faults::writing()?;
    file.write_all_at(bytes, pos)
}

/// Syncs what `file` has.
pub(crate) fn sync_file(file: &File) -> io::Result<()> {
    #[cfg(test)]
    faults::SYNCS.with(|n| n.set(n.get() + 1));
    #[cfg(test)]
    faults::writing()?;
    file.sync_data()
}

/// Gives `file` the length `len`.
pub(crate) fn set_len(file: &File, len: u64) -> io::Result<()> {
    #[cfg(test)]
    faults::writing()?;
    file.set_len(len)
}

/// Deletes the file `name`.
pub(crate) fn remove(name: &Path) -> io::Result<()> {
    #[cfg(test)]
    faults::writing()?;
    std::fs::remove_file(name)
}

/// Syncs the directory of `path`, so that a power failure does not take the
/// name of a new file away, or bring a deleted one back. As in `unixSync()`,
/// not every system can.
pub(crate) fn sync_directory(path: &Path) {
    #[cfg(test)]
    faults::NAMES.with(|n| n.set(n.get() + 1));
    let dir = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let _ = File::open(dir).and_then(|d| d.sync_data());
}

/// Calls that fail, and counts of those that were made, for the tests of this
/// thread.
#[cfg(test)]
pub(crate) mod faults {
    use std::cell::Cell;
    use std::io;

    thread_local! {
        /// How many files, and directories, were synced.
        pub static SYNCS: Cell<u32> = const { Cell::new(0) };
        pub static NAMES: Cell<u32> = const { Cell::new(0) };
        /// How many reads and writes there were.
        pub static CALLS: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
        /// How many calls that change something go well, and how many fail after
        /// them.
        static WRITES: Cell<(u32, u32)> = const { Cell::new((u32::MAX, 0)) };
        /// Whether the reads are broken off, and which one this is.
        static READS: Cell<Option<u32>> = const { Cell::new(None) };
        /// How many words of an index are written before the process dies.
        /// and whether it has died.
        static STORES: Cell<Option<(u32, bool)>> = const { Cell::new(None) };
        /// How many reads go well before one fails.
        static BAD_READ: Cell<Option<u32>> = const { Cell::new(None) };
    }

    /// What `f` gives when the writes from the one numbered `first` on fail,
    /// `many` of them, and whether one did.
    pub fn with_writes<R>(first: u32, many: u32, f: impl FnOnce() -> R) -> (R, bool) {
        WRITES.set((first, many));
        let result = f();
        let (first_left, many_left) = WRITES.replace((u32::MAX, 0));
        (result, first_left == 0 && many_left < many)
    }

    /// What can happen to who writes a log and its index.
    #[derive(Debug, Clone, Copy)]
    pub enum Fault {
        /// From the write numbered so on, that many to a file fail.
        Writes(u32, u32),
        /// It is killed before it writes the word of the index numbered so: no
        /// later write of any kind is made.
        Killed(u32),
    }

    impl Fault {
        /// One of each kind at the place `n`.
        pub fn at(n: u32) -> [Fault; 3] {
            [Fault::Writes(n, 1), Fault::Writes(n, 99), Fault::Killed(n)]
        }

        /// Whether nothing can be put right after it.
        pub fn lasts(self) -> bool {
            !matches!(self, Fault::Writes(_, 1))
        }

        /// What `f` gives when this happens to it, and whether it did.
        pub fn on<R>(self, f: impl FnOnce() -> R) -> (R, bool) {
            match self {
                Fault::Writes(first, many) => with_writes(first, many, f),
                Fault::Killed(first) => {
                    STORES.set(Some((first, false)));
                    let result = f();
                    let left = STORES.take();
                    (result, left.is_some_and(|(_, hit)| hit))
                }
            }
        }
    }

    /// Whether a word of an index may be written.
    pub fn storing() -> io::Result<()> {
        match STORES.get() {
            None => Ok(()),
            Some((0, _)) => {
                STORES.set(Some((0, true)));
                Err(io::Error::other("killed"))
            }
            Some((left, hit)) => {
                STORES.set(Some((left - 1, hit)));
                Ok(())
            }
        }
    }

    /// What `f` gives when the read numbered `first` fails, and whether there
    /// was one.
    pub fn with_a_bad_read<R>(first: u32, f: impl FnOnce() -> R) -> (R, bool) {
        BAD_READ.set(Some(first));
        let result = f();
        (result, BAD_READ.take().is_none())
    }

    /// What `f` gives when every other read is interrupted by a signal, and the
    /// others give a few bytes.
    pub fn with_short_reads<R>(f: impl FnOnce() -> R) -> R {
        READS.set(Some(0));
        let result = f();
        READS.set(None);
        result
    }

    pub(super) fn writing() -> io::Result<()> {
        if STORES.get().is_some_and(|(_, dead)| dead) {
            return Err(io::Error::other("killed"));
        }
        match WRITES.get() {
            (0, 0) => Ok(()),
            (0, many) => {
                WRITES.set((0, many - 1));
                Err(io::Error::from_raw_os_error(libc::EIO))
            }
            (first, many) => {
                WRITES.set((first - 1, many));
                Ok(())
            }
        }
    }

    pub(super) fn reading(to: &mut [u8]) -> io::Result<&mut [u8]> {
        match BAD_READ.get() {
            Some(0) => {
                BAD_READ.set(None);
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
            left => BAD_READ.set(left.map(|n| n - 1)),
        }
        let Some(n) = READS.get() else {
            return Ok(to);
        };
        READS.set(Some(n.wrapping_add(1)));
        if n % 2 == 0 {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let some = to.len().min(7);
        Ok(&mut to[..some])
    }
}
