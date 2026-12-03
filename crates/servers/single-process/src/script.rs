// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The source of the PHP scripts the PHP threads run, kept between
//! requests.
//!
//! A request used to read its script, check it was a file (a second
//! `stat`), and hand the bytes on. With opcache on, the bytes only matter
//! when the script is not compiled yet, so the read is mostly waste: a
//! request now makes one `stat` and takes the source from here when the
//! file is the one it saw before. "The same file" is its device, inode,
//! size, and modification and status-change times, to the nanosecond: a
//! write changes the times, a rename or an editor's save-by-replacing
//! changes the inode, and `touch -d` (which back-dates the modification
//! time) still moves the status-change time.
//!
//! A file touched in the last [`RACY_SECS`] seconds is never kept, as git
//! treats an index entry newer than the index as "racy": the kernel's file
//! times tick in milliseconds, so a second write within the same tick of
//! one the cache saw, of the same size, would carry the same stamp.

use std::collections::HashMap;
use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// A file touched less than this many seconds ago is read each time, not
/// kept.
const RACY_SECS: i64 = 2;

/// The largest script kept.
const MAX_SCRIPT: u64 = 4 << 20;

/// The most source bytes kept in all; past it the cache starts over.
const BUDGET: u64 = 64 << 20;

/// What identifies a version of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    dev: u64,
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

impl Stamp {
    /// The stamp of a regular file; `None` for anything else.
    fn of(meta: &Metadata) -> Option<Stamp> {
        meta.is_file().then(|| Stamp {
            dev: meta.dev(),
            ino: meta.ino(),
            size: meta.size(),
            mtime: (meta.mtime(), meta.mtime_nsec()),
            ctime: (meta.ctime(), meta.ctime_nsec()),
        })
    }

    /// Whether a write could still be in the same clock tick as the stamp
    /// at Unix time `now`.
    fn racy(&self, now: i64) -> bool {
        now - self.mtime.0.max(self.ctime.0) < RACY_SECS
    }
}

#[derive(Debug)]
struct Kept {
    stamp: Stamp,
    source: Arc<[u8]>,
}

#[derive(Debug, Default)]
struct Files {
    map: HashMap<PathBuf, Kept>,
    /// The source bytes the map holds.
    used: u64,
}

/// The scripts' sources, shared by the PHP threads.
#[derive(Debug, Default)]
pub struct ScriptCache {
    files: RwLock<Files>,
}

impl ScriptCache {
    /// The contents of the script at `path`. `None` when it is no regular
    /// file or cannot be read, or is larger than the cache keeps: the
    /// request then reads it itself, and makes its own report of what is
    /// wrong.
    pub fn get(&self, path: &Path) -> Option<Arc<[u8]>> {
        let stamp = Stamp::of(&std::fs::metadata(path).ok()?)?;
        if let Ok(files) = self.files.read() {
            if let Some(kept) = files.map.get(path).filter(|k| k.stamp == stamp) {
                return Some(kept.source.clone());
            }
        }
        if stamp.size > MAX_SCRIPT {
            return None;
        }
        let source: Arc<[u8]> = Arc::from(std::fs::read(path).ok()?);
        if !stamp.racy(php_cli_server::status::now()) {
            self.keep(path, stamp, &source);
        }
        Some(source)
    }

    fn keep(&self, path: &Path, stamp: Stamp, source: &Arc<[u8]>) {
        let Ok(mut files) = self.files.write() else {
            return;
        };
        let size = source.len() as u64;
        if let Some(old) = files.map.remove(path) {
            files.used -= old.source.len() as u64;
        }
        if files.used + size > BUDGET {
            files.map.clear();
            files.used = 0;
        }
        files.used += size;
        files.map.insert(
            path.to_path_buf(),
            Kept {
                stamp,
                source: source.clone(),
            },
        );
    }

    /// The source bytes held.
    #[cfg(test)]
    fn used(&self) -> u64 {
        self.files.read().map_or(0, |f| f.used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("php-server-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Sets the modification time of `path` to `secs` ago.
    fn age(path: &Path, secs: u64) {
        let t = SystemTime::now() - Duration::from_secs(secs);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn a_stamp_is_racy_until_the_file_is_a_while_old() {
        let stamp = |m: i64, c: i64| Stamp {
            dev: 1,
            ino: 2,
            size: 3,
            mtime: (m, 0),
            ctime: (c, 0),
        };
        assert!(stamp(100, 100).racy(100));
        assert!(stamp(100, 100).racy(101));
        assert!(!stamp(100, 100).racy(102));
        // The newer of the two times counts.
        assert!(stamp(50, 100).racy(101));
        assert!(!stamp(100, 50).racy(102));
    }

    #[test]
    fn an_old_file_is_kept_and_a_changed_one_read_again() {
        let d = dir("script");
        let path = d.join("a.php");
        std::fs::write(&path, "<?php echo 1;").unwrap();
        // The status-change time is now, so the file counts as just
        // written: read each time, not kept.
        let cache = ScriptCache::default();
        assert_eq!(&cache.get(&path).unwrap()[..], b"<?php echo 1;");
        assert_eq!(cache.used(), 0);

        // Keeping needs a status-change time older than the racy window:
        // the stamp is taken as given here.
        let stamp = Stamp::of(&std::fs::metadata(&path).unwrap()).unwrap();
        let source: Arc<[u8]> = Arc::from(&b"stale"[..]);
        cache.keep(&path, stamp, &source);
        assert_eq!(cache.used(), 5);
        // The same file: its kept source, not a read.
        assert_eq!(&cache.get(&path).unwrap()[..], b"stale");

        // Written again (any change to the stamp): read afresh.
        std::fs::write(&path, "<?php echo 22;").unwrap();
        age(&path, 10);
        assert_eq!(&cache.get(&path).unwrap()[..], b"<?php echo 22;");

        assert!(cache.get(Path::new("/no/such/file.php")).is_none());
        assert!(cache.get(&d).is_none(), "a directory is no script");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_replaced_file_is_not_the_kept_one() {
        let d = dir("script-replace");
        let (a, b) = (d.join("a.php"), d.join("b.php"));
        std::fs::write(&a, "<?php 1;").unwrap();
        std::fs::write(&b, "<?php 2;").unwrap();
        let cache = ScriptCache::default();
        let stamp = Stamp::of(&std::fs::metadata(&a).unwrap()).unwrap();
        cache.keep(&a, stamp, &Arc::from(&b"old"[..]));
        // Same size, as the editor's save-by-rename leaves it: only the
        // inode tells.
        std::fs::rename(&b, &a).unwrap();
        assert_eq!(&cache.get(&a).unwrap()[..], b"<?php 2;");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_budget_starts_the_cache_over() {
        let d = dir("script-budget");
        let path = d.join("a.php");
        std::fs::write(&path, "x").unwrap();
        let cache = ScriptCache::default();
        let stamp = Stamp::of(&std::fs::metadata(&path).unwrap()).unwrap();
        cache.files.write().unwrap().used = BUDGET;
        cache.keep(&path, stamp, &Arc::from(&b"x"[..]));
        assert_eq!(cache.used(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
