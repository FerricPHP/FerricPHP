// Derived from php-src TSRM/tsrm_virtual_cwd.c.
//   Copyright © The PHP Group and Contributors.
//   Authors: Andi Gutmans <andi@php.net>
//            Sascha Schumann <sascha@schumann.cx>
//            Pierre Joye <pierre@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Virtual working directory (`TSRM/tsrm_virtual_cwd.c`).
//!
//! Under `feature = "zts"`, each thread keeps its own working directory
//! (`CWDG(cwd)`) so `chdir()` in one thread does not affect any other
//! thread. Without `zts`, these helpers forward directly to the process
//! working directory (`std::env::current_dir` / `std::env::set_current_dir`).

use std::io;
use std::path::{Path, PathBuf};

#[cfg(feature = "zts")]
mod imp {
    use std::cell::{Cell, RefCell};
    use std::io;
    use std::path::{Path, PathBuf};

    thread_local! {
        static CWD: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
        /// The process's working directory is this thread's
        /// ([`use_process_cwd`]).
        static OWNS_PROCESS: Cell<bool> = const { Cell::new(false) };
    }

    pub fn use_process_cwd() {
        OWNS_PROCESS.with(|o| o.set(true));
        reset_thread_cwd();
    }

    pub fn current_dir() -> io::Result<PathBuf> {
        CWD.with(|c| {
            let mut c = c.borrow_mut();
            if let Some(ref p) = *c {
                return Ok(p.clone());
            }
            let p = std::env::current_dir()?;
            *c = Some(p.clone());
            Ok(p)
        })
    }

    pub fn set_current_dir(path: &Path) -> io::Result<()> {
        if OWNS_PROCESS.with(Cell::get) {
            std::env::set_current_dir(path)?;
            // Asked for when a relative path needs it.
            reset_thread_cwd();
            return Ok(());
        }
        let target = resolve(path);
        let canonical = std::fs::canonicalize(&target)?;
        let meta = std::fs::metadata(&canonical)?;
        if !meta.is_dir() {
            return Err(io::Error::from_raw_os_error(20)); // ENOTDIR
        }
        // Verify search permission (X_OK) on the directory without requiring
        // read permission (R_OK), matching POSIX chdir(2).
        let _ = std::fs::metadata(canonical.join("."))?;
        CWD.with(|c| *c.borrow_mut() = Some(canonical));
        Ok(())
    }

    pub fn resolve(path: &Path) -> PathBuf {
        if path.is_absolute() || path.as_os_str().is_empty() {
            return path.to_path_buf();
        }
        match current_dir() {
            Ok(mut cwd) => {
                cwd.push(path);
                cwd
            }
            Err(_) => path.to_path_buf(),
        }
    }

    pub fn resolve_bytes(path: &[u8]) -> Vec<u8> {
        if path.is_empty() || path[0] == b'/' {
            return path.to_vec();
        }
        let scheme = path
            .iter()
            .take_while(|&&c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
            .count();
        if scheme > 1 && path[scheme..].starts_with(b"://") {
            return path.to_vec();
        }
        match current_dir() {
            Ok(cwd) => {
                let mut out = cwd.into_os_string().into_encoded_bytes();
                if out.last() != Some(&b'/') {
                    out.push(b'/');
                }
                out.extend_from_slice(path);
                out
            }
            Err(_) => path.to_vec(),
        }
    }

    pub fn reset_thread_cwd() {
        CWD.with(|c| *c.borrow_mut() = None);
    }
}

#[cfg(not(feature = "zts"))]
mod imp {
    use std::io;
    use std::path::{Path, PathBuf};

    #[inline]
    pub fn current_dir() -> io::Result<PathBuf> {
        std::env::current_dir()
    }

    #[inline]
    pub fn set_current_dir(path: &Path) -> io::Result<()> {
        std::env::set_current_dir(path)
    }

    #[inline]
    pub fn resolve(path: &Path) -> PathBuf {
        path.to_path_buf()
    }

    #[inline]
    pub fn resolve_bytes(path: &[u8]) -> Vec<u8> {
        path.to_vec()
    }

    #[inline]
    pub fn reset_thread_cwd() {}

    #[inline]
    pub fn use_process_cwd() {}
}

/// Returns the current thread's working directory (`VCWD_GETCWD`).
///
/// # Errors
/// Returns an error if the process working directory cannot be read.
pub fn current_dir() -> io::Result<PathBuf> {
    imp::current_dir()
}

/// Changes the current thread's working directory (`VCWD_CHDIR`).
///
/// # Errors
/// Returns an error if `path` does not exist, is not a directory, or is not
/// searchable.
pub fn set_current_dir(path: &Path) -> io::Result<()> {
    imp::set_current_dir(path)
}

/// Resolves `path` against the current thread's virtual working directory
/// when `path` is relative (no-op without `zts`).
#[must_use]
pub fn resolve(path: &Path) -> PathBuf {
    imp::resolve(path)
}

/// Byte-slice variant of [`resolve`] (leaves stream wrapper URIs untouched).
#[must_use]
pub fn resolve_bytes(path: &[u8]) -> Vec<u8> {
    imp::resolve_bytes(path)
}

/// Clears this thread's cached virtual working directory so the next access
/// re-reads the process working directory.
pub fn reset_thread_cwd() {
    imp::reset_thread_cwd();
}

/// Makes the process's working directory this thread's own: changing it is
/// one `chdir()`, as in a build of C PHP without threads, where the virtual
/// one is resolved link by link. For a process with one PHP thread (a worker
/// of php-fpm or php-cgi).
pub fn use_process_cwd() {
    imp::use_process_cwd();
}

#[cfg(all(test, feature = "zts"))]
mod tests {
    use super::*;

    #[test]
    fn zts_chdir_is_isolated_per_thread() {
        let base = std::env::temp_dir().join(format!("php-vcwd-test-{}", std::process::id()));
        let d1 = base.join("a");
        let d2 = base.join("b");
        std::fs::create_dir_all(&d1).unwrap();
        std::fs::create_dir_all(&d2).unwrap();
        let d1 = std::fs::canonicalize(&d1).unwrap();
        let d2 = std::fs::canonicalize(&d2).unwrap();

        let (tx1, rx1) = std::sync::mpsc::channel();
        let (tx2, rx2) = std::sync::mpsc::channel();
        let d1c = d1.clone();
        let d2c = d2.clone();

        let t1 = std::thread::spawn(move || {
            set_current_dir(&d1c).unwrap();
            tx1.send(()).unwrap();
            rx2.recv().unwrap();
            assert_eq!(current_dir().unwrap(), d1c);
            assert_eq!(resolve(Path::new("x.php")), d1c.join("x.php"));
        });
        let t2 = std::thread::spawn(move || {
            rx1.recv().unwrap();
            set_current_dir(&d2c).unwrap();
            tx2.send(()).unwrap();
            assert_eq!(current_dir().unwrap(), d2c);
            assert_eq!(resolve(Path::new("x.php")), d2c.join("x.php"));
        });
        t1.join().unwrap();
        t2.join().unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }
}
