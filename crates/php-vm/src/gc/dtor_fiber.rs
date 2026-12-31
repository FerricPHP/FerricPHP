// Derived from php-src Zend/zend_gc.c. Similarity metric to original: 10%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: David Wang <planetbeing@gmail.com>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Destructors of garbage run inside a fiber (`gc_call_destructors_in_fiber`,
//! `Zend/zend_gc.c`), so a destructor may suspend without suspending the
//! collection.
//!
//! The collector makes that fiber for the first run inside a fiber that has a
//! destructor to call, and keeps it (`GC_G(dtor_fiber)`): between two runs it
//! is suspended, and a later one resumes it. A destructor that suspends it
//! takes it from the collector: whoever has a handle may resume it, and the
//! remaining destructors get a new one, which is the one kept from then on.
//! What is kept at the end of the request is unwound with the other fibers.

use crate::fiber::FiberState;
use crate::func::{Args, Builtin, Func};
use crate::vm::{Throw, Vm, VmResult};
use php_runtime::{Obj, Value, ZStr};
use std::cell::RefCell;
use std::rc::Rc;

/// The collector's part of `zend_gc_globals` for destructors in a fiber.
#[derive(Default)]
struct State {
    /// `gc_destructor_fiber`, the function of every such fiber: one, since
    /// the VM keeps a frame record for good of each internal function that
    /// was called ([`internal_function_for_builtin`]).
    ///
    /// [`internal_function_for_builtin`]: crate::zend_execute::internal_function_for_builtin
    function: Option<Rc<Builtin>>,
    /// `dtor_fiber`: the fiber the collector owns.
    fiber: Option<Obj>,
    /// Tells it from the fibers it owned before: the number of the fiber
    /// made last, 0 when none is owned.
    owned: u64,
    /// How many were made.
    made: u64,
    /// `dtor_fiber_running`: it calls destructors (or was suspended by one).
    running: bool,
    /// The objects to destruct in this run, and how many of them were come to
    /// (`dtor_idx`, `dtor_end`).
    objects: Vec<php_runtime::ObjWeak>,
    next: usize,
    /// What the destructors threw.
    err: Option<Throw>,
    /// See [`Vm::gc_destruct_one`].
    zombies: Vec<Obj>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// The name the function has in backtraces.
const FN_NAME: &str = "gc_destructor_fiber";

/// The internal function `gc_destructor_fiber`.
fn function() -> Rc<Builtin> {
    state(|s| {
        let f = s.function.get_or_insert_with(|| {
            php_memlimit::persistent(|| {
                let name = ZStr::from(FN_NAME);
                let sig = "gc_destructor_fiber(): void";
                Rc::new(Builtin::from_static_stub(name, sig, 0, gc_destructor_fiber))
            })
        });
        f.clone()
    })
}

/// The fiber is not the collector's any more.
fn disown() -> Option<Obj> {
    state(|s| {
        s.owned = 0;
        s.fiber.take()
    })
}

/// Lets go of the kept fiber once the destructors of a request have run
/// (`gc_reset`; it was unwound with them, unless a fatal error skipped them).
pub(crate) fn forget_dtor_fiber() {
    drop(disown());
}

/// The body of a destructor fiber (`ZEND_FUNCTION(gc_destructor_fiber)`).
fn gc_destructor_fiber(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let me = state(|s| s.owned);
    loop {
        state(|s| s.running = true);
        while let Some(w) = state(|s| {
            let w = s.objects.get(s.next).cloned();
            s.next += usize::from(w.is_some());
            w
        }) {
            let mut err = state(|s| s.err.take());
            let r = vm.gc_destruct_one(&w, &mut err);
            // Suspended by the destructor and resumed since (the run it was
            // called in may be over long ago): the outcome is of whoever
            // resumed it.
            if state(|s| s.owned) != me {
                return match (r, err) {
                    (Err(e), _) | (Ok(_), Some(e)) => Err(e),
                    (Ok(_), None) => Ok(Value::Null),
                };
            }
            state(|s| s.err = err);
            let zombie = r?;
            state(|s| s.zombies.extend(zombie));
        }
        // All were called: until the next run.
        state(|s| s.running = false);
        if let Err(e) = vm.fiber_suspend_internal() {
            // Destroyed at the end of the request (`ZEND_FIBER_FLAG_DESTROYED`).
            if state(|s| s.owned) == me {
                if let Some(o) = disown() {
                    super::possible_root_obj(&o);
                }
            }
            return Err(e);
        }
    }
}

impl Vm {
    /// Calls the destructors of `dtors` in the collector's fiber, and in others
    /// if some suspend it.
    pub(super) fn gc_call_destructors_in_fiber(
        &mut self,
        dtors: &[php_runtime::ObjWeak],
        err: &mut Option<Throw>,
        zombies: &mut Vec<Obj>,
    ) -> VmResult<()> {
        state(|s| {
            s.objects = dtors.to_vec();
            s.next = 0;
            s.err = err.take();
        });
        let r = self.gc_run_destructor_fibers();
        if r.is_err() {
            // An exit or a fatal error ended it.
            forget_dtor_fiber();
        }
        let (e, z) = state(|s| {
            s.objects = Vec::new();
            s.next = 0;
            (s.err.take(), std::mem::take(&mut s.zombies))
        });
        *err = e;
        zombies.extend(z);
        r
    }

