// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Static files, served by the network threads and never queued for PHP.
//!
//! A file is sent from memory when it fits: files up to a per-file limit
//! are kept, keyed by path, within a total budget that drops the least
//! recently used file first. A response from memory is one write of
//! memory to the socket (one copy into the kernel), with no read per
//! request. Each request checks
//! the file's size and modification time with one `stat`, made on the
//! network thread (a `stat` of a cached path costs less than handing it to
//! another thread); the plan's file watcher, which makes it unnecessary,
//! comes later (`todo.md`). A file over the limits streams from disk in
//! large chunks.
//!
//! On HTTP/1.x, a file of `SENDFILE_MIN` bytes or more is not copied at
//! all: it goes to the socket with `sendfile` (`crate::sendfile`), from
//! the kernel's page cache. Smaller files stay one write from memory, which
//! costs less than a second system call.

use bytes::Bytes;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

/// A file as the cache holds it.
#[derive(Debug)]
pub struct Entry {
    /// The content.
    pub bytes: Bytes,
    /// `Content-Type`.
    pub mime: &'static str,
    /// `ETag`: the size and modification time, as nginx makes it.
    pub etag: String,
    size: u64,
    modified: SystemTime,
    /// The cache's clock when the file was last served.
    last_used: AtomicU64,
}

/// A file too large to keep, opened for streaming.
#[derive(Debug)]
pub struct DiskFile {
    /// The open file.
    pub file: File,
    /// Its size at the `stat`: the response's `Content-Length`.
    pub size: u64,
    /// `Content-Type`.
    pub mime: &'static str,
    /// `ETag`.
    pub etag: String,
    /// Its modification time at the `stat`.
    pub modified: SystemTime,
}

/// How a file is served.
#[derive(Debug)]
pub enum Served {
    /// From memory.
    Memory(Arc<Entry>),
    /// From disk.
    Disk(DiskFile),
}

impl Served {
    /// `Content-Type`.
    pub fn mime(&self) -> &'static str {
        match self {
            Served::Memory(e) => e.mime,
            Served::Disk(d) => d.mime,
        }
    }

    /// `ETag`.
    pub fn etag(&self) -> &str {
        match self {
            Served::Memory(e) => &e.etag,
            Served::Disk(d) => &d.etag,
        }
    }

    /// The file's size.
    pub fn size(&self) -> u64 {
        match self {
            Served::Memory(e) => e.size,
            Served::Disk(d) => d.size,
        }
    }

    /// The modification time, in Unix seconds (`Last-Modified`'s).
    pub fn modified_secs(&self) -> i64 {
        let t = match self {
            Served::Memory(e) => e.modified,
            Served::Disk(d) => d.modified,
        };
        t.duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }
}

#[derive(Debug, Default)]
struct Files {
    map: HashMap<PathBuf, Arc<Entry>>,
    /// The bytes the map holds.
    used: u64,
}

/// The cache.
#[derive(Debug, Default)]
pub struct StaticCache {
    files: RwLock<Files>,
    /// The largest file kept.
    max_file: u64,
    /// The most bytes kept in all.
    budget: u64,
    clock: AtomicU64,
}

/// The smallest file sent with `sendfile` where the protocol allows it.
pub const SENDFILE_MIN: u64 = 64 << 10;

/// The `Content-Type` of `path`, from `php -S`'s table of extensions.
pub fn mime_of(path: &Path) -> &'static str {
    path.extension()
        .and_then(|e| php_cli_server::mime::lookup(e.as_encoded_bytes()))
        .unwrap_or("application/octet-stream")
}

/// nginx's `ETag`: `"<mtime in hex>-<size in hex>"`.
fn etag(size: u64, modified: SystemTime) -> String {
    let secs = modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    format!("\"{secs:x}-{size:x}\"")
}

impl StaticCache {
    /// A cache keeping files of up to `max_file` bytes, `budget` bytes in
    /// all.
    pub fn new(max_file: u64, budget: u64) -> Self {
        StaticCache {
            files: RwLock::default(),
            max_file,
            budget,
            clock: AtomicU64::new(0),
        }
    }

    /// The bytes held.
    pub fn used(&self) -> u64 {
        self.files.read().map_or(0, |f| f.used)
    }

