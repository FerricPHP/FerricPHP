//! Temporary call-count instrumentation (diagnostics).
//!
//! Enabled by setting `BUZZS_CALL_STATS=1`. Counts user-function frame
//! activations and builtin handler invocations, and dumps the table to
//! stderr at process exit. Not compiled out, but each site is a single
//! `LazyLock<bool>` read when disabled.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;
use std::sync::Mutex;

pub(crate) static ON: LazyLock<bool> = LazyLock::new(|| {
    if std::env::var_os("BUZZS_CALL_STATS").is_none() {
        return false;
    }
    unsafe extern "C" {
        fn atexit(f: extern "C" fn()) -> i32;
    }
    extern "C" fn dump() {
        dump_stats();
    }
    unsafe { atexit(dump) };
    true
});

static COUNTS: LazyLock<Mutex<HashMap<String, u64>>> = LazyLock::new(Default::default);

pub(crate) fn note(key: String) {
    let mut m = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    *m.entry(key).or_insert(0) += 1;
}

/// Counts a builtin handler's call when the statistics are on: the test
/// in line, the counting out of line (as a call of its own, the disabled
/// test cost each builtin call ~16 instructions).
#[inline(always)]
#[allow(clippy::inline_always)] // a load and a test per builtin call
pub(crate) fn note_native(name: &[u8]) {
    if *ON {
        note_native_slow(name);
    }
}

#[cold]
#[inline(never)]
fn note_native_slow(name: &[u8]) {
    note(format!("native:{}", String::from_utf8_lossy(name)));
}

/// Counts op `op` reaching `site` of the tape's slower paths (`ext`:
/// `hot::step_ext`, an op the tape has no row for or whose row declined;
/// `vmop`: `run_vm_op`, an op that needs the VM), by the op's kind: which
/// ops leave the core loop most, to give rows to. The test in line, the
/// counting out of line.
#[inline(always)]
#[allow(clippy::inline_always)] // a load and a test per op on those paths
pub(crate) fn note_op(site: &str, op: &crate::opcode::Op) {
    if *ON {
        note_op_slow(site, op);
    }
}

#[cold]
#[inline(never)]
fn note_op_slow(site: &str, op: &crate::opcode::Op) {
    // The variant's name: the `Debug` text up to its fields.
    let text = format!("{op:?}");
    let kind = text
        .split(|c: char| c == ' ' || c == '{' || c == '(')
        .next()
        .unwrap_or("");
    note(format!("{site}:{kind}"));
}

pub(crate) fn enabled() -> bool {
    *ON
}

pub(crate) fn note_frame(code: &Rc<crate::opcode::OpArray>, kind: crate::vm::FrameKind) {
    let line = code.lines.first().copied().unwrap_or(0);
    let k = match kind {
        crate::vm::FrameKind::Function => "user",
        crate::vm::FrameKind::Main => "main",
        crate::vm::FrameKind::Include => "include",
        crate::vm::FrameKind::Eval => "eval",
        crate::vm::FrameKind::Builtin => "builtin",
        crate::vm::FrameKind::ConstExpr => "constexpr",
    };
    note(format!(
        "{k}:{} @L{line} [{:p}]",
        code.filename,
        Rc::as_ptr(code)
    ));
}

fn dump_stats() {
    let m = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut rows: Vec<(&String, u64)> = m.iter().map(|(k, v)| (k, *v)).collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.1));
    eprintln!("=== BUZZS_CALL_STATS: {} distinct keys ===", rows.len());
    for (k, v) in rows {
        eprintln!("{v:>9} {k}");
    }
}
