// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `inotify(7)` over `libc`: the file watcher behind the static cache
//! (`SERVER_PLAN.md`, `todo.md`).
//!
//! A [`Watcher`] watches directories, not files: one watch reports every
//! change to the files in it, by name. [`parse_events`] splits what `read`
//! returns into [`RawEvent`]s, and [`Watcher::translate`] turns one into the
//! [`Change`]s the cache must act on (a file, a whole directory when the
//! watched directory itself went away, or everything when the kernel's
//! queue overflowed and events were lost).
//!
//! The kernel's constants are written out (they are ABI, fixed) so their
//! types do not depend on the `libc` crate's choices.

use std::collections::HashMap;
use std::ffi::{CString, OsString};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const IN_MODIFY: u32 = 0x0000_0002;
const IN_ATTRIB: u32 = 0x0000_0004;
const IN_CLOSE_WRITE: u32 = 0x0000_0008;
const IN_MOVED_FROM: u32 = 0x0000_0040;
const IN_MOVED_TO: u32 = 0x0000_0080;
const IN_CREATE: u32 = 0x0000_0100;
const IN_DELETE: u32 = 0x0000_0200;
const IN_DELETE_SELF: u32 = 0x0000_0400;
const IN_MOVE_SELF: u32 = 0x0000_0800;
const IN_UNMOUNT: u32 = 0x0000_2000;
const IN_Q_OVERFLOW: u32 = 0x0000_4000;
const IN_IGNORED: u32 = 0x0000_8000;
const IN_ONLYDIR: u32 = 0x0100_0000;

/// What a watch reports: every way a file in the directory, or the
/// directory, can change.
const MASK: u32 = IN_MODIFY
    | IN_ATTRIB
    | IN_CLOSE_WRITE
    | IN_MOVED_FROM
    | IN_MOVED_TO
    | IN_CREATE
    | IN_DELETE
    | IN_DELETE_SELF
    | IN_MOVE_SELF
    | IN_ONLYDIR;

/// The size of `struct inotify_event` before its name.
const HEADER: usize = 16;

/// One `struct inotify_event`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEvent {
    /// The watch descriptor.
    pub wd: i32,
    /// The event mask.
    pub mask: u32,
    /// The name of the file in the watched directory, when the event is
    /// about one.
    pub name: Option<OsString>,
}

/// What the cache has to forget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// This file (or one that is now there, or no longer is).
    File(PathBuf),
    /// Every file in this directory: it was removed, moved or unmounted.
    Dir(PathBuf),
    /// Everything: events were lost.
    All,
}

fn word(b: &[u8]) -> [u8; 4] {
    [b[0], b[1], b[2], b[3]]
}

/// The events in a buffer `read` filled. A truncated last event is
/// dropped.
pub fn parse_events(buf: &[u8]) -> Vec<RawEvent> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(head) = buf.get(at..at + HEADER) {
        let wd = i32::from_ne_bytes(word(&head[0..4]));
        let mask = u32::from_ne_bytes(word(&head[4..8]));
        let len = u32::from_ne_bytes(word(&head[12..16])) as usize;
        let Some(name) = buf.get(at + HEADER..at + HEADER + len) else {
            break;
        };
        // The name is padded with NULs.
        let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
        out.push(RawEvent {
            wd,
            mask,
            name: (end > 0).then(|| OsString::from_vec(name[..end].to_vec())),
        });
        at += HEADER + len;
    }
    out
}

#[derive(Debug, Default)]
struct Dirs {
    by_path: HashMap<PathBuf, i32>,
    /// A directory reached by two paths (a symlink) has one descriptor.
    by_wd: HashMap<i32, Vec<PathBuf>>,
}

/// An inotify instance and the directories it watches.
#[derive(Debug)]
pub struct Watcher {
    fd: OwnedFd,
    dirs: Mutex<Dirs>,
}