    fn gc_run_destructor_fibers(&mut self) -> VmResult<()> {
        // (One that was ended by a handle to it is of no use.)
        let kept = state(|s| s.fiber.clone())
            .filter(|f| crate::fiber::state_of(f) == FiberState::Suspended);
        if let Some(fiber) = kept {
            self.fiber_resume_internal(&fiber)?;
        } else {
            self.gc_create_destructor_fiber()?;
        }
        while state(|s| s.running) {
            // Suspended by a destructor. `zend_object_release(&fiber->std)`:
            // unless the application kept it, the abandoned fiber is destroyed
            // now, before the next one starts; what its unwinding throws is
            // remembered with the destructors' exceptions
            // (`remember_prev_exception`).
            drop(disown());
            if let Err(e) = self.run_pending_destructors() {
                remember_exception(e)?;
            }
            self.gc_create_destructor_fiber()?;
        }
        Ok(())
    }

    /// `gc_create_destructor_fiber`: makes the collector's fiber and starts it.
    fn gc_create_destructor_fiber(&mut self) -> VmResult<()> {
        let Some(cls) = self.find_class(b"Fiber") else {
            return Ok(());
        };
        // The function is reachable only through this fiber.
        let lc = ZStr::from(FN_NAME);
        self.functions.insert(lc.clone(), Func::Builtin(function()));
        crate::func::bump_func_table_version();
        self.internal_fn_gen += 1;
        let fiber = self.new_object_with_args(&cls, vec![Value::string(FN_NAME)]);
        self.functions.remove(&lc);
        crate::func::bump_func_table_version();
        self.internal_fn_gen += 1;
        let fiber = fiber?;
        state(|s| {
            s.made += 1;
            s.owned = s.made;
            s.running = false;
            s.fiber = Some(fiber.clone());
        });
        // `zend_fiber_start`, not `Fiber->start()`: the destructors'
        // backtraces continue with the frame that ran the collection.
        self.fiber_start_internal(&fiber).map(|_| ())
    }
}

/// `remember_prev_exception`: chains an exception thrown while the
/// collector switches destructor fibers to the ones already collected.
/// Other unwinds (exit, fatal errors) are returned.
fn remember_exception(e: Throw) -> VmResult<()> {
    let Throw::Exception(new) = e else {
        return Err(e);
    };
    if let Some(Throw::Exception(old)) = state(|s| s.err.take()) {
        crate::exceptions::chain_previous(&new, &old);
    }
    state(|s| s.err = Some(Throw::Exception(new)));
    Ok(())
}
