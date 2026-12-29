// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
// Follows SQLite 3.45.1 src/os_unix.c (`unixShmMap()`), whose authors dedicated
// it to the public domain.
//! The index of a write-ahead log, the `-shm` file, in the memory of this
//! process, where every program that has the database open has it.
//!
//! In WebAssembly (Emscripten) a file cannot be in memory, but no other process
//! uses it either: there each number is read from the file and written to it.

use crate::files::{read_all, write_at};
use crate::locks;
use std::fs::File;
use std::io;
use std::ops::Range;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU32, Ordering};

/// The file grows by so many bytes at once (`WALINDEX_PGSZ`).
pub(crate) const BLOCK: usize = 32768;

/// Whether the system can have a file in memory (`MAP_SHARED`).
const MAPS: bool = !cfg!(target_arch = "wasm32");

pub(crate) struct Index {
    pub file: File,
    writable: bool,
    /// See [`MAPS`]. Without, `map` is null and `len` says how much of the file
    /// is used.
    maps: bool,
    /// The first `len` bytes of the file, if there are any, in the memory of
    /// this `process`.
    map: *mut libc::c_void,
    len: usize,
    process: u32,
}

// SAFETY: the mapping is this value's alone and is as good in one thread as in
// another; what is in it is only read and written as atomic numbers.
unsafe impl Send for Index {}

impl Index {
    pub fn new(file: File, writable: bool) -> Self {
        Index {
            file,
            writable,
            maps: MAPS,
            map: std::ptr::null_mut(),
            len: 0,
            process: locks::process(),
        }
    }

    /// Takes the first `blocks` blocks of the file into memory. When the file is
    /// shorter, it grows (`more`), or the answer is false. Only for who has the
    /// lock of those that use the index: without it somebody may cut the file
    /// off, and whoever reads there then is killed.
    pub fn reach(&mut self, blocks: u32, more: bool) -> io::Result<bool> {
        let len = blocks as usize * BLOCK;
        if len <= self.len {
            return Ok(true);
        }
        let there = self.file.metadata()?.len();
        if there < len as u64 {
            if !more || !self.writable {
                return Ok(false);
            }
            // Each page is written to, or there might be no room for it when a
            // transaction is already in the log.
            for end in (4096..=len as u64).step_by(4096).filter(|e| *e > there) {
                write_at(&self.file, end - 1, &[0])?;
            }
        }
        if !self.maps {
            self.len = len;
            return Ok(true);
        }
        let read = libc::PROT_READ;
        let allowed = if self.writable {
            read | libc::PROT_WRITE
        } else {
            read
        };
        let (null, file) = (std::ptr::null_mut(), self.file.as_raw_fd());
        // SAFETY: a new mapping at a place the kernel chooses, of an open file
        // that has `len` bytes.
        let map = unsafe { libc::mmap(null, len, allowed, libc::MAP_SHARED, file, 0) };
        if map == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        // Memory keeps a file open as a descriptor does, and an open file its
        // locks: a child made by `fork()` must not have it (`locks::Own`).
        #[cfg(target_os = "linux")]
        // SAFETY: the mapping just made.
        if unsafe { libc::madvise(map, len, libc::MADV_DONTFORK) } != 0 {
            let e = io::Error::last_os_error();
            // SAFETY: as above, and nobody has borrowed from it.
            unsafe { libc::munmap(map, len) };
            return Err(e);
        }
        self.give_up();
        (self.map, self.len) = (map, len);
        Ok(true)
    }

    fn give_up(&mut self) {
        if self.maps && self.is_there() {
            // SAFETY: made in `reach()` with this length by this process; who
            // borrowed from it borrowed `self`, which nobody does now.
            unsafe { libc::munmap(self.map, self.len) };
        }
        self.len = 0;
    }

    /// Whether there is a mapping, and this is not a child of the process that
    /// has it: there, something else may be at that place.
    fn is_there(&self) -> bool {
        self.len > 0 && self.process == locks::process()
    }

    /// The words that are in memory.
    fn words(&self) -> &[AtomicU32] {
        if !self.maps || !self.is_there() {
            return &[];
        }
        // SAFETY: `len` bytes are mapped until `give_up()`, which nobody can call
        // while this is borrowed, from the start of a page. They stay in the
        // file for as long as this process holds the lock `reach()` asks for.
        // Other processes write there at any time, which atomic numbers allow.
        unsafe { std::slice::from_raw_parts(self.map.cast(), self.len / 4) }
    }

