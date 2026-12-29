// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `popen()` / `pclose()`: process pipes as plain streams.

use std::cell::RefCell;
use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, Stdio};

use php_runtime::Value;
use php_streams::plain;
use php_vm::ext::{Args, ModuleBuilder, VmResult};
use php_vm::Vm;

use crate::bridge;
use crate::res::{self, path_arg, str_arg};

thread_local! {
    /// Children of open `popen()` streams, by library stream id.
    static CHILDREN: RefCell<rustc_hash::FxHashMap<u64, Child>> =
        const { RefCell::new(rustc_hash::FxHashMap::with_hasher(rustc_hash::FxBuildHasher)) };
}

fn popen(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cmd = path_arg(vm, a, 0)?;
    let mode = str_arg(a, 1);
    let mut posix = mode.clone();
    if let Some(p) = posix.iter().position(|&c| c == b'b') {
        posix.remove(p);
    }
    let reading = match posix.as_slice() {
        b"r" => true,
        b"w" => false,
        _ => {
            return Err(a.value_error(vm, 2, "must be one of \"r\", \"rb\", \"w\", or \"wb\""));
        }
    };
    vm.flush_stdout();
    let mut c = Command::new("/bin/sh");
    // `popen()`: the shell's name is `sh`.
    std::os::unix::process::CommandExt::arg0(&mut c, "sh");
    c.arg("-c")
        .arg(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&cmd));
    // Where the script is after a `chdir()`.
    #[cfg(feature = "zts")]
    if let Ok(cwd) = php_support::vcwd::current_dir() {
        c.current_dir(cwd);
    }
    if reading {
        c.stdout(Stdio::piped());
    } else {
        c.stdin(Stdio::piped());
    }
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            vm.php_warning(&php_streams::sys::error_text(&e))?;
            return Ok(Value::Bool(false));
        }
    };
    let fd: Option<OwnedFd> = if reading {
        child.stdout.take().map(OwnedFd::from)
    } else {
        child.stdin.take().map(OwnedFd::from)
    };
    let Some(fd) = fd else {
        return Ok(Value::Bool(false));
    };
    let mode_s = php_runtime::message::text(&mode).into_owned();
    let stream = plain::stream_from_pipe(File::from(fd), &mode_s);
    CHILDREN.with(|m| m.borrow_mut().insert(stream.id(), child));
    Ok(res::new_stream(stream, None))
}

fn exit_code(c: Option<Child>) -> i64 {
    c.and_then(|mut c| c.wait().ok()).map_or(-1, |st| {
        st.code()
            .map_or_else(|| st.signal().map_or(-1, i64::from), i64::from)
    })
}

fn pclose(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (r, cell) = res::stream_arg_res(vm, a, 0)?;
    // `PHP_STREAM_FLAG_NO_FCLOSE`, as `fclose()` checks it: a stream in use
    // by one of its own callbacks (a user filter, a user wrapper method).
    let busy = cell.get().is_none();
    let no_fclose = (busy && php_streams::user::in_guarded_call(cell.id()))
        || cell
            .get()
            .is_some_and(|s| s.has_flag(php_streams::stream::flags::NO_FCLOSE));
    if no_fclose {
        vm.php_warning("cannot close the provided stream, as it must not be manually closed")?;
        return Ok(Value::Int(-1));
    }
    let mut closed = 0;
    if let Some(mut s) = cell.take() {
        let ret = bridge::run(vm, || s.close());
        cell.release_context();
        closed = ret?;
    }
    r.close();
    // `FG(pclose_ret)`: the child's exit status for a `popen()` stream,
    // else what closing the stream returned (0 when it closed cleanly).
    let child = CHILDREN.with(|m| m.borrow_mut().remove(&cell.id()));
    Ok(Value::Int(match child {
        Some(c) => exit_code(Some(c)),
        None => i64::from(closed),
    }))
}

/// Waits for the process of a closed `popen()` stream, as `pclose()` in
/// `php_stdiop_close()` does.
pub fn reap(stream_id: u64) {
    // Every fclose() comes here: most streams are not pipes.
    let child = CHILDREN.with(|m| {
        let mut m = m.borrow_mut();
        if m.is_empty() {
            None
        } else {
            m.remove(&stream_id)
        }
    });
    if child.is_some() {
        let _ = exit_code(child);
    }
}

/// Registers the functions of this module.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.function_static("popen(string $command, string $mode)", popen)
        .function_static("pclose($handle): int", pclose);
}