impl Watcher {
    /// A new instance; `None` when the kernel refuses (no inotify, or the
    /// per-user limit of instances).
    pub fn new() -> Option<Watcher> {
        // SAFETY: a plain system call with constant flags.
        let fd = unsafe { libc::inotify_init1(libc::O_NONBLOCK | libc::O_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        Some(Watcher {
            // SAFETY: `fd` is a fresh descriptor nothing else owns.
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
            dirs: Mutex::default(),
        })
    }

    /// Watches `dir` (once): `true` when changes in it will be reported;
    /// `false` when the watch could not be made (not a directory, no
    /// permission, the per-user limit of watches).
    pub fn watch(&self, dir: &Path) -> bool {
        let Ok(mut dirs) = self.dirs.lock() else {
            return false;
        };
        if dirs.by_path.contains_key(dir) {
            return true;
        }
        let Ok(path) = CString::new(dir.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: an open inotify descriptor and a NUL-terminated path.
        let wd = unsafe { libc::inotify_add_watch(self.fd.as_raw_fd(), path.as_ptr(), MASK) };
        if wd < 0 {
            return false;
        }
        dirs.by_path.insert(dir.to_path_buf(), wd);
        let paths = dirs.by_wd.entry(wd).or_default();
        if !paths.iter().any(|p| p == dir) {
            paths.push(dir.to_path_buf());
        }
        true
    }

    /// Waits up to `timeout_ms` for events, and reads what is there into
    /// `buf` (which should hold a few events: 64 KiB is plenty).
    pub fn wait_events(&self, buf: &mut [u8], timeout_ms: i32) -> Vec<RawEvent> {
        let mut pfd = libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid `pollfd`.
        let ready = unsafe { libc::poll(&raw mut pfd, 1, timeout_ms) };
        if ready <= 0 {
            return Vec::new();
        }
        // SAFETY: an open descriptor and a writable buffer of `buf.len()`.
        let n = unsafe { libc::read(self.fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        usize::try_from(n).map_or_else(|_| Vec::new(), |n| parse_events(&buf[..n]))
    }

    /// What `event` means for the cache. A directory that went away is
    /// forgotten (a later [`watch`](Self::watch) makes a new watch).
    pub fn translate(&self, event: &RawEvent) -> Vec<Change> {
        if event.mask & IN_Q_OVERFLOW != 0 {
            return vec![Change::All];
        }
        let Ok(mut dirs) = self.dirs.lock() else {
            return vec![Change::All];
        };
        let Some(paths) = dirs.by_wd.get(&event.wd).cloned() else {
            return Vec::new();
        };
        if event.mask & (IN_IGNORED | IN_DELETE_SELF | IN_MOVE_SELF | IN_UNMOUNT) != 0 {
            dirs.by_wd.remove(&event.wd);
            for p in &paths {
                dirs.by_path.remove(p);
            }
            if event.mask & IN_IGNORED == 0 {
                // SAFETY: an open inotify descriptor; the kernel validates
                // the watch descriptor.
                unsafe { libc::inotify_rm_watch(self.fd.as_raw_fd(), event.wd) };
            }
            return paths.into_iter().map(Change::Dir).collect();
        }
        match &event.name {
            Some(name) => paths
                .iter()
                .map(|dir| Change::File(dir.join(name)))
                .collect(),
            None => paths.into_iter().map(Change::Dir).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(wd: i32, mask: u32, name: &str) -> Vec<u8> {
        // The kernel pads the name with NULs to a multiple of 16 bytes.
        let mut padded = name.as_bytes().to_vec();
        padded.push(0);
        while padded.len() % 16 != 0 {
            padded.push(0);
        }
        let mut out = Vec::new();
        out.extend_from_slice(&wd.to_ne_bytes());
        out.extend_from_slice(&mask.to_ne_bytes());
        out.extend_from_slice(&0u32.to_ne_bytes());
        let len = if name.is_empty() { 0 } else { padded.len() };
        out.extend_from_slice(&u32::try_from(len).unwrap().to_ne_bytes());
        if !name.is_empty() {
            out.extend_from_slice(&padded);
        }
        out
    }

    #[test]
    fn events_are_split_and_named() {
        let mut buf = event(1, IN_MODIFY, "a.css");
        buf.extend(event(2, IN_DELETE_SELF, ""));
        buf.extend(event(1, IN_MOVED_TO, "b.js"));
        let events = parse_events(&buf);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].wd, 1);
        assert_eq!(events[0].mask, IN_MODIFY);
        assert_eq!(events[0].name.as_deref(), Some("a.css".as_ref()));
        assert_eq!(events[1].name, None);
        assert_eq!(events[2].name.as_deref(), Some("b.js".as_ref()));
        // A cut-off event is dropped, not misread.
        assert_eq!(parse_events(&buf[..buf.len() - 3]).len(), 2);
        assert_eq!(parse_events(&[1, 2, 3]), Vec::<RawEvent>::new());
    }

    #[test]
    fn a_real_directory_reports_its_files() {
        let dir = std::env::temp_dir().join(format!("php-server-inotify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let w = Watcher::new().expect("inotify");
        assert!(w.watch(&dir));
        assert!(
            w.watch(&dir),
            "a second watch of the same directory is free"
        );
        assert!(!w.watch(&dir.join("no-such-dir")));
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        let mut buf = vec![0u8; 4096];
        let mut changes = Vec::new();
        for _ in 0..5 {
            for ev in w.wait_events(&mut buf, 500) {
                changes.extend(w.translate(&ev));
            }
            if changes.contains(&Change::File(dir.join("a.txt"))) {
                break;
            }
        }
        assert!(changes.contains(&Change::File(dir.join("a.txt"))));
        // The directory going away is a change of the whole directory.
        std::fs::remove_dir_all(&dir).unwrap();
        let mut gone = false;
        for _ in 0..5 {
            for ev in w.wait_events(&mut buf, 500) {
                gone |= w.translate(&ev).contains(&Change::Dir(dir.clone()));
            }
            if gone {
                break;
            }
        }
        assert!(gone);
    }

    #[test]
    fn an_overflow_forgets_everything() {
        let w = Watcher::new().expect("inotify");
        let ev = RawEvent {
            wd: -1,
            mask: IN_Q_OVERFLOW,
            name: None,
        };
        assert_eq!(w.translate(&ev), vec![Change::All]);
    }
}
