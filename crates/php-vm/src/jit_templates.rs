// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause

//! EXPERIMENT (`BUZZS_JIT_TEMPLATES=1`, x86-64 Linux): machine-code templates
//! installed as the `handler` of single ops. A template follows the handler
//! ABI of [`crate::zend_execute::Handler`] (`vm` in r12, the frame in r13,
//! the op in r14; it ends in a jump to the next op's handler), so entering
//! and leaving native code costs nothing and every case a template does not
//! take is a jump to the op's own handler with the registers untouched.
//! A template reads only what cannot change after the handlers are set and
//! addresses the op through r14, so a copied op array runs it as well.

use crate::zend_op::ZendOp;

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
mod imp {
    use super::ZendOp;
    use crate::vm_stack::{ExecuteData, RawZval};
    use php_runtime::Value;
    use std::collections::HashMap;
    use std::mem::offset_of;
    use std::sync::{Mutex, OnceLock};

    /// The code area: one mapping, filled from the start, never freed.
    struct Area {
        base: *mut u8,
        len: usize,
        used: usize,
        /// `ZEND_RECV` templates by (argument number, result slot).
        recv: HashMap<(u32, u32), usize>,
        /// Byte offset of a value's type byte.
        ty_at: u32,
    }
    // SAFETY: the mapping is only written under the mutex.
    unsafe impl Send for Area {}

    static AREA: OnceLock<Option<Mutex<Area>>> = OnceLock::new();

    /// Byte offset of `Value`'s type byte, found by looking at two values.
    fn ty_offset() -> Option<u32> {
        let a = Value::from(1i64);
        let b = Value::Null;
        let (pa, pb) = (
            std::ptr::from_ref(&a).cast::<u8>(),
            std::ptr::from_ref(&b).cast::<u8>(),
        );
        let mut found = None;
        for i in 8..size_of::<Value>() {
            // SAFETY: bytes inside the two live values; past the 8 payload
            // bytes every byte of a `Value` is initialised.
            let (x, y) = unsafe { (*pa.add(i), *pb.add(i)) };
            if x == a.ty() && y == b.ty() {
                if found.is_some() {
                    return None;
                }
                found = u32::try_from(i).ok();
            }
        }
        found
    }

    fn area() -> Option<&'static Mutex<Area>> {
        AREA.get_or_init(|| {
            if std::env::var_os("BUZZS_JIT_TEMPLATES").is_none_or(|v| v != "1") {
                return None;
            }
            let ty_at = ty_offset()?;
            let len = 1 << 20;
            // SAFETY: a fresh private anonymous mapping.
            let base = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                    -1,
                    0,
                )
            };
            if base == libc::MAP_FAILED {
                return None;
            }
            Some(Mutex::new(Area {
                base: base.cast(),
                len,
                used: 0,
                recv: HashMap::new(),
                ty_at,
            }))
        })
        .as_ref()
    }

    /// `ZEND_RECV` of argument `arg_num` into slot `result`:
    /// the argument was passed and its type bit is in the op's mask (`op2`,
    /// read from the op: it is set after the handlers are); else `slow`.
    fn recv_code(arg_num: u32, result: u32, ty_at: u32, slow: usize) -> Vec<u8> {
        let num_args = offset_of!(ExecuteData, this) + offset_of!(RawZval, num_args);
        let op2 = offset_of!(ZendOp, op2);
        assert!(num_args < 128 && op2 < 128 && size_of::<ZendOp>() == 32);
        let mut c: Vec<u8> = Vec::with_capacity(48);
        // cmp dword [r13 + num_args], arg_num
        c.extend([0x41, 0x81, 0x7D, num_args as u8]);
        c.extend(arg_num.to_le_bytes());
        // jb slow
        c.extend([0x0F, 0x82]);
        let jb = c.len();
        c.extend([0; 4]);
        // movzx ecx, byte [r13 + result + ty_at]
        c.extend([0x41, 0x0F, 0xB6, 0x8D]);
        c.extend((result + ty_at).to_le_bytes());
        // mov eax, [r14 + op2]
        c.extend([0x41, 0x8B, 0x46, op2 as u8]);
        // bt eax, ecx
        c.extend([0x0F, 0xA3, 0xC8]);
        // jnc slow
        c.extend([0x0F, 0x83]);
        let jnc = c.len();
        c.extend([0; 4]);
        // add r14, 32 ; jmp [r14]
        c.extend([0x49, 0x83, 0xC6, 0x20, 0x41, 0xFF, 0x26]);
        // slow: jmp [rip + 0] ; .quad slow
        let at = c.len();
        c.extend([0xFF, 0x25, 0, 0, 0, 0]);
        c.extend((slow as u64).to_le_bytes());
        for j in [jb, jnc] {
            let rel = u32::try_from(at - (j + 4)).unwrap_or(0);
            c[j..j + 4].copy_from_slice(&rel.to_le_bytes());
        }
        c
    }

    pub(super) fn install(ops: &mut [ZendOp], recv_handler: usize) {
        let Some(area) = area() else { return };
        let Ok(mut a) = area.lock() else { return };
        for o in ops.iter_mut() {
            if o.opcode != crate::zend_op::op::RECV || o.handler != recv_handler {
                continue;
            }
            let key = (o.op1, o.result);
            if let Some(&at) = a.recv.get(&key) {
                o.handler = at;
                continue;
            }
            let code = recv_code(o.op1, o.result, a.ty_at, recv_handler);
            if a.used + code.len() > a.len {
                return;
            }
            // SAFETY: `used + len <= self.len` inside the mapping.
            let at = unsafe {
                let p = a.base.add(a.used);
                std::ptr::copy_nonoverlapping(code.as_ptr(), p, code.len());
                p as usize
            };
            a.used += code.len().next_multiple_of(16);
            a.recv.insert(key, at);
            o.handler = at;
        }
    }
}

/// Gives the ops of `ops` that have a template its code as their handler
/// (`recv_handler`: the handler of a `ZEND_RECV`). Nothing unless
/// `BUZZS_JIT_TEMPLATES=1`.
pub(crate) fn install(ops: &mut [ZendOp], recv_handler: usize) {
    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    imp::install(ops, recv_handler);
    #[cfg(not(all(target_arch = "x86_64", target_os = "linux")))]
    let _ = (ops, recv_handler);
}
