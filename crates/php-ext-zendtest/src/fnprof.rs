// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Not in php-src: a call-timing profiler for measuring this engine against
//! the C implementation (perf tooling). With `FNPROF_OUT=<file>` set in the
//! environment, every user and internal function call is timed through the
//! observer hooks; per function name: calls, inclusive and self
//! nanoseconds, the worst call and a log2 histogram of call times, appended
//! as one JSON line per request at request shutdown. The C counterpart is
//! an observer extension of the same output (`perf/bench` scratch tooling).
//! Without the variable nothing is installed.

use php_runtime::{Value, ZStr};
use php_vm::ext::{ModuleBuilder, ObservedFrame, ObserverHooks};
use php_vm::Vm;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::time::Instant;

const BUCKETS: usize = 32;

#[derive(Default)]
struct Stat {
    calls: u64,
    incl: u64,
    self_ns: u64,
    worst: u64,
    hist: [u64; BUCKETS],
}

struct Open {
    start: Instant,
    child: u64,
    key: usize,
}

#[derive(Default)]
struct Prof {
    index: HashMap<(Option<ZStr>, Option<ZStr>, Option<ZStr>), usize>,
    names: Vec<String>,
    stats: Vec<Stat>,
    stack: Vec<Open>,
}

thread_local! {
    static PROF: RefCell<Prof> = RefCell::new(Prof::default());
}

fn key_of(p: &mut Prof, f: &ObservedFrame) -> usize {
    let k = (
        f.scope.clone(),
        f.function.clone(),
        if f.function.is_none() {
            f.filename.clone()
        } else {
            None
        },
    );
    if let Some(&i) = p.index.get(&k) {
        return i;
    }
    let name = match (&f.scope, &f.function) {
        (Some(c), Some(n)) => format!("{}::{}", c.to_string_lossy(), n.to_string_lossy()),
        (None, Some(n)) => n.to_string_lossy(),
        (_, None) => format!(
            "(file) {}",
            f.filename
                .as_ref()
                .map_or_else(|| "?".to_string(), ZStr::to_string_lossy)
        ),
    };
    let i = p.names.len();
    p.names.push(name);
    p.stats.push(Stat::default());
    p.index.insert(k, i);
    i
}

/// Every function is observed (`zend_observer_fcall_register`'s init
/// handler returning begin and end handlers for all of them).
fn init(_vm: &mut Vm, _f: &ObservedFrame) -> bool {
    true
}

fn begin(_vm: &mut Vm, f: &ObservedFrame) {
    PROF.with(|p| {
        let mut p = p.borrow_mut();
        let key = key_of(&mut p, f);
        p.stack.push(Open {
            start: Instant::now(),
            child: 0,
            key,
        });
    });
}

fn end(_vm: &mut Vm, _f: &ObservedFrame, _rv: Option<&Value>) {
    let t = Instant::now();
    PROF.with(|p| {
        let mut p = p.borrow_mut();
        let Some(o) = p.stack.pop() else {
            return;
        };
        let d = u64::try_from(t.duration_since(o.start).as_nanos()).unwrap_or(u64::MAX);
        let st = &mut p.stats[o.key];
        st.calls += 1;
        st.incl += d;
        st.self_ns += d.saturating_sub(o.child);
        st.worst = st.worst.max(d);
        let b = if d == 0 {
            0
        } else {
            63 - d.leading_zeros() as usize
        };
        st.hist[b.min(BUCKETS - 1)] += 1;
        if let Some(parent) = p.stack.last_mut() {
            parent.child += d;
        }
    });
}

fn request_shutdown(_vm: &mut Vm) {
    let Some(out) = std::env::var_os("FNPROF_OUT") else {
        return;
    };
    PROF.with(|p| {
        let mut p = p.borrow_mut();
        p.stack.clear();
        let mut line = String::from("{");
        let mut first = true;
        for (name, st) in p.names.iter().zip(&p.stats) {
            if st.calls == 0 {
                continue;
            }
            if !first {
                line.push(',');
            }
            first = false;
            let esc = name.replace('\\', "\\\\").replace('"', "\\\"");
            let _ = write!(
                line,
                "\"{esc}\":[{},{},{},{},[",
                st.calls, st.incl, st.self_ns, st.worst
            );
            for (i, h) in st.hist.iter().enumerate() {
                let _ = write!(line, "{}{h}", if i == 0 { "" } else { "," });
            }
            line.push_str("]]");
        }
        line.push_str("}\n");
        for st in &mut p.stats {
            *st = Stat::default();
        }
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(out)
        {
            let _ = f.write_all(line.as_bytes());
        }
    });
}

/// Installs the hooks when `FNPROF_OUT` is set; `true` if it did.
pub(crate) fn install(vm: &mut Vm) -> bool {
    if std::env::var_os("FNPROF_OUT").is_none() {
        return false;
    }
    vm.set_observer(ObserverHooks {
        init: Some(init),
        begin: Some(begin),
        end: Some(end),
        // `begin`/`end` see internal functions too; these would time
        // each built-in call a second time.
        internal_enter: None,
        internal_leave: None,
        fiber_init: None,
        fiber_switch: None,
        fiber_destroy: None,
        function_declared: None,
        class_linked: None,
    });
    true
}

/// Each request may run in a fresh VM (`php -S`): the hooks go on each.
fn request_startup(vm: &mut Vm) {
    install(vm);
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    // (Without it nothing is profiled, see [`install`].)
    if std::env::var_os("FNPROF_OUT").is_none() {
        return;
    }
    m.on_request_startup(request_startup);
    m.on_request_shutdown(request_shutdown);
}
