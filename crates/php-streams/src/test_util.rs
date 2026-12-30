// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Test helpers.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

static COUNTER: AtomicU32 = AtomicU32::new(0);

/// A temporary directory removed on drop.
#[derive(Debug)]
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Creates a fresh directory under the system temp dir.
    pub fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("php-streams-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let path = std::fs::canonicalize(path).unwrap();
        TempDir { path }
    }

    /// The directory path as bytes.
    pub fn path(&self) -> Vec<u8> {
        crate::util::path_bytes(&self.path)
    }

    /// A path inside the directory.
    pub fn file(&self, name: &str) -> Vec<u8> {
        crate::util::path_bytes(&self.path.join(name))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Runs `f` on a thread with an allocator of its own, so that the other tests'
/// allocations and limits do not show in its counts.
pub fn on_own_heap(f: impl FnOnce() + Send) {
    std::thread::scope(|s| {
        s.spawn(|| {
            let _attached = php_memlimit::attach_thread().expect("a free memlimit slot");
            php_memlimit::request_start(None).expect("no limit");
            f();
            php_memlimit::request_end();
        })
        .join()
        .expect("the test thread");
    });
}