    /// The file at `path`: from memory while it is unchanged, read into
    /// memory when it fits, otherwise opened for streaming; opened, too,
    /// when it can go with `sendfile` (`zero_copy`) and is large enough.
    /// `None` when it is no regular file or cannot be read.
    pub async fn get(&self, path: &Path, zero_copy: bool) -> Option<Served> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let (size, modified) = (meta.len(), meta.modified().ok()?);
        if let Some(e) = self.files.read().ok()?.map.get(path) {
            if e.size == size && e.modified == modified {
                e.last_used.store(
                    self.clock.fetch_add(1, Ordering::Relaxed),
                    Ordering::Relaxed,
                );
                return Some(Served::Memory(e.clone()));
            }
        }
        if size > self.max_file || size > self.budget || (zero_copy && size >= SENDFILE_MIN) {
            return Some(Served::Disk(DiskFile {
                file: File::open(path).ok()?,
                size,
                mime: mime_of(path),
                etag: etag(size, modified),
                modified,
            }));
        }
        // A first request (or a changed file): read it off this thread.
        let bytes = Bytes::from(tokio::fs::read(path).await.ok()?);
        // What was read is what is kept: a file changed between the `stat`
        // and the read has a newer time than `modified`, so the next
        // request reads it again.
        let entry = Arc::new(Entry {
            mime: mime_of(path),
            etag: etag(size, modified),
            size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            modified,
            last_used: AtomicU64::new(self.clock.fetch_add(1, Ordering::Relaxed)),
            bytes,
        });
        if entry.size <= self.max_file {
            if let Ok(mut files) = self.files.write() {
                self.insert(&mut files, path, entry.clone());
            }
        }
        Some(Served::Memory(entry))
    }

    /// Keeps `entry`, dropping the least recently served files until it
    /// fits the budget.
    fn insert(&self, files: &mut Files, path: &Path, entry: Arc<Entry>) {
        if let Some(old) = files.map.remove(path) {
            files.used -= old.size;
        }
        while files.used + entry.size > self.budget {
            let Some(oldest) = files
                .map
                .iter()
                .min_by_key(|(_, e)| e.last_used.load(Ordering::Relaxed))
                .map(|(p, _)| p.clone())
            else {
                break;
            };
            if let Some(old) = files.map.remove(&oldest) {
                files.used -= old.size;
            }
        }
        files.used += entry.size;
        files.map.insert(path.to_path_buf(), entry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("php-server-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn memory(s: Served) -> Arc<Entry> {
        match s {
            Served::Memory(e) => e,
            Served::Disk(_) => panic!("served from disk"),
        }
    }

    #[test]
    fn a_changed_file_is_read_again() {
        let d = dir("static");
        let path = d.join("a.css");
        rt().block_on(async {
            let cache = StaticCache::new(1 << 20, 1 << 20);
            std::fs::write(&path, "a{}").unwrap();
            let first = memory(cache.get(&path, false).await.unwrap());
            assert_eq!(&first.bytes[..], b"a{}");
            assert_eq!(first.mime, "text/css");
            let again = memory(cache.get(&path, false).await.unwrap());
            assert!(Arc::ptr_eq(&first, &again));
            std::fs::write(&path, "a{color:red}").unwrap();
            let changed = memory(cache.get(&path, false).await.unwrap());
            assert_eq!(&changed.bytes[..], b"a{color:red}");
            assert_ne!(changed.etag, first.etag);
            assert_eq!(cache.used(), 12);
            assert!(cache.get(Path::new("/no/such/file"), false).await.is_none());
            assert!(cache.get(&d, false).await.is_none());
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_budget_drops_the_least_recently_served() {
        let d = dir("budget");
        let (a, b, c) = (d.join("a.txt"), d.join("b.txt"), d.join("c.txt"));
        for p in [&a, &b, &c] {
            std::fs::write(p, [b'x'; 40]).unwrap();
        }
        rt().block_on(async {
            let cache = StaticCache::new(64, 100);
            let first_a = memory(cache.get(&a, false).await.unwrap());
            cache.get(&b, false).await.unwrap();
            // `a` is served again, so `b` is the least recently served.
            cache.get(&a, false).await.unwrap();
            cache.get(&c, false).await.unwrap();
            assert_eq!(cache.used(), 80);
            assert!(Arc::ptr_eq(
                &first_a,
                &memory(cache.get(&a, false).await.unwrap())
            ));
            let files = cache.files.read().unwrap();
            assert!(files.map.contains_key(&c));
            assert!(!files.map.contains_key(&b));
        });
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_over_the_limit_streams() {
        let d = dir("large");
        let path = d.join("big.bin");
        std::fs::write(&path, [0u8; 100]).unwrap();
        rt().block_on(async {
            let cache = StaticCache::new(64, 1000);
            let Some(Served::Disk(f)) = cache.get(&path, false).await else {
                panic!("not streamed");
            };
            assert_eq!(f.size, 100);
            assert_eq!(f.mime, "application/octet-stream");
            assert_eq!(cache.used(), 0);
            // Under the limits, but for `sendfile`.
            let cache = StaticCache::new(1 << 20, 1 << 20);
            std::fs::write(&path, vec![0u8; 70_000]).unwrap();
            assert!(matches!(
                cache.get(&path, true).await,
                Some(Served::Disk(_))
            ));
            assert!(matches!(
                cache.get(&path, false).await,
                Some(Served::Memory(_))
            ));
        });
        let _ = std::fs::remove_dir_all(&d);
    }
}
