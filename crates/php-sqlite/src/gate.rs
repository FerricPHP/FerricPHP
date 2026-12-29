// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! One process at a time opens or closes a database.
//!
//! The processes that have a database open agree on its log through a `.tshm`
//! file. An engine that opens the database puts that file in order: it reads
//! what is there, sees that nobody writes at the moment, and writes back what it
//! has read. What another process commits in between is lost: the next checkpoint
//! doesn't know of it. And the last process to close the database removes the
//! log and the file, which one that opens it just then goes on using.
//!
//! So a process holds a lock on a byte of the file while it does either. Others
//! that have the database open by then can still commit: an engine that finds a
//! checkpoint running leaves the file as it is, so whoever opens the database
//! beside others holds the lock of a checkpoint, too.

use crate::disk;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use turso_core::io::{File, SharedWalLockKind};
use turso_core::{OpenFlags, PlatformIO, IO as _};

/// The byte of the gate, next to that of `BEGIN EXCLUSIVE`.
const GATE: u64 = crate::ffi::EXCLUSIVE_LOCK_OFFSET + 1;
/// The engine's bytes: each process that has the database open shares the first.
const OPEN: u64 = 0;
const CHECKPOINT: u64 = 2;
/// The locks belong to the file as it was opened here, not to the process.
/// Where they belong to the process (macOS), there is no gate: closing this file
/// would give up the engine's locks on it.
const KIND: SharedWalLockKind = SharedWalLockKind::LinuxOfd;
/// Opening and closing take a millisecond; a checkpoint may take longer.
const PATIENCE: Duration = Duration::from_secs(5);

/// The gate of a database while this process is in it.
pub(crate) struct Gate {
    file: Arc<dyn File>,
    checkpoint: bool,
}

/// Another process has been in the gate for longer than [`PATIENCE`].
#[derive(Debug)]
pub(crate) struct Shut;

impl Gate {
    /// Waits for the gate of the database with the `.tshm` file `tshm`, which is
    /// made if `make` has the database. `None` where there is no such file, or it
    /// can't be locked.
    pub fn enter(tshm: &Path, make: Option<&Path>) -> Result<Option<Gate>, Shut> {
        if !cfg!(target_os = "linux") {
            return Ok(None);
        }
        let Ok(io) = PlatformIO::new() else {
            return Ok(None);
        };
        let name = tshm.to_string_lossy();
        let id = || std::fs::metadata(tshm).ok().map(|m| (m.dev(), m.ino()));
        let mut wait = Wait::new();
        loop {
            let before = id();
            if before.is_none() {
                let made = make.map(|db| disk::open_tshm(&io, &name, db).is_ok());
                if made != Some(true) && id().is_none() {
                    return Ok(None);
                }
                wait.once()?;
                continue;
            }
            let opened = match make {
                // Not one that somebody else has put there.
                Some(db) => disk::open_tshm(&io, &name, db),
                None => io.open_file(&name, OpenFlags::NoLock, false),
            };
            // Another process may have removed it just now, or made a new one.
            let same = id() == before;
            let file = match opened {
                Ok(file) if same => file,
                Err(_) if same => return Ok(None),
                _ => {
                    wait.once()?;
                    continue;
                }
            };
            while !match file.shared_wal_try_lock_byte(GATE, true, KIND) {
                Ok(done) => done,
                Err(_) => return Ok(None),
            } {
                wait.once()?;
            }
            let gate = Gate {
                file,
                checkpoint: false,
            };
            // The one that was in it before may have removed the file.
            if id() == before {
                return Ok(Some(gate));
            }
            wait.once()?;
        }
    }

    /// Keeps the engine that is about to open the database from putting the file
    /// in order, if others have the database open.
    pub fn beside_others(mut self) -> Self {
        if let Ok(true) = self.file.shared_wal_try_lock_byte(OPEN, true, KIND) {
            // Nobody else has it open, and nobody can open it now.
            let _ = self.file.shared_wal_unlock_byte(OPEN, KIND);
            return self;
        }
        let mut wait = Wait::new();
        while !self.checkpoint {
            let locked = self.file.shared_wal_try_lock_byte(CHECKPOINT, true, KIND);
            self.checkpoint = locked.is_ok_and(|done| done);
            if !self.checkpoint && wait.once().is_err() {
                // The engine will find the checkpoint that takes so long.
                break;
            }
        }
        self
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        if self.checkpoint {
            let _ = self.file.shared_wal_unlock_byte(CHECKPOINT, KIND);
        }
        let _ = self.file.shared_wal_unlock_byte(GATE, KIND);
    }
}

struct Wait {
    until: Instant,
    pause: Duration,
}

impl Wait {
    fn new() -> Self {
        Wait {
            until: Instant::now() + PATIENCE,
            pause: Duration::from_micros(50),
        }
    }

    fn once(&mut self) -> Result<(), Shut> {
        if Instant::now() >= self.until {
            return Err(Shut);
        }
        std::thread::sleep(self.pause);
        self.pause = (self.pause * 2).min(Duration::from_millis(5));
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tshm(name: &str) -> PathBuf {
        let name = format!("php_sqlite_gate_{name}_{}", std::process::id());
        std::env::temp_dir().join(name)
    }

    #[test]
    fn who_waits_for_the_gate_gets_the_file_that_is_there_then() {
        let tshm = tshm("waits");
        assert!(matches!(Gate::enter(&tshm, None), Ok(None)));
        let first = Gate::enter(&tshm, Some(&tshm.with_extension("db")))
            .expect("free")
            .expect("made");
        let (sender, receiver) = std::sync::mpsc::channel();
        let path = tshm.clone();
        let second = std::thread::spawn(move || {
            let gate = Gate::enter(&path, Some(&path.with_extension("db"))).expect("free in time");
            sender.send(()).expect("sent");
            gate.expect("made")
        });
        let early = receiver.recv_timeout(Duration::from_millis(60));
        assert!(early.is_err(), "two in the gate");
        std::fs::remove_file(&tshm).expect("removed");
        drop(first);
        let second = second.join().expect("entered");
        // The gate it is in is that of a new file.
        let io = PlatformIO::new().expect("io");
        let file = io
            .open_file(&tshm.to_string_lossy(), OpenFlags::NoLock, false)
            .expect("there");
        let lock = || {
            file.shared_wal_try_lock_byte(GATE, true, KIND)
                .expect("asked")
        };
        assert!(!lock());
        drop(second);
        assert!(lock());
        std::fs::remove_file(&tshm).expect("removed");
    }

    #[test]
    fn only_who_opens_beside_others_holds_the_lock_of_a_checkpoint() {
        let tshm = tshm("beside");
        let gate = Gate::enter(&tshm, Some(&tshm.with_extension("db")))
            .expect("free")
            .expect("made");
        let gate = gate.beside_others();
        assert!(!gate.checkpoint);
        let io = PlatformIO::new().expect("io");
        let other = io
            .open_file(&tshm.to_string_lossy(), OpenFlags::NoLock, false)
            .expect("there");
        let lock = |byte, alone| other.shared_wal_try_lock_byte(byte, alone, KIND);
        assert!(lock(OPEN, false).expect("asked"));
        let gate = gate.beside_others();
        assert!(gate.checkpoint);
        assert!(!lock(CHECKPOINT, true).expect("asked"));
        drop(gate);
        assert!(lock(CHECKPOINT, true).expect("asked"));
        std::fs::remove_file(&tshm).expect("removed");
    }
}
