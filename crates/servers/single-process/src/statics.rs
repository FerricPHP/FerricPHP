// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Static files, served by the network threads and never queued for PHP.
//! Files up to a size limit are kept in memory, keyed by path and checked
//! against the file's size and modification time on each request (the
//! plan's file watcher, which makes that `stat` unnecessary, comes later);
//! larger ones are read for each request.

use bytes::Bytes;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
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
}

/// The cache.
#[derive(Debug, Default)]
pub struct StaticCache {
    files: RwLock<HashMap<PathBuf, Arc<Entry>>>,
    /// The largest file kept.
    max: u64,
}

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
    /// A cache keeping files of up to `max` bytes.
    pub fn new(max: u64) -> Self {
        StaticCache {
            files: RwLock::default(),
            max,
        }
    }

    /// The file at `path`, from the cache while it is unchanged; `None`
    /// when it cannot be read.
    pub async fn get(&self, path: &Path) -> Option<Arc<Entry>> {
        let meta = tokio::fs::metadata(path).await.ok()?;
        let (size, modified) = (meta.len(), meta.modified().ok()?);
        if let Some(e) = self.files.read().ok()?.get(path) {
            if e.size == size && e.modified == modified {
                return Some(e.clone());
            }
        }
        let bytes = Bytes::from(tokio::fs::read(path).await.ok()?);
        let entry = Arc::new(Entry {
            mime: mime_of(path),
            etag: etag(size, modified),
            size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            modified,
            bytes,
        });
        if entry.size <= self.max {
            if let Ok(mut files) = self.files.write() {
                files.insert(path.to_path_buf(), entry.clone());
            }
        }
        Some(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_file_is_read_again() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let path =
            std::env::temp_dir().join(format!("php-server-static-{}.css", std::process::id()));
        rt.block_on(async {
            let cache = StaticCache::new(1 << 20);
            std::fs::write(&path, "a{}").unwrap();
            let first = cache.get(&path).await.unwrap();
            assert_eq!(&first.bytes[..], b"a{}");
            assert_eq!(first.mime, "text/css");
            let again = cache.get(&path).await.unwrap();
            assert!(Arc::ptr_eq(&first, &again));
            std::fs::write(&path, "a{color:red}").unwrap();
            let changed = cache.get(&path).await.unwrap();
            assert_eq!(&changed.bytes[..], b"a{color:red}");
            assert_ne!(changed.etag, first.etag);
            assert!(cache.get(Path::new("/no/such/file")).await.is_none());
        });
        let _ = std::fs::remove_file(&path);
    }
}
