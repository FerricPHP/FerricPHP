// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause

//! `BUZZS_OP_PAIRS=<file>`: counts which op handler runs after which, for the
//! layout of the release build (`scripts/bolt-build.sh`). x86-64 Linux only.
//!
//! LLVM BOLT cannot count most handlers itself. One without a stack frame
//! ends in an indirect jump that nothing marks as a tail call, so BOLT does
//! not trust the function's control flow and leaves it out of the profile:
//! the hottest handlers of all stayed where the linker had put them. So the
//! training runs with this: each op's `handler` is a few instructions of
//! machine code that count the pair (handler before, this one) and jump to
//! the handler itself. At exit the process writes `<file>.<pid>`, a line
//! `<address before> <address> <times>` (hexadecimal, hexadecimal, decimal)
//! per pair; `scripts/bolt-op-pairs.py` makes a profile of the lines.
//!
//! Without the variable an op array costs one test when its handlers are
//! set, and its ops nothing. The counts are of one thread (the command line
//! and `php -S`); several would lose some of each other's.

use crate::zend_op::ZendOp;

/// Has the ops of `ops`, whose handlers are set, counted when the variable
/// names a file.
#[inline]
pub(crate) fn count(ops: &mut [ZendOp]) {
    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    imp::count(ops);
    #[cfg(not(all(target_arch = "x86_64", target_os = "linux")))]
    let _ = ops;
}

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
mod imp {
    use super::ZendOp;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::fmt::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};

    /// The handlers told apart (there are some 900); the ops of more run
    /// uncounted.
    const MOST: usize = 1024;
    /// The bytes of one handler's stub.
    const STUB: usize = 64;

    struct Pairs {
        file: OsString,
        /// `MOST` stubs.
        code: *mut u8,
        /// `MOST` rows (the handler before) of `MOST` counts (this one);
        /// row 0 is for the ops that follow none.
        counts: *mut u64,
        /// A handler's number, from 1.
        ids: HashMap<usize, usize>,
        handlers: Vec<usize>,
    }
    // SAFETY: both mappings are the process's for good; the stubs are
    // written under the mutex, before any op has their address.
    unsafe impl Send for Pairs {}

    static PAIRS: OnceLock<Option<Mutex<Pairs>>> = OnceLock::new();
    /// The address of the row of the handler that ran last.
    static ROW: AtomicU64 = AtomicU64::new(0);

    fn map(len: usize, prot: i32) -> Option<*mut u8> {
        // SAFETY: a fresh private anonymous mapping.
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                prot,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        (p != libc::MAP_FAILED).then_some(p.cast())
    }

    fn pairs() -> Option<&'static Mutex<Pairs>> {
        PAIRS
            .get_or_init(|| {
                let file = std::env::var_os("BUZZS_OP_PAIRS").filter(|f| !f.is_empty())?;
                let rw = libc::PROT_READ | libc::PROT_WRITE;
                let code = map(MOST * STUB, rw | libc::PROT_EXEC)?;
                let counts = map(MOST * MOST * size_of::<u64>(), rw)?;
                ROW.store(counts as u64, Ordering::Relaxed);
                // SAFETY: a function without arguments, for the exit path.
                unsafe { libc::atexit(write_file) };
                Some(Mutex::new(Pairs {
                    file,
                    code,
                    counts: counts.cast(),
                    ids: HashMap::new(),
                    handlers: vec![0],
                }))
            })
            .as_ref()
    }

    /// The code that counts and goes on to `handler`, the one with number
    /// `id`. It changes `rax` and the flags, neither of which holds
    /// anything where a handler begins (as in [`crate::jit_templates`]).
    fn stub(row: u64, counts: u64, id: usize, handler: usize) -> Vec<u8> {
        let row_of_id = counts + (id * MOST * size_of::<u64>()) as u64;
        let mut c = Vec::with_capacity(STUB);
        // mov rax, [ROW]
        c.extend_from_slice(&[0x48, 0xA1]);
        c.extend_from_slice(&row.to_le_bytes());
        // inc qword [rax + 8 * id]
        c.extend_from_slice(&[0x48, 0xFF, 0x80]);
        #[allow(clippy::cast_possible_truncation)] // below 8 * MOST
        c.extend_from_slice(&((id * size_of::<u64>()) as u32).to_le_bytes());
        // mov rax, row_of_id; mov [ROW], rax
        c.extend_from_slice(&[0x48, 0xB8]);
        c.extend_from_slice(&row_of_id.to_le_bytes());
        c.extend_from_slice(&[0x48, 0xA3]);
        c.extend_from_slice(&row.to_le_bytes());
        // jmp [rip]; the handler's address
        c.extend_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
        c.extend_from_slice(&handler.to_le_bytes());
        c
    }

    pub(super) fn count(ops: &mut [ZendOp]) {
        let Some(pairs) = pairs() else { return };
        // (The tables are the process's, not the request's.)
        php_memlimit::persistent(|| {
            let Ok(mut p) = pairs.lock() else { return };
            for o in ops {
                let id = if let Some(&id) = p.ids.get(&o.handler) {
                    id
                } else {
                    let id = p.handlers.len();
                    if id == MOST {
                        continue;
                    }
                    let c = stub(ROW.as_ptr() as u64, p.counts as u64, id, o.handler);
                    assert!(c.len() <= STUB);
                    // SAFETY: stub `id` of the `MOST` mapped, which no op
                    // has the address of yet.
                    unsafe { p.code.add(id * STUB).copy_from(c.as_ptr(), c.len()) };
                    p.ids.insert(o.handler, id);
                    p.handlers.push(o.handler);
                    id
                };
                o.handler = p.code as usize + id * STUB;
            }
        });
    }

    extern "C" fn write_file() {
        let Some(Ok(p)) = pairs().map(Mutex::lock) else {
            return;
        };
        let mut s = String::new();
        for (a, from) in p.handlers.iter().enumerate() {
            for (b, to) in p.handlers.iter().enumerate().skip(1) {
                // SAFETY: both numbers are below `MOST`.
                let n = unsafe { p.counts.add(a * MOST + b).read() };
                if n > 0 {
                    let _ = writeln!(s, "{from:x} {to:x} {n}");
                }
            }
        }
        let mut file = p.file.clone();
        file.push(format!(".{}", std::process::id()));
        if let Err(e) = std::fs::write(&file, s) {
            eprintln!("BUZZS_OP_PAIRS: {}: {e}", file.display());
        }
    }
}