    /// The word the byte `at` is in.
    pub fn word(&self, at: usize) -> io::Result<u32> {
        if !self.maps && at < self.len {
            let mut word = [0; 4];
            read_all(&self.file, (at / 4 * 4) as u64, &mut word)?;
            return Ok(u32::from_ne_bytes(word));
        }
        match self.words().get(at / 4) {
            Some(word) => Ok(word.load(Ordering::Relaxed)),
            None => Err(io::ErrorKind::UnexpectedEof.into()),
        }
    }

    /// The `N` words from the byte `at` on, in this order.
    pub fn read<const N: usize>(&self, at: usize) -> io::Result<[u32; N]> {
        let mut to = [0; N];
        if self.maps {
            let words = self.words().get(at / 4..at / 4 + N);
            for (to, word) in to
                .iter_mut()
                .zip(words.ok_or(io::ErrorKind::UnexpectedEof)?)
            {
                *to = word.load(Ordering::Relaxed);
            }
        } else {
            for (to, at) in to.iter_mut().zip((at..).step_by(4)) {
                *to = self.word(at)?;
            }
        }
        Ok(to)
    }

    /// Writes the words `new` from the byte `at` on, in this order.
    pub fn write<const N: usize>(&self, at: usize, new: &[u32; N]) -> io::Result<()> {
        if !self.maps {
            let mut words = (at..).step_by(4).zip(new);
            return words.try_for_each(|(at, new)| self.set_word(at, *new));
        }
        if !self.writable {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let words = self.words().get(at / 4..at / 4 + N);
        for (word, new) in words.ok_or(io::ErrorKind::UnexpectedEof)?.iter().zip(new) {
            #[cfg(test)]
            crate::files::faults::storing()?;
            word.store(*new, Ordering::Relaxed);
        }
        Ok(())
    }

    pub fn set_word(&self, at: usize, new: u32) -> io::Result<()> {
        self.set_words(at..at + 4, new)
    }

    /// Writes zeros over the bytes `at`, which are whole words.
    pub fn clear(&self, at: Range<usize>) -> io::Result<()> {
        self.set_words(at, 0)
    }

    fn set_words(&self, at: Range<usize>, new: u32) -> io::Result<()> {
        if !self.writable {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(test)]
        crate::files::faults::storing()?;
        if !self.maps && at.end / 4 * 4 <= self.len {
            let bytes = new.to_ne_bytes().repeat(at.len() / 4);
            return write_at(&self.file, (at.start / 4 * 4) as u64, &bytes);
        }
        let words = self.words().get(at.start / 4..at.end / 4);
        for word in words.ok_or(io::ErrorKind::UnexpectedEof)? {
            word.store(new, Ordering::Relaxed);
        }
        Ok(())
    }

    /// The number of two bytes at the byte `at`.
    pub fn half(&self, at: usize) -> io::Result<u16> {
        self.word(at).map(|word| half_of(word, at))
    }

    /// The first of the `count` numbers of two bytes at the byte `start` that is
    /// 0: from the one `from` on, and after the last one from the first. None if
    /// `most` of them are something else.
    pub fn free(
        &self,
        start: usize,
        count: usize,
        from: usize,
        most: usize,
    ) -> io::Result<Option<usize>> {
        let words = self.words();
        let (mut slot, mut left) = (from, most.min(count));
        while left > 0 {
            let at = start + 2 * slot;
            // Many are looked at when the log has the same page many times: two
            // at once, as long as both are something else.
            if at.is_multiple_of(4) {
                let pairs = left.min(count - slot) / 2;
                let words = words.get(at / 4..at / 4 + pairs).unwrap_or_default();
                let taken = |word: &AtomicU32| {
                    let word = word.load(Ordering::Relaxed);
                    word & 0xffff != 0 && word >> 16 != 0
                };
                let passed = 2 * words.iter().take_while(|word| taken(word)).count();
                if passed > 0 {
                    slot = if slot + passed == count {
                        0
                    } else {
                        slot + passed
                    };
                    left -= passed;
                    continue;
                }
            }
            if self.half(at)? == 0 {
                return Ok(Some(slot));
            }
            slot = if slot + 1 == count { 0 } else { slot + 1 };
            left -= 1;
        }
        Ok(None)
    }

    /// Only one process at a time writes to the index, so nobody changes the
    /// other half of the word meanwhile.
    pub fn set_half(&self, at: usize, new: u16) -> io::Result<()> {
        let mut word = self.word(at)?.to_ne_bytes();
        word[at % 4..at % 4 + 2].copy_from_slice(&new.to_ne_bytes());
        self.set_word(at, u32::from_ne_bytes(word))
    }
}

/// The number of two bytes at the byte `at` in the `word` that is there.
fn half_of(word: u32, at: usize) -> u16 {
    let word = word.to_ne_bytes();
    u16::from_ne_bytes(if at.is_multiple_of(4) {
        [word[0], word[1]]
    } else {
        [word[2], word[3]]
    })
}

impl Drop for Index {
    fn drop(&mut self) {
        self.give_up();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_is_the_same_in_memory_and_in_its_file() {
        let path = std::env::temp_dir().join(format!("php-sqlite-index-{}", locks::process()));
        let open = || {
            let mut options = File::options();
            let file = options.read(true).write(true).create(true).open(&path);
            Index::new(file.expect("open"), true)
        };
        let (mut mapped, mut plain) = (open(), open());
        plain.maps = false;
        assert!(!plain.reach(1, false).expect("too short"));
        assert!(plain.word(0).is_err() && plain.set_word(0, 1).is_err());
        assert!(plain.reach(2, true).expect("grows"));
        assert!(mapped.reach(2, false).expect("is there"));
        let last = 2 * BLOCK - 4;
        for (at, new) in [(0, 7), (BLOCK, u32::MAX), (last, 0x0102_0304)] {
            plain.set_word(at, new).expect("written");
            assert_eq!(mapped.word(at).expect("read"), new);
            mapped.set_word(at, !new).expect("written");
            assert_eq!(plain.word(at).expect("read"), !new);
        }
        mapped.set_word(8, 0).expect("written");
        plain.set_half(10, 515).expect("written");
        let halves = [8, 10].map(|at| {
            (
                mapped.half(at).expect("read"),
                plain.half(at).expect("read"),
            )
        });
        assert_eq!(halves, [(0, 0), (515, 515)]);
        plain.clear(4..BLOCK + 4).expect("cleared");
        assert_eq!([8, BLOCK].map(|at| mapped.word(at).expect("read")), [0, 0]);
        assert_eq!(mapped.word(0).expect("read"), !7);
        for slot in [0, 5, 6, 7] {
            plain.set_half(BLOCK + 2 * slot, 1).expect("written");
        }
        for index in [&mapped, &plain] {
            let free = |from, most| index.free(BLOCK, 8, from, most).expect("read");
            assert_eq!(
                [free(5, 8), free(5, 5), free(5, 4)],
                [Some(1), Some(1), None]
            );
            assert_eq!(
                [free(1, 1), free(4, 8), free(7, 0)],
                [Some(1), Some(4), None]
            );
            assert!(index.free(2 * BLOCK, 8, 0, 8).is_err());
        }
        for (index, other, start) in [(&mapped, &plain, 40), (&plain, &mapped, 80)] {
            let mut next = u32::MAX;
            let new = std::array::from_fn(|_| {
                next -= 1;
                next
            });
            index.write::<12>(start, &new).expect("written");
            assert_eq!(other.read::<12>(start).expect("read"), new);
            assert_eq!(index.read::<12>(start).expect("read"), new);
            assert_eq!(other.word(start + 48).expect("read"), 0);
            assert!(index.read::<2>(last).is_err() && index.write(last, &[1, 2]).is_err());
        }
        assert!(plain.word(last + 4).is_err() && plain.clear(last..last + 8).is_err());
        drop((mapped, plain));
        std::fs::remove_file(&path).expect("removed");
    }

    #[test]
    fn a_free_slot_is_found_as_one_by_one() {
        const COUNT: usize = 16;
        let path = std::env::temp_dir().join(format!("php-sqlite-free-{}", locks::process()));
        let mut options = File::options();
        let file = options.read(true).write(true).create(true).open(&path);
        let mut index = Index::new(file.expect("open"), true);
        assert!(index.reach(1, true).expect("grows"));
        for full in (0..1_u32 << COUNT).step_by(7) {
            for slot in 0..COUNT {
                // Also a number whose lower or upper byte is 0.
                let entry = [1, 256, 4096, u16::MAX][slot % 4] * u16::from(full >> slot & 1 == 1);
                index
                    .set_half(BLOCK / 2 + 2 * slot, entry)
                    .expect("written");
            }
            for from in 0..COUNT {
                let most = (full as usize + from) % (COUNT + 3);
                let mut slots = (from..COUNT).chain(0..from).take(most);
                let one = slots.find(|slot| full >> slot & 1 == 0);
                let free = index.free(BLOCK / 2, COUNT, from, most).expect("read");
                assert_eq!(free, one, "{full:b} {from} {most}");
            }
        }
        drop(index);
        std::fs::remove_file(&path).expect("removed");
    }
}
