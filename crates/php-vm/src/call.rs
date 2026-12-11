// Derived from php-src Zend/zend_vm_def.h, Zend/zend_execute.c. Similarity metric to original: 4%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>
//            Zeev Suraski <zeev@php.net>
//            Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! Function calls: `INIT_*`, `SEND_*`, `DO_FCALL`, `RECV*` and returns.

use crate::class::Class;
use crate::exec::scope_display;
use crate::func::{flags, Args, Builtin, Func, Method, UserFunction};
use crate::object;
use crate::opcode::{ArgSrc, ClassSpec, FetchMode, MethodCallCacheEntry, Op, Operand};
use crate::typecheck::{given_type, TypeCtx};
use crate::vm::{Frame, FrameKind, PendingCall, PlainClosure, RetTarget, Throw, Vm, VmResult};
use php_runtime::{ArrayKey, HashTable, Obj, PhpRef, Value, ZArray, ZStr};
use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};
use std::rc::Rc;

thread_local! {
    /// The stand-in constructor of `new` on a constructor-less class with
    /// arguments, built once: it is never called, it only lets the SEND ops
    /// evaluate the arguments (see `Vm::op_new`).
    static NO_CTOR: Rc<Builtin> = Rc::new(Builtin::new(
        ZStr::from("__construct"),
        crate::func::Signature::default(),
        flags::NO_BODY,
        |_vm, _args| Ok(Value::Null),
    ));
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(crate) enum CallTarget<'a> {
    Func(&'a str),
    Method(&'a Obj, &'a str),
    Static(&'a Rc<Class>, &'a str),
}

/// Whether a closure called from Rust (`zend_call_function`) runs on C's
/// ops: not yet (see [`Vm::zend_op_array_for`]).
const CLOSURES_FROM_RUST_ON_ZEND: bool = true;

impl Vm {
    /// Returns true if execution observers are active.
    #[inline(always)]
    pub(crate) fn has_observers(&self) -> bool {
        self.observer.enabled
    }

    /// Dynamic or named function/callable initialization (`op_init_call`).
    #[inline(always)]
    #[allow(dead_code)]
    pub(crate) fn op_init_call(&mut self, callee: Value) -> VmResult<()> {
        self.op_init_dyn_call(callee)
    }

    /// Calls a target directly by enum, avoiding lowercase allocation if already lowercase ASCII.
    #[inline]
    #[allow(dead_code)]
    pub(crate) fn op_init_call_target(&mut self, target: CallTarget<'_>) -> VmResult<()> {
        match target {
            CallTarget::Func(name) => {
                let bytes = name.as_bytes();
                let f = if bytes.iter().any(u8::is_ascii_uppercase) {
                    let lc = name.to_ascii_lowercase();
                    self.functions.get(lc.as_bytes()).cloned()
                } else {
                    self.functions.get(bytes).cloned()
                };
                let Some(f) = f else {
                    std::hint::cold_path();
                    return Err(
                        self.make_throw("Error", &format!("Call to undefined function {name}()"))
                    );
                };
                self.push_pending(PendingCall::new(f));
                Ok(())
            }
            CallTarget::Method(o, name) => {
                let call = self.method_call(o, &ZStr::from(name))?;
                self.push_pending(call);
                Ok(())
            }
            CallTarget::Static(cls, name) => {
                let call = self.static_method_call(cls, &ZStr::from(name), false)?;
                self.push_pending(call);
                Ok(())
            }
        }
    }
    /// Display name of a function for messages (`A::m`, `foo`):
    /// `get_function_or_method_name`. A closure is named after its bound
    /// scope like a method (`K::{closure:K::mk():3}`, `Closure::{closure:…}`
    /// for an object bound without a scope); only an unscoped one prints
    /// its bare name.
    #[allow(clippy::unused_self)] // method-style API used across the VM
    /// `Class::method` (or `function`) as error messages name it: the full
    /// class name, so an anonymous class keeps its NUL byte and the file and
    /// line after it (GH-25352).
    pub(crate) fn func_display(&self, func: &Func, scope: Option<&Rc<Class>>) -> String {
        let name = func.name().to_string_lossy();
        match scope {
            Some(c) => format!("{}::{}", c.name.to_string_lossy(), name),
            None => name,
        }
    }

    #[allow(dead_code)]
    fn frame_func_display(&self, f: &Frame) -> String {
        match &f.func_ref() {
            Some(func) => {
                let mut n = self.func_display(func, f.scope());
                if let Some(m) = f.magic_name_ref() {
                    if func.is_closure() && m.eq_ignore_ascii_case(b"__invoke") {
                        n = "Closure::__invoke".to_string();
                    } else {
                        n = format!(
                            "{}::{}",
                            (*f.scope_ref())
                                .as_ref()
                                .map_or_else(String::new, |c| c.name.to_string_lossy()),
                            m
                        );
                    }
                }
                n
            }
            None => String::new(),
        }
    }

    // ------------------------------------------------------------------
    // INIT
    // ------------------------------------------------------------------

    /// Pushes a pending call. Always inlined: as a call, the 184-byte
    /// `PendingCall` is copied once more on the way into `calls`.
    #[inline(always)]
    #[allow(clippy::inline_always)] // see above: one copy of the call less per INIT
    fn push_pending(&mut self, call: PendingCall) {
        self.frame_mut().calls_mut().push(call);
    }

    /// Pushes the pending call `make` builds, built in place in the
    /// `calls` vector (php-src's `zend_vm_stack_push_call_frame` writes the
    /// call into the VM stack slot directly). `Vec::push` takes a finished
    /// `PendingCall` (184 bytes), built on the native stack and then copied
    /// with an out-of-line `memcpy`, because the vector may grow between
    /// the two; here the room is reserved first and the call is written
    /// straight into it.
    #[inline(always)]
    #[allow(clippy::inline_always)] // the point is building in place
    fn push_pending_with(&mut self, make: impl FnOnce() -> PendingCall) {
        push_call_in_place(self.frame_mut().calls_mut(), make);
    }

    /// Returns an argument buffer to the pool, keeping larger capacities when
    /// small Rust-origin callback buffers compete with prewarmed buffers.
    #[inline]
    pub(crate) fn put_arg_vec(&mut self, mut v: Vec<Value>) {
        if v.capacity() > 0 && v.capacity() <= 256 {
            v.clear();
            if self.call_bufs.args.len() < 4 {
                self.call_bufs.args.push(v);
            } else if let Some(smallest) = self
                .call_bufs
                .args
                .iter_mut()
                .min_by_key(|buffer| buffer.capacity())
            {
                if smallest.capacity() < v.capacity() {
                    *smallest = v;
                }
            }
        }
    }

    /// Returns a ZPP value buffer to the pool.
    #[inline]
    pub(crate) fn put_val_vec(&mut self, mut v: Vec<Value>) {
        if v.capacity() > 0 && v.capacity() <= 256 && self.call_bufs.values.len() < 4 {
            v.clear();
            self.call_bufs.values.push(v);
        }
    }

    /// Returns a ZPP passed-flag buffer to the pool.
    #[inline]
    pub(crate) fn put_bool_vec(&mut self, mut v: Vec<bool>) {
        if v.capacity() > 0 && v.capacity() <= 256 && self.call_bufs.passed.len() < 4 {
            v.clear();
            self.call_bufs.passed.push(v);
        }
    }

    /// `ZEND_INIT_FCALL` of a call site whose function is in the run-time
    /// cache, from the dispatch loop's hot-instruction block (no
    /// `SAVE_OPLINE`): [`Vm::op_init_fcall`]'s cache hit for a name without
    /// a global fallback (the fallback's per-site slot is found by the
    /// saved instruction pointer). Returns `false`, having changed
    /// nothing, otherwise.
    #[inline]
    pub(crate) fn init_fcall_fast(&mut self, name: u32, fallback: Option<u32>) -> bool {
        if fallback.is_some() {
            return false;
        }
        let Some(frame) = self.frames.last_mut() else {
            return false;
        };
        init_fcall_in(frame, name)
    }

    pub(crate) fn op_init_fcall(
        &mut self,
        name: u32,
        fallback: Option<u32>,
        display: u32,
    ) -> VmResult<()> {
        // A site that resolved to the global fallback keeps it, even after
        // another site cached a later-declared `ns\foo` under the literal.
        if fallback.is_some() {
            if let Some(func) = self.fallback_site_cached() {
                self.push_pending_with(move || PendingCall::new(func));
                return Ok(());
            }
        }
        let frame = self.frames.last_mut().expect("active frame");
        let cached = frame
            .code()
            .fcall_cache
            .borrow()
            .get(name as usize)
            .and_then(|c| c.as_ref().and_then(crate::opcode::CachedFunc::get));
        if let Some(func) = cached {
            let direct = fallback.is_none();
            push_call_in_place(frame.calls_mut(), move || PendingCall {
                direct,
                ..PendingCall::new(func)
            });
            return Ok(());
        }
        let lc = self.lit_str(name);
        let mut f = self.functions.get(&lc).cloned();
        // Primary-name hits are cached by literal; global-fallback hits are
        // cached per call site (literals are shared between call sites, and
        // a later `ns\foo` declaration must win over the global fallback at
        // sites that have not run yet).
        let cacheable = f.is_some();
        if f.is_none() {
            if let Some(fb) = fallback {
                let fbn = self.lit_str(fb);
                f = self.functions.get(&fbn).cloned();
                if let Some(func) = &f {
                    self.cache_fallback_site(func);
                }
            }
        }
        let Some(func) = f else {
            let d = self.lit_str(display);
            return Err(self.make_throw(
                "Error",
                &format!("Call to undefined function {}()", d.to_string_lossy()),
            ));
        };
        if cacheable {
            let slot = name as usize;
            // Sized for every literal at the first miss, like the run-time
            // cache `init_func_run_time_cache()` allocates up front: later
            // call sites never grow it while the code runs (which
            // `memory_get_usage()` deltas would show, bug #81142).
            let size = self.frame().code().literals.len().max(slot + 1);
            let mut cache = self.frame().code().fcall_cache.borrow_mut();
            if cache.len() <= slot {
                crate::rtcache::grow_slots(&mut cache, size, || None);
            }
            cache[slot] = Some(crate::opcode::CachedFunc::new(&func));
        }
        let mut call = PendingCall::new(func);
        call.direct = fallback.is_none();
        self.push_pending(call);
        Ok(())
    }

    /// The `fcall_cache` slot of the running `InitFCall` when it resolved
    /// to the global fallback: `ZEND_INIT_NS_FCALL_BY_NAME` caches the
    /// function in the call site's run-time cache slot, so the site keeps
    /// calling it after a same-named namespaced function is declared.
    /// Slots past the literals are indexed by op.
    fn fallback_site_slot(&self) -> usize {
        let f = self.frame();
        f.code().literals.len() + f.ip()
    }

    #[inline]
    fn fallback_site_cached(&self) -> Option<Func> {
        let slot = self.fallback_site_slot();
        self.frame()
            .code()
            .fcall_cache
            .borrow()
            .get(slot)
            .and_then(|c| c.as_ref().and_then(crate::opcode::CachedFunc::get))
    }

    #[cold]
    fn cache_fallback_site(&self, func: &Func) {
        let slot = self.fallback_site_slot();
        let code = &self.frame().code();
        let size = (code.literals.len() + code.ops.len()).max(slot + 1);
        let mut cache = code.fcall_cache.borrow_mut();
        if cache.len() <= slot {
            crate::rtcache::grow_slots(&mut cache, size, || None);
        }
        cache[slot] = Some(crate::opcode::CachedFunc::new(func));
    }

    #[inline]
    fn static_site_cached(&self) -> Option<(Func, Option<Rc<Class>>, Option<Rc<Class>>)> {
        let slot = self.fallback_site_slot();
        self.frame()
            .code()
            .fcall_cache
            .borrow()
            .get(slot)
            .and_then(|c| c.as_ref().and_then(crate::opcode::CachedFunc::get_call))
    }

    #[cold]
    fn cache_static_site(
        &self,
        func: &Func,
        scope: Option<&Rc<Class>>,
        called: Option<&Rc<Class>>,
    ) {
        let slot = self.fallback_site_slot();
        let code = &self.frame().code();
        let size = (code.literals.len() + code.ops.len()).max(slot + 1);
        let mut cache = code.fcall_cache.borrow_mut();
        if cache.len() <= slot {
            crate::rtcache::grow_slots(&mut cache, size, || None);
        }
        cache[slot] = Some(crate::opcode::CachedFunc::new_static(func, scope, called));
    }

    /// `zend_init_dynamic_call_*` for C's `ZEND_INIT_DYNAMIC_CALL`: the
    /// call a callee value makes (a closure's from its data, a string or
    /// array callable resolved, the errors), marked dynamic.
    /// php-src's count of string argument `s` of a builtin call
    /// (`zend_test_refcount()`): `debug_zval_dump()`'s, without the
    /// caller's own copy of it (`own`) and the builtin protocol's.
    #[must_use]
    pub fn sent_string_refcount(&self, s: &ZStr, own: usize) -> usize {
        crate::builtins::dump::sent_string_refcount(self, s, own + 1)
    }

    pub(crate) fn zend_init_dynamic_call(&mut self, callee: &Value) -> VmResult<PendingCall> {
        let callee = callee.deref();
        if let Some(o) = callee.as_object() {
            if let Some(mut call) = self.closure_user_call(o).or_else(|| self.closure_call(o)) {
                call.dynamic = true;
                return Ok(call);
            }
        }
        let mut call = self.resolve_dyn_callable(&callee)?;
        call.dynamic = true;
        Ok(call)
    }

    pub(crate) fn op_init_dyn_call(&mut self, callee: Value) -> VmResult<()> {
        let callee = callee.deref();
        // `$closure()` (`zend_init_dynamic_call_object` of a closure): the
        // call is built straight from the closure's data.
        if let Some(o) = callee.as_object() {
            if self.push_closure_user_call(o) {
                return Ok(());
            }
            if let Some(mut call) = self.closure_call(o) {
                call.dynamic = true;
                self.push_pending(call);
                return Ok(());
            }
        }
        let mut call = self.resolve_dyn_callable(&callee)?;
        call.dynamic = true;
        self.push_pending(call);
        Ok(())
    }

    /// `ZEND_INIT_DYNAMIC_CALL` of `$cv()` for a variable holding a closure
    /// of a user function, from the dispatch loop's hot-instruction block
    /// (no `SAVE_OPLINE`): [`Vm::op_init_dyn_call`]'s first case without
    /// the generic operand read. Returns `false`, having changed nothing,
    /// for an undefined variable, a reference or anything but such a
    /// closure, and in a frame with an attached symbol table.
    #[inline]
    pub(crate) fn init_closure_call_fast(&mut self, cv: u32) -> bool {
        let Some(frame) = self.frames.last_mut() else {
            std::hint::cold_path();
            return false;
        };
        if frame.symtab_attached() {
            std::hint::cold_path();
            return false;
        }
        // The variable's object is borrowed, not copied: the call takes
        // its own handle (`closure`) from it.
        let (calls, slots, _) = frame.calls_slots_code_mut();
        match slots
            .cvs()
            .get(cv as usize)
            .and_then(crate::vm::CvSlot::get)
            .map(Value::kind)
        {
            Some(Kind::Object(o)) => push_closure_user_call_in(calls, o),
            // `global $c;` leaves the closure behind the lazy global
            // reference: the call goes through it.
            Some(Kind::Reference(r)) => match r.try_borrow() {
                Some(inner) => match inner.kind() {
                    Kind::Object(o) => push_closure_user_call_in(calls, o),
                    _ => false,
                },
                None => false,
            },
            _ => false,
        }
    }

    /// [`Vm::closure_user_call`] as a dynamic call (`$closure()`), the call
    /// built in place in `calls` ([`Vm::push_pending_with`]): only the
    /// handles the call takes from the closure are carried out of its
    /// data, not a whole `PendingCall` returned and pushed (two copies of
    /// 184 bytes). Returns `false`, having pushed nothing, when the object
    /// is not a closure of a user function.
    #[inline]
    fn push_closure_user_call(&mut self, o: &Obj) -> bool {
        push_closure_user_call_in(self.frame_mut().calls_mut(), o)
    }

    /// `zend_init_dynamic_call_string` / `_array`: like
    /// [`Vm::resolve_callable_for_call`], but a `"C::m"` / `["C", "m"]`
    /// callee never borrows the caller's `$this` (a non-static method, or
    /// the `__call` trampoline, "cannot be called statically"), and the
    /// method name of `[$obj, "P::m"]` is looked up whole by the object's
    /// `get_method` handler (an undefined method, or `__call("P::m")`):
    /// only `zend_is_callable_ex` splits such names, for `call_user_func()`
    /// and `Z_PARAM_FUNC`.
    fn resolve_dyn_callable(&mut self, callee: &Value) -> VmResult<PendingCall> {
        let class_method = match callee.kind() {
            Kind::Str(s) => find_double_colon(s.as_bytes()).map(|p| {
                (
                    ZStr::from(&s.as_bytes()[..p]),
                    ZStr::from(&s.as_bytes()[p + 2..]),
                )
            }),
            Kind::Array(a) if a.len() == 2 => {
                let target = a.get(&ArrayKey::Int(0)).map(Value::deref);
                let method = a.get(&ArrayKey::Int(1)).map(Value::deref);
                match (
                    target.as_ref().map(Value::kind),
                    method.as_ref().map(Value::kind),
                ) {
                    (Some(Kind::Str(c)), Some(Kind::Str(m))) => Some((c.clone(), m.clone())),
                    (Some(Kind::Object(o)), Some(Kind::Str(m)))
                        if find_double_colon(m.as_bytes()).is_some() =>
                    {
                        return self.method_call(o, m);
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        let Some((cls_name, m)) = class_method else {
            if let Owned::Object(o) = callee.deref().into_owned() {
                if let Some(c) = self.closure_user_call(&o) {
                    return Ok(c);
                }
            }
            return self.resolve_callable_for_call(callee);
        };
        let cls = self.lookup_class_or_error(&cls_name)?;
        self.static_method_call_ex(&cls, &m, false, false)
    }

    /// Resolves a callable value for a dynamic call (`$f()`).
    pub(crate) fn resolve_callable_for_call(&mut self, callee: &Value) -> VmResult<PendingCall> {
        match callee.kind() {
            Kind::Str(s) => {
                if let Some(p) = find_double_colon(s.as_bytes()) {
                    let cls_name = ZStr::from(&s.as_bytes()[..p]);
                    let m = ZStr::from(&s.as_bytes()[p + 2..]);
                    let cls = self.lookup_class_or_error(&cls_name)?;
                    return self.static_method_call(&cls, &m, false);
                }
                let name = s.as_bytes().strip_prefix(b"\\").unwrap_or(s.as_bytes());
                let f = if name.iter().any(u8::is_ascii_uppercase) {
                    let lc = name.to_ascii_lowercase();
                    self.functions.get(lc.as_slice()).cloned()
                } else {
                    self.functions.get(name).cloned()
                };
                match f {
                    Some(f) => Ok(PendingCall::new(f)),
                    None => Err(self.make_throw(
                        "Error",
                        &format!("Call to undefined function {}()", s.to_string_lossy()),
                    )),
                }
            }
            Kind::Array(a) => {
                if a.len() != 2 {
                    std::hint::cold_path();
                    return Err(
                        self.make_throw("Error", "Array callback must have exactly two elements")
                    );
                }
                let (Some(target), Some(method)) =
                    (a.get(&ArrayKey::Int(0)), a.get(&ArrayKey::Int(1)))
                else {
                    std::hint::cold_path();
                    return Err(
                        self.make_throw("Error", "Array callback has to contain indices 0 and 1")
                    );
                };
                let target = target.deref();
                let method = method.deref();
                // `zend_init_dynamic_call_array`: the target is checked
                // before the method name.
                if !target.ty_in(php_runtime::tymask::OBJECT | php_runtime::tymask::STRING) {
                    std::hint::cold_path();
                    return Err(self.make_throw(
                        "Error",
                        "First array member is not a valid class name or object",
                    ));
                }
                let Owned::Str(m) = method.into_owned() else {
                    std::hint::cold_path();
                    return Err(
                        self.make_throw("Error", "Second array member is not a valid method")
                    );
                };
                match target.into_owned() {
                    Owned::Object(o) => {
                        if let Some(p) = find_double_colon(m.as_bytes()) {
                            // `[$obj, 'parent::m']` split like
                            // `zend_is_callable_ex` does: reached by the
                            // callers that do not resolve through it yet
                            // (`Fiber`) and by [`Vm::call_value`]'s error
                            // path (no parent class).
                            let cn = ZStr::from(&m.as_bytes()[..p]);
                            let mn = ZStr::from(&m.as_bytes()[p + 2..]);
                            let cls = if cn.eq_ignore_ascii_case(b"parent") {
                                object::class_of(&o).parent.clone().ok_or_else(|| {
                                    self.make_throw("Error", "Cannot use \"parent\" when current class scope has no parent")
                                })?
                            } else {
                                self.lookup_class_or_error(&cn)?
                            };
                            let mut c = self.method_call_on(&o, &cls, &mn)?;
                            c.called = Some(object::class_of(&o).clone());
                            return Ok(c);
                        }
                        self.method_call(&o, &m)
                    }
                    Owned::Str(cn) => {
                        let cls = self.lookup_class_or_error(&cn)?;
                        self.static_method_call(&cls, &m, false)
                    }
                    _ => Err(self.make_throw(
                        "Error",
                        "First array member is not a valid class name or object",
                    )),
                }
            }
            Kind::Object(o) => {
                if let Some(c) = self.closure_user_call(o) {
                    return Ok(c);
                }
                if let Some(c) = self.closure_call(o) {
                    return Ok(c);
                }
                let cls = object::class_of(o).clone();
                match cls.magic.invoke.clone() {
                    Some(m) => Ok(PendingCall {
                        this: Some(o.clone()),
                        scope: Some(m.scope()),
                        called: Some(cls),
                        ..PendingCall::new(m.func.clone())
                    }),
                    None => Err(self.make_throw(
                        "Error",
                        &format!(
                            "Object of type {} is not callable",
                            object::display_name(&cls.name)
                        ),
                    )),
                }
            }
            _ => Err(self.make_throw(
                "Error",
                &format!("Value of type {} is not callable", callee.type_name()),
            )),
        }
    }

    /// The object operand of `ZEND_INIT_METHOD_CALL`: for op1 `IS_UNUSED`
    /// (`$this->name()` where the compiler found `$this` guaranteed) the
    /// frame's `$this`, otherwise the operand's value. A frame without one
    /// (a closure nested in a closure that was unbound from its object)
    /// throws as `ZEND_FETCH_THIS` would (as PHP 8.3 did; the handler of 8.5
    /// and master assumes an object, and 8.5 crashes on such a script).
    #[inline]
    pub(crate) fn method_object(&mut self, obj: Operand) -> VmResult<Value> {
        if !matches!(obj, Operand::Unused) {
            return self.read(obj);
        }
        match self.frame().this().cloned() {
            Some(o) => Ok(Value::Object(o)),
            None => Err(self.make_throw("Error", "Using $this when not in object context")),
        }
    }

    /// `ZEND_INIT_METHOD_CALL` with the method name as an operand. A
    /// literal name (`$o->m()`) probes the run-time cache in place
    /// ([`Vm::init_cached_method_call`]); other names, and misses, are read
    /// and take [`Vm::op_init_method_call`].
    pub(crate) fn op_init_method_call_op(&mut self, obj: Value, name: Operand) -> VmResult<()> {
        let obj = match name {
            Operand::Lit(lit) => match self.init_cached_method_call(obj, lit) {
                Ok(()) => return Ok(()),
                Err(obj) => obj,
            },
            _ => obj,
        };
        let n = self.read(name)?;
        self.op_init_method_call(obj, n)
    }

    /// `ZEND_INIT_METHOD_CALL` of `$cv->name()`, `$tmp->name()` (`$this`
    /// fetched by `FetchThis`, a call result, ...) or `$this->name()` (op1
    /// [`Operand::Unused`]) on a run-time cache hit, from the dispatch
    /// loop's hot-instruction block (no `SAVE_OPLINE`): the hit of
    /// [`Vm::init_cached_method_call`] without the generic operand read.
    /// The call's `$this` is a handle of its own, as there: a copy of the
    /// variable's object or of the frame's `$this`, or the temporary's,
    /// moved out of it as the read moves it. `slot` is the instruction's
    /// index (its cache slot). Returns `false`, having changed nothing, for
    /// an undefined variable, a reference or a value that is not an object,
    /// a variable of a frame with an attached symbol table, a frame without
    /// `$this`, a class with a native `get_method` handler or a cache miss.
    #[inline]
    pub(crate) fn init_method_call_fast(&mut self, obj: Operand, lit: u32, slot: usize) -> bool {
        let Some(frame) = self.frames.last_mut() else {
            std::hint::cold_path();
            return false;
        };
        init_method_call_in(frame, obj, lit, slot)
    }

    /// The run-time cache hit of `ZEND_INIT_METHOD_CALL` for the method
    /// named by literal `lit` (`CACHED_POLYMORPHIC_PTR`): the call is pushed
    /// straight from the cached method, `$this` moved in, with the name read
    /// in place from the op array and the calling scope from the current
    /// frame (it executes this op, so it is not a builtin frame and is the
    /// frame [`Vm::scope`] finds). Gives the operand back on a miss, for an
    /// object whose class has a native `get_method` handler, and for a
    /// non-object.
    #[inline]
    fn init_cached_method_call(&mut self, obj: Value, lit: u32) -> Result<(), Value> {
        let o = match obj.try_into_obj() {
            Ok(o) => o,
            Err(obj) => {
                std::hint::cold_path();
                return Err(obj);
            }
        };
        let cls = object::class_of(&o);
        if cls.hooks.as_ref().and_then(|h| h.get_method).is_some() {
            std::hint::cold_path();
            return Err(Value::Object(o));
        }
        let f = self.frame();
        let slot = f.ip().saturating_sub(1);
        let cls_addr = Rc::as_ptr(cls) as usize;
        let scope_addr = f.scope().map_or(0, |s| Rc::as_ptr(s) as usize);

        let hit = method_entry_hit(f.code(), slot, cls_addr, scope_addr, lit);

        if let Some((func, scope, is_static)) = hit {
            let called = cls.clone();
            let this = if is_static { None } else { Some(o) };
            self.push_pending_with(move || PendingCall {
                this,
                scope,
                called: Some(called),
                ..PendingCall::new(func)
            });
            return Ok(());
        }

        let Some(name) = f.code().literals.get(lit as usize).and_then(Value::as_str) else {
            std::hint::cold_path();
            return Err(Value::Object(o));
        };
        if name.eq_ignore_ascii_case(b"__invoke") {
            if let Some(mut call) = self.closure_user_call(&o) {
                call.set_magic_name(Some(ZStr::from("__invoke")));
                self.push_pending(call);
                return Ok(());
            }
        }
        let Some(m) = self.call_bufs.methods.get(cls, f.scope(), name) else {
            std::hint::cold_path();
            return Err(Value::Object(o));
        };
        let called = cls.clone();
        let is_static = m.is_static() && m.flags & flags::STATIC_KEEPS_THIS == 0;
        let entry = MethodCallCacheEntry {
            class_addr: cls_addr,
            scope_addr,
            class: Rc::downgrade(cls),
            method_scope: Some(Rc::downgrade(&m.scope())),
            func: crate::opcode::CachedFunc::new(&m.func),
            is_static,
            name_lit: Some(lit),
            name: name.clone(),
            magic: false,
            accessor: std::cell::Cell::new(0),
        };
        let mut cache = f.code().method_cache.borrow_mut();
        if cache.len() <= slot {
            let size = f.code().ops.len().max(slot + 1);
            crate::rtcache::grow_slots(&mut cache, size, || None);
        }
        // The entry of another class this one replaces becomes the site's
        // second entry ([`method_entry_hit`]).
        if let Some(old) = cache[slot].replace(entry) {
            if old.class_addr != cls_addr {
                let second = second_method_slot(f.code(), slot);
                if cache.len() <= second {
                    crate::rtcache::grow_slots(&mut cache, second + 1, || None);
                }
                cache[second] = Some(old);
            }
        }
        drop(cache);

        self.push_pending(PendingCall {
            this: if is_static { None } else { Some(o) },
            scope: Some(m.scope()),
            called: Some(called),
            ..PendingCall::new(m.func.clone())
        });
        Ok(())
    }

    pub(crate) fn op_init_method_call(&mut self, obj: Value, name: Value) -> VmResult<()> {
        let Owned::Str(name) = name.into_owned() else {
            std::hint::cold_path();
            return Err(self.make_throw("Error", "Method name must be a string"));
        };
        let o = match obj.try_into_obj() {
            Ok(o) => o,
            Err(obj) => {
                std::hint::cold_path();
                return Err(self.make_throw(
                    "Error",
                    &format!(
                        "Call to a member function {}() on {}",
                        name.to_string_lossy(),
                        obj.value_name()
                    ),
                ));
            }
        };
        if name.eq_ignore_ascii_case(b"__invoke") {
            if let Some(mut call) = self.closure_user_call(&o) {
                call.set_magic_name(Some(ZStr::from("__invoke")));
                self.push_pending(call);
                return Ok(());
            }
        }
        let cls = object::class_of(&o);
        let has_get_method = cls.hooks.as_ref().and_then(|h| h.get_method).is_some();
        let slot = self.frame().ip().saturating_sub(1);
        let cls_addr = Rc::as_ptr(cls) as usize;
        let scope = self.frame().scope().cloned();
        let scope_addr = scope.as_ref().map_or(0, |s| Rc::as_ptr(s) as usize);

        let hit = if has_get_method {
            None
        } else {
            if let Some(Some(cached)) = self.frame().code().method_cache.borrow().get(slot) {
                if cached.class_addr == cls_addr
                    && cached.scope_addr == scope_addr
                    && cached.name.as_bytes().eq_ignore_ascii_case(name.as_bytes())
                {
                    cached.func.get().map(|func| {
                        (
                            func,
                            cached
                                .method_scope
                                .as_ref()
                                .and_then(std::rc::Weak::upgrade),
                            cached.is_static,
                            cached.magic,
                        )
                    })
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some((func, method_scope, is_static, magic)) = hit {
            let called = cls.clone();
            let this = if is_static { None } else { Some(o) };
            // A `__call()` trampoline the site already resolved: the walk
            // that answered the same name last time (lower-casing it, the
            // private-method rule, the method-table misses) decided it;
            // the entry carries the trampoline itself.
            let extra = if magic {
                crate::vm::PendingCallExtra::magic(trampoline_name(&name))
            } else {
                None
            };
            self.push_pending(PendingCall {
                this,
                scope: method_scope,
                called: Some(called),
                extra,
                ..PendingCall::new(func)
            });
            return Ok(());
        }
        // A hit in the run-time cache of `ZEND_INIT_METHOD_CALL`: the call
        // is pushed straight from the cached method, `$this` moved in.
        let cls = cls.clone();
        if !has_get_method {
            if let Some(m) = self.call_bufs.methods.get(&cls, scope.as_ref(), &name) {
                let is_static = m.is_static() && m.flags & flags::STATIC_KEEPS_THIS == 0;
                let entry = MethodCallCacheEntry {
                    class_addr: cls_addr,
                    scope_addr,
                    class: Rc::downgrade(&cls),
                    method_scope: Some(Rc::downgrade(&m.scope())),
                    func: crate::opcode::CachedFunc::new(&m.func),
                    is_static,
                    name_lit: match self.frame().code().ops.get(slot) {
                        Some(Op::InitMethodCall {
                            name: Operand::Lit(lit),
                            ..
                        }) => Some(*lit),
                        _ => None,
                    },
                    name: name.clone(),
                    magic: false,
                    accessor: std::cell::Cell::new(0),
                };
                let mut cache = self.frame().code().method_cache.borrow_mut();
                if cache.len() <= slot {
                    let size = self.frame().code().ops.len().max(slot + 1);
                    crate::rtcache::grow_slots(&mut cache, size, || None);
                }
                cache[slot] = Some(entry);
                drop(cache);

                self.push_pending(PendingCall {
                    this: if is_static { None } else { Some(o) },
                    scope: Some(m.scope()),
                    called: Some(cls),
                    ..PendingCall::new(m.func.clone())
                });
                return Ok(());
            }
        }
        let call = self.method_call(&o, &name)?;
        // A plain method, or a `__call()` trampoline the walk just found:
        // both are cached, the entry marked for the trampoline so its hit
        // pushes the called name with it (and so no name-literal path,
        // which would drop that name, takes it).
        let magic = call.is_magic_trampoline();
        if !has_get_method && (call.magic_name().is_none() || magic) {
            let is_static = call.this.is_none();
            let entry = MethodCallCacheEntry {
                class_addr: cls_addr,
                scope_addr,
                class: Rc::downgrade(&cls),
                method_scope: call.scope.as_ref().map(Rc::downgrade),
                func: crate::opcode::CachedFunc::new(&call.func),
                is_static,
                name_lit: match self.frame().code().ops.get(slot) {
                    Some(Op::InitMethodCall {
                        name: Operand::Lit(lit),
                        ..
                    }) => Some(*lit),
                    _ => None,
                },
                name,
                magic,
                accessor: std::cell::Cell::new(0),
            };
            let mut cache = self.frame().code().method_cache.borrow_mut();
            if cache.len() <= slot {
                let size = self.frame().code().ops.len().max(slot + 1);
                crate::rtcache::grow_slots(&mut cache, size, || None);
            }
            cache[slot] = Some(entry);
        }
        self.push_pending(call);
        Ok(())
    }

    /// Whether `scope` may call method `m`.
    pub(crate) fn can_access_method(&self, m: &Method, scope: Option<&Rc<Class>>) -> bool {
        match m.visibility() {
            flags::PUBLIC => true,
            flags::PRIVATE => scope.is_some_and(|s| Rc::ptr_eq(s, &m.scope())),
            _ => {
                let Some(s) = scope else {
                    return false;
                };
                let root = m.proto_scope.upgrade().unwrap_or_else(|| m.scope());
                s.is_subclass_of(&root) || root.is_subclass_of(s) || {
                    let ms = m.scope();
                    s.is_subclass_of(&ms) || ms.is_subclass_of(s)
                }
            }
        }
    }

    /// Prepares `$obj->name()`.
    pub(crate) fn method_call(&mut self, o: &Obj, name: &ZStr) -> VmResult<PendingCall> {
        let cls = object::class_of(o).clone();
        // Native `get_method` handler (e.g. SPL's "wasn't initialized
        // properly" check before any method runs).
        if let Some(f) = cls.hooks.as_ref().and_then(|h| h.get_method) {
            f(self, o, name)?;
        }
        if name.eq_ignore_ascii_case(b"__invoke") {
            if let Some(mut call) = self.closure_user_call(o) {
                call.set_magic_name(Some(ZStr::from("__invoke")));
                return Ok(call);
            }
        }
        // The run-time cache of `ZEND_INIT_METHOD_CALL`.
        let scope = self.scope();
        if let Some(m) = self.call_bufs.methods.get(&cls, scope.as_ref(), name) {
            return Ok(self.pending_for_method(&m, Some(o.clone()), cls));
        }
        self.method_call_on(o, &cls, name)
    }

    fn method_call_on(&mut self, o: &Obj, cls: &Rc<Class>, name: &ZStr) -> VmResult<PendingCall> {
        let scope = self.scope();
        // The name lower-cased on the stack (the method tables' keys): a
        // call `__call()` answers is never cached, so this runs on each one.
        let mut buf = [0u8; 64];
        let long;
        let lc: &[u8] = if !name.as_bytes().iter().any(u8::is_ascii_uppercase) {
            name.as_bytes()
        } else if let Some(dst) = buf.get_mut(..name.len()) {
            for (d, s) in dst.iter_mut().zip(name.as_bytes()) {
                *d = s.to_ascii_lowercase();
            }
            dst
        } else {
            long = name.to_ascii_lowercase();
            long.as_bytes()
        };
        // Only a lookup for the object's own class is cached: the private
        // method rule below depends on it.
        let cacheable = Rc::ptr_eq(cls, object::class_of(o));
        // A private method of the calling scope takes precedence.
        if let Some(s) = &scope {
            if let Some(m) = s.methods.get(lc) {
                if m.visibility() == flags::PRIVATE
                    && Rc::ptr_eq(&m.scope(), s)
                    && object::class_of(o).is_subclass_of(s)
                {
                    if cacheable {
                        self.call_bufs.methods.insert(cls, Some(s), name, m);
                    }
                    return Ok(self.pending_for_method(
                        m,
                        Some(o.clone()),
                        object::class_of(o).clone(),
                    ));
                }
            }
        }
        if let Some(m) = cls.methods.get(lc).cloned() {
            if self.can_access_method(&m, scope.as_ref()) {
                if cacheable {
                    self.call_bufs.methods.insert(cls, scope.as_ref(), name, &m);
                }
                return Ok(self.pending_for_method(
                    &m,
                    Some(o.clone()),
                    object::class_of(o).clone(),
                ));
            }
            if let Some(callm) = cls.magic.call.clone() {
                return Ok(self.magic_call(&callm, Some(o.clone()), cls.clone(), name));
            }
            let vis = if m.visibility() == flags::PRIVATE {
                "private"
            } else {
                "protected"
            };
            // `zend_bad_method_call`: the method's declaring scope and the
            // name as spelled by the caller.
            return Err(self.make_throw(
                "Error",
                &format!(
                    "Call to {vis} method {}::{}() from {}",
                    m.scope().name.to_string_lossy(),
                    name.to_string_lossy(),
                    scope_display(scope.as_ref())
                ),
            ));
        }
        if let Some(mut c) = self.closure_method_call(o, lc) {
            c.set_magic_name(Some(ZStr::from("__invoke")));
            return Ok(c);
        }
        if let Some(callm) = cls.magic.call.clone() {
            return Ok(self.magic_call(&callm, Some(o.clone()), cls.clone(), name));
        }
        if let Some(m) = self.extra_method(o, cls, name) {
            return Ok(self.pending_for_method(&m, Some(o.clone()), object::class_of(o).clone()));
        }
        Err(self.make_throw(
            "Error",
            &format!(
                "Call to undefined method {}::{}()",
                object::display_name(&cls.name),
                name.to_string_lossy()
            ),
        ))
    }

    /// The rest of an object's `get_method` handler once
    /// `zend_std_get_method` found nothing ([`ClassHooks::extra_method`],
    /// e.g. PDO's driver methods): asked only for the object's own class
    /// and when that class has no `__call` (whose trampoline
    /// `zend_std_get_method` would have returned).
    ///
    /// [`ClassHooks::extra_method`]: crate::ext::ClassHooks::extra_method
    #[cold]
    #[inline(never)]
    pub(crate) fn extra_method(
        &mut self,
        o: &Obj,
        cls: &Rc<Class>,
        name: &ZStr,
    ) -> Option<Rc<Method>> {
        if !Rc::ptr_eq(cls, object::class_of(o)) || cls.magic.call.is_some() {
            return None;
        }
        let f = cls.hooks.as_ref().and_then(|h| h.extra_method)?;
        f(self, o, name)
    }

    fn pending_for_method(
        &self,
        m: &Rc<Method>,
        this: Option<Obj>,
        called: Rc<Class>,
    ) -> PendingCall {
        let is_static = m.is_static() && m.flags & flags::STATIC_KEEPS_THIS == 0;
        PendingCall {
            this: if is_static { None } else { this },
            scope: Some(m.scope()),
            called: Some(called),
            ..PendingCall::new(m.func.clone())
        }
    }

    /// `X::__construct()` on an inaccessible private constructor
    /// (`ZEND_INIT_STATIC_METHOD_CALL` with an unused op2): "Cannot call
    /// private `X::`__`construct()`" unless `$this` is exactly the constructor's
    /// class.
    #[cold]
    fn private_ctor_call_error(
        &mut self,
        cls: &Rc<Class>,
        m: &Method,
        this: Option<&Obj>,
        lc: &ZStr,
    ) -> Option<Throw> {
        if lc.as_bytes() != b"__construct" || m.visibility() != flags::PRIVATE {
            return None;
        }
        if this.is_some_and(|t| Rc::ptr_eq(object::class_of(t), &m.scope())) {
            return None;
        }
        Some(self.make_throw(
            "Error",
            &format!(
                "Cannot call private {}::__construct()",
                object::display_name(&cls.name)
            ),
        ))
    }

    fn magic_call(
        &self,
        m: &Rc<Method>,
        this: Option<Obj>,
        called: Rc<Class>,
        name: &ZStr,
    ) -> PendingCall {
        PendingCall {
            this,
            scope: Some(m.scope()),
            called: Some(called),
            extra: crate::vm::PendingCallExtra::magic(trampoline_name(name)),
            ..PendingCall::new(m.func.clone())
        }
    }

    /// Prepares `Class::name()`.
    pub(crate) fn static_method_call(
        &mut self,
        cls: &Rc<Class>,
        name: &ZStr,
        forward: bool,
    ) -> VmResult<PendingCall> {
        self.static_method_call_ex(cls, name, forward, true)
    }

    /// [`Vm::static_method_call`]; `use_this: false` is a dynamic call's
    /// `zend_std_get_static_method` without object forwarding.
    #[allow(clippy::too_many_lines)] // zend_std_get_static_method, one lookup order
    fn static_method_call_ex(
        &mut self,
        cls: &Rc<Class>,
        name: &ZStr,
        forward: bool,
        use_this: bool,
    ) -> VmResult<PendingCall> {
        let scope = self.scope();
        let (this, cur_called) = if self.zend_on_top() {
            // The innermost user frame is on C's ops: its `EX(This)`.
            // SAFETY: the chain of live frames on C's ops.
            unsafe {
                (
                    crate::zend_execute::frame_user_this(self.current_execute_data),
                    crate::zend_execute::frame_called(self, self.current_execute_data),
                )
            }
        } else {
            let f = self
                .frames
                .iter()
                .rev()
                .find(|f| f.kind() != FrameKind::Builtin);
            (
                f.and_then(|f| f.this().cloned()),
                f.and_then(|f| f.called().cloned()),
            )
        };
        let lc = if name.as_bytes().iter().any(u8::is_ascii_uppercase) {
            name.to_ascii_lowercase()
        } else {
            name.clone()
        };
        let found = cls.methods.get(&lc).cloned();
        let m = match found {
            Some(m) if self.can_access_method(&m, scope.as_ref()) => m,
            other => {
                if let Some(m) = &other {
                    if let Some(e) = self.private_ctor_call_error(cls, m, this.as_ref(), &lc) {
                        return Err(e);
                    }
                }
                // __call in object context, else __callStatic
                // (`get_static_method_fallback`): the top-level `__call()`
                // of `$this`'s class is favoured over the named class's.
                if let Some(t) = &this {
                    if cls.magic.call.is_some() && object::class_of(t).is_subclass_of(cls) {
                        if let Some(callm) = object::class_of(t).magic.call.clone() {
                            if !use_this {
                                // The (non-static) trampoline needs `$this`.
                                return Err(self.make_throw(
                                    "Error",
                                    &format!(
                                        "Non-static method {}::{}() cannot be called statically",
                                        object::display_name(&callm.scope().name),
                                        name.to_string_lossy()
                                    ),
                                ));
                            }
                            return Ok(self.magic_call(
                                &callm,
                                Some(t.clone()),
                                object::class_of(t).clone(),
                                name,
                            ));
                        }
                    }
                }
                if let Some(cs) = cls.magic.call_static.clone() {
                    // `zend_get_call_trampoline_func` copies
                    // `ZEND_ACC_ABSTRACT`: an interface's or abstract
                    // class's `__callStatic` cannot be called (GH-17718).
                    if cs.is_abstract() {
                        std::hint::cold_path();
                        return Err(self.abstract_method_error(&cs.scope(), name));
                    }
                    // The trampoline forwards the called scope like a
                    // resolved static method would.
                    let called = forwarded_called(cur_called, cls, forward);
                    return Ok(self.magic_call(&cs, None, called, name));
                }
                return Err(match other {
                    Some(m) => {
                        let vis = if m.visibility() == flags::PRIVATE {
                            "private"
                        } else {
                            "protected"
                        };
                        self.make_throw(
                            "Error",
                            &format!(
                                "Call to {vis} method {}::{}() from {}",
                                m.scope().name.to_string_lossy(),
                                name.to_string_lossy(),
                                scope_display(scope.as_ref())
                            ),
                        )
                    }
                    None => self.make_throw(
                        "Error",
                        &format!(
                            "Call to undefined method {}::{}()",
                            object::display_name(&cls.name),
                            name.to_string_lossy()
                        ),
                    ),
                });
            }
        };
        if m.is_abstract() {
            std::hint::cold_path();
            return Err(self.abstract_method_error(&m.scope(), &m.name));
        }
        if m.is_static() {
            let called = forwarded_called(cur_called, cls, forward);
            return Ok(PendingCall {
                scope: Some(m.scope()),
                called: Some(called),
                ..PendingCall::new(m.func.clone())
            });
        }
        // Non-static method: needs a compatible $this.
        if let Some(t) = this.filter(|_| use_this) {
            if object::class_of(&t).is_subclass_of(cls) {
                let called = object::class_of(&t).clone();
                return Ok(PendingCall {
                    this: Some(t),
                    scope: Some(m.scope()),
                    called: Some(called),
                    ..PendingCall::new(m.func.clone())
                });
            }
        }
        Err(self.make_throw(
            "Error",
            &format!(
                "Non-static method {}::{}() cannot be called statically",
                object::display_name(&m.scope().name),
                m.name
            ),
        ))
    }

    /// `zend_abstract_method_call`.
    #[cold]
    fn abstract_method_error(&mut self, scope: &Class, name: &ZStr) -> Throw {
        self.make_throw(
            "Error",
            &format!(
                "Cannot call abstract method {}::{}()",
                object::display_name(&scope.name),
                name.to_string_lossy()
            ),
        )
    }

    /// `ZEND_INIT_STATIC_METHOD_CALL` of `self::name()`, `parent::name()`
    /// or `static::name()` on a hit in the op's own monomorphic slot
    /// (php-src's `CACHED_PTR(opline->result.num) == ce`, then `fbc` from
    /// the next slot): the op's [`OpArray::method_cache`] entry remembers
    /// the class the spec resolved to, the calling scope and the method
    /// [`Vm::static_call_hit`] found for that pair
    /// ([`Vm::cache_relative_static_site`]), so a hit is two address
    /// compares where the member cache searched its entries, checked the
    /// access and upgraded the method. The call is then set up as that hit
    /// sets it up: a static method gets the frame's called scope when that
    /// is a subclass of the resolved class (`self::`, `parent::` and
    /// `static::` forward it), else the class; an instance method the
    /// frame's `$this` when its class is one. Returns `false`, having
    /// pushed nothing, on a miss, a released method, and an instance
    /// method without such a `$this` (the generic path raises the error).
    ///
    /// [`OpArray::method_cache`]: crate::opcode::OpArray::method_cache
    #[inline]
    fn init_relative_static_call_cached(&mut self, spec: &ClassSpec, lit: u32) -> bool {
        let Some(f) = self.frames.last_mut() else {
            std::hint::cold_path();
            return false;
        };
        if f.kind() == FrameKind::Builtin {
            std::hint::cold_path();
            return false;
        }
        let slot = f.ip().wrapping_sub(1);
        init_relative_static_in(f, spec, lit, slot)
    }

    /// Fills the monomorphic slot of the running `self::name()` /
    /// `parent::name()` / `static::name()` op
    /// ([`Vm::init_relative_static_call_cached`]) from `hit`, the member
    /// cache's hit for the class the spec resolves to and the calling
    /// scope: only a pair the member cache already resolved (an accessible,
    /// non-abstract method found by name in a class that is not a trait,
    /// `Vm::static_call_fill`), which the same pair resolves to for good.
    #[cold]
    #[inline(never)]
    fn cache_relative_static_site(
        &self,
        spec: &ClassSpec,
        lit: u32,
        hit: &crate::rtcache::StaticCallHit,
    ) {
        let f = self.frame();
        let (Some(cls), Some(Kind::Str(name))) = (
            relative_spec_class(f, spec),
            f.code().literals.get(lit as usize).map(Value::kind),
        ) else {
            return;
        };
        let slot = f.ip().wrapping_sub(1);
        if slot >= f.code().ops.len() {
            return;
        }
        let entry = MethodCallCacheEntry {
            class_addr: Rc::as_ptr(cls) as usize,
            scope_addr: f.scope().map_or(0, |s| Rc::as_ptr(s) as usize),
            class: Rc::downgrade(cls),
            method_scope: Some(Rc::downgrade(&hit.scope)),
            func: crate::opcode::CachedFunc::new(&hit.func),
            is_static: hit.this.is_none(),
            name_lit: Some(lit),
            name: name.clone(),
            magic: false,
            accessor: std::cell::Cell::new(0),
        };
        let Ok(mut cache) = f.code().method_cache.try_borrow_mut() else {
            return;
        };
        if cache.len() <= slot {
            let size = f.code().ops.len();
            crate::rtcache::grow_slots(&mut cache, size, || None);
        }
        cache[slot] = Some(entry);
    }

    pub(crate) fn op_init_static_call(&mut self, class: &ClassSpec, name: Operand) -> VmResult<()> {
        let is_literal = matches!(class, ClassSpec::Named(_)) && matches!(name, Operand::Lit(_));
        if is_literal {
            if let Some((func, scope, called)) = self.static_site_cached() {
                self.push_pending_with(move || PendingCall {
                    scope,
                    called,
                    ..PendingCall::new(func)
                });
                return Ok(());
            }
        }
        let relative = match (class, name) {
            (ClassSpec::SelfClass | ClassSpec::Parent | ClassSpec::Static, Operand::Lit(lit)) => {
                if self.init_relative_static_call_cached(class, lit) {
                    return Ok(());
                }
                Some(lit)
            }
            _ => None,
        };
        // The op's run-time cache slot (see `rtcache`).
        if let Some(hit) = self.static_call_hit(class, name) {
            if let Some(lit) = relative {
                self.cache_relative_static_site(class, lit, &hit);
            }
            // The literal's entry is shared by every site naming the
            // method: a site that first runs after another one filled it
            // takes its own slot here (the one the tape's prepared static
            // call reads), as the resolution below would.
            if is_literal
                && hit.this.is_none()
                && !hit.called.is_trait()
                && hit.func.flags() & flags::VISIBILITY == flags::PUBLIC
            {
                self.cache_static_site(&hit.func, Some(&hit.scope), Some(&hit.called));
            }
            let crate::rtcache::StaticCallHit {
                func,
                this,
                scope,
                called,
            } = hit;
            self.push_pending_with(move || PendingCall {
                this,
                scope: Some(scope),
                called: Some(called),
                ..PendingCall::new(func)
            });
            return Ok(());
        }
        let name_op = name;
        let forward = matches!(
            class,
            ClassSpec::SelfClass | ClassSpec::Parent | ClassSpec::Static
        );
        // The class is fetched before the method name operand is read
        // (FETCH_CLASS / INIT_STATIC_METHOD_CALL).
        let cls = self.resolve_class_spec(class)?;
        let Owned::Str(name) = self.read(name)?.into_owned() else {
            std::hint::cold_path();
            return Err(self.make_throw("Error", "Method name must be a string"));
        };
        // `X::__construct()` compiles to `ZEND_INIT_STATIC_METHOD_CALL` with
        // an unused method operand: it calls `ce->constructor`, never a
        // `__callStatic` fallback.
        if cls.magic.construct.is_none() && name.as_bytes().eq_ignore_ascii_case(b"__construct") {
            std::hint::cold_path();
            return Err(self.make_throw("Error", "Cannot call constructor"));
        }
        let call = self.static_method_call(&cls, &name, forward)?;
        self.static_call_fill(class, name_op, &cls, &call);
        if is_literal
            && call.this.is_none()
            && call.magic_name().is_none()
            && !cls.is_trait()
            && call.func.flags() & flags::VISIBILITY == flags::PUBLIC
        {
            self.cache_static_site(&call.func, call.scope.as_ref(), call.called.as_ref());
        }
        self.static_trait_method_deprecation(&cls, &name, &call)?;
        self.push_pending(call);
        Ok(())
    }

    /// `zend_std_get_static_method`'s deprecation of a static call to a
    /// trait's method (or its `__callStatic` trampoline), which is scoped
    /// to the trait itself.
    pub(crate) fn static_trait_method_deprecation(
        &mut self,
        cls: &Rc<Class>,
        name: &ZStr,
        call: &PendingCall,
    ) -> VmResult<()> {
        if !cls.is_trait() {
            return Ok(());
        }
        let fname = match call.magic_name() {
            Some(n) => n.clone(),
            None => cls
                .find_method(name.as_bytes())
                .map_or_else(|| name.clone(), |m| m.name.clone()),
        };
        self.error(
            crate::errors::level::DEPRECATED,
            &format!(
                "Calling static trait method {}::{fname} is deprecated, it should only be called on a class using the trait",
                object::display_name(&cls.name)
            ),
        )
    }

    /// `new`: creates the object, stores it and starts the constructor call.
    #[inline]
    pub(crate) fn op_new(&mut self, class: &ClassSpec, dst: u32) -> VmResult<bool> {
        let cls = self.resolve_class_spec(class)?;
        if cls.magic.construct.is_none() {
            let skip = match self
                .frame()
                .code()
                .ops
                .get(self.frame().ip().saturating_sub(1))
            {
                Some(Op::New { skip, .. }) => *skip,
                _ => match self.frame().code().ops.get(self.frame().ip()) {
                    Some(Op::New { skip, .. }) => *skip,
                    _ => 0,
                },
            };
            if skip != 0 {
                let o = self.instantiate(&cls)?;
                if let Some(hooks) = &cls.hooks {
                    if let Some(f) = hooks.get_constructor {
                        f(self, &o)?;
                    }
                }
                self.set_tmp(dst, Value::Object(o));
                return Ok(false);
            }
        }
        let o = self.instantiate(&cls)?;
        if cls.magic.construct.is_none() {
            if let Some(hooks) = &cls.hooks {
                if let Some(f) = hooks.get_constructor {
                    f(self, &o)?;
                }
            }
            // A constructor-less class still evaluates positional arguments and
            // rejects named arguments, without declaring a reflected constructor.
            let func = Func::Builtin(NO_CTOR.with(Rc::clone));
            let mut call = PendingCall::new(func);
            call.is_ctor = true;
            // Never called; marks the object constructor-failed when an
            // argument throws (`ZEND_LIVE_NEW`).
            call.this = Some(o.clone());
            self.set_tmp(dst, Value::Object(o));
            self.push_pending(call);
            return Ok(true);
        }
        self.set_tmp(dst, Value::Object(o.clone()));
        if let Some(hooks) = &cls.hooks {
            if let Some(f) = hooks.get_constructor {
                f(self, &o)?;
            }
        }
        let ctor = cls.magic.construct.as_ref().unwrap();
        // `zend_std_get_constructor` checks the scope only for a
        // non-public constructor.
        if ctor.visibility() != flags::PUBLIC {
            self.check_ctor_access(ctor, &o)?;
        }
        let is_static = ctor.is_static() && ctor.flags & flags::STATIC_KEEPS_THIS == 0;
        let scope = if std::rc::Weak::as_ptr(&ctor.scope) == Rc::as_ptr(&cls) {
            Some(cls.clone())
        } else {
            Some(ctor.scope())
        };
        let ctor_func = ctor.func.clone();
        // `ZEND_NEW` writes the constructor's call frame straight into the
        // VM stack: built in place, the call is not copied on the way.
        self.push_pending_with(move || PendingCall {
            this: if is_static { None } else { Some(o) },
            scope,
            called: Some(cls),
            is_ctor: true,
            ..PendingCall::new(ctor_func)
        });
        Ok(true)
    }

    /// The constructor's call `new` begins for object `o` of `cls`
    /// (`get_constructor`: the access check of a non-public one), `None`
    /// for a class without one (`ZEND_NEW` on C's ops).
    pub(crate) fn constructor_call(
        &mut self,
        cls: &Rc<Class>,
        o: &Obj,
    ) -> VmResult<Option<PendingCall>> {
        let Some(ctor) = cls.magic.construct.clone() else {
            return Ok(None);
        };
        if ctor.visibility() != flags::PUBLIC {
            self.check_ctor_access(&ctor, o)?;
        }
        let is_static = ctor.is_static() && ctor.flags & flags::STATIC_KEEPS_THIS == 0;
        let scope = if std::rc::Weak::as_ptr(&ctor.scope) == Rc::as_ptr(cls) {
            Some(cls.clone())
        } else {
            Some(ctor.scope())
        };
        Ok(Some(PendingCall {
            this: if is_static { None } else { Some(o.clone()) },
            scope,
            called: Some(cls.clone()),
            is_ctor: true,
            ..PendingCall::new(ctor.func.clone())
        }))
    }

    /// The scope check of a non-public constructor called by `new`.
    #[cold]
    #[inline(never)]
    fn check_ctor_access(&mut self, ctor: &Method, o: &Obj) -> VmResult<()> {
        let scope = self.scope();
        if !self.can_access_method(ctor, scope.as_ref()) {
            // zend_std_get_constructor: zend_object_store_ctor_failed()
            // (GH-14456), so the destructor never runs.
            let d = object::data(o);
            d.flags.set(d.flags.get() | object::oflags::DESTRUCTED);
            let vis = if ctor.visibility() == flags::PRIVATE {
                "private"
            } else {
                "protected"
            };
            return Err(self.make_throw(
                "Error",
                &format!(
                    "Call to {vis} {}::{}() from {}",
                    ctor.scope().name.to_string_lossy(),
                    ctor.name,
                    scope_display(scope.as_ref())
                ),
            ));
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // SEND
    // ------------------------------------------------------------------

    pub(crate) fn arg_position(&mut self, name: &ZStr) -> VmResult<Option<usize>> {
        let call = self.frame().calls().last().expect("pending call");
        if call.is_magic_trampoline() {
            return Ok(None);
        }
        let params = call.func.params();
        if let Some(p) = params.iter().position(|p| p.name == *name && !p.variadic) {
            return Ok(Some(p));
        }
        if call.func.is_variadic() {
            return Ok(None);
        }
        Err(self.make_throw(
            "Error",
            &format!("Unknown named parameter ${}", name.to_string_lossy()),
        ))
    }

    #[inline(always)]
    #[allow(dead_code)]
    pub(crate) fn op_send_val(&mut self, v: Value) -> VmResult<()> {
        let frame = self.frames.last_mut().expect("active frame");
        let call = frame.calls_mut().last_mut().expect("pending call");
        let arg_idx = call.arg_count();
        let by_val =
            !call.is_magic_trampoline() && !call.has_named && !call.func.arg_by_ref(arg_idx);
        if by_val {
            // `ZEND_SEND_VAL`: the next argument slot.
            call.push_arg(v);
            return Ok(());
        }
        let pos = Some(arg_idx);
        let by_ref = {
            let magic = call.is_magic_trampoline();
            !magic && call.func.arg_by_ref(arg_idx)
        };
        if by_ref {
            std::hint::cold_path();
            return Err(self.not_passable_by_reference(pos));
        }
        self.push_arg(pos, None, v)
    }

    /// `ZEND_SEND_VAL` / `ZEND_SEND_VAR` of a positional by-value argument
    /// into the pending call's inline buffer, from the dispatch loop's
    /// hot-instruction block (no `SAVE_OPLINE`): a literal, a temporary
    /// (a call result included) or a defined compiled variable, possibly
    /// named by a plain `$cv` place, of a frame without an attached symbol
    /// table, for a call that is not a `__call` trampoline, has had no
    /// named argument and has inline room. That is [`Vm::op_send`]'s own
    /// fast path for these operands, which cannot warn, throw or run code;
    /// returns `false`, having changed nothing, for everything else.
    #[inline]
    pub(crate) fn send_fast(&mut self, src: &ArgSrc) -> bool {
        let Some(frame) = self.frames.last_mut() else {
            std::hint::cold_path();
            return false;
        };
        send_in(frame, src)
    }

    pub(crate) fn op_send(&mut self, src: &ArgSrc, name: Option<ZStr>) -> VmResult<()> {
        // Fast path: a positional by-value argument of an ordinary call
        // (the general path below computes the same thing in more steps).
        if name.is_none() {
            let by_val = {
                let frame = self.frames.last_mut().expect("active frame");
                let symtab_attached = frame.symtab_attached();
                let (calls, slots, code) = frame.calls_slots_code_mut();
                let call = calls.last_mut().expect("pending call");
                let arg_idx = call.arg_count();
                let by_val = !call.is_magic_trampoline()
                    && !call.has_named
                    && !call.func.arg_by_ref(arg_idx);
                if by_val {
                    let v = match src {
                        ArgSrc::Val(Operand::Lit(i)) => Some(code.literals[*i as usize].clone()),
                        ArgSrc::Val(Operand::Tmp(t)) | ArgSrc::CallResult(Operand::Tmp(t)) => Some(
                            match std::mem::take(&mut slots.tmps_mut()[*t as usize]).into_owned() {
                                Owned::Reference(r) => r.get(),
                                v => Value::from(v),
                            },
                        ),
                        ArgSrc::Val(Operand::Cv(cv)) if !symtab_attached => {
                            send_cv_value(slots, *cv)
                        }
                        ArgSrc::Place(pid) if !symtab_attached => code
                            .places
                            .get(*pid as usize)
                            .and_then(|p| match (&p.base, p.segs.is_empty()) {
                                (crate::opcode::PlaceBase::Cv(cv), true) => Some(*cv),
                                _ => None,
                            })
                            .and_then(|cv| send_cv_value(slots, cv)),
                        _ => None,
                    };
                    if let Some(v) = v {
                        // `ZEND_SEND_VAL` / `ZEND_SEND_VAR`: the next argument slot.
                        call.push_arg(v);
                        return Ok(());
                    }
                }
                by_val
            };
            if by_val {
                let v = match src {
                    ArgSrc::Val(op) => self.read(*op)?,
                    ArgSrc::CallResult(op) => self.read_raw(*op)?.deref(),
                    // `ZEND_SEND_VAR` of a plain compiled variable (`f($x)`):
                    // read here, without entering the place walk.
                    ArgSrc::Place(pid) => match self.plain_cv_place(*pid) {
                        Some(cv) => self.read_cv(cv)?,
                        None => self.send_place_read(*pid)?,
                    },
                    ArgSrc::TempPlace(pid) => self.send_place_read(*pid)?,
                };
                let frame = self.frames.last_mut().expect("active frame");
                let call = frame.calls_mut().last_mut().expect("pending call");
                // `ZEND_SEND_VAL`: the next argument slot.
                call.push_arg(v);
                return Ok(());
            }
        }
        let pos = match &name {
            Some(n) => self.arg_position(n)?,
            None => Some(
                self.frame()
                    .calls()
                    .last()
                    .expect("pending call")
                    .arg_count(),
            ),
        };
        let by_ref = {
            let call = self.frame().calls().last().expect("pending call");
            let magic = call.is_magic_trampoline();
            !magic && pos.is_some_and(|p| call.func.arg_by_ref(p))
                || (!magic && pos.is_none() && call.func.arg_by_ref(call.func.params().len()))
        };
        // ZEND_ARG_SEND_PREFER_REF: by reference when possible, else by
        // value without complaint.
        let prefer_ref = by_ref && {
            let call = self.frame().calls().last().expect("pending call");
            let ps = call.func.params();
            pos.and_then(|p| ps.get(p).or_else(|| ps.last().filter(|l| l.variadic)))
                .is_some_and(|x| x.promote & crate::opcode::PREFER_REF != 0)
        };
        let value = self.send_value(src, pos, by_ref, prefer_ref)?;
        self.push_arg(pos, name, value)
    }

    /// A by-value argument place of the current frame (`ZEND_FETCH_*_R`
    /// or `_FUNC_ARG` for a by-value parameter, then `ZEND_SEND_VAR`): the
    /// specialised fetch ops' hit ([`Frame::send_place_hit`]), else the
    /// place walk with its diagnostics.
    #[inline]
    fn send_place_read(&mut self, pid: crate::opcode::PlaceId) -> VmResult<Value> {
        if let Some(v) = self.frames.last_mut().and_then(|f| f.send_place_hit(pid)) {
            return Ok(v);
        }
        self.place_fetch(pid, FetchMode::Read)
    }

    /// The compiled variable that place `pid` of the current frame names,
    /// when the place is a plain one (`$x`, no dimension or property): what
    /// [`Vm::place_fetch`] reads with [`Vm::read_cv`] in `Read` mode.
    #[inline]
    fn plain_cv_place(&self, pid: crate::opcode::PlaceId) -> Option<u32> {
        let p = self.frame().code().places.get(pid as usize)?;
        match (&p.base, p.segs.is_empty()) {
            (crate::opcode::PlaceBase::Cv(cv), true) => Some(*cv),
            _ => None,
        }
    }
}

#[inline(always)]
#[allow(dead_code)]
fn deref_cv(s: Option<&Value>) -> Option<Value> {
    match s.map(|v| (v, v.kind())) {
        Some((_, Kind::Reference(r))) => Some(r.get()),
        Some((v, _)) => Some(v.clone()),
        None => None,
    }
}

impl Vm {
    /// The value the general path of [`Vm::op_send`] sends for the argument
    /// at `pos`: read by value, or as a reference for a by-reference
    /// parameter (`ZEND_SEND_REF`, `ZEND_SEND_VAR_NO_REF`,
    /// `ZEND_SEND_FUNC_ARG`), with the errors of a value that cannot become
    /// one.
    fn send_value(
        &mut self,
        src: &ArgSrc,
        pos: Option<usize>,
        by_ref: bool,
        prefer_ref: bool,
    ) -> VmResult<Value> {
        Ok(match src {
            ArgSrc::Val(op) => {
                let v = self.read(*op)?;
                if by_ref && !prefer_ref {
                    std::hint::cold_path();
                    return Err(self.not_passable_by_reference(pos));
                }
                v
            }
            ArgSrc::CallResult(op) => {
                let v = self.read_raw(*op)?;
                if by_ref {
                    match v.into_owned() {
                        Owned::Reference(r) => Value::Reference(r),
                        other if prefer_ref => Value::from(other),
                        other => {
                            let other = Value::from(other);
                            self.notice("Only variables should be passed by reference")?;
                            Value::Reference(PhpRef::new(other))
                        }
                    }
                } else {
                    v.deref()
                }
            }
            ArgSrc::Place(pid) => {
                let globals = {
                    let frame = self.frames.last().ok_or(Throw::Fatal)?;
                    let p = frame.code().places.get(*pid as usize).ok_or(Throw::Fatal)?;
                    matches!(p.base, crate::opcode::PlaceBase::GlobalsArray) && p.segs.is_empty()
                };
                if by_ref && globals && !prefer_ref {
                    std::hint::cold_path();
                    return Err(self.not_passable_by_reference(pos));
                }
                if by_ref && !globals {
                    Value::Reference(self.place_make_ref(*pid)?)
                } else {
                    self.place_fetch(*pid, FetchMode::Read)?
                }
            }
            ArgSrc::TempPlace(pid) => {
                if by_ref {
                    // zend_use_tmp_in_write_context_helper
                    return Err(self
                        .make_throw("Error", "Cannot use temporary expression in write context"));
                }
                self.place_fetch(*pid, FetchMode::Read)?
            }
        })
    }

    /// `zend_cannot_pass_by_reference`: the Error for a value sent to the
    /// by-reference parameter at `pos` (`None`: the variadic one) of the
    /// pending call.
    #[cold]
    fn not_passable_by_reference(&mut self, pos: Option<usize>) -> Throw {
        let Some(call) = self.frames.last().and_then(|f| f.calls().last()).cloned() else {
            return Throw::Fatal;
        };
        let p = pos.unwrap_or_else(|| call.func.params().len().saturating_sub(1));
        let pname = call
            .func
            .params()
            .get(p)
            .filter(|p| !p.variadic)
            .map_or_else(String::new, |x| format!(" (${})", x.name));
        let fname = self.func_display(&call.func, call.scope.as_ref());
        self.make_throw(
            "Error",
            &format!(
                "{fname}(): Argument #{}{pname} could not be passed by reference",
                p + 1
            ),
        )
    }

    fn push_arg(&mut self, pos: Option<usize>, name: Option<ZStr>, value: Value) -> VmResult<()> {
        self.push_arg_ex(pos, name, value, false)
    }

    /// [`Vm::push_arg`]; `unpacked`: a positional element of a
    /// `ZEND_SEND_UNPACK` after a named argument of an earlier one
    /// (`f(...['a' => 1], ...[2])`), which php-src appends at the call's
    /// argument count (its "positional after named" check only covers the
    /// elements of one unpack, `send_unpacked`).
    fn push_arg_ex(
        &mut self,
        pos: Option<usize>,
        name: Option<ZStr>,
        value: Value,
        unpacked: bool,
    ) -> VmResult<()> {
        let frame = self.frames.last_mut().expect("active frame");
        let call = frame.calls_mut().last_mut().expect("pending call");
        match (pos, name) {
            (Some(p), Some(n)) => {
                call.has_named = true;
                if call.args.len() > p && call.args[p].is_def() {
                    let what = if call
                        .pfa()
                        .is_some_and(|x| x.placeholders.get(p).copied().unwrap_or(false))
                    {
                        "placeholder"
                    } else {
                        "argument"
                    };
                    return Err(self.make_throw(
                        "Error",
                        &format!(
                            "Named parameter ${} overwrites previous {what}",
                            n.to_string_lossy()
                        ),
                    ));
                }
                if call.args.len() <= p {
                    call.args.resize(p + 1, Value::UNDEF);
                }
                call.args[p] = value;
            }
            (Some(_), None) => {
                if call.has_named && !unpacked {
                    std::hint::cold_path();
                    return Err(self.make_throw(
                        "Error",
                        "Cannot use positional argument after named argument",
                    ));
                }
                call.args.push(value);
            }
            (None, Some(n)) => {
                call.has_named = true;
                if call.named().iter().any(|(k, _)| *k == n) {
                    std::hint::cold_path();
                    return Err(self.make_throw(
                        "Error",
                        &format!(
                            "Named parameter ${} overwrites previous argument",
                            n.to_string_lossy()
                        ),
                    ));
                }
                call.named_mut().push((n, value));
            }
            (None, None) => call.args.push(value),
        }
        Ok(())
    }

    /// `ZEND_SEND_UNPACK`: the elements of an array or `Traversable` as
    /// arguments of the pending call.
    /// `ZEND_SEND_UNPACK` of a list (keys `0..n`, `$obj->$method(...$args)`
    /// in Laravel's `Facade::__callStatic()`) into a pending call whose
    /// arguments so far are its inline ones (no buffer, no named or
    /// partial-application arguments, no `__call` trampoline), when every
    /// parameter the elements reach takes its argument by value and they
    /// fit the inline slots: the elements, dereferenced (a by-value send's
    /// `ZVAL_COPY_DEREF`), go into those slots, where the call's plain
    /// paths read them (`Vm::push_simple_ucall`), instead of moving every
    /// argument to the buffer (`push_arg`), which sent the call down the
    /// generic `push_user_call`. A temporary operand is consumed. `false`,
    /// nothing changed, for anything else (string keys, a `Traversable`,
    /// a by-reference parameter, too many arguments): the generic send.
    fn send_unpack_inline(&mut self, src: Operand) -> bool {
        let Some(f) = self.frames.last_mut() else {
            std::hint::cold_path();
            return false;
        };
        if f.symtab_attached() {
            std::hint::cold_path();
            return false;
        }
        let arr = match src {
            Operand::Cv(cv) => {
                if let Some(Kind::Array(a)) = f
                    .slots
                    .cvs()
                    .get(cv as usize)
                    .and_then(crate::vm::CvSlot::get)
                    .map(Value::kind)
                {
                    a.clone()
                } else {
                    std::hint::cold_path();
                    return false;
                }
            }
            Operand::Tmp(t) => {
                if let Some(a) = f.slots.tmps().get(t as usize).and_then(Value::as_array) {
                    a.clone()
                } else {
                    std::hint::cold_path();
                    return false;
                }
            }
            _ => {
                std::hint::cold_path();
                return false;
            }
        };
        let n = arr.len();
        let Some(call) = f.calls_mut().last_mut() else {
            std::hint::cold_path();
            return false;
        };
        let start = call.args.len();
        if call.has_named
            || !call.named().is_empty()
            || call.pfa().is_some()
            || call.magic_name().is_some()
            || start + n > crate::vm::INLINE_ARGS
            || !arr.is_list()
            || (start..start + n).any(|i| call.func.arg_by_ref(i))
        {
            std::hint::cold_path();
            return false;
        }
        for v in arr.values() {
            call.args.push(v.deref());
        }
        drop(arr);
        if let Operand::Tmp(t) = src {
            if let Some(slot) = f.slots.tmps_mut().get_mut(t as usize) {
                drop(std::mem::take(slot));
            }
        }
        true
    }

    pub(crate) fn op_send_unpack(&mut self, src: Operand) -> VmResult<()> {
        if self.send_unpack_inline(src) {
            return Ok(());
        }
        let raw = match src {
            Operand::Cv(cv) => match self.cv_get(cv) {
                Some(v) => v,
                None => self.read(src)?,
            },
            _ => self.read_raw(src)?,
        };
        let mut v = raw.deref();
        let items: Vec<(Value, Value)> = match v.kind() {
            Kind::Array(a) => a.iter().map(|(k, v)| (k.to_value(), v.clone())).collect(),
            Kind::Object(o) if self.instance_of(o, b"traversable") => {
                // Each element is sent as the iterator yields it: its
                // by-reference warning or argument error comes before the
                // iterator moves on, and when an exception ends the walk the
                // iterator, then this operand (`FREE_OP1`, the locals here),
                // then the arguments sent so far (`cleanup_unfinished_calls`)
                // are released.
                let o = o.clone();
                let mut have_named = false;
                return self.iterate_each(&o, &mut |vm: &mut Vm, key: Value, val: Value| {
                    vm.send_unpacked(key, val, None, &mut have_named)
                        .map(|_| ())
                });
            }
            _ => {
                // ZEND_SEND_UNPACK raises zend_type_error.
                return Err(self.make_throw(
                    "TypeError",
                    &format!(
                        "Only arrays and Traversables can be unpacked, {} given",
                        given_type(&v)
                    ),
                ));
            }
        };
        let mut changed = false;
        let mut have_named = false;
        for (k, val) in items {
            changed |= self.send_unpacked(k, val, Some(&mut v), &mut have_named)?;
        }
        if changed {
            match raw.into_owned() {
                Owned::Reference(r) => {
                    self.assign_ref(&r, v)?;
                }
                _ => {
                    if let Operand::Cv(cv) = src {
                        if let Some((r, value)) = self.cv_assign(cv, v) {
                            self.assign_ref(&r, value)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Sends the element `val` with key `k` of an unpacked array (`array`:
    /// that array, whose element becomes a reference when the parameter
    /// takes one; returns whether it did) or `Traversable` (`array: None`),
    /// as one step of `ZEND_SEND_UNPACK`.
    fn send_unpacked(
        &mut self,
        k: Value,
        val: Value,
        array: Option<&mut Value>,
        have_named: &mut bool,
    ) -> VmResult<bool> {
        let traversable = array.is_none();
        // ZEND_SEND_UNPACK: a Traversable's numeric string keys
        // (ZEND_HANDLE_NUMERIC) are positional (GH-18581).
        let k = match k.into_owned() {
            Owned::Str(s) if traversable => match ArrayKey::from_zstr(&s).into_owned() {
                KeyOwned::Int(i) => Value::Int(i),
                KeyOwned::Str(s) => Value::Str(s),
            },
            k => Value::from(k),
        };
        let (pos, name) = match k.kind() {
            Kind::Str(s) => {
                *have_named = true;
                (self.arg_position(s)?, Some(s.clone()))
            }
            Kind::Int(_) => {
                // `have_named_params` is the one `ZEND_SEND_UNPACK`'s own: a
                // later unpack's positional elements follow a named one.
                if *have_named {
                    std::hint::cold_path();
                    return Err(self.make_throw(
                        "Error",
                        "Cannot use positional argument after named argument during unpacking",
                    ));
                }
                let call = self.frame().calls().last().expect("pending call");
                (Some(call.arg_count()), None)
            }
            _ => {
                std::hint::cold_path();
                return Err(self.make_throw(
                    "Error",
                    "Keys must be of type int|string during argument unpacking",
                ));
            }
        };
        let (by_ref, n, prefer_ref) = {
            let call = self.frame().calls().last().expect("pending call");
            let params = call.func.params();
            let n = pos.unwrap_or_else(|| params.len().saturating_sub(1));
            let param = params.get(n).or_else(|| params.last());
            (
                !call.is_magic_trampoline() && call.func.arg_by_ref(n),
                n,
                param.is_some_and(|p| p.promote & crate::opcode::PREFER_REF != 0),
            )
        };
        let mut changed = false;
        let val = if by_ref && !traversable {
            let value = match val.into_owned() {
                Owned::Reference(r) => Value::Reference(r),
                other => {
                    let other = Value::from(other);
                    Value::Reference(PhpRef::new(other))
                }
            };
            if let Some(KindMut::Array(mut a)) = array.map(Value::kind_mut) {
                let key = match k.kind() {
                    Kind::Str(s) => ArrayKey::Str(s.clone()),
                    Kind::Int(i) => ArrayKey::Int(*i),
                    _ => unreachable!("validated unpack key"),
                };
                a.make_mut().insert(key, value.clone());
                changed = true;
            }
            value
        } else if by_ref && !prefer_ref {
            let call = self.frame().calls().last().expect("pending call");
            let fname = self.func_display(&call.func, call.scope.as_ref());
            self.warning(&format!(
                "Cannot pass by-reference argument {} of {fname}() by unpacking a Traversable, passing by-value instead", n + 1
            ))?;
            Value::Reference(PhpRef::new(val.deref()))
        } else {
            val.deref()
        };
        self.push_arg_ex(pos, name, val, true)?;
        Ok(changed)
    }

    // ------------------------------------------------------------------
    // DO_FCALL
    // ------------------------------------------------------------------

    /// Performs the pending call. Returns `true` when a user frame was
    /// pushed.
    ///
    /// The dispatch loop tries [`Vm::push_simple_ucall`] before it gets
    /// here.
    pub(crate) fn op_do_call(&mut self, dst: Option<u32>) -> VmResult<bool> {
        // `ZEND_FRAMELESS_ICALL_n`: a frameless builtin, called in place.
        if let Some(r) = self.frameless_icall_in_place(dst) {
            let v = r?;
            if let Some(d) = dst {
                self.set_tmp(d, v);
            }
            return Ok(false);
        }
        // `ZEND_DO_ICALL`: a plain builtin call, made where the pending
        // call lies (not popped and moved first).
        if let Some(r) = self.do_icall_in_place(dst) {
            let v = r?;
            if let Some(d) = dst {
                self.set_tmp(d, v);
            }
            return Ok(false);
        }
        // A builtin evaluated without its handler (`is_int($x)`,
        // `strlen($s)`), also where the pending call lies.
        if let Some(r) = self.fast_builtin_call_in_place() {
            let v = r?;
            if let Some(d) = dst {
                self.set_tmp(d, v);
            }
            return Ok(false);
        }
        let frame = self.frames.last_mut().expect("active frame");
        let strict = frame.code().strict_types;
        let mut call = frame.calls_mut().pop().expect("pending call");
        // `ZEND_DO_UCALL`: a user function that is neither deprecated, nor
        // `#[\NoDiscard]`, nor a body-less constructor. The call's parts
        // move into the frame (no copy of the call, no husk to drop).
        if let Func::User(uf) = &call.func {
            if uf.flags & (flags::DEPRECATED | flags::NODISCARD | flags::NO_BODY) == 0 {
                let ret = dst.map_or(RetTarget::Discard, RetTarget::Tmp);
                self.push_user_call(call, ret, strict, false)?;
                return Ok(true);
            }
        }
        // Builtin fast path: plain calls without named arguments that are not
        // `#[\NoDiscard]` and not constructors skip `op_do_call_checked`.
        if let Func::Builtin(b) = &call.func {
            let b = b.clone();
            if !self.observer.enabled {
                if let Some(r) = self.fast_builtin_call(&b, &mut call) {
                    let v = r?;
                    if let Some(d) = dst {
                        self.set_tmp(d, v);
                    }
                    return Ok(false);
                }
                if let Some(r) = self.call_builtin_pooled(&b, &mut call, dst, true) {
                    let v = r?;
                    release_spent_call(call);
                    if let Some(d) = dst {
                        self.set_tmp(d, v);
                    }
                    return Ok(false);
                }
            }
            if b.flags & flags::NODISCARD == 0 && !call.is_ctor {
                self.pending_call_dst = dst;
                // `fast_builtin_call` was tried just above.
                let v = self.call_builtin_framed(&b, call, strict)?;
                if let Some(d) = dst {
                    self.set_tmp(d, v);
                }
                return Ok(false);
            }
        }
        if dst.is_none() && call.func.flags() & flags::NODISCARD != 0 {
            return self.op_do_call_nodiscard(call, strict);
        }
        self.op_do_call_checked(call, dst, strict)
    }

    /// `ZEND_DO_UCALL` of a plain user function, closure or method
    /// (`i_init_func_execute_data`'s common case), done where everything
    /// lives: the pending call is read in place in the caller's `calls`,
    /// the callee frame is the pooled frame just above the live ones
    /// (php-src's VM stack slot), and the arguments move from the call
    /// straight into the callee's compiled variables. Neither the
    /// `PendingCall` nor the `Frame` is moved (each move is an out-of-line
    /// `memcpy` of 184 or 328 bytes), and the emptied call is not passed
    /// to its drop glue (five out-of-line `drop_in_place` calls, ~140
    /// instructions per call, for fields that hold nothing by then).
    ///
    /// The call qualifies when the general path would take the fast branch
    /// of [`Vm::push_user_call`] anyway: a user function that is neither
    /// deprecated, `#[\NoDiscard]`, body-less nor a generator, without
    /// static variables, foreach or finally slots, called with positional
    /// arguments only (all in the inline buffer, at least the required
    /// ones, none spread or by reference, each accepted by its declared
    /// type as it is), not a partial application nor a `__call`
    /// trampoline (a constructor called by `new` qualifies: the frame
    /// keeps `is_ctor` for unwinding, as the general path's does), with
    /// no observer and a pooled frame ready. It then does exactly what that branch does, in the same order; a
    /// closure's bound variables are bound afterwards as the general path
    /// binds them. `caller_ip` is stored as the caller's resume point
    /// (`SAVE_OPLINE`) when the call is made. Returns `false`, having
    /// changed nothing, otherwise.
    ///
    /// A pooled frame that last ran the same function still holds its
    /// handles ([`Frame::clear_for_reuse`] keeps them): they are not
    /// replaced.
    ///
    /// Out of line on purpose: inlined into a dispatch loop (`Vm::run`'s
    /// fast `DoCall` arm, or `exec::tape::run_tape`, which then goes on in
    /// the callee's frame itself), whose registers are taken by the loop's
    /// own state, every counter and pointer here lived in a stack slot (the
    /// per-argument loops cost ~13 and ~17 instructions an argument); a
    /// function of its own keeps them in registers for the price of one
    /// call.
    #[inline(never)]
    #[allow(clippy::same_item_push)] // `resize` is an out-of-line call (see the argument buffer)
    pub(crate) fn push_simple_ucall(&mut self, dst: Option<u32>, caller_ip: usize) -> bool {
        if php_runtime::hint::unexpected(self.observer.enabled) {
            std::hint::cold_path();
            return false;
        }
        let live = self.frames.len();
        // `push_user_call`'s stack-depth backstop is the general path's.
        if live == 0 || live > 50_000 {
            std::hint::cold_path();
            return false;
        }
        let (spare_args, closure) = {
            let Some((caller, frame)) = self.frames.both_mut(live) else {
                std::hint::cold_path();
                return false;
            };
            let caller_strict = caller.code().strict_types;
            // The result slot's address (`EX(return_value)`), taken before
            // the pending call borrows the caller.
            let ret_addr = dst.and_then(|t| caller.slots.tmp_addr(t));
            let pending = caller.calls().len();
            let Some(call) = caller.calls_mut().last_mut() else {
                std::hint::cold_path();
                return false;
            };
            let Func::User(uf) = &call.func else {
                std::hint::cold_path();
                return false;
            };
            let n = call.args.len();
            if !simple_ucall(uf, call, n) {
                std::hint::cold_path();
                return false;
            }
            // A plain declaration (no static variables, by-reference or
            // variadic parameter, generator), not returning by reference.
            let plain_decl =
                matches!(
                    uf.call_shape(),
                    crate::func::CallShape::UNTYPED | crate::func::CallShape::TYPED
                ) && uf.flags & (flags::VARIADIC | flags::RETURN_REF | flags::GENERATOR) == 0;
            let code = &uf.code;
            let same_func = frame.ufn_addr() == Rc::as_ptr(uf) as usize;
            // `FrameStack::push_in_place`; nothing to ready in a frame the
            // direct return of a call of this same function released
            // (`calls::ready_frame`'s test).
            if same_func && frame.released_direct() {
                debug_assert!(frame.is_released_for(uf));
                frame.set_released_direct(false);
            } else if frame.released_direct() && frame.ready_released_for(uf) {
                // Released by another function's direct return: the
                // handles are this function's now (`same_func` below).
            } else if frame.slots.cvs().len() == code.cv_names.len()
                && frame.slots.tmps().len() == code.num_tmps as usize
                && frame.iters().len() == code.num_iters as usize
                && frame.fins().len() == code.num_finally as usize
            {
                frame.reinit_same_call(code, FrameKind::Function);
            } else {
                frame.reinit_for_call(code, FrameKind::Function);
            }
            set_opt(frame.this_mut(), call.this.take());
            set_opt(frame.scope_mut(), call.scope.take());
            set_opt(frame.called_mut(), call.called.take());
            frame.set_return(dst.map_or(RetTarget::Discard, RetTarget::Tmp), ret_addr);
            frame.set_caller_strict(caller_strict);
            frame.set_called_from_internal(false);
            // `new`'s constructor call (`ZEND_NEW` pushes it like any
            // other): the frame only remembers it for unwinding
            // (`zend_object_store_ctor_failed`).
            frame.set_is_ctor(call.is_ctor);
            // The passed-argument count (`ZEND_CALL_NUM_ARGS`): every
            // argument moves into its compiled variable, and the count is
            // kept in `direct_argc` with the buffer left empty, the layout
            // of the tape's prepared call (`exec::tape::calls::enter`),
            // whose readers (`Frame::num_args`) take both. The recycled
            // buffer is empty (`Frame::clear_for_reuse`).
            if !frame.args().is_empty() {
                frame.args_mut().clear();
            }
            // A variadic function's arguments past its declared parameters
            // go to the buffer for its `RECV_VARIADIC`, after an empty
            // entry for each declared parameter bound into its variable
            // (`push_user_call`'s layout, as `calls::enter` leaves it);
            // every other argument has its parameter (`simple_ucall`).
            let bound = if uf.flags & flags::VARIADIC == 0 {
                n
            } else {
                n.min(uf.params.len().saturating_sub(1))
            };
            // The callee's block on the VM stack before its arguments go
            // in (`ZEND_INIT_FCALL` pushes the frame, `ZEND_SEND_*` write
            // into it); `enter_pooled` below finds it there.
            frame.slots.activate_fresh();
            for (slot, arg) in frame
                .slots
                .cvs_mut()
                .iter_mut()
                .zip(&mut call.args[..bound])
            {
                // The slot is empty: nothing to release.
                if let Some(old) = slot.set(arg.take()) {
                    drop(old);
                }
            }
            if bound < n {
                // A `push` per entry (an inline capacity test and two
                // stores): `extend` of a mapped range compiled to an
                // out-of-line `Vec::extend_trusted` call of ~30
                // instructions per call.
                for _ in 0..bound {
                    frame.args_mut().push(Value::UNDEF);
                }
                variadic_extras(frame.args_mut(), &mut call.args[bound..n]);
            }
            #[allow(clippy::cast_possible_truncation)] // at most the inline buffer's length
            {
                frame.set_direct_argc(n as u32);
            }
            // `RECV` of an argument that was passed and needs no coercion
            // has nothing left to do: start after it (after a `RECV_INIT`'s
            // default-value code). Worked out once per argument count with
            // the call shape (`simple_ucall` read it), not walked per call.
            frame.set_ip(uf.plain_first_op(n));
            call.args.forget_moved();
            let spare = call.args.take_spare();
            // Its named arguments, `__call` name and partial application
            // are empty (`simple_ucall`), but the cold part may be
            // allocated (and own a buffer).
            if call.extra.is_some() {
                std::hint::cold_path();
                drop(call.extra.take());
            }
            let closure = call.closure.take();
            // Every field but the slots, the passed arguments, the handles
            // set above and the resume state is as the release left it:
            // the return releases the frame directly
            // (`Frame::release_direct`) and leaves it ready for the next
            // call of the same function at this depth
            // (`Frame::released_direct`), as after a prepared call, instead
            // of the full `Frame::clear_for_reuse` and a readying again.
            frame.set_direct(true);
            // A plain declaration: its return is the short one
            // (`Vm::return_plain`), as after a prepared call
            // (`exec::tape::calls::enter`).
            // (A closure's object, put in the frame below, is released by
            // `Frame::release_plain` too.)
            frame.set_plain(plain_decl);
            // What is left of the call owns nothing but its function
            // handle: `this`, `scope`, `called`, `closure`, the argument
            // buffer and the cold part were taken above, the inline
            // arguments `..n` moved into the frame and those after `n` are
            // `None` (the inline buffer is filled in order: the
            // `debug_assert` above, and what `gc::traverse` relies on), and
            // the other fields are plain data.
            //
            // SAFETY: `pending - 1` is the index of `call` (the last
            // element, `pending >= 1` as `last_mut` found it). Its `func` is
            // read out once and the vector's length is then cut below the
            // element, so the element is never dropped or read again and
            // the handle is owned by `func` alone; nothing between the read
            // and the length store can panic. Forgetting the rest of the
            // element leaks nothing (see above).
            let func = unsafe { std::ptr::read(&raw const call.func) };
            // (`ready_released_for` above may have given the frame this
            // function's handles.)
            let same_func = same_func
                || matches!(&func, Func::User(f) if (frame.ufn_addr() == Rc::as_ptr(f) as usize));
            // SAFETY: as above: `call` was the last element and its handle
            // was read out, so the shorter vector never drops it again.
            unsafe { caller.calls_mut().set_len(pending - 1) };
            caller.set_ip(caller_ip);
            if same_func {
                // The frame holds this function already: the call's handle
                // is released by an inline reference-count decrement (the
                // frame's `func` holds another, so it is never the last),
                // where dropping the `Func` was an out-of-line
                // `drop_in_place::<Func>` call per call.
                if let Func::User(uf) = func {
                    drop(uf);
                }
            } else {
                drop(frame.set_func(Some(func)));
            }
            (spare, closure)
        };
        self.frames.enter_pooled(live);
        if let Some(args) = spare_args {
            self.put_arg_vec(args);
        }
        if let Some(c) = closure {
            self.bind_closure_vars(live, &c);
            *self.frames.pooled_at_mut(live).closure_mut() = Some(c);
        }
        true
    }

    /// `ZEND_RETURN` from a user function frame on the common path
    /// (`zend_leave_helper` for a plain `ZEND_CALL_TOP_FUNCTION`-less call):
    /// the value is read and checked against the return type in place, the
    /// frame is released as [`Vm::op_return_raw`] releases it and the value
    /// is stored into the caller's temporary, with one lookup of the frame
    /// instead of one per step and without the out-of-line read and
    /// return-type calls.
    ///
    /// It applies to a function frame that is not the base frame of this
    /// `run`, not the main script's, not a generator's, has no symbol table
    /// attached and does not return by reference, with no observer, when
    /// the operand is a defined compiled variable, a temporary not holding
    /// a reference, a literal, or none (`return;`, the implicit return of
    /// a body, without a return type or with `void`), and the value is
    /// accepted by the return type as it is (`verify_return`'s fast path).
    /// The result is then the one `op_return` gives: the same checks, the
    /// same release order ([`Frame::release_returning`]: each variable's
    /// possible root and release, then the call's handle) and a
    /// dereferenced value (`copy_on_assign` has nothing left to do).
    /// `ip` is the instruction after the `RETURN`, stored as the frame's
    /// resume point before the release (`SAVE_OPLINE`). Returns `None`,
    /// having changed nothing, otherwise.
    ///
    /// Out of line for the reason [`Vm::push_simple_ucall`] is; called by
    /// `Vm::run`'s fast `Return` arm and by `exec::tape::run_tape`.
    ///
    /// Every value a user function returns runs here, arrays, objects
    /// and referenced variables included, and into a caller's result slot
    /// holding anything: they went to [`Vm::return_generic`], which
    /// repeated every test (~300 instructions a return of an array). What
    /// is left to it is a value the return type must coerce or refuses, a
    /// temporary holding a reference, an unused result whose release may
    /// run a destructor, and the operand shapes dispatched before this
    /// function's prologue.
    #[inline(never)]
    pub(crate) fn return_simple(
        &mut self,
        val: Operand,
        base: usize,
        ip: usize,
    ) -> Option<crate::exec::Flow> {
        if !matches!(
            val,
            Operand::Cv(_) | Operand::Tmp(_) | Operand::Lit(_) | Operand::Unused
        ) {
            return self.return_generic::<false>(val, base, ip);
        }
        if php_runtime::hint::unexpected(self.observer.enabled) {
            std::hint::cold_path();
            return None;
        }
        let fidx = self.frames.len().checked_sub(1)?;
        if fidx <= base {
            std::hint::cold_path();
            return None;
        }
        let old = {
            let (caller, frame) = self.frames.both_mut(fidx)?;
            if frame.kind() != FrameKind::Function
                || frame.symtab_attached()
                || frame.generator().is_some()
                || Rc::ptr_eq(frame.vars_store(), &self.globals)
            {
                std::hint::cold_path();
                return None;
            }
            // The user function, through the frame's uncounted address of
            // it (`Frame::ufn`): its slots change below while it is read.
            let ufp = frame.ufn_ptr()?;
            // SAFETY: `ufn` is the function `func` holds (`set_func` and
            // `take_func` keep it in step), and nothing below changes
            // `func` before the last use of `uf` (only the slots and the
            // caller's result slot are written), so the function lives
            // and is not mutated while `uf` is used.
            let uf = unsafe { &*ufp.as_ptr() };
            if uf.flags & (flags::RETURN_REF | flags::GENERATOR) != 0 {
                std::hint::cold_path();
                return None;
            }
            let rt = uf.return_type.as_ref();
            // A value its declared return type does not take as it is
            // (`return_accepts`) is left to `return_generic`: coercion
            // rules may rewrite it (int 3 returned from a `: string`
            // function gives "3"), or it fails. So is a temporary holding
            // a reference, and an unused result whose release may run a
            // destructor. Every test comes before the value moves out of
            // its slot: `return_generic` reads it there again.
            let dst = match frame.ret() {
                RetTarget::Tmp(t) => match caller.slots.tmps_mut().get_mut(t as usize) {
                    Some(slot) => Some(slot),
                    None => return self.return_generic::<false>(val, base, ip),
                },
                RetTarget::Discard => None,
            };
            // The returned value: in place in the frame's variable or
            // temporary (`Ok`, moved), or a copy (`Err`). With a declared
            // return type, only a value the type takes as it is
            // (`return_accepts`).
            //
            // A scalar, null or a string in a compiled variable is no
            // possible cycle root, so it moves out without changing what
            // the release records. An array or an object there is copied
            // (one count increment): the variable keeps its handle, whose
            // release below buffers the value as a possible root, as
            // `zend_leave_helper`'s `i_free_compiled_variables` does after
            // `ZEND_RETURN`'s `ZVAL_COPY_DEREF`. A variable bound by
            // reference returns a copy of the referenced value
            // (`ZVAL_COPY_DEREF`) and releases the reference with the
            // frame. A temporary moves out (it is no variable: nothing is
            // buffered for it), except a reference, and except a value
            // whose release may run a destructor when the result is
            // unused (`Vm::op_return_raw` runs it in this frame). A
            // literal is copied (a shared, immutable value). These were
            // `return_generic`'s cases: a second run of every test above.
            let src: Result<&mut Value, Value> = match val {
                Operand::Cv(cv) => {
                    let Some(slot) = frame.slots.cvs_mut().get_mut(cv as usize) else {
                        return self.return_generic::<false>(val, base, ip);
                    };
                    match slot.get().map(|v| (v, v.kind())) {
                        Some((v, _)) if returns_directly(v) => {
                            if rt.is_some() && !return_accepts(rt, v) {
                                return self.return_generic::<false>(val, base, ip);
                            }
                            Ok(slot.as_mut().as_opt_mut()?)
                        }
                        // The copies are inline count increments (the
                        // handles' own `clone`), where `Value::clone` is an
                        // out-of-line call dispatching on the tag again.
                        Some((v, Kind::Array(a))) => {
                            if rt.is_some() && !return_accepts(rt, v) {
                                return self.return_generic::<false>(val, base, ip);
                            }
                            Err(Value::Array(a.clone()))
                        }
                        Some((v, Kind::Object(o))) => {
                            if rt.is_some() && !return_accepts(rt, v) {
                                return self.return_generic::<false>(val, base, ip);
                            }
                            Err(Value::Object(o.clone()))
                        }
                        Some((_, Kind::Reference(r))) => {
                            let v = r.get();
                            if rt.is_some() && !return_accepts(rt, &v) {
                                return self.return_generic::<false>(val, base, ip);
                            }
                            Err(v)
                        }
                        _ => return self.return_generic::<false>(val, base, ip),
                    }
                }
                Operand::Tmp(t) => match frame.slots.tmps_mut().get_mut(t as usize) {
                    Some(slot)
                        if !slot.ty_in(php_runtime::tymask::REFERENCE)
                            && (dst.is_some() || !may_destruct(slot))
                            && (rt.is_none() || return_accepts(rt, slot)) =>
                    {
                        Ok(slot)
                    }
                    _ => return self.return_generic::<false>(val, base, ip),
                },
                Operand::Lit(l) => match frame.code().literals.get(l as usize) {
                    Some(lit)
                        if !lit.ty_in(php_runtime::tymask::REFERENCE)
                            && (rt.is_none() || return_accepts(rt, lit)) =>
                    {
                        Err(clone_value(lit))
                    }
                    _ => return self.return_generic::<false>(val, base, ip),
                },
                // `return;` and the implicit return at the end of a body (a
                // constructor's, a procedure's): null, for no return type
                // or `void` (`verify_return(None)`; any other type goes on
                // to its diagnostics in `return_generic`).
                Operand::Unused if rt.is_none_or(crate::types::TypeDecl::is_void) => {
                    Err(Value::Null)
                }
                _ => return self.return_generic::<false>(val, base, ip),
            };
            // The store runs before the release: the value's register is
            // then dead across it (the possible-root walk only reads the
            // frame and the caller's `$this`). The caller's slot held a
            // scalar, which owns nothing: a moved value trades places with
            // it (one 16-byte swap, where the move out and the store in
            // went through a stack temporary byte group by byte group),
            // and the scalar left in the frame's slot is released with the
            // frame (`release_cv` / `release_slot`: forgotten). A
            // discarded string is released.
            //
            // A caller's slot holding anything else (a result its
            // consumer copied instead of moving) gives its value up here
            // and keeps it in `old`, released after the frame, as
            // `set_tmp` released it after `return_generic`'s pop: the same
            // order, and nothing reads the caller's temporaries meanwhile
            // (the release queues destructors; no user code runs in it).
            let mut old = None;
            match (dst, src) {
                (Some(slot), Ok(v)) => {
                    if is_scalar(slot) {
                        std::mem::swap(slot, v);
                    } else {
                        old = Some(std::mem::replace(slot, std::mem::take(v)));
                    }
                }
                (Some(slot), Err(v)) => {
                    let prev = std::mem::replace(slot, v);
                    if is_scalar(&prev) {
                        std::mem::forget(prev);
                    } else {
                        old = Some(prev);
                    }
                }
                // `ZEND_RETURN` releases an unused result before the frame
                // is left. A scalar owns nothing; anything else loses one
                // count (a value whose release may run a destructor stayed
                // with `return_generic` above).
                (None, src) => {
                    let v = match src {
                        Ok(v) => std::mem::take(v),
                        Err(v) => v,
                    };
                    if is_scalar(&v) {
                        std::mem::forget(v);
                    } else {
                        drop(v);
                    }
                }
            }
            // `zend_leave_helper`: the possible roots of the frame's
            // variables and call handle, then `FrameStack::release_top` of
            // the frame at hand, in one step and in place (no out-of-line
            // call, no second lookup of the top frame); the stack is
            // popped just below. (`SAVE_OPLINE()` first: the release may
            // report this line.)
            frame.set_ip(ip);
            frame.release_returning(caller.this(), &self.empty_code);
            old
        };
        self.frames.pop_cleared_top();
        if let Some(v) = old {
            release_result_slot(v);
        }
        Some(crate::exec::Flow::Reload)
    }

    /// `ZEND_RETURN` from a plain call's frame ([`Frame::plain`]: a call
    /// plan's, or any prepared call of a plain declaration), tried by the
    /// tape before [`Vm::return_simple`]: the value moved or copied into
    /// the caller's temporary as `return_simple` moves it (a declared
    /// return type must take it as it is; an unused result is released,
    /// unless that may run a destructor), then the frame released in one
    /// pass ([`Frame::release_plain`]: slots, a method's `$this` and
    /// scopes, the call's fields) and popped. What `return_simple` tests
    /// about the frame on every return (its kind, generator, by-reference
    /// return, the function it keeps) is what the mark says.
    /// The base frame of the nested execution `Vm::run_base_on_tape`
    /// runs (`Vm::tape_base`) returns here too: its value goes to
    /// `Vm::tape_base_value`, and the stack is left at `base`.
    /// `false`, nothing changed, for a frame, a value or a result slot it
    /// leaves to `return_simple`.
    ///
    /// ref: `Zend/zend_vm_def.h` (`ZEND_RETURN`, `zend_leave_helper`),
    /// `Zend/zend_execute.c` (`i_free_compiled_variables`). What C does at a
    /// return and what this does in its place:
    /// - `retval_ptr`/`return_value`: the operand, `TMP` tested first; the
    ///   result slot's address was stored at the call, as C's
    ///   `EX(return_value)` (`Frame::set_return`), and is written through
    ///   without a lookup.
    /// - `call_info & (ZEND_CALL_CODE | ZEND_CALL_TOP |
    ///   ZEND_CALL_HAS_SYMBOL_TABLE | ...)`: one mask test of the frame's
    ///   flags word (`Frame::plain_return_ready`), with the pending calls
    ///   and the closure or'ed in; a closure's frame takes the full test
    ///   out of line.
    /// - `ZVAL_COPY_VALUE(return_value, retval_ptr)` for a `TMP`: a move
    ///   (the temporary left `null`), not a swap.
    /// - `i_free_compiled_variables`: [`crate::vm::Frame::release_plain`]'s
    ///   loop over the compiled variables, as C's.
    /// - `call_info & (ZEND_CALL_RELEASE_THIS | ZEND_CALL_CLOSURE | ...)`:
    ///   one test in `release_plain` of the flags word's `HELD` bit for
    ///   `$this`, a closure and scopes, with the extra arguments or'ed in,
    ///   which a plain function's return passes over.
    /// - `EG(vm_stack_top) = (zval*)execute_data`: `FrameStack::pop_returned`
    ///   lowers the top to the frame's index, known here.
    ///
    /// What is still more than C's: the frame's position and the result
    /// slot's scalar tested before anything is changed (C's handler is
    /// chosen for the frame's kind by `call_info`; ours declines to
    /// `return_simple`), and the stores of the released state of
    /// the call's fields (C writes its frame header at the next call; our
    /// pooled frame is shared with builtin calls and the call protocols
    /// that read it as released, `Frame::release_plain`).
    #[inline(never)]
    pub(crate) fn return_plain<const AT_BASE: bool>(
        &mut self,
        val: Operand,
        base: usize,
        ip: usize,
    ) -> bool {
        let live = self.frames.len();
        // `AT_BASE`: the base frame of the nested execution
        // `Vm::run_base_on_tape` runs on the tape (a method native code
        // called: `offsetGet()`, `__toString()`, ...), whose value is the
        // execution's result, left in `tape_base_value` (`return_at_base`'s
        // `Flow::Done`). A parameter of the type, so the ordinary return
        // compiles to the tests it had before.
        let at_base = AT_BASE;
        // The frame is the top one, above `base` (and so above a caller):
        // one comparison (`live > base + 1`; `base` is a frame index, far
        // below `usize::MAX`).
        let placed = if at_base {
            live == base + 1 && base > 0 && self.tape_base == base + 1
        } else {
            live > base + 1
        };
        // (C has an observer variant of the handler instead:
        // `SPEC(OBSERVER)`.) One branch for the two.
        if !placed | php_runtime::hint::unexpected(self.observer.enabled) {
            std::hint::cold_path();
            return false;
        }
        let fidx = live - 1;
        // SAFETY: `placed`: `live > base + 1 >= 1`, or at the base
        // `live == base + 1` with `base > 0`; so `1 <= fidx < live`, the
        // contract of `returning_pair_mut`.
        let (caller, frame) = unsafe { self.frames.returning_pair_mut(fidx) };
        // `zend_leave_helper`'s one test of `call_info`: the flags word
        // masked is `PLAIN` alone (no symbol table, rare state or variable
        // store looked at, the result slot's address stored at the call),
        // no pending call, no closure. A closure's frame takes the full
        // test, out of line.
        if !frame.plain_return_ready() && !frame.plain_releasable() {
            std::hint::cold_path();
            return false;
        }
        // The caller's result slot, `EX(return_value)`: its address was
        // stored at the call (`Frame::set_return`), or none for an unused
        // result. A scalar there owns nothing and is overwritten.
        debug_assert!(
            at_base
                || frame.return_value()
                    == match frame.ret() {
                        RetTarget::Tmp(t) => caller.slots.tmp_addr(t),
                        RetTarget::Discard => None,
                    },
            "a plain frame's result slot is the caller's temporary `ret` names"
        );
        let mut dst = if at_base {
            Some(&mut self.tape_base_value)
        } else {
            match frame.return_value() {
                Some(p) => {
                    // SAFETY: `return_value` is the address of the caller's
                    // temporary that `ret` names, stored at the call
                    // (`Frame::set_return`; `RET_UNPLACED` is clear, tested
                    // above), and the caller (`caller`, live below this
                    // frame) has not had its temporaries refitted or
                    // released since: that happens only when a frame is
                    // readied or released, never while it is live (see
                    // `Frame`'s `return_value`). Nothing else borrows that
                    // slot here: `caller` is used below for its `$this`
                    // alone, and `frame`'s slots are its own buffers.
                    let slot = unsafe { &mut *p.as_ptr() };
                    if !is_scalar(slot) {
                        std::hint::cold_path();
                        return false;
                    }
                    Some(slot)
                }
                None => None,
            }
        };
        // The declared return type must take the value as it is
        // (`return_simple`'s rule); anything else is its to coerce or
        // refuse.
        let crate::vm::ReturnParts {
            func,
            ufn,
            scope: in_scope,
            called: late_bound,
            slots,
            code,
        } = frame.return_parts_mut();
        let rt = crate::vm::ufn_of(func, ufn).and_then(|u| u.return_type.as_ref());
        // (The scopes are read only for a declared type.)
        let takes = |v: &Value| return_plain_takes(rt, v, in_scope, late_bound);
        // `ZEND_RETURN`'s `TMP`, then its `CV`, then a scalar `CONST`, each
        // tested alone, and the rarer operands (another literal, none) out
        // of line (`return_plain_other`): as a `match` of the five kinds it was a
        // jump table every return loaded and jumped through, with the
        // registers it needed spilled around it.
        if let Operand::Tmp(s) = val {
            let Some(slot) = slots.tmps_mut().get_mut(s as usize) else {
                std::hint::cold_path();
                return false;
            };
            // (An unused result whose release may run a destructor is
            // `return_generic`'s.)
            if slot.ty_in(php_runtime::tymask::REFERENCE)
                || !takes(slot)
                || (dst.is_none() && may_destruct(slot))
            {
                std::hint::cold_path();
                return false;
            }
            match dst.as_deref_mut() {
                // `ZVAL_COPY_VALUE(return_value, retval_ptr)`: the 16 bytes
                // copied over the result slot's old scalar (it owns
                // nothing: tested above), then `null` stored in the
                // temporary's tag. C leaves the temporary as it is
                // (nothing reads a consumed `TMP`); ours is left `null`
                // because the sweep below must not see the value twice.
                // As a typed move (`mem::swap`, `mem::take`, `replace`) the
                // value went through registers in byte-offset pieces, the
                // tag, the bytes after it and the word (11 instructions).
                Some(d) => {
                    // SAFETY: `d` (the caller's temporary) and `slot` (this
                    // frame's) are distinct live slots, so the two do not
                    // overlap; `d`'s old value is a scalar, which owns
                    // nothing, so overwriting it forgets no handle; the
                    // value then has one owner, `d`, as `slot` is left
                    // `null`.
                    unsafe {
                        std::ptr::copy_nonoverlapping(
                            std::ptr::from_ref::<Value>(slot),
                            std::ptr::from_mut::<Value>(d),
                            1,
                        );
                        std::ptr::write(std::ptr::from_mut::<Value>(slot), Value::Null);
                    }
                }
                // `if (!return_value)`: released (`Z_DELREF`,
                // `rc_dtor_func`).
                None => {
                    let v = std::mem::take(slot);
                    if is_scalar(&v) {
                        std::mem::forget(v);
                    } else {
                        drop(v);
                    }
                }
            }
        } else if let Operand::Cv(cv) = val {
            let Some(slot) = slots.cvs_mut().get_mut(cv as usize) else {
                std::hint::cold_path();
                return false;
            };
            match (slot.as_mut(), dst.as_deref_mut()) {
                (v, Some(d)) if returns_directly(v) && takes(v) => {
                    // The value moved to the result slot and the slot's old
                    // scalar into the variable, released with it below. An
                    // untyped exchange of the 16 bytes (two words each
                    // way): `mem::swap`'s typed one moves a `Value` in
                    // byte-offset pieces (see the `TMP` case above).
                    // SAFETY: `d` (the caller's temporary) and `v` (this
                    // frame's compiled variable) are distinct live slots,
                    // so they do not overlap; each keeps one owner.
                    unsafe {
                        std::ptr::swap_nonoverlapping(
                            std::ptr::from_mut::<Value>(d),
                            std::ptr::from_mut::<Value>(v),
                            1,
                        );
                    }
                }
                (v, Some(d))
                    if v.ty_in(php_runtime::tymask::ARRAY | php_runtime::tymask::OBJECT)
                        && takes(v) =>
                {
                    let copy = clone_value(v);
                    std::mem::forget(std::mem::replace(d, copy));
                }
                // A variable bound by reference (`global $x; return $x;`,
                // a by-reference parameter): `retval_ptr =
                // Z_REFVAL_P(retval_ptr)`, `Z_ADDREF_P` of a counted value,
                // `ZVAL_COPY_VALUE(return_value, ...)`. The reference stays
                // in the variable and loses its handle with the frame's
                // variables below (`i_free_compiled_variables`). It went to
                // `return_simple`, through a tape exit and `Vm::run`'s
                // `Return` arm, and the caller's tape taken up again after
                // it.
                (v, Some(d)) if v.is_reference() => {
                    let Some(r) = v.as_php_ref() else {
                        return false;
                    };
                    let copy = {
                        let inner: &Value = &PhpRef::borrow(r);
                        if !takes(inner) {
                            std::hint::cold_path();
                            return false;
                        }
                        clone_value(inner)
                    };
                    std::mem::forget(std::mem::replace(d, copy));
                }
                // Unused: the value stays in its variable, released with
                // the frame's (a reference too: `if (!return_value)` copies
                // nothing out of a CV).
                (v, None)
                    if match v.kind() {
                        Kind::Reference(r) => {
                            let inner: &Value = &PhpRef::borrow(r);
                            takes(inner)
                        }
                        Kind::Undef => false,
                        _ => takes(v),
                    } => {}
                _ => {
                    std::hint::cold_path();
                    return false;
                }
            }
        } else if let Some(lit) = match val {
            // `return true;`, `return null;`, `return 0;` (a fifth of a
            // request's returns): `ZEND_RETURN`'s `CONST` operand,
            // `ZVAL_COPY_VALUE(return_value, retval_ptr)`, here as in C.
            // Out of line (`return_plain_other`) it cost a call with its
            // arguments on the stack and its own prologue (~25
            // instructions a return).
            Operand::Lit(l) => code.literals.get(l as usize).filter(|v| is_scalar(v)),
            _ => None,
        } {
            if !takes(lit) {
                std::hint::cold_path();
                return false;
            }
            if let Some(d) = dst.as_deref_mut() {
                // SAFETY: `lit` is a scalar, which owns nothing, so its 16
                // bytes are a copy of it (`clone_value`'s result); `d`'s old
                // value is a scalar too (tested above), so overwriting it
                // forgets no handle; `lit` (the op array's) and `d` (the
                // caller's temporary) do not overlap.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        std::ptr::from_ref::<Value>(lit),
                        std::ptr::from_mut::<Value>(d),
                        1,
                    );
                }
            }
        } else if matches!(val, Operand::Unused) && rt.is_none_or(crate::types::TypeDecl::is_void) {
            // `return;` and the implicit one at a body's end: `null` stored
            // over the result slot's scalar (it owns nothing: tested above).
            if let Some(d) = dst.as_deref_mut() {
                std::mem::forget(std::mem::replace(d, Value::Null));
            }
        } else if !return_plain_other(val, &code.literals, rt, in_scope, late_bound, dst) {
            std::hint::cold_path();
            return false;
        }
        // `SAVE_OPLINE()`: the release below may report this line.
        frame.set_ip(ip);
        // `zend_leave_helper`'s fast path: `i_free_compiled_variables`, then
        // the one test of `call_info` for the call's own handles
        // (`ZEND_CALL_RELEASE_THIS`, `ZEND_CALL_CLOSURE`, extra arguments).
        // The caller is passed whole: its `$this` is read only by a frame
        // that holds a handle, not loaded and kept across the variables'
        // release on every return.
        frame.release_plain(caller);
        // `EG(vm_stack_top) = (zval*)execute_data`: the frame's index is
        // known (`fidx`), so the top is lowered to it without reading and
        // testing the count again.
        self.frames.pop_returned(fidx);
        true
    }

    /// [`Vm::return_plain`] of the base frame of a nested execution that
    /// `Vm::run` runs (its `Return` arm): a method native code called
    /// whose body the tape does not enter (`tape::worth_entering`: a
    /// destructor's one assignment, ...). The execution's result, or
    /// `None`, nothing changed, for a frame `return_at_base` is to return.
    pub(crate) fn return_plain_base(
        &mut self,
        val: Operand,
        base: usize,
        ip: usize,
    ) -> Option<Value> {
        if self.frames.len() != base + 1 || !self.frames.last().is_some_and(super::vm::Frame::plain)
        {
            std::hint::cold_path();
            return None;
        }
        let outer = std::mem::replace(&mut self.tape_base, base + 1);
        let done = self.return_plain::<true>(val, base, ip);
        self.tape_base = outer;
        done.then(|| std::mem::take(&mut self.tape_base_value))
    }

    /// `ZEND_RETURN` from the frame a nested execution started with
    /// (`base`: a callback called by a builtin, `zend_call_function`):
    /// [`Vm::return_generic`]'s direct return, whose result is the
    /// execution's (`Flow::Done`) instead of going to a caller's slot.
    /// `None`, having changed nothing, for any frame or value it leaves to
    /// the generic `Return`.
    pub(crate) fn return_at_base(
        &mut self,
        val: Operand,
        base: usize,
        ip: usize,
    ) -> Option<crate::exec::Flow> {
        self.return_generic::<true>(val, base, ip)
    }

    /// The generic `ZEND_RETURN` of [`Vm::return_simple`]: any frame or
    /// result shape the direct path leaves, with the value's slot order
    /// (`set_tmp` releasing the result slot after the frame) it keeps.
    /// With `AT_BASE`, of the frame `base` itself ([`Vm::return_at_base`]);
    /// otherwise of a frame above it.
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // the direct path's shape, in full
    #[cold]
    fn return_generic<const AT_BASE: bool>(
        &mut self,
        val: Operand,
        base: usize,
        ip: usize,
    ) -> Option<crate::exec::Flow> {
        // A parameter of the type, so the ordinary return compiles to the
        // tests it had before (it is every call's return).
        let at_base = AT_BASE;
        if php_runtime::hint::unexpected(self.observer.enabled) {
            return None;
        }
        let fidx = self.frames.len().checked_sub(1)?;
        if fidx < base || (fidx == base) != at_base || fidx == 0 {
            return None;
        }
        let (v, ret) = {
            let (caller, frame) = self.frames.both_mut(fidx)?;
            if frame.kind() != FrameKind::Function
                || frame.symtab_attached()
                || frame.generator().is_some()
                || Rc::ptr_eq(frame.vars_store(), &self.globals)
            {
                return None;
            }
            let fret = frame.ret();
            let crate::vm::ReturnParts {
                func,
                scope,
                called,
                slots,
                code,
                ..
            } = frame.return_parts_mut();
            let uf = crate::vm::user_fn(func)?;
            if uf.flags & (flags::RETURN_REF | flags::GENERATOR) != 0 {
                return None;
            }
            let rt = uf.return_type.as_ref();
            let (scope, late) = (scope.as_ref(), called.as_ref());
            // `return_accepts` is inline: the closure it replaces was an
            // out-of-line call per return.
            let v = match val {
                Operand::Cv(cv) => {
                    let slot = slots.cvs_mut().get_mut(cv as usize)?.as_mut();
                    let cur = slot.as_opt()?;
                    if let Some(r) = cur.as_php_ref() {
                        let v = r.get();
                        if !return_accepts_in(rt, &v, scope, late) {
                            return None;
                        }
                        v
                    } else {
                        let v = cur;
                        if !return_accepts_in(rt, v, scope, late) {
                            return None;
                        }
                        // The frame is released below and nothing else
                        // reads its variables (no symbol table is
                        // attached): a value that cannot be a garbage
                        // collection root moves out of its slot instead
                        // of being copied and then released with the
                        // frame (a reference count up and down for a
                        // string). Arrays and objects are copied, so
                        // that `gc::frame_released` still buffers them
                        // as possible roots, as `zend_leave_helper`'s
                        // release of the variables does.
                        // (The copies are the handles' own inline
                        // count increments, not `Value::clone`.)
                        match v.kind() {
                            Kind::Array(a) => Value::Array(a.clone()),
                            Kind::Object(o) => Value::Object(o.clone()),
                            _ => slot.take()?,
                        }
                    }
                }
                Operand::Tmp(t) => {
                    let slot = slots.tmps_mut().get_mut(t as usize)?;
                    if slot.ty_in(php_runtime::tymask::REFERENCE)
                        || !return_accepts_in(rt, slot, scope, late)
                    {
                        return None;
                    }
                    // An unused result whose release may run a destructor
                    // is left to `Vm::op_return_raw`, which runs it in this
                    // frame and rethrows what it throws in the caller
                    // (`ZEND_RETURN`'s release of the temporary).
                    if !at_base && fret == RetTarget::Discard && may_destruct(slot) {
                        return None;
                    }
                    std::mem::take(slot)
                }
                // A literal is shared with the op array: its release here
                // frees nothing.
                Operand::Lit(i) => {
                    let lit = code.literals.get(i as usize)?;
                    if lit.ty_in(php_runtime::tymask::REFERENCE)
                        || !return_accepts_in(rt, lit, scope, late)
                    {
                        return None;
                    }
                    clone_value(lit)
                }
                // `return;` and the implicit return at the end of a body:
                // `verify_return(None)` gives null for no return type and
                // for `void`, and goes on to its diagnostics otherwise.
                Operand::Unused => {
                    if !rt.is_none_or(crate::types::TypeDecl::is_void) {
                        return None;
                    }
                    Value::Null
                }
                Operand::TmpKeep(_) => return None,
            };
            // `SAVE_OPLINE()`: the release below may report this line.
            frame.set_ip(ip);
            let ret = frame.ret();
            // `ZEND_RETURN` releases an unused result before the frame is
            // left (`EX(return_value)` is NULL). What arrives here cannot
            // run a destructor (`may_destruct`; a compiled variable's value
            // is a copy, released with the frame's variables); a scalar
            // owns nothing, so the out-of-line drop glue is skipped.
            let v = match ret {
                RetTarget::Discard if !at_base => {
                    if is_scalar(&v) {
                        std::mem::forget(v);
                    } else {
                        drop(v);
                    }
                    None
                }
                _ => Some(v),
            };
            // `ZEND_RETURN` copies the value into the caller's result slot
            // (`EX(return_value)`) before `zend_leave_helper` releases the
            // frame: done here, through the caller already at hand, when
            // the slot holds a scalar (its release has no effect). Another
            // value in the slot is released after the frame, by `set_tmp`
            // below, as before. The possible-root walk of the release
            // reads only the frame and the caller's `$this`, so it may
            // follow the store.
            let v = match (ret, v) {
                (_, None) => None,
                // The execution's result: no caller slot.
                (_, v) if at_base => v,
                (RetTarget::Tmp(t), Some(v)) => match caller.slots.tmps_mut().get_mut(t as usize) {
                    Some(slot) if is_scalar(slot) => {
                        std::mem::forget(std::mem::replace(slot, v));
                        None
                    }
                    _ => Some(v),
                },
                (RetTarget::Discard, v) => v,
            };
            // `zend_leave_helper`: the possible roots, then
            // `FrameStack::release_top` of the frame at hand, in one step
            // and in place (no out-of-line call, no second lookup of the
            // top frame); the stack is popped just below. Same release,
            // same order (the frame's values, then the result's slot).
            frame.release_returning(caller.this(), &self.empty_code);
            (v, ret)
        };
        self.frames.pop_cleared_top();
        let Some(v) = v else {
            return Some(crate::exec::Flow::Reload);
        };
        if at_base {
            return Some(crate::exec::Flow::Done(v));
        }
        // An unused result was released above, in the frame.
        if let RetTarget::Tmp(t) = ret {
            self.set_tmp(t, v);
        }
        Some(crate::exec::Flow::Reload)
    }

    /// `ZEND_DO_FCALL` of a `#[\NoDiscard]` function whose result is
    /// unused: `zend_deprecated_function` first, then
    /// `zend_nodiscard_function`, both before the call.
    #[cold]
    #[inline(never)]
    fn op_do_call_nodiscard(&mut self, call: PendingCall, strict: bool) -> VmResult<bool> {
        let deprecated = call.func.flags() & flags::DEPRECATED != 0;
        if deprecated {
            self.check_deprecated_call(&call)?;
        }
        self.check_nodiscard_call(&call)?;
        if deprecated && matches!(call.func, Func::Builtin(_)) {
            // Already reported: `call_builtin_impl` must not repeat it.
            self.builtin_deprecation_reported = true;
        }
        let r = self.op_do_call_checked(call, None, strict);
        self.builtin_deprecation_reported = false;
        r
    }

    /// Avoids native argument snapshots only for the float-key lifetime case.
    pub(crate) fn op_array_key_exists(&mut self, src: &ArgSrc, dst: Option<u32>) -> VmResult<bool> {
        let key = {
            let call = self.frame().calls().last().expect("pending call");
            let first_arg = if call.args.len() == 1 {
                call.args[0].as_opt()
            } else {
                None
            };
            match (&call.func, first_arg.map(Value::kind)) {
                (Func::Builtin(b), Some(Kind::Float(f)))
                    if b.name.as_bytes() == b"array_key_exists"
                        && b.flags & (flags::DEPRECATED | flags::NODISCARD) == 0
                        && (!f.is_finite() || !php_runtime::convert::double_fits_long(*f)) =>
                {
                    Some(*f)
                }
                _ => None,
            }
        };
        let array = key.and_then(|_| {
            let ArgSrc::Place(pid) = src else {
                return None;
            };
            let p = &self.frame().code().places[*pid as usize];
            let crate::opcode::PlaceBase::Cv(cv) = &p.base else {
                return None;
            };
            if !p.segs.is_empty() {
                return None;
            }
            self.cv_get(*cv).map(|v| v.deref())
        });
        if let (Some(f), Some(Kind::Array(a))) = (key, array.as_ref().map(Value::kind)) {
            let mut call = self.frame_mut().calls_mut().pop().expect("pending call");
            self.put_arg_vec(call.args.take_vec());
            // This snapshot is Zend's temporary addref, not a surviving owner.
            let had_owner = a.refcount() > 1;
            let found =
                php_stdarr::basic::array_key_exists(self, "array_key_exists", &Value::Float(f), a)
                    .map_err(|e| self.rt_throw(e))?;
            let lost_owner = had_owner && a.refcount() == 1;
            if let Some(d) = dst {
                self.set_tmp(d, Value::Bool(!lost_owner && found));
            }
            return Ok(false);
        }
        self.op_send(src, None)?;
        self.op_do_call(dst)
    }

    fn op_do_call_checked(
        &mut self,
        call: PendingCall,
        dst: Option<u32>,
        strict: bool,
    ) -> VmResult<bool> {
        if call.is_ctor && call.func.flags() & flags::NO_BODY != 0 {
            return Ok(false);
        }
        let skip_deprecation = dst.is_none() && call.func.flags() & flags::NODISCARD != 0;
        match &call.func {
            Func::User(uf) => {
                if !skip_deprecation && uf.flags & flags::DEPRECATED != 0 {
                    self.check_deprecated_call(&call)?;
                }
                let ret = dst.map_or(RetTarget::Discard, RetTarget::Tmp);
                self.push_user_call(call, ret, strict, false)?;
                Ok(true)
            }
            Func::Builtin(b) => {
                let b = b.clone();
                self.pending_call_dst = dst;
                let v = self.call_builtin(&b, call, strict)?;
                if let Some(d) = dst {
                    self.set_tmp(d, v);
                }
                Ok(false)
            }
        }
    }

    /// `zend_nodiscard_function`.
    pub(crate) fn check_nodiscard_call(&mut self, call: &PendingCall) -> VmResult<()> {
        let (attrs, code) = match &call.func {
            Func::User(uf) => (uf.attributes.clone(), crate::errors::level::USER_WARNING),
            Func::Builtin(b) => {
                // Stub attributes (`zend_add_function_attribute`), keyed
                // like `builtin_key`: lowercase `name` or `class::method`.
                let name = b.name.as_bytes().to_ascii_lowercase();
                let key = match &call.scope {
                    Some(sc) => {
                        let mut k = sc.lc_name.as_bytes().to_vec();
                        k.extend_from_slice(b"::");
                        k.extend_from_slice(&name);
                        ZStr::from(k)
                    }
                    None => ZStr::from(name),
                };
                let attrs = self
                    .builtin_attributes
                    .get(&key)
                    .map(|v| (**v).clone())
                    .unwrap_or_default();
                (attrs, crate::errors::level::WARNING)
            }
        };
        let mut suffix = Vec::new();
        if let Some(info) = attrs
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(b"NoDiscard"))
        {
            if !info.args.is_empty() {
                if let Some(cls) = self.find_class(b"NoDiscard") {
                    let info = info.clone();
                    let o = self.attribute_object(&info, &cls, call.scope.as_ref())?;
                    if let Ok(Kind::Str(m)) =
                        self.get_property(&o, "message").as_ref().map(Value::kind)
                    {
                        if !m.is_empty() {
                            suffix.extend_from_slice(b", ");
                            suffix.extend_from_slice(m.as_bytes());
                        }
                    }
                }
            }
        }
        let name = match (call.magic_name(), &call.scope) {
            // The __call/__callStatic trampoline carries the called name.
            (Some(m), Some(sc)) => {
                format!(
                    "{}::{}",
                    crate::object::display_name(&sc.name),
                    m.to_string_lossy()
                )
            }
            _ => self.func_display(&call.func, call.scope.as_ref()),
        };
        let kind = if call.scope.is_some() {
            "method"
        } else {
            "function"
        };
        let mut msg = format!(
            "The return value of {kind} {name}() should either be used or intentionally ignored by casting it as (void)"
        )
        .into_bytes();
        msg.extend_from_slice(&suffix);
        self.error_bytes(code, &msg)
    }

    /// `get_deprecation_suffix_from_attribute()` instantiates the
    /// `#[\Deprecated]` attribute of an internal function too; the suffix
    /// of a builtin is precomputed, so its constructor call is only made
    /// where it is observable (observers).
    #[cold]
    #[inline(never)]
    fn observe_deprecated_attribute(&mut self) -> VmResult<()> {
        if let Some(cls) = self.find_class(b"Deprecated") {
            self.construct_with(&cls, Vec::new(), Vec::new())?;
        }
        Ok(())
    }

    pub(crate) fn check_deprecated_call(&mut self, call: &PendingCall) -> VmResult<()> {
        if call.func.flags() & flags::DEPRECATED != 0 {
            // `zend_deprecated_function`.
            let (suffix, scope, code) = match &call.func {
                Func::User(uf) => {
                    let scope = call.scope.clone();
                    let suffix = self.deprecation_suffix(&uf.attributes, scope.as_ref())?;
                    (suffix, scope, crate::errors::level::USER_DEPRECATED)
                }
                Func::Builtin(b) => {
                    let suffix = self
                        .builtin_deprecations
                        .get(&b.name.to_ascii_lowercase())
                        .cloned()
                        .unwrap_or_default();
                    if !suffix.is_empty() && self.observer.enabled {
                        self.observe_deprecated_attribute()?;
                    }
                    (suffix, call.scope.clone(), crate::errors::level::DEPRECATED)
                }
            };
            let name = match (call.magic_name(), &scope) {
                // The __call/__callStatic trampoline carries the called name.
                (Some(m), Some(sc)) => {
                    format!(
                        "{}::{}",
                        crate::object::display_name(&sc.name),
                        m.to_string_lossy()
                    )
                }
                _ => self.func_display(&call.func, scope.as_ref()),
            };
            let kind = if call.scope.is_some() {
                "Method"
            } else {
                "Function"
            };
            let mut msg = format!("{kind} {name}() is deprecated").into_bytes();
            msg.extend_from_slice(&suffix);
            self.error_bytes(code, &msg)?;
        }
        Ok(())
    }

    /// Pushes the frame of a user function call (`ZEND_DO_UCALL`:
    /// `zend_vm_stack_push_call_frame` + `i_init_func_execute_data`).
    ///
    /// The pending call's parts move into the frame, which is set up where
    /// it lives on the frame stack: a `Frame` is a few hundred bytes and
    /// every move of one is a `memcpy`, so a pooled frame is copied once
    /// (pool to stack, [`move_last_frame`]) and initialised in place, and
    /// the arguments move straight into their compiled variables
    /// ([`init_cvs`]), as php-src's SEND ops store them in the callee frame.
    /// `uf` is the user function `call.func` holds.
    pub(crate) fn push_user_call(
        &mut self,
        mut call: PendingCall,
        ret: RetTarget,
        caller_strict: bool,
        from_internal: bool,
    ) -> VmResult<()> {
        if self.frames.len() > 50_000 {
            // A backstop like `execute`'s nesting limit: php-src would have
            // hit its native stack limit by now, so the error is
            // `zend_call_stack_size_error()`'s. The error object is created
            // before the arguments are released (object handle reuse is
            // observable); the rest of the call goes with it, in order.
            let e = crate::builtins::dump::stack_size_error(self);
            self.put_arg_vec(call.args.take_vec());
            return Err(e);
        }
        let PendingCall {
            func,
            this,
            scope,
            called,
            mut args,
            extra,
            closure,
            is_ctor,
            has_named,
            ..
        } = call;
        let (named, magic_name) = match extra {
            None => (Vec::new(), None),
            Some(e) => {
                std::hint::cold_path();
                let e = *e;
                (e.named, e.magic_name)
            }
        };
        let Func::User(uf) = func else { unreachable!() };

        let passed_argc = args.len();

        // `uf.statics` is not looked at (see `simple_ucall`): without
        // static variables the call never reads it, and a cached `static`
        // closure object sits in it.
        if !uf.is_generator()
            && uf.code.num_statics == 0
            && uf.code.num_finally == 0
            && named.is_empty()
            && !self.has_observers()
            && magic_name.is_none()
            && !has_named
            && !args.spilled()
            && passed_argc >= uf.required as usize
            && args.iter().all(Value::is_def)
            && passed_argc <= uf.params.len()
            && uf.params.iter().all(|p| !p.variadic && !p.by_ref)
            && uf.params[..passed_argc]
                .iter()
                .enumerate()
                .all(|(i, p)| match &p.ty {
                    None => true,
                    Some(ty) => args[i].as_opt().is_some_and(|v| param_accepts(ty, v)),
                })
        {
            let idx = self.frames.push_in_place(&uf.code, FrameKind::Function);
            let f = &mut self.frames[idx];
            *f.this_mut() = this;
            *f.scope_mut() = scope;
            *f.called_mut() = called;
            f.set_ret(ret);
            f.set_caller_strict(caller_strict);
            f.set_called_from_internal(from_internal);
            f.set_is_ctor(is_ctor);

            f.args_mut().clear();
            f.args_mut().resize(passed_argc, Value::UNDEF);

            for i in 0..passed_argc {
                if let Some(slot) = f.slots.cvs_mut().get_mut(i) {
                    slot.set(args[i].take());
                }
            }
            args.forget_moved();
            let spare = args.take_spare();

            let mut first_op = 0;
            for i in 0..passed_argc {
                match uf.code.ops.get(first_op) {
                    Some(Op::Recv { n, .. }) if *n as usize == i => first_op += 1,
                    Some(Op::RecvInit { n, skip, .. }) if *n as usize == i => {
                        first_op = *skip as usize;
                    }
                    _ => break,
                }
            }
            f.set_ip(first_op);
            drop(f.set_func(Some(Func::User(uf.clone()))));

            // A closure (e.g. an arrow function passed to `array_map`)
            // binds its captured variables after the arguments, as below.
            if let Some(c) = closure {
                self.bind_closure_vars(idx, &c);
                *self.frames[idx].closure_mut() = Some(c);
            }
            if let Some(v) = spare {
                self.put_arg_vec(v);
            }
            return Ok(());
        }

        let is_generator = uf.is_generator();
        let idx = self.frames.push_in_place(&uf.code, FrameKind::Function);
        let spare_args = {
            let f = &mut self.frames[idx];
            *f.this_mut() = this;
            *f.scope_mut() = scope;
            *f.called_mut() = called;
            f.set_ret(ret);
            f.set_caller_strict(caller_strict);
            f.set_called_from_internal(from_internal);
            f.set_is_ctor(is_ctor);
            f.magic_name_mut().clone_from(&magic_name);
            let spare = if magic_name.is_none()
                && named.is_empty()
                && !has_named
                && !args.is_empty()
                && !args.spilled()
            {
                let n = args.len();
                f.args_mut().clear();
                f.args_mut().resize(n, Value::UNDEF);
                let (slots, code) = f.slots_code_mut();
                let ncv = code.cv_names.len();
                let ops = &code.ops;
                let mut skipping = true;
                let mut first_op = 0;
                let mut bound_count = 0;
                for (i, p) in uf.params.iter().enumerate().take(n) {
                    if p.variadic || i == ncv {
                        break;
                    }
                    if let Some(v) = args[i].take() {
                        let ok = match &p.ty {
                            None => true,
                            Some(ty) => ty.is_mixed() || accepts_without_coercion(ty.mask, &v),
                        };
                        if let Some(slot) = slots.cvs_mut().get_mut(i) {
                            slot.set(Some(v));
                        }
                        bound_count = i + 1;
                        if skipping && ok {
                            match ops.get(first_op) {
                                Some(Op::Recv { n, .. }) if *n as usize == i => first_op += 1,
                                Some(Op::RecvInit { n, skip, .. }) if *n as usize == i => {
                                    first_op = *skip as usize;
                                }
                                _ => skipping = false,
                            }
                        } else {
                            skipping = false;
                        }
                    } else {
                        skipping = false;
                    }
                }
                for j in bound_count..n {
                    f.args_mut()[j] = Value::from_opt(args[j].take());
                }
                f.set_ip(first_op);
                None
            } else {
                let spare = match magic_name {
                    Some(name) if !uf.is_closure() => {
                        // __call($name, $args). `ZEND_CALL_TRAMPOLINE` packs the
                        // arguments as sent: `zend_call_function` does not
                        // unwrap references for a trampoline (bug #50394), the
                        // VM's sends already passed values.
                        let mut arr = HashTable::new();
                        let mut args = args.into_vec();
                        for a in args.drain(..).filter(php_runtime::Value::is_def) {
                            let _ = arr.push(a);
                        }
                        for (k, v) in named {
                            arr.insert(ArrayKey::Str(k), v);
                        }
                        f.args_mut().clear();
                        f.args_mut().push(Value::Str(name));
                        f.args_mut().push(Value::Array(ZArray::from_table(arr)));
                        args
                    }
                    _ => {
                        if !named.is_empty() {
                            f.cold_mut().named = named;
                        }
                        // The frame takes the call's argument buffer (the
                        // extra arguments stay in it); its own goes back to
                        // the pool.
                        std::mem::replace(f.args_mut(), args.into_vec())
                    }
                };
                let first = init_cvs(&uf, f);
                f.set_ip(first);
                Some(spare)
            };
            drop(f.set_func(Some(Func::User(uf.clone()))));
            spare
        };
        if let Some(spare) = spare_args {
            self.put_arg_vec(spare);
        }
        // A pending `memory_limit` violation is raised as a `__call` /
        // `__callStatic` trampoline is entered (`ZEND_VM_ENTER`): the
        // backtrace shows the trampoline (GHSA-8mjj-2r7p-4hg2).
        if php_memlimit::is_pending()
            && self.frames[idx].magic_name().is_some()
            && closure.is_none()
        {
            self.trampoline_entry = Some(idx);
        }
        if let Some(c) = closure {
            self.bind_closure_vars(idx, &c);
            *self.frames[idx].closure_mut() = Some(c);
        }
        if self.observer.enabled && !is_generator {
            self.observer_begin_top();
        }
        Ok(())
    }

    /// Calls a builtin.
    /// The coerced arguments of the internal call on C's ops written into
    /// its frame's slots ([`Vm::icall_mirror`]), as their bits (the
    /// builtin's [`Args`] owns them; the frame's slots are cleared, not
    /// released, after the call). Taken once: a call the builtin makes in
    /// turn has its own.
    #[cold]
    #[inline(never)]
    fn mirror_icall_args(&mut self, args: &Args) {
        let (slots, n, _) = std::mem::replace(
            &mut self.icall_mirror,
            (std::ptr::null_mut(), 0, std::ptr::null()),
        );
        for (i, v) in args.values.iter().take(n).enumerate() {
            // SAFETY: the C-ops call frame's `n` argument slots, holding
            // unowned bits; a bitwise copy of the owned value replaces them.
            unsafe { std::ptr::write(slots.add(i), std::ptr::read(v)) };
        }
    }

    pub(crate) fn call_builtin(
        &mut self,
        b: &Rc<Builtin>,
        mut call: PendingCall,
        strict: bool,
    ) -> VmResult<Value> {
        if !self.observer.enabled {
            if let Some(r) = self.fast_builtin_call(b, &mut call) {
                return r;
            }
        }
        self.call_builtin_framed(b, call, strict)
    }

    /// `ZEND_DO_ICALL` (ref: `Zend/zend_vm_def.h`) of the running frame's
    /// newest pending call, made where the call lies, as C's handler takes
    /// `EX(call)` where `INIT_FCALL` pushed it: the call is read in place in
    /// the caller's `calls`, its inline arguments move into the pooled
    /// builtin frame above the caller (php-src's call frame on the VM
    /// stack, `ZEND_CALL_NUM_ARGS` of them), its function handle moves out
    /// and the vector is cut below it (`EX(call) = call->prev_execute_data`).
    /// [`Vm::call_builtin_pooled`] made the same call from a `PendingCall`
    /// popped first: a 184-byte move, a second handle on the function, an
    /// out-of-line call returning `Option<VmResult>`, and the spent call's
    /// release after it.
    ///
    /// It applies exactly where `op_do_call`'s [`Vm::call_builtin_pooled`]
    /// applies, for a call whose arguments are all in the inline buffer and
    /// whose function has no [`Vm::fast_builtin_call`] id (that one keeps
    /// its handler-less evaluation, tried first as before): with no
    /// observer, no named arguments, `$this`, scope, closure, `__call` name
    /// or partial application, not dynamic and not a constructor, a
    /// function `Builtin::plain_call_upto` answers
    /// [`PlainCall::Named`](crate::func::PlainCall) for (neither deprecated
    /// nor `#[\NoDiscard]`), at least its required arguments and none past
    /// its parameters unless variadic, each accepted as it is, and no
    /// frameless form for them. The steps after the frame holds the
    /// arguments are [`Vm::run_pooled_builtin`]'s, in the same order; the
    /// call's spare buffers and its function handle are released after the
    /// handler, as `release_spent_call` released them. Returns `None`,
    /// having changed nothing (but for a released frame appended to the
    /// pool above the caller when there was none, as the call the general
    /// path makes instead appends it), otherwise.
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // the builtin call protocol, as `call_builtin_pooled`
    fn do_icall_in_place(&mut self, dst: Option<u32>) -> Option<VmResult<Value>> {
        if php_runtime::hint::unexpected(self.observer.enabled) {
            std::hint::cold_path();
            return None;
        }
        let live = self.frames.len();
        if live == 0 {
            std::hint::cold_path();
            return None;
        }
        self.frames
            .ensure_pooled(&self.empty_code, &self.empty_vars);
        let (b, args, spare) = {
            let (caller, frame) = self.frames.both_mut(live)?;
            let pending = caller.calls().len();
            let call = caller.calls_mut().last_mut()?;
            let Func::Builtin(b) = &call.func else {
                std::hint::cold_path();
                return None;
            };
            // `call.extra`: no named arguments, `__call` name or partial
            // application (one pointer test, as php-src's `call_info`
            // flags; a cold part left empty goes the general way too).
            if b.fast_eval_id() != fe::NONE
                || call.has_named
                || call.dynamic
                || call.is_ctor
                || call.extra.is_some()
                || call.this.is_some()
                || call.scope.is_some()
                || call.called.is_some()
                || call.closure.is_some()
            {
                std::hint::cold_path();
                return None;
            }
            let n = call.args.len();
            let (kind, upto) = b.plain_call_upto();
            if kind != crate::func::PlainCall::Named {
                std::hint::cold_path();
                return None;
            }
            let sig = b.signature();
            if n < sig.required as usize || (b.flags & flags::VARIADIC == 0 && n > sig.params.len())
            {
                std::hint::cold_path();
                return None;
            }
            let sent: &[Value] = &call.args;
            let class = (b.flags & flags::FRAMELESS) >> flags::FRAMELESS_SHIFT;
            if class != 0 && crate::special::frameless_args(class, sent) {
                std::hint::cold_path();
                return None;
            }
            // `call_builtin_pooled`'s test of each argument, the same way.
            let table = b.accepts();
            let last = table.last().copied().unwrap_or(u32::MAX);
            let taken = sent.iter().enumerate().all(|(i, arg)| {
                let Some(v) = arg.as_opt() else {
                    std::hint::cold_path();
                    return false;
                };
                if i >= upto {
                    let (by_ref, prefer) = b.param_ref_at(i);
                    if by_ref {
                        return prefer && !v.ty_in(php_runtime::tymask::REFERENCE);
                    }
                }
                crate::func::accepted_param(v, table.get(i).copied().unwrap_or(last), b, i)
            });
            if !taken {
                std::hint::cold_path();
                return None;
            }
            // The call is made from here on.
            if self.checked_callable.is_some() {
                self.checked_callable = None;
            }
            let mut args = self.call_bufs.take_args();
            // The pooled frame is readied for the builtin below
            // (`Frame::ready_builtin`), once the function is out of the
            // call; it becomes the top one after (`enter_pooled`).
            if !frame.args().is_empty() {
                frame.args_mut().clear();
            }
            for arg in &mut *call.args {
                frame.args_mut().push(Value::from_opt(arg.take()));
            }
            call.args.forget_moved();
            // The handler's copies (php-src's handler reads them in the
            // frame).
            crate::func::push_sent_args(&mut args, frame.args());
            // Empty (tested above), but it may own a buffer: released
            // after the handler, as `release_spent_call` released it.
            let spare = call.args.take_spare();
            // What is left of the call owns nothing but its function
            // handle: the inline arguments `..n` moved into the frame and
            // those after `n` are `None` (the buffer is filled in order),
            // the buffer was taken just above, and `$this`, the scopes,
            // the closure and the cold part are `None` (tested above); the
            // other fields are plain data.
            //
            // SAFETY: `pending - 1` is the index of `call` (the last
            // element: `last_mut` found it, so `pending >= 1`). Its `func`
            // is read out once and the vector's length is cut below the
            // element right after, so the element is never dropped or read
            // again and the handle is owned by `func` alone; nothing
            // between the read and the length store can panic. Forgetting
            // the rest of the element leaks nothing (see above).
            let func = unsafe { std::ptr::read(&raw const call.func) };
            // SAFETY: as above.
            unsafe { caller.calls_mut().set_len(pending - 1) };
            let Func::Builtin(b) = func else {
                unreachable!("tested to be a builtin above")
            };
            // `FrameStack::push_builtin_for`'s readying of the pooled
            // frame, named (`PlainCall::Named`, tested above).
            frame.ready_builtin(&self.empty_code, &self.empty_vars, &b, true);
            ready_plain_builtin_frame(frame);
            (b, args, spare)
        };
        self.frames.enter_pooled(live);
        let r = self.run_pooled_builtin(&b, args, live, dst);
        drop(b);
        if let Some(v) = spare {
            drop(v);
        }
        Some(r)
    }

    /// `ZEND_DO_ICALL` of a pending call of a builtin by name whose
    /// arguments are all by value and of the declared types as they are:
    /// the call the tape's prepared native call makes
    /// (`exec::tape::calls::call_native`), from the pending call's inline
    /// arguments or its argument vector (a spread list). A call whose arguments include another call's result, an
    /// array or closure literal, `$this` or a static property is not
    /// prepared by the tape (`stays_prepared`) and comes here; the general
    /// [`Vm::call_builtin_impl`] it took instead moves the call twice,
    /// copies its function, scope and name handles into the frame, tests
    /// each argument's parameter field by field and releases the frame
    /// through `pop_frames_to` (about 900 instructions more than the
    /// prepared call: `implode(',', array_keys($a))` 5,667 against 4,773
    /// as two statements).
    ///
    /// The builtin frame is the pooled one above the caller
    /// (`FrameStack::push_builtin_for`), its argument buffer takes the
    /// arguments (`ZEND_CALL_NUM_ARGS`, what backtraces and
    /// `func_get_args()` of callers read), the handler gets copies and the
    /// declared defaults of the omitted parameters, and the frame is
    /// released in place (`Frame::release_builtin`). It applies to a call
    /// with no named arguments, `$this`, scope, closure, `__call` name or
    /// partial application, not dynamic and not a constructor, with no
    /// observer, of a function `Builtin::plain_call_upto` answers
    /// [`PlainCall::Named`](crate::func::PlainCall) for, given at least its
    /// required arguments, each accepted as it is ([`Builtin::accepts`]),
    /// by value (a value at a prefer-ref parameter too); a function with a frameless class whose
    /// arguments allow its frameless call keeps that one. Returns `None`,
    /// having changed nothing, otherwise.
    ///
    /// Out of line, as [`Vm::push_simple_ucall`] is.
    #[inline(never)]
    #[allow(clippy::too_many_lines)] // the builtin call protocol, as `call_builtin_impl`
    fn call_builtin_pooled(
        &mut self,
        b: &Rc<Builtin>,
        call: &mut PendingCall,
        dst: Option<u32>,
        frameless_elsewhere: bool,
    ) -> Option<VmResult<Value>> {
        if call.has_named
            || call.dynamic
            || call.is_ctor
            || !call.named().is_empty()
            || call.magic_name().is_some()
            || call.this.is_some()
            || call.scope.is_some()
            || call.called.is_some()
            || call.closure.is_some()
            || call.pfa().is_some()
        {
            std::hint::cold_path();
            return None;
        }
        // The arguments are in the inline buffer, or all in the argument
        // vector (`ZEND_SEND_UNPACK` of a list: `array_merge(...$lists)`).
        let from_vec = call.args.spilled();
        let n = call.args.len();
        let (kind, upto) = b.plain_call_upto();
        if kind != crate::func::PlainCall::Named {
            std::hint::cold_path();
            return None;
        }
        let sig = b.signature();
        let nparams = sig.params.len();
        let variadic = b.flags & flags::VARIADIC != 0;
        if n < sig.required as usize || (!variadic && n > nparams) {
            std::hint::cold_path();
            return None;
        }
        let sent: &[Value] = &call.args;
        let class = (b.flags & flags::FRAMELESS) >> flags::FRAMELESS_SHIFT;
        if frameless_elsewhere && class != 0 && crate::special::frameless_args(class, sent) {
            std::hint::cold_path();
            return None;
        }
        let table = b.accepts();
        let last = table.last().copied().unwrap_or(u32::MAX);
        // From the first by-reference parameter on, a by-reference
        // position takes only a value sent to a prefer-ref parameter
        // (`current(f())`: `ZEND_SEND_VAR_NO_REF_EX` passes it by value); a
        // reference sent by the generic `Send` is the general call's
        // (typed-reference writes, `flush_typed_arg_writes`).
        let taken = sent.iter().enumerate().all(|(i, arg)| {
            let Some(v) = arg.as_opt() else {
                std::hint::cold_path();
                return false;
            };
            if i >= upto {
                let (by_ref, prefer) = b.param_ref_at(i);
                if by_ref {
                    return prefer && !v.ty_in(php_runtime::tymask::REFERENCE);
                }
            }
            crate::func::accepted_param(v, table.get(i).copied().unwrap_or(last), b, i)
        });
        if !taken {
            std::hint::cold_path();
            return None;
        }
        // A resolution left by an earlier builtin's callable argument is
        // not this call's (`call_builtin_impl`).
        if self.checked_callable.is_some() {
            self.checked_callable = None;
        }
        // A pooled record, taken whole for the call
        // (`CallBufs::take_args`).
        let mut args = self.call_bufs.take_args();
        let live = self.frames.len();
        let spare = {
            // Readied for `b`, named (tested above): nothing to store
            // when the last call at this depth was of `b`.
            let frame = self
                .frames
                .push_builtin_for(&self.empty_code, &self.empty_vars, b, true);
            if !frame.args().is_empty() {
                frame.args_mut().clear();
            }
            // The frame takes an argument vector as it is (as
            // `call_builtin_impl` does), and the inline arguments one by one.
            let spare = if from_vec {
                Some(std::mem::replace(frame.args_mut(), call.args.take_vec()))
            } else {
                for arg in &mut *call.args {
                    frame.args_mut().push(Value::from_opt(arg.take()));
                }
                None
            };
            // The handler's copies (php-src's handler reads them in the
            // frame).
            crate::func::push_sent_args(&mut args, frame.args());
            ready_plain_builtin_frame(frame);
            spare
        };
        call.args.forget_moved();
        if let Some(buf) = spare.filter(|v| v.capacity() > 0) {
            self.put_arg_vec(buf);
        }
        Some(self.run_pooled_builtin(b, args, live, dst))
    }

    /// `ZEND_DO_ICALL` (ref: `Zend/zend_vm_def.h`) on C's ops of builtin
    /// `b` with the `sent` arguments its frame holds: the handler called on
    /// its copies of them, as C's handler reads them in the frame, without a
    /// pending call. The arguments move to the builtin frame, the slots
    /// keeping their bits unowned for a backtrace ([`Vm::icall_mirror`]);
    /// the caller clears them after the call. `None`, having changed
    /// nothing, for a call that needs
    /// the general protocol: observers, a deprecated or `#[\NoDiscard]`
    /// function, an argument at a by-reference position, a count outside
    /// the signature's, or an argument its parameter does not take as it is
    /// (coercion and its errors are the general call's).
    #[inline(never)]
    ///
    /// # Safety
    /// `slots` are the call frame's `n` argument slots.
    pub(crate) unsafe fn zend_icall_direct(
        &mut self,
        b: &Rc<Builtin>,
        slots: *mut Value,
        n: usize,
    ) -> Option<VmResult<Value>> {
        // SAFETY: the caller's.
        unsafe { self.zend_icall_direct_ex(b, slots, n, false) }
    }

    /// [`Vm::zend_icall_direct`]; `bare`: a frameless call
    /// (`ZEND_FRAMELESS_ICALL_*`), whose handler runs with no frame of its
    /// own, as C runs it (its name and arguments, for an error's origin,
    /// from [`Vm::zend_bare_icall`]); the arguments released after it.
    ///
    /// # Safety
    /// As [`Vm::zend_icall_direct`].
    pub(crate) unsafe fn zend_icall_direct_ex(
        &mut self,
        b: &Rc<Builtin>,
        slots: *mut Value,
        n: usize,
        bare: bool,
    ) -> Option<VmResult<Value>> {
        // SAFETY: the caller's.
        let sent = unsafe { std::slice::from_raw_parts(slots.cast_const(), n) };
        if self.observer.enabled || b.flags & (flags::DEPRECATED | flags::NODISCARD) != 0 {
            std::hint::cold_path();
            return None;
        }
        // A function with an answer for these arguments that reports
        // nothing, throws nothing and runs no PHP code (`fast_eval`, a
        // direct function): evaluated without a frame, as C calls a
        // frameless function's handler; the arguments released here. (Not
        // when the arguments are large for the memory left: the handler
        // reserves its result up front and raises the memory-limit fatal.)
        let fits = !sent
            .iter()
            .any(|v| v.ty_in(php_runtime::tymask::STRING | php_runtime::tymask::ARRAY))
            || {
                let budget: usize = sent
                    .iter()
                    .map(|v| match v.kind() {
                        Kind::Str(s) => s.len(),
                        Kind::Array(a) => a.len().saturating_mul(64),
                        _ => 0,
                    })
                    .sum::<usize>()
                    .saturating_mul(4)
                    .saturating_add(1 << 16);
                php_memlimit::would_fit(budget)
            };
        if !fits {
            std::hint::cold_path();
        } else if n == 1 {
            let id = b.fast_eval_id();
            if id != fe::NONE && !sent[0].is_reference() {
                if let Some(res) = fast_eval(id, &sent[0]) {
                    // SAFETY: the caller's; the slot left undefined.
                    unsafe { drop(std::ptr::replace(slots, Value::UNDEF)) };
                    return Some(self.check_interrupt().map(|()| res));
                }
            }
        }
        let leaf = b.leaf_id();
        if leaf >= crate::direct::BASE
            && n <= DIRECT_ARGS
            && !b.sends_ref_within(n)
            && !sent.iter().any(Value::is_reference)
            && fits
        {
            let mut args: [&Value; DIRECT_ARGS] = [Value::null_ref(); DIRECT_ARGS];
            for (slot, a) in args.iter_mut().zip(sent.iter()) {
                *slot = a;
            }
            if let Some(res) = crate::direct::eval(self, leaf, &args[..n]) {
                for i in 0..n {
                    // SAFETY: the caller's; each slot left undefined.
                    unsafe { drop(std::ptr::replace(slots.add(i), Value::UNDEF)) };
                }
                return Some(self.check_interrupt().map(|()| res));
            }
        }
        let (kind, upto) = b.plain_call_known();
        if kind != crate::func::PlainCall::Named || n > upto {
            std::hint::cold_path();
            return None;
        }
        let sig = b.signature();
        if n < sig.required as usize || (b.flags & flags::VARIADIC == 0 && n > sig.params.len()) {
            std::hint::cold_path();
            return None;
        }
        let table = b.accepts();
        let last = table.last().copied().unwrap_or(u32::MAX);
        let taken = sent.iter().enumerate().all(|(i, v)| {
            !v.is_undef()
                && !v.ty_in(php_runtime::tymask::REFERENCE)
                && crate::func::accepted_param(v, table.get(i).copied().unwrap_or(last), b, i)
        });
        if !taken {
            std::hint::cold_path();
            return None;
        }
        if self.checked_callable.is_some() {
            self.checked_callable = None;
        }
        let mut args = self.call_bufs.take_args();
        if bare {
            // The handler on its copies of the arguments (`ZEND_FLF_HANDLER`),
            // no frame pushed; the declared defaults of omitted parameters.
            crate::func::push_sent_args(&mut args, sent);
            let sig = b.signature();
            let upto = if b.flags & flags::VARIADIC != 0 {
                sig.params.len().saturating_sub(1)
            } else {
                sig.params.len()
            };
            while args.values.len() < upto {
                let i = args.values.len();
                match self.builtin_default(b, i) {
                    Some(d) if i >= sig.required as usize => {
                        args.values.push(d);
                        args.passed.push(false);
                    }
                    _ => break,
                }
            }
            if self.magic_call_name.is_some() {
                self.magic_call_name = None;
            }
            if let Some(old) = args.func.replace(Rc::clone(b)) {
                drop(old);
            }
            let saved = std::mem::replace(
                &mut self.zend_bare_icall,
                (Rc::as_ptr(b), self.frames.len(), slots.cast_const(), n),
            );
            let mut r = (b.handler)(self, &mut args);
            self.zend_bare_icall = saved;
            if r.is_ok() {
                if let Err(e) = self.check_interrupt() {
                    r = Err(e);
                }
            }
            args.release_in_place();
            self.call_bufs.put_args(args);
            for i in 0..n {
                // SAFETY: the caller's; each slot left undefined.
                unsafe { drop(std::ptr::replace(slots.add(i), Value::UNDEF)) };
            }
            return Some(r);
        }
        let live = self.frames.len();
        {
            let frame = self
                .frames
                .push_builtin_for(&self.empty_code, &self.empty_vars, b, true);
            if !frame.args().is_empty() {
                frame.args_mut().clear();
            }
            for i in 0..n {
                // SAFETY: the caller's; the slot keeps the bits, unowned.
                frame
                    .args_mut()
                    .push(unsafe { std::ptr::read(slots.add(i)) });
            }
            crate::func::push_sent_args(&mut args, frame.args());
            ready_plain_builtin_frame(frame);
        }
        self.icall_mirror = (slots, n, Rc::as_ptr(b));
        let r = self.run_pooled_builtin(b, args, live, None);
        self.icall_mirror = (std::ptr::null_mut(), 0, std::ptr::null());
        Some(r)
    }

    /// [`Vm::call_prepared`] of a builtin function (`array_map('strtoupper',
    /// $a)`, `usort($a, 'strcmp')`, `array_filter($a, 'is_int')`): the call
    /// [`Vm::call_builtin_pooled`] makes for a pending call, made from the
    /// argument slice (moved out, left `null`) without the pending call
    /// that clones the template, is moved by value through `call_pending`,
    /// `call_pending_ex`, `call_builtin`, `call_builtin_framed` and
    /// `call_builtin_impl` (184 bytes a move) and takes its arguments
    /// through a pooled vector, and with the
    /// handler-less evaluation of the one-argument predicates
    /// ([`Vm::fast_builtin_call`]). The interrupt check and the
    /// exception's interruption are `call_pending_ex`'s.
    ///
    /// `None`, having changed nothing, for a template or arguments that
    /// need the general call: a method, closure, named, spread or
    /// partially applied callee, a deprecated or `#[\NoDiscard]` function,
    /// a reference argument (dereferenced, or a by-reference parameter's
    /// warning, by the general call), or an argument its parameter does not
    /// take as it is.
    #[inline(never)]
    fn call_prepared_builtin(
        &mut self,
        template: &PendingCall,
        b: &Rc<Builtin>,
        args: &mut [Value],
    ) -> Option<VmResult<Value>> {
        if self.observer.enabled
            || b.flags & (flags::DEPRECATED | flags::NODISCARD) != 0
            || template.has_named
            || template.dynamic
            || template.is_ctor
            || template.magic_name().is_some()
            || template.this.is_some()
            || template.scope.is_some()
            || template.called.is_some()
            || template.closure.is_some()
            || template.pfa().is_some()
            || !template.named().is_empty()
            || !template.args.is_empty()
        {
            std::hint::cold_path();
            return None;
        }
        let n = args.len();
        if args.iter().any(Value::is_reference) {
            std::hint::cold_path();
            return None;
        }
        let id = b.fast_eval_id();
        if id != fe::NONE && n == 1 {
            if let Some(res) = fast_eval(id, &args[0]) {
                if let Err(e) = self.check_interrupt() {
                    return Some(Err(e));
                }
                args[0] = Value::Null;
                return Some(Ok(res));
            }
        }
        // A builtin with a direct function (`crate::direct`: `trim`,
        // `strtolower`, ...): evaluated without a frame when its arguments
        // have a shape it answers, as the tape's direct call of it by name
        // does (`calls::direct_now`). It reports nothing, throws nothing and
        // runs no PHP code; anything else gets `None` and the framed call.
        let leaf = b.leaf_id();
        if leaf >= crate::direct::BASE && n <= DIRECT_ARGS && !b.sends_ref_within(n) {
            let mut sent: [&Value; DIRECT_ARGS] = [Value::null_ref(); DIRECT_ARGS];
            for (slot, a) in sent.iter_mut().zip(args.iter()) {
                *slot = a;
            }
            if let Some(res) = crate::direct::eval(self, leaf, &sent[..n]) {
                if let Err(e) = self.check_interrupt() {
                    return Some(Err(e));
                }
                for a in args.iter_mut() {
                    drop(std::mem::take(a));
                }
                return Some(Ok(res));
            }
        }
        let (kind, upto) = b.plain_call_upto();
        if kind != crate::func::PlainCall::Named {
            std::hint::cold_path();
            return None;
        }
        let sig = b.signature();
        let nparams = sig.params.len();
        if n < sig.required as usize || (b.flags & flags::VARIADIC == 0 && n > nparams) {
            std::hint::cold_path();
            return None;
        }
        let class = (b.flags & flags::FRAMELESS) >> flags::FRAMELESS_SHIFT;
        if class != 0 && crate::special::frameless_values(class, args) {
            std::hint::cold_path();
            return None;
        }
        let table = b.accepts();
        let last = table.last().copied().unwrap_or(u32::MAX);
        let taken = args.iter().enumerate().all(|(i, v)| {
            if i >= upto {
                let (by_ref, prefer) = b.param_ref_at(i);
                if by_ref {
                    return prefer;
                }
            }
            crate::func::accepted_param(v, table.get(i).copied().unwrap_or(last), b, i)
        });
        if !taken {
            std::hint::cold_path();
            return None;
        }
        if let Err(e) = self.check_interrupt() {
            return Some(Err(e));
        }
        if self.checked_callable.is_some() {
            self.checked_callable = None;
        }
        let mut hargs = self.call_bufs.take_args();
        let live = self.frames.len();
        {
            // Readied for `b`, named (tested above).
            let frame = self
                .frames
                .push_builtin_for(&self.empty_code, &self.empty_vars, b, true);
            if !frame.args().is_empty() {
                frame.args_mut().clear();
            }
            for a in args.iter_mut() {
                frame.args_mut().push(std::mem::take(a));
            }
            crate::func::push_sent_args(&mut hargs, frame.args());
            ready_plain_builtin_frame(frame);
        }
        Some(match self.run_pooled_builtin(b, hargs, live, None) {
            Err(Throw::Exception(old)) => self.interrupt_after_throw(old),
            r => r,
        })
    }

    /// The part of [`Vm::call_builtin_pooled`] after its builtin frame
    /// (the pooled one at `live`) holds the arguments and `args` its
    /// copies: the declared defaults of the omitted parameters, the handler,
    /// the interrupt check, the record's return to the pool, the pending
    /// destructors, and the frame's release.
    fn run_pooled_builtin(
        &mut self,
        b: &Rc<Builtin>,
        mut args: Box<crate::func::Args>,
        live: usize,
        dst: Option<u32>,
    ) -> VmResult<Value> {
        let sig = b.signature();
        let nparams = sig.params.len();
        let variadic = b.flags & flags::VARIADIC != 0;
        // The declared defaults of the omitted trailing parameters, not
        // marked as passed.
        let upto = if variadic {
            nparams.saturating_sub(1)
        } else {
            nparams
        };
        while args.values.len() < upto {
            let i = args.values.len();
            match self.builtin_default(b, i) {
                Some(d) if i >= sig.required as usize => {
                    args.values.push(d);
                    args.passed.push(false);
                }
                _ => break,
            }
        }
        self.pending_call_dst = dst;
        // Stored only when set: the assignment ran the out-of-line drop
        // glue of the old `Option<ZStr>` on every call.
        if self.magic_call_name.is_some() {
            self.magic_call_name = None;
        }
        // The pooled record's `func` is empty (`Args::release_in_place`).
        if let Some(old) = args.func.replace(Rc::clone(b)) {
            drop(old);
        }
        if std::ptr::eq(self.icall_mirror.2, Rc::as_ptr(b)) {
            std::hint::cold_path();
            self.mirror_icall_args(&args);
        }
        crate::callstats::note_native(b.name.as_bytes());
        let mut r = (b.handler)(self, &mut args);
        if r.is_ok() {
            if let Err(e) = self.check_interrupt() {
                r = Err(e);
            }
        }
        // Emptied (`Args::release_in_place`), back to the pool.
        args.release_in_place();
        self.call_bufs.put_args(args);
        // Released by the handler, destructed while its frame is current.
        if object::has_pending_destructors() && self.frames.len() == live + 1 {
            if let Err(e) = self.run_pending_destructors() {
                r = match (r, e) {
                    (Ok(_), e) => Err(e),
                    (Err(Throw::Exception(old)), Throw::Exception(new)) => {
                        crate::exceptions::chain_previous(&new, &old);
                        Err(Throw::Exception(new))
                    }
                    (Err(old), _) => Err(old),
                };
            }
        }
        if self.frames.len() == live + 1
            && self
                .frames
                .pooled_at_mut(live)
                .release_builtin(&self.empty_vars)
        {
            self.frames.pop_cleared_top();
        } else {
            self.pop_frames_to(live + 1);
        }
        r
    }

    /// An internal method called from native code (`zend_call_method`:
    /// `FilterIterator::valid()` for a `foreach`, an inner iterator's
    /// `next()`, ...), as [`Vm::call_builtin_pooled`] calls a function: the
    /// pooled builtin frame above the current one takes `$this`, the
    /// method's scope and the object's class and the arguments, the handler
    /// gets copies of them and the declared defaults of the omitted
    /// parameters, and the frame is released by [`Vm::pop_frames_to`]
    /// (`Frame::release_native_call`). The general way there
    /// (`pending_for_method`, `call_pending_ex`, `call_builtin_framed`,
    /// `call_builtin_impl`) built and moved a pending call and tested each
    /// argument field by field: ~1,000 instructions a call.
    ///
    /// It applies with no observer, to a non-static method that is neither
    /// deprecated nor `#[\NoDiscard]`, whose builtin makes a plain call
    /// ([`Builtin::plain_call_upto`]), given at least its required
    /// arguments and none past its parameters, each a value its parameter
    /// takes as it is (no by-reference parameter among them), and that has
    /// no frameless form for them. `Err` gives the arguments back,
    /// nothing changed, otherwise.
    #[inline(never)]
    fn call_builtin_method_native(
        &mut self,
        o: &Obj,
        m: &Rc<Method>,
        b: &Rc<Builtin>,
        mut args: Vec<Value>,
    ) -> Result<VmResult<Value>, Vec<Value>> {
        if self.observer.enabled
            || m.is_static()
            || b.flags & (flags::DEPRECATED | flags::NODISCARD) != 0
        {
            std::hint::cold_path();
            return Err(args);
        }
        let n = args.len();
        let (kind, upto) = b.plain_call_upto();
        if kind != crate::func::PlainCall::Named || n > upto {
            std::hint::cold_path();
            return Err(args);
        }
        let sig = b.signature();
        let nparams = sig.params.len();
        let variadic = b.flags & flags::VARIADIC != 0;
        if n < sig.required as usize || (!variadic && n > nparams) {
            std::hint::cold_path();
            return Err(args);
        }
        // By-value arguments are passed dereferenced (`call_pending_ex`).
        for a in &mut args {
            if let Some(r) = a.as_php_ref() {
                let v = r.get();
                *a = v;
            }
        }
        let table = b.accepts();
        let last = table.last().copied().unwrap_or(u32::MAX);
        if !args.iter().enumerate().all(|(i, v)| {
            crate::func::accepted_param(v, table.get(i).copied().unwrap_or(last), b, i)
        }) {
            std::hint::cold_path();
            return Err(args);
        }
        let class = (b.flags & flags::FRAMELESS) >> flags::FRAMELESS_SHIFT;
        if class != 0 {
            let sent: Vec<Value> = args.to_vec();
            if crate::special::frameless_args(class, &sent) {
                std::hint::cold_path();
                return Err(args);
            }
        }
        // `zend_call_function` services pending interrupts before the call.
        if let Err(t) = self.check_interrupt() {
            return Ok(Err(t));
        }
        if self.checked_callable.is_some() {
            self.checked_callable = None;
        }
        let mut hargs = self.call_bufs.take_args();
        let live = self.frames.len();
        {
            let frame = self.frames.push_builtin(&self.empty_code, &self.empty_vars);
            if !frame.args().is_empty() {
                frame.args_mut().clear();
            }
            hargs.values.extend(args.iter().map(crate::func::copy_arg));
            frame.args_mut().append(&mut args);
            if !frame.named().is_empty() {
                frame.cold_mut().named.clear();
            }
            set_opt(frame.this_mut(), Some(o.clone()));
            set_opt(frame.closure_mut(), None);
            set_opt(frame.scope_mut(), Some(m.scope()));
            set_opt(frame.called_mut(), Some(Rc::clone(object::class_of(o))));
            set_opt(frame.magic_name_mut(), None);
            drop(frame.set_func(Some(Func::Builtin(Rc::clone(b)))));
            set_opt(frame.builtin_name_mut(), Some(b.name.clone()));
            frame.set_observer_hidden(false);
        }
        if args.capacity() > 0 {
            drop(args);
        }
        let given = hargs.values.len();
        crate::special::push_passed(&mut hargs.passed, given);
        let upto = if variadic {
            nparams.saturating_sub(1)
        } else {
            nparams
        };
        while hargs.values.len() < upto {
            let i = hargs.values.len();
            match self.builtin_default(b, i) {
                Some(d) if i >= sig.required as usize => {
                    hargs.values.push(d);
                    hargs.passed.push(false);
                }
                _ => break,
            }
        }
        hargs.this = Some(o.clone());
        hargs.called = Some(Rc::clone(object::class_of(o)));
        self.pending_call_dst = None;
        self.magic_call_name = None;
        hargs.func = Some(Rc::clone(b));
        crate::callstats::note_native(b.name.as_bytes());
        let mut r = (b.handler)(self, &mut hargs);
        if r.is_ok() {
            if let Err(e) = self.check_interrupt() {
                r = Err(e);
            }
        }
        if self.checked_callable.is_some() {
            self.checked_callable = None;
        }
        hargs.release_in_place();
        self.call_bufs.put_args(hargs);
        if object::has_pending_destructors() && self.frames.len() == live + 1 {
            if let Err(e) = self.run_pending_destructors() {
                r = match (r, e) {
                    (Ok(_), e) => Err(e),
                    (Err(Throw::Exception(old)), Throw::Exception(new)) => {
                        crate::exceptions::chain_previous(&new, &old);
                        Err(Throw::Exception(new))
                    }
                    (Err(old), _) => Err(old),
                };
            }
        }
        if let Some(f) = self.frames.get(live) {
            root_released_args(f.args());
        }
        self.pop_frames_to(live + 1);
        Ok(match r {
            Err(Throw::Exception(old)) => self.interrupt_after_throw(old),
            r => r,
        })
    }

    /// [`Vm::call_builtin`] after its [`Vm::fast_builtin_call`] attempt
    /// (which `op_do_call` has just made itself).
    #[inline]
    fn call_builtin_framed(
        &mut self,
        b: &Rc<Builtin>,
        call: PendingCall,
        strict: bool,
    ) -> VmResult<Value> {
        if !self.observer.enabled {
            // php-src's frameless internal calls, where no frame can be seen.
            if crate::special::frameless_call(b, &call) {
                return self.call_builtin_frameless(b, call);
            }
            return self.call_builtin_impl(b, call, strict, false);
        }
        let depth = self.frames.len();
        let keep = std::mem::replace(&mut self.observer.keep_builtin_frame, true);
        let quiet = std::mem::take(&mut self.observer.quiet_builtin);
        let result = self.call_builtin_impl(b, call, strict, quiet);
        self.observer.keep_builtin_frame = keep;
        self.observer_end_frame(depth, result.as_ref().ok(), result.as_ref().err());
        self.frames.truncate(depth);
        result
    }

    /// [`Vm::fast_builtin_call`] of a prepared one-argument call of `b`
    /// (`exec/tape/calls.rs`, `call_native`): the argument sent into the
    /// pooled frame is evaluated without the handler, as the frameless call
    /// of `Vm::frameless_icall_prepared` evaluates its quick functions, the
    /// caller's resume point saved (`SAVE_OPLINE`), the argument released
    /// and the result stored in `dst`. `None`, nothing changed, when the
    /// function needs its handler for the argument.
    pub(crate) fn fast_eval_prepared(
        &mut self,
        b: &Builtin,
        calls_len: usize,
        dst: Option<u32>,
        caller_ip: usize,
    ) -> Option<VmResult<()>> {
        if b.flags & (flags::DEPRECATED | flags::NODISCARD) != 0 {
            std::hint::cold_path();
            return None;
        }
        let id = b.fast_eval_id();
        let live = self.frames.len();
        let (caller, frame) = self.frames.both_mut(live)?;
        if caller.calls().len() != calls_len || frame.args().len() != 1 {
            std::hint::cold_path();
            return None;
        }
        // The names are global functions': a method of the same name
        // (`BcMath\Number::sqrt($scale)`, readied with its `$this` and
        // scopes) is not one of them.
        if frame.this().is_some() || frame.called().is_some() || frame.scope().is_some() {
            std::hint::cold_path();
            return None;
        }
        let a0 = frame.args()[0].as_opt()?;
        let v = match a0.kind() {
            Kind::Reference(r) => fast_eval(id, &*r.try_borrow()?)?,
            _ => fast_eval(id, a0)?,
        };
        caller.set_ip(caller_ip);
        frame.args_mut().clear();
        if let Err(e) = self.check_interrupt() {
            return Some(Err(e));
        }
        self.put_call_result(dst, v);
        Some(Ok(()))
    }

    /// Fast path for single-argument builtin calls matching deterministic type
    /// predicates (`is_int`, `is_string`, `is_array`, etc.) or scalar functions
    /// (`strlen`, `count`). Avoids full call-frame setup and parameter reflection.
    #[inline]
    fn fast_builtin_call(
        &mut self,
        b: &Builtin,
        call: &mut PendingCall,
    ) -> Option<VmResult<Value>> {
        let id = b.fast_eval_id();
        if id == fe::NONE
            || b.flags & (flags::DEPRECATED | flags::NODISCARD) != 0
            || call.has_named
            || !call.named().is_empty()
            || call.is_ctor
            || call.magic_name().is_some()
            || call.dynamic
            // The names are global functions': a method of the same name
            // (`BcMath\Number::sqrt`) is not one of them.
            || call.scope.is_some()
            || call.this.is_some()
        {
            return None;
        }
        let raw = if call.args.len() == 1 {
            call.args[0].as_opt()?
        } else {
            return None;
        };
        let res = match raw.kind() {
            Kind::Reference(r) => {
                let borrowed = r.try_borrow()?;
                fast_eval(id, &borrowed)?
            }
            _ => fast_eval(id, raw)?,
        };
        if let Err(e) = self.check_interrupt() {
            return Some(Err(e));
        }
        call.args.clear();
        if let Some(v) = call.args.take_spare() {
            self.put_arg_vec(v);
        }
        // (The cold part, `None` for nearly every call here, goes with the
        // call: its drop is one pointer test.)
        Some(Ok(res))
    }

    /// [`Vm::fast_builtin_call`] of the running frame's newest pending
    /// call, made where it lies: the call is read in place, and once
    /// answered it is dropped where it lies (`Vec::truncate`) rather than
    /// popped first, a 184-byte move per call (php-src's
    /// `ZEND_DO_ICALL` reads its call frame on the VM stack and lowers
    /// the stack top). The same tests, in the same order, and the same
    /// releases: the interrupt check after the evaluation, then the
    /// argument and the argument buffer (back to the pool), or on an
    /// interrupt the whole call after the check. `None`, having changed
    /// nothing, where `fast_builtin_call` would answer `None`, and while
    /// observers are enabled (as `op_do_call` tried it).
    #[inline(never)]
    fn fast_builtin_call_in_place(&mut self) -> Option<VmResult<Value>> {
        if php_runtime::hint::unexpected(self.observer.enabled) {
            std::hint::cold_path();
            return None;
        }
        let res = {
            let frame = self.frames.last_mut()?;
            let call = frame.calls_mut().last_mut()?;
            let Func::Builtin(b) = &call.func else {
                return None;
            };
            let id = b.fast_eval_id();
            if id == fe::NONE
                || b.flags & (flags::DEPRECATED | flags::NODISCARD) != 0
                || call.has_named
                || !call.named().is_empty()
                || call.is_ctor
                || call.magic_name().is_some()
                || call.dynamic
                // The names are global functions': a method of the same
                // name (`BcMath\Number::sqrt`) is not one of them.
                || call.scope.is_some()
                || call.this.is_some()
            {
                return None;
            }
            let raw = if call.args.len() == 1 {
                call.args[0].as_opt()?
            } else {
                return None;
            };
            match raw.kind() {
                Kind::Reference(r) => {
                    let borrowed = r.try_borrow()?;
                    fast_eval(id, &borrowed)?
                }
                _ => fast_eval(id, raw)?,
            }
        };
        let interrupted = self.check_interrupt();
        let spare = {
            let calls = self.frames.last_mut().expect("active frame").calls_mut();
            let spare = match (&interrupted, calls.last_mut()) {
                (Ok(()), Some(call)) => {
                    call.args.clear();
                    call.args.take_spare()
                }
                _ => None,
            };
            let len = calls.len();
            calls.truncate(len.saturating_sub(1));
            spare
        };
        if let Some(args) = spare {
            self.put_arg_vec(args);
        }
        Some(interrupted.map(|()| res))
    }
}

/// The functions [`fast_builtin_call`](Vm::fast_builtin_call) evaluates
/// without their handlers, by the id [`fast_eval_id`] gives their names
/// (kept by each [`Builtin`]: `Builtin::fast_eval_id`), so a call matches
/// one byte instead of the name against each of them.
/// The most arguments a direct function takes from a callback
/// ([`Vm::call_prepared_builtin`]), as the tape's leaf calls take
/// (`exec::tape::calls`).
const DIRECT_ARGS: usize = 4;

pub(crate) mod fe {
    /// Not one of them.
    pub(crate) const NONE: u8 = 0;
    pub(crate) const IS_INT: u8 = 1;
    pub(crate) const IS_STRING: u8 = 2;
    pub(crate) const IS_ARRAY: u8 = 3;
    pub(crate) const IS_BOOL: u8 = 4;
    pub(crate) const IS_NULL: u8 = 5;
    pub(crate) const IS_FLOAT: u8 = 6;
    pub(crate) const IS_OBJECT: u8 = 7;
    pub(crate) const IS_RESOURCE: u8 = 8;
    pub(crate) const IS_SCALAR: u8 = 9;
    pub(crate) const IS_NUMERIC: u8 = 10;
    pub(crate) const STRLEN: u8 = 11;
    pub(crate) const COUNT: u8 = 12;
    pub(crate) const ABS: u8 = 13;
    pub(crate) const ORD: u8 = 14;
    pub(crate) const CHR: u8 = 15;
    pub(crate) const IS_ITERABLE: u8 = 16;
    pub(crate) const IS_COUNTABLE: u8 = 17;
    pub(crate) const GETTYPE: u8 = 18;
    pub(crate) const GET_CLASS: u8 = 19;
    pub(crate) const SPL_OBJECT_ID: u8 = 20;
    pub(crate) const ARRAY_IS_LIST: u8 = 21;
    /// `intval($v)`, `floatval($v)`, `boolval($v)` with one argument: the
    /// casts (a by-name call compiles to the cast op; these ids serve calls
    /// made otherwise, a callback's `array_map('intval', ...)`).
    pub(crate) const INTVAL: u8 = 22;
    pub(crate) const FLOATVAL: u8 = 23;
    pub(crate) const BOOLVAL: u8 = 24;
    /// The last of the ids above (`special::QUICK_FAST` adds them to its
    /// own range).
    pub(crate) const LAST: u8 = BOOLVAL;
    /// A math function of [`super::float_builtin_eval`]: this plus its
    /// [`super::ff`] id.
    pub(crate) const FLOAT_BASE: u8 = 64;
}

/// The [`fe`] id of the builtin named `name`.
pub(crate) fn fast_eval_id(name: &[u8]) -> u8 {
    match name {
        b"is_int" | b"is_integer" | b"is_long" => fe::IS_INT,
        b"is_string" => fe::IS_STRING,
        b"is_array" => fe::IS_ARRAY,
        b"is_bool" => fe::IS_BOOL,
        b"is_null" => fe::IS_NULL,
        b"is_float" | b"is_double" | b"is_real" => fe::IS_FLOAT,
        b"is_object" => fe::IS_OBJECT,
        b"is_resource" => fe::IS_RESOURCE,
        b"is_scalar" => fe::IS_SCALAR,
        b"is_numeric" => fe::IS_NUMERIC,
        b"strlen" => fe::STRLEN,
        b"count" | b"sizeof" => fe::COUNT,
        b"abs" => fe::ABS,
        b"ord" => fe::ORD,
        b"chr" => fe::CHR,
        b"is_iterable" => fe::IS_ITERABLE,
        b"is_countable" => fe::IS_COUNTABLE,
        b"gettype" => fe::GETTYPE,
        b"get_class" => fe::GET_CLASS,
        b"spl_object_id" => fe::SPL_OBJECT_ID,
        b"array_is_list" => fe::ARRAY_IS_LIST,
        b"intval" => fe::INTVAL,
        b"floatval" | b"doubleval" => fe::FLOATVAL,
        b"boolval" => fe::BOOLVAL,
        _ => float_fn_id(name).map_or(fe::NONE, |f| fe::FLOAT_BASE + f),
    }
}

/// Whether `n` arguments of a call made from native code go in `call`'s
/// inline buffer ([`Vm::give_args`]): a user function with neither a
/// by-reference nor a variadic parameter, so that `push_user_call` takes
/// its plain branch (which only takes inline arguments).
fn inline_args_fit(call: &PendingCall, n: usize) -> bool {
    match &call.func {
        Func::User(uf) => {
            n <= crate::vm::INLINE_ARGS
                && call.magic_name().is_none()
                && !uf.params.iter().any(|p| p.by_ref || p.variadic)
        }
        Func::Builtin(_) => false,
    }
}

/// Puts `args` into `call`'s inline buffer, dereferenced (as
/// `call_pending_ex` dereferences them); [`inline_args_fit`] said they fit.
fn fill_inline_args(call: &mut PendingCall, args: impl IntoIterator<Item = Value>) {
    call.args.clear();
    for v in args {
        call.args.push(match v.try_into_ref() {
            Ok(r) => r.get(),
            Err(v) => v,
        });
    }
}

#[cfg(test)]
fn fast_builtin_eval(name: &[u8], val: &Value) -> Option<Value> {
    fast_eval(fast_eval_id(name), val)
}

/// What the builtin with [`fe`] id `id` returns for `val`, when its handler
/// reports nothing for it; `None` otherwise (the handler runs).
#[inline]
pub(crate) fn fast_eval(id: u8, val: &Value) -> Option<Value> {
    match id {
        fe::INTVAL => crate::exec::plain_cast(crate::opcode::CastKind::Int, val),
        fe::FLOATVAL => crate::exec::plain_cast(crate::opcode::CastKind::Float, val),
        fe::BOOLVAL => crate::exec::plain_cast(crate::opcode::CastKind::Bool, val),
        fe::IS_INT => Some(Value::Bool(val.ty_in(php_runtime::tymask::LONG))),
        fe::IS_STRING => Some(Value::Bool(val.ty_in(php_runtime::tymask::STRING))),
        fe::IS_ARRAY => Some(Value::Bool(val.ty_in(php_runtime::tymask::ARRAY))),
        fe::IS_BOOL => Some(Value::Bool(val.ty_in(php_runtime::tymask::BOOL))),
        fe::IS_NULL => Some(Value::Bool(
            val.ty_in(php_runtime::tymask::UNDEF | php_runtime::tymask::NULL),
        )),
        fe::IS_FLOAT => Some(Value::Bool(val.ty_in(php_runtime::tymask::DOUBLE))),
        fe::IS_OBJECT => Some(Value::Bool(val.ty_in(php_runtime::tymask::OBJECT))),
        fe::IS_RESOURCE => Some(Value::Bool(
            matches!(val.kind(), Kind::Resource(r) if !r.is_closed()),
        )),
        fe::IS_SCALAR => Some(Value::Bool(val.ty_in(
            php_runtime::tymask::LONG
                | php_runtime::tymask::DOUBLE
                | php_runtime::tymask::STRING
                | php_runtime::tymask::BOOL,
        ))),
        fe::IS_NUMERIC => Some(Value::Bool(match val.kind() {
            Kind::Int(_) | Kind::Float(_) => true,
            Kind::Str(s) => php_runtime::numeric::is_numeric(s.as_bytes()),
            _ => false,
        })),
        fe::STRLEN => match val.kind() {
            Kind::Str(s) => Some(Value::Int(i64::try_from(s.len()).unwrap_or(i64::MAX))),
            _ => None,
        },
        fe::COUNT => match val.kind() {
            Kind::Array(a) => Some(Value::Int(i64::try_from(a.len()).unwrap_or(i64::MAX))),
            _ => None,
        },
        fe::ABS => match val.kind() {
            Kind::Int(i) if *i != i64::MIN => Some(Value::Int(i.abs())),
            Kind::Float(f) => Some(Value::Float(f.abs())),
            _ => None,
        },
        fe::ORD => match val.kind() {
            Kind::Str(s) if s.len() == 1 => Some(Value::Int(i64::from(s.as_bytes()[0]))),
            _ => None,
        },
        fe::CHR => match val.kind() {
            // The shared one-character string (`ZSTR_CHAR`), as the
            // handler returns it.
            Kind::Int(c) => u8::try_from(*c)
                .ok()
                .map(|c| Value::Str(ZStr::from_byte(c))),
            _ => None,
        },
        // `is_iterable()`, `is_countable()` (`mixed`): an array, or an
        // object of a class implementing the interface.
        fe::IS_ITERABLE | fe::IS_COUNTABLE => Some(Value::Bool(match val.kind() {
            Kind::Array(_) => true,
            Kind::Object(o) => {
                crate::object::class_of(o).instance_of_name(if id == fe::IS_ITERABLE {
                    b"traversable"
                } else {
                    b"countable"
                })
            }
            _ => false,
        })),
        fe::GETTYPE => Some(Value::Str(ZStr::from(val.legacy_type_name()))),
        // The ones taking an object, or an array: any other argument is
        // the handler's to refuse (its `TypeError`).
        fe::GET_CLASS => match val.kind() {
            Kind::Object(o) => Some(Value::Str(crate::object::class_of(o).name.clone())),
            _ => None,
        },
        fe::SPL_OBJECT_ID => match val.kind() {
            Kind::Object(o) => Some(Value::Int(i64::from(o.handle()))),
            _ => None,
        },
        fe::ARRAY_IS_LIST => match val.kind() {
            Kind::Array(a) => Some(Value::Bool(a.is_list())),
            _ => None,
        },
        id if id >= fe::FLOAT_BASE => float_fn_eval(id - fe::FLOAT_BASE, val),
        _ => None,
    }
}

/// The one-argument math functions of `ext/standard/math.c` evaluated
/// without their handlers, for an int or a float argument (`None` for
/// any other name or argument): what the handler returns, computed by the
/// same functions, for arguments with which the handler reports nothing.
/// `Z_PARAM_DOUBLE` (`sqrt()`, `sin()`, ..., `log()` without a base,
/// `is_nan()`) widens an int silently in either typing mode;
/// `Z_PARAM_NUMBER` (`floor()`, `ceil()`, `round()` without places or
/// mode) takes an int as it is. These are the functions of frameless
/// classes `FLOAT`, `LOG` and `ROUND` (`special::frameless_flags`) called
/// with one argument, so the frameless call needs no handler, argument
/// buffers or signature for them.
///
/// The names are matched most frequent first ([`float_fn_id`]); a name
/// that is not one of them (an alias, say) falls back to the handler.
#[inline]
pub(crate) fn float_builtin_eval(name: &[u8], val: &Value) -> Option<Value> {
    float_fn_eval(float_fn_id(name)?, val)
}

/// The functions [`float_builtin_eval`] evaluates, by the id
/// [`float_fn_id`] gives their names: what a caller that resolved the name
/// once (a tape instruction) carries instead of it.
pub(crate) mod ff {
    pub(crate) const SQRT: u8 = 0;
    pub(crate) const SIN: u8 = 1;
    pub(crate) const COS: u8 = 2;
    pub(crate) const FLOOR: u8 = 3;
    pub(crate) const CEIL: u8 = 4;
    pub(crate) const ROUND: u8 = 5;
    pub(crate) const EXP: u8 = 6;
    pub(crate) const TAN: u8 = 7;
    pub(crate) const ATAN: u8 = 8;
    pub(crate) const LOG: u8 = 9;
    pub(crate) const LOG10: u8 = 10;
    pub(crate) const ASIN: u8 = 11;
    pub(crate) const ACOS: u8 = 12;
    pub(crate) const SINH: u8 = 13;
    pub(crate) const COSH: u8 = 14;
    pub(crate) const TANH: u8 = 15;
    pub(crate) const ASINH: u8 = 16;
    pub(crate) const ACOSH: u8 = 17;
    pub(crate) const ATANH: u8 = 18;
    pub(crate) const EXPM1: u8 = 19;
    pub(crate) const LOG1P: u8 = 20;
    pub(crate) const DEG2RAD: u8 = 21;
    pub(crate) const RAD2DEG: u8 = 22;
    pub(crate) const IS_NAN: u8 = 23;
    pub(crate) const IS_FINITE: u8 = 24;
    pub(crate) const IS_INFINITE: u8 = 25;
    /// One more than the largest id.
    pub(crate) const COUNT: u8 = 26;
}

/// The id ([`ff`]) of the function of [`float_builtin_eval`] named `name`
/// (lower case); `None` for any other name.
#[inline]
pub(crate) fn float_fn_id(name: &[u8]) -> Option<u8> {
    Some(match name {
        b"sqrt" => ff::SQRT,
        b"sin" => ff::SIN,
        b"cos" => ff::COS,
        b"floor" => ff::FLOOR,
        b"ceil" => ff::CEIL,
        b"round" => ff::ROUND,
        b"exp" => ff::EXP,
        b"tan" => ff::TAN,
        b"atan" => ff::ATAN,
        // `log()` without a base: `log(num)`.
        b"log" => ff::LOG,
        b"log10" => ff::LOG10,
        b"asin" => ff::ASIN,
        b"acos" => ff::ACOS,
        b"sinh" => ff::SINH,
        b"cosh" => ff::COSH,
        b"tanh" => ff::TANH,
        b"asinh" => ff::ASINH,
        b"acosh" => ff::ACOSH,
        b"atanh" => ff::ATANH,
        b"expm1" => ff::EXPM1,
        b"log1p" => ff::LOG1P,
        b"deg2rad" => ff::DEG2RAD,
        b"rad2deg" => ff::RAD2DEG,
        b"is_nan" => ff::IS_NAN,
        b"is_finite" => ff::IS_FINITE,
        b"is_infinite" => ff::IS_INFINITE,
        _ => {
            std::hint::cold_path();
            return None;
        }
    })
}

/// [`float_builtin_eval`] of the function with id `id` ([`ff`]); `None`
/// for an id that names none and for an argument that is neither an int
/// nor a float.
#[inline]
pub(crate) fn float_fn_eval(id: u8, val: &Value) -> Option<Value> {
    use php_stdstr::math as m;
    let x = if let Some(f) = val.as_float() {
        f
    } else {
        // `Z_PARAM_NUMBER`: `floor()`/`ceil()`/`round()` of an int are
        // `(double) $num` (`round()` with no places:
        // `math::round_long(num, 0)`).
        #[allow(clippy::cast_precision_loss)]
        let f = val.as_int()? as f64;
        if matches!(id, ff::FLOOR | ff::CEIL | ff::ROUND) {
            return Some(Value::Float(f));
        }
        f
    };
    let r = match id {
        ff::SQRT => x.sqrt(),
        ff::SIN => x.sin(),
        ff::COS => x.cos(),
        ff::FLOOR => x.floor(),
        ff::CEIL => x.ceil(),
        ff::ROUND => php_support::fmt::php_round(x, 0, php_support::fmt::RoundingMode::HalfUp),
        ff::EXP => x.exp(),
        ff::TAN => x.tan(),
        ff::ATAN => x.atan(),
        ff::LOG => x.ln(),
        ff::LOG10 => x.log10(),
        ff::ASIN => x.asin(),
        ff::ACOS => x.acos(),
        ff::SINH => x.sinh(),
        ff::COSH => x.cosh(),
        ff::TANH => x.tanh(),
        ff::ASINH => m::asinh(x),
        ff::ACOSH => m::acosh(x),
        ff::ATANH => m::atanh(x),
        ff::EXPM1 => x.exp_m1(),
        ff::LOG1P => x.ln_1p(),
        ff::DEG2RAD => m::deg2rad(x),
        ff::RAD2DEG => m::rad2deg(x),
        ff::IS_NAN => return Some(Value::Bool(x.is_nan())),
        ff::IS_FINITE => return Some(Value::Bool(x.is_finite())),
        ff::IS_INFINITE => return Some(Value::Bool(x.is_infinite())),
        _ => return None,
    };
    Some(Value::Float(r))
}

/// The method of `cls` named `name` (any case), looked up by its lower-case
/// name; a short name is lowered on the stack (`offsetGet`, `current` and
/// the others the engine calls by name, each call: a `String` each time
/// before).
fn method_by_name(cls: &Class, name: &str) -> Option<Rc<Method>> {
    let b = name.as_bytes();
    if !b.iter().any(u8::is_ascii_uppercase) {
        return cls.methods.get(b).cloned();
    }
    let mut buf = [0u8; 32];
    match buf.get_mut(..b.len()) {
        Some(lc) => {
            for (d, c) in lc.iter_mut().zip(b) {
                *d = c.to_ascii_lowercase();
            }
            cls.methods.get(&*lc).cloned()
        }
        None => cls
            .methods
            .get(name.to_ascii_lowercase().as_bytes())
            .cloned(),
    }
}

impl Vm {
    /// `zend_try_compile_special_func()`: statically named calls without
    /// named arguments that php-src compiles to dedicated opcodes, so no
    /// internal call exists for observers to see. Inside a function body,
    /// `func_num_args()` / `func_get_args()` become `ZEND_FUNC_NUM_ARGS` /
    /// `ZEND_FUNC_GET_ARGS`; `strlen($x)` becomes `ZEND_STRLEN`. (A
    /// `call_user_func()` / `call_user_func_array()` php-src compiles to
    /// `ZEND_INIT_USER_CALL` compiles to `Op::InitUserCall` here too, so
    /// no builtin call is made for it.) (Only consulted while observers
    /// are enabled.)
    fn compiles_to_opcode(&self, b: &Builtin, call: &PendingCall) -> bool {
        if !call.direct || call.has_named {
            return false;
        }
        match b.name.as_bytes() {
            b"func_num_args" | b"func_get_args" => {
                call.args.is_empty()
                    && self
                        .frames
                        .last()
                        .is_some_and(|caller| caller.kind() == FrameKind::Function)
            }
            b"strlen" => call.args.len() == 1,
            _ => false,
        }
    }

    #[allow(clippy::too_many_lines)] // the builtin call protocol (zend_execute_internal)
    fn call_builtin_impl(
        &mut self,
        b: &Rc<Builtin>,
        mut call: PendingCall,
        strict: bool,
        quiet: bool,
    ) -> VmResult<Value> {
        // A native `__call`/`__callStatic` gets the called name through
        // `vm.magic_call_name()`.
        self.magic_call_name = call.take_magic_name();
        // A resolution left by an earlier builtin's callable argument is
        // not this call's.
        if self.checked_callable.is_some() {
            self.checked_callable = None;
        }
        let ctor_this = if call.is_ctor {
            call.this.clone()
        } else {
            None
        };
        let nparams = b.params.len();
        let variadic = b.flags & flags::VARIADIC != 0;
        let npassed = call.args.len();
        // Zero-argument calls (func_num_args() and friends) never touch the
        // buffer pools: empty Vecs are free.
        let (mut values, mut passed): (Vec<Value>, Vec<bool>) = if npassed == 0 && nparams == 0 {
            (Vec::new(), Vec::new())
        } else {
            let cap = nparams.max(npassed);
            let mut values = self.call_bufs.take_values();
            values.reserve(cap);
            let mut passed = self.call_bufs.take_passed();
            passed.reserve(cap);
            (values, passed)
        };
        if b.flags & flags::DEPRECATED != 0
            && !std::mem::take(&mut self.builtin_deprecation_reported)
        {
            // Before zpp, like ZEND_DO_ICALL.
            self.check_deprecated_call(&call)?;
        }
        // Builtin frame (for backtraces and func_get_args of callers),
        // pushed before zpp so arity and argument errors show it. It is
        // pushed first and filled in place: a `Frame` is a few hundred
        // bytes, and every move of one is a `memcpy`.
        // (`call_user_func[_array]()` written by name never gets here: it
        // compiles to `Op::InitUserCall`, as php-src's does.)
        let builtin_name = Some(b.name.clone());
        // Computed before the push: `compiles_to_opcode` inspects the caller.
        let observer_hidden = self.observer.enabled
            && (quiet
                || (b.name.as_bytes() == b"__destruct"
                    && call.scope.as_ref().is_some_and(|c| {
                        matches!(
                            c.name.as_bytes(),
                            b"Generator" | b"Fiber" | b"_ZendTestFiber"
                        )
                    }))
                || self.compiles_to_opcode(b, &call));
        // The frame takes the pending call's argument buffer as is
        // (php-src's arguments stay in the call frame on the VM stack); the
        // handler gets copies.
        let pushed_args = std::mem::take(&mut call.args);
        // The builtin frame, readied in place in the frame pool (a pooled
        // frame keeps its buffers for the next user call at this depth)
        // and without allocating: no compiled variables, temporaries or
        // pending calls (a handler that starts a call grows `calls` then),
        // and the argument buffer is the call's own. Only the named
        // arguments, `$this` and scopes the call has are copied; every
        // other field is in its released state.
        let magic_name = self.magic_call_name.clone();
        let frame = self.frames.push_builtin(&self.empty_code, &self.empty_vars);
        if !call.named().is_empty() {
            let named = &mut frame.cold_mut().named;
            named.clear();
            named.extend_from_slice(call.named());
        }
        let spare_args = std::mem::replace(frame.args_mut(), pushed_args.into_vec());
        set_opt(frame.this_mut(), call.this.clone());
        set_opt(frame.closure_mut(), call.closure.clone());
        drop(frame.set_func(Some(call.func.clone())));
        set_opt(frame.scope_mut(), call.scope.clone());
        set_opt(frame.called_mut(), call.called.clone());
        set_opt(frame.builtin_name_mut(), builtin_name);
        set_opt(frame.magic_name_mut(), magic_name);
        frame.set_observer_hidden(observer_hidden);
        if spare_args.capacity() > 0 {
            self.put_arg_vec(spare_args);
        }
        let depth = self.frames.len();
        self.observer_begin_top();
        // `zend_execute_internal` wraps the handler, which parses its own
        // arguments: internal enter precedes arity and type checks.
        self.observer_internal(depth - 1, None);
        // The display name is only needed for error messages: build it lazily.
        let fname =
            |vm: &Self| vm.func_display(&Func::Builtin(b.clone()), vm.frames[depth - 1].scope());
        // Arity.
        if npassed < b.required as usize && (!call.has_named || !call.named().is_empty()) {
            let name = fname(self);
            let e = self.arg_count_error_builtin(&name, b, npassed);
            return self.builtin_arg_error(depth, e);
        }
        if !variadic && npassed > nparams {
            let name = fname(self);
            let e = self.arg_count_error_builtin(&name, b, npassed);
            return self.builtin_arg_error(depth, e);
        }
        let nframe_args = npassed;
        if !call.has_named {
            // Positional fast path: all passed arguments are in place without
            // gaps. Arity, type acceptance check and copying into `values` are
            // performed in a single pass.
            for i in 0..npassed {
                let p = if i < nparams {
                    &b.params[i]
                } else {
                    &b.params[nparams - 1]
                };
                let mut v = self.frames[depth - 1].args()[i].as_opt().unwrap().clone();
                let accepted = match &p.ty {
                    None => true,
                    Some(ty) => {
                        p.by_ref
                            || p.promote & crate::opcode::UNCHECKED_TYPE != 0
                            || ty.is_mixed()
                            || accepts_without_coercion(ty.mask, &v)
                    }
                };
                if !accepted {
                    if let Err(e) =
                        self.coerce_builtin_arg(b, &call, strict, i, &mut v, depth, nframe_args)
                    {
                        return self.builtin_arg_error(depth, e);
                    }
                }
                values.push(v);
                passed.push(true);
            }
            if !variadic || values.len() + 1 < nparams {
                let upto = if variadic {
                    nparams.saturating_sub(1)
                } else {
                    nparams
                };
                while values.len() < upto {
                    let i = values.len();
                    match self.builtin_default(b, i) {
                        Some(d) if i >= b.required as usize => {
                            values.push(d);
                            passed.push(false);
                        }
                        _ => break,
                    }
                }
            }
        } else {
            for i in 0..npassed {
                if let Some(v) = self.frames[depth - 1].args()[i].clone().into_opt() {
                    values.push(v);
                    passed.push(true);
                } else {
                    if i < b.required as usize {
                        let pname = b
                            .params
                            .get(i)
                            .map_or_else(String::new, |p| p.name.to_string_lossy());
                        let fname = fname(self);
                        let e = self.make_throw(
                            "ArgumentCountError",
                            &format!("{fname}(): Argument #{} (${pname}) not passed", i + 1),
                        );
                        return self.builtin_arg_error(depth, e);
                    }
                    values.push(self.builtin_default(b, i).unwrap_or_default());
                    passed.push(false);
                }
            }
            // Omitted trailing optional parameters get their declared defaults
            // (not marked as passed); backtraces only show the passed ones.
            if !variadic || values.len() + 1 < nparams {
                let upto = if variadic { nparams - 1 } else { nparams };
                while values.len() < upto {
                    let i = values.len();
                    match self.builtin_default(b, i) {
                        Some(d) if i >= b.required as usize => {
                            values.push(d);
                            passed.push(false);
                        }
                        _ => break,
                    }
                }
            }
            if values.len() < b.required as usize {
                let i = values.len();
                let pname = b
                    .params
                    .get(i)
                    .map_or_else(String::new, |p| p.name.to_string_lossy());
                let fname = fname(self);
                let e = self.make_throw(
                    "ArgumentCountError",
                    &format!("{fname}(): Argument #{} (${pname}) not passed", i + 1),
                );
                return self.builtin_arg_error(depth, e);
            }
            // Only named-argument gaps (`None`s, now filled with defaults) can
            // make `values` differ from the copy taken when the frame was pushed.
            if let Some(f) = self.frames.get_mut(depth - 1) {
                frame_args(&values[..nframe_args], f.args_mut());
            }
            // Array variadics use Z_PARAM_VARIADIC, not Z_PARAM_VARIADIC_WITH_NAMED.
            if !call.named().is_empty() && b.name.as_bytes().starts_with(b"array_") {
                let e = self.make_throw(
                    "ArgumentCountError",
                    &format!(
                        "Internal function {}() does not accept named variadic arguments",
                        fname(self)
                    ),
                );
                return self.builtin_arg_error(depth, e);
            }
            // Type coercion.
            for (i, v) in values.iter_mut().enumerate() {
                if !passed[i] {
                    continue;
                }
                let p = if i < nparams {
                    &b.params[i]
                } else if variadic {
                    &b.params[nparams - 1]
                } else {
                    continue;
                };
                let Some(ty) = &p.ty else { continue };
                if p.by_ref || p.promote & crate::opcode::UNCHECKED_TYPE != 0 {
                    continue;
                }
                // Fast path: the value already has an accepted type, so
                // `verify_type` would accept it unchanged and without side effects.
                if ty.is_mixed() || accepts_without_coercion(ty.mask, v) {
                    continue;
                }
                if let Err(e) = self.coerce_builtin_arg(b, &call, strict, i, v, depth, nframe_args)
                {
                    return self.builtin_arg_error(depth, e);
                }
            }
        }
        if call.dynamic && self.frames[depth - 1].scope().is_none() {
            if let Some(e) = self.forbidden_dynamic_call(b) {
                return self.builtin_arg_error(depth, e);
            }
        }
        let mut args = Args {
            values,
            passed,
            named: call.take_named(),
            this: call.this,
            called: call.called,
            func: Some(b.clone()),
        };
        if std::ptr::eq(self.icall_mirror.2, Rc::as_ptr(b)) {
            std::hint::cold_path();
            self.mirror_icall_args(&args);
        }
        crate::callstats::note_native(b.name.as_bytes());
        let mut r = (b.handler)(self, &mut args);
        r = self.flush_typed_arg_writes(r);
        self.observer_internal(depth - 1, Some(&r));
        // Blocking builtins (sleep, stream reads) return to a pending
        // interrupt.
        if r.is_ok() {
            if let Err(e) = self.check_interrupt() {
                r = Err(e);
            }
        }
        // The resolution of this call's callable argument
        // (`coerce_builtin_arg`) goes with the call: kept until the next
        // builtin call cleared it, it held the callable, and what a
        // closure captured was destructed that much later than under
        // php-src (`array_map($f, $a); unset($f);`).
        if self.checked_callable.is_some() {
            self.checked_callable = None;
        }
        // Objects released by the builtin (e.g. by-ref outputs overwriting
        // the last reference) are destructed while its frame is still
        // active, so traces show `[internal function]` + the builtin.
        args.release_into(&mut self.call_bufs);
        // Emptied by `release_into`: no drop glue to run.
        std::mem::forget(args);
        if object::has_pending_destructors() && self.frames.len() == depth {
            if let Err(e) = self.run_pending_destructors() {
                r = match (r, e) {
                    (Ok(_), e) => Err(e),
                    (Err(Throw::Exception(old)), Throw::Exception(new)) => {
                        crate::exceptions::chain_previous(&new, &old);
                        Err(Throw::Exception(new))
                    }
                    (Err(old), _) => Err(old),
                };
            }
        }
        if let Some(f) = self.frames.get(depth - 1) {
            root_released_args(f.args());
        }
        self.pop_frames_to(depth);
        if let Some(t) = &ctor_this {
            // `zend_object_store_ctor_failed` for native constructors.
            if r.is_err() {
                let d = object::data(t);
                d.flags.set(d.flags.get() | object::oflags::DESTRUCTED);
            }
            // `OBJ_RELEASE(This)` of `new` (`ZEND_CALL_RELEASE_THIS`).
            crate::gc::released_ctor_this(t);
        }
        r
    }

    /// The zpp of builtin argument `i` (`v`) whose value does not already
    /// have an accepted type: callable checks, weak-mode coercion and the
    /// `TypeError`. Out of line: the common call has accepted types only.
    #[cold]
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn coerce_builtin_arg(
        &mut self,
        b: &Rc<Builtin>,
        call: &PendingCall,
        strict: bool,
        i: usize,
        v: &mut Value,
        depth: usize,
        nframe_args: usize,
    ) -> Result<(), Throw> {
        let nparams = b.params.len();
        let p = if i < nparams {
            &b.params[i]
        } else {
            &b.params[nparams - 1]
        };
        let Some(ty) = &p.ty else { return Ok(()) };
        let ctx = TypeCtx {
            scope: call.scope.as_ref(),
            called: call.called.as_ref(),
            strict,
            internal_arg: Some(crate::typecheck::InternalArg {
                func: b,
                argn: i + 1,
                param: &p.name,
            }),
        };
        // The function's and the parameter's display names, for the
        // messages only (most calls need neither).
        let names = |vm: &Self| {
            (
                vm.func_display(&Func::Builtin(b.clone()), call.scope.as_ref()),
                p.name.to_string_lossy(),
            )
        };
        if ty.mask & crate::types::mask::CALLABLE != 0
            && !ty.has_classes()
            && ty.mask & !(crate::types::mask::CALLABLE | crate::types::mask::NULL) == 0
            && !(ty.allows_null() && v.is_null())
        {
            // A Closure is always callable, and its resolution has no
            // effect.
            if let KindMut::Object(o) = v.kind_mut() {
                if object::class_of(o).lc_name.as_bytes() == b"closure" {
                    return Ok(());
                }
            }
            let resolved = self.zend_is_callable(v, true)?;
            if let Ok(call) = resolved {
                // `Z_PARAM_FUNC` hands the resolution to the function
                // (`zend_fcall_info_cache`): `call_user_func[_array]()`
                // takes it instead of resolving the callable again, when
                // resolving it cannot raise a callable deprecation.
                if plain_callable(v) {
                    self.checked_callable = Some((v.clone(), call));
                }
                return Ok(());
            }
            if let Err(why) = resolved {
                // `Z_PARAM_FUNC` checks without suppressing the callable
                // deprecations; a valid callable emits them when the
                // function resolves it, an invalid one here (a class that
                // was not found has none, and is not autoloaded twice).
                if !why.contains("not found") {
                    let _ = self.zend_is_callable(v, false)?;
                }
                let (fname, pname) = names(self);
                let nul = if ty.allows_null() { " or null" } else { "" };
                return Err(self.make_throw(
                    "TypeError",
                    &format!(
                        "{fname}(): Argument #{} (${pname}) must be a valid callback{nul}, {why}",
                        i + 1
                    ),
                ));
            }
            return Ok(());
        }
        if !self.verify_type(ty, v, &ctx)? {
            let (fname, pname) = names(self);
            let msg = if ty.mask & crate::types::mask::CALLABLE != 0
                && !ty.has_classes()
                && ty.mask & !(crate::types::mask::CALLABLE | crate::types::mask::NULL) == 0
            {
                let why = self.callable_error(v);
                let nul = if ty.allows_null() { " or null" } else { "" };
                format!(
                    "{fname}(): Argument #{} (${pname}) must be a valid callback{nul}, {why}",
                    i + 1
                )
            } else {
                format!(
                    "{fname}(): Argument #{} (${pname}) must be of type {}, {} given",
                    i + 1,
                    builtin_param_type_name(ty),
                    given_type(v)
                )
            };
            return Err(self.make_throw("TypeError", &msg));
        }
        // Weak-mode zpp converts to a string in place
        // (`zend_parse_arg_str_weak`), which backtraces show; other scalar
        // conversions only fill C locals, leaving the argument as passed
        // (`NULL` for a deprecated null-to-int).
        if v.ty_in(php_runtime::tymask::STRING) && i < nframe_args {
            if let Some(slot) = self
                .frames
                .get_mut(depth - 1)
                .and_then(|f| f.args_mut().get_mut(i))
            {
                *slot = v.clone();
            }
        }
        Ok(())
    }

    /// The default of native parameter `i`: a parsed literal, or a
    /// constant (`SOME_CONST`, `Class::CONST`) resolved at call time.
    ///
    /// The literal (what nearly every omitted parameter has) is read in
    /// line; only a default given by name goes out of line.
    #[inline]
    pub(crate) fn builtin_default(&mut self, b: &Builtin, i: usize) -> Option<Value> {
        if let Some(v) = b.defaults.get(i).and_then(Value::as_opt) {
            return Some(clone_value(v));
        }
        self.builtin_default_named(b, i)
    }

    /// [`Vm::builtin_default`] of a parameter whose default is not a
    /// literal: a constant's value, or `None`.
    ///
    /// The resolution is kept with the function ([`Builtin::cached_default`])
    /// when it cannot change: no default (`UNKNOWN`, text that names no
    /// constant), or the scalar value of a constant of the engine or an
    /// extension (`SORT_STRING`) or of an internal class: those are
    /// registered at start-up and cannot be redefined. Resolved on every
    /// call, the text's trim, its scan and the constant table's lookup cost
    /// ~120 instructions per omitted parameter (~355 an `array_unique($a)`).
    /// A constant a script defined, or a value that is not a scalar, is
    /// looked up every time, as before.
    #[inline(never)]
    fn builtin_default_named(&mut self, b: &Builtin, i: usize) -> Option<Value> {
        match b.cached_default(i) {
            crate::func::NamedDefault::Absent => return None,
            crate::func::NamedDefault::Value(v) => return Some(v),
            crate::func::NamedDefault::Unresolved => {}
        }
        match self.resolve_builtin_default(b, i) {
            DefaultResolution::Absent => {
                if i < b.params.len() {
                    b.cache_default(i, None);
                }
                None
            }
            DefaultResolution::Fixed(v) => {
                b.cache_default(i, Some(&v));
                Some(v)
            }
            DefaultResolution::Varying(v) => v,
        }
    }

    /// The resolution of [`Vm::builtin_default_named`], and whether it can
    /// be kept.
    ///
    /// `UNKNOWN` is no constant: it is `gen_stub`'s marker of a parameter
    /// whose default the function works out itself (`array_keys()`'s
    /// `$filter_value`, `mt_rand()`'s bounds), which php-src never looks
    /// up. It is answered before anything else: looking it up as a
    /// constant on every call of such a function cost ~250 instructions
    /// a call, and a script's own `UNKNOWN` constant is not the default.
    fn resolve_builtin_default(&mut self, b: &Builtin, i: usize) -> DefaultResolution {
        let Some(text) = b.params.get(i).and_then(|p| p.default_text.as_deref()) else {
            return DefaultResolution::Absent;
        };
        let text = text.trim();
        if text == "UNKNOWN" {
            return DefaultResolution::Absent;
        }
        let text = text.strip_prefix('\\').unwrap_or(text);
        if text.is_empty()
            || !text
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b':' || c == b'\\')
        {
            return DefaultResolution::Absent;
        }
        if let Some(p) = find_double_colon(text.as_bytes()) {
            // `X::class` names the class and is no constant: the function
            // applies it itself when the argument is omitted, as it does
            // an `UNKNOWN` one.
            if text.as_bytes()[p + 2..].eq_ignore_ascii_case(b"class") {
                return DefaultResolution::Absent;
            }
            let Some(cls) = self.find_class(&text.as_bytes()[..p]) else {
                return DefaultResolution::Varying(None);
            };
            let v = self
                .class_constant(&cls, &ZStr::from(&text.as_bytes()[p + 2..]))
                .ok();
            return match v {
                // An internal class's constant (no declaration).
                Some(v) if cls.decl.is_none() => DefaultResolution::Fixed(v),
                v => DefaultResolution::Varying(v),
            };
        }
        let v = self.constants.get(text.as_bytes()).cloned();
        match v {
            Some(v)
                if !self
                    .user_constants
                    .iter()
                    .any(|n| n.as_bytes().eq_ignore_ascii_case(text.as_bytes())) =>
            {
                DefaultResolution::Fixed(v)
            }
            v => DefaultResolution::Varying(v),
        }
    }

    /// Pops frames above `depth - 1` (the builtin frame pushed at `depth`).
    pub(crate) fn pop_frames_to(&mut self, depth: usize) {
        if self.observer.keep_builtin_frame {
            return;
        }
        if self.frames.len() >= depth {
            let mut args = std::mem::take(self.frames[depth - 1].args_mut());
            // Frames left above the builtin's (none, normally) go; the
            // builtin frame itself is released into the pool, as php-src
            // pops its call frame off the VM stack without touching the
            // stack above.
            if self.frames.len() > depth {
                self.frames.truncate(depth);
            }
            // `zend_vm_stack_free_args()` runs before the call's `$this` is
            // released (`ZEND_DO_FCALL`), so a temporary argument is
            // destructed before a temporary receiver.
            args.clear();
            let released = self
                .frames
                .pooled_mut(depth - 1)
                .is_some_and(|f| f.release_native_call(&self.empty_vars));
            if released {
                self.frames.leave_released();
            } else {
                self.frames
                    .release_builtin_top(&self.empty_code, &self.empty_vars);
            }
            // The emptied argument buffer goes back to the pooled frame, which
            // keeps it: the next builtin call readied
            // in it pushes its arguments there
            // (`exec::tape::calls::send_native_run`). Moved to the buffer
            // pool instead, it left the frame without one, and every such
            // call allocated a buffer, which the next call through here
            // freed again (54,000 times a request of a framework
            // application).
            if args.capacity() <= 256 {
                if let Some(frame) = self.frames.pooled_mut(depth - 1) {
                    *frame.args_mut() = args;
                }
            }
        }
    }

    /// `zend_forbid_dynamic_call()` of the scope-introspection functions,
    /// after their parameter parsing.
    #[cold]
    fn forbidden_dynamic_call(&mut self, b: &Builtin) -> Option<Throw> {
        matches!(
            b.name.as_bytes(),
            b"extract"
                | b"compact"
                | b"get_defined_vars"
                | b"func_get_args"
                | b"func_get_arg"
                | b"func_num_args"
        )
        .then(|| {
            self.make_throw(
                "Error",
                &format!("Cannot call {}() dynamically", b.name.to_string_lossy()),
            )
        })
    }

    /// An argument error raised before a builtin's handler ran: the
    /// internal-leave notification, then the frame pop.
    #[cold]
    fn builtin_arg_error(&mut self, depth: usize, e: Throw) -> VmResult<Value> {
        if let (Throw::Exception(o), Some(Func::Builtin(b))) = (
            &e,
            self.frames
                .get(depth - 1)
                .and_then(|f| f.func_ref().as_ref()),
        ) {
            if b.flags & flags::SCRUB_ARG_ERROR_TRACE != 0 {
                scrub_trace_args(o);
            }
        }
        let r = Err(e);
        self.observer_internal(depth - 1, Some(&r));
        self.pop_frames_to(depth);
        r
    }

    #[cold]
    fn arg_count_error_builtin(&mut self, fname: &str, b: &Builtin, given: usize) -> Throw {
        let variadic = b.flags & flags::VARIADIC != 0;
        let nparams = b.params.len();
        let required = b.required as usize;
        let (kind, n) = if let Some(exact) = zpp_exact_count(b.name.as_bytes(), given) {
            ("exactly", exact)
        } else if given < required {
            if let Some(min) = zpp_min_args(b.name.as_bytes()) {
                ("at least", min)
            } else if required == nparams && !variadic {
                ("exactly", required)
            } else {
                ("at least", required)
            }
        } else if required == nparams {
            ("exactly", nparams)
        } else {
            ("at most", nparams)
        };
        self.make_throw(
            "ArgumentCountError",
            &format!(
                "{fname}() expects {kind} {n} argument{}, {given} given",
                if n == 1 { "" } else { "s" }
            ),
        )
    }

    // ------------------------------------------------------------------
    // RECV
    // ------------------------------------------------------------------

    #[cold]
    fn recv_type_error(&mut self, n: u32, v: &Value) -> Throw {
        let f = self.frame();
        let func = f.func_ref().clone();
        let uf = f.ufunc().cloned();
        let scope = f.scope().cloned();
        let called = f.called().cloned();
        let internal = f.called_from_internal();
        let (Some(func), Some(uf)) = (func, uf) else {
            return Throw::Fatal;
        };
        let p = uf
            .params
            .get(n as usize)
            .or_else(|| uf.params.last())
            .cloned();
        let Some(p) = p else { return Throw::Fatal };
        let tyname = p.ty.as_ref().map_or_else(String::new, |t| {
            t.display(
                scope.as_ref().map(|s| &s.name),
                scope.as_ref().and_then(|s| s.parent_name()),
                called.as_ref().map(|c| &c.name),
            )
        });
        // Argument errors use `%pS` for the complete member name, including
        // the NUL-separated suffix of an anonymous class.
        let fname = match scope.as_ref() {
            Some(c) => format!("{}::{}", c.name, func.name()),
            None => func.name().to_string_lossy(),
        };
        let pname = if p.variadic {
            String::new()
        } else {
            format!(" (${})", p.name)
        };
        let mut msg = format!(
            "{fname}(): Argument #{}{pname} must be of type {tyname}, {} given",
            n + 1,
            given_type(v)
        );
        let through_call_user_func = self.frames.iter().rev().nth(1).is_some_and(|caller| {
            caller.builtin_name().is_none()
                && caller.func_ref().as_ref().is_some_and(|func| {
                    let name = func.name();
                    matches!(name.as_bytes(), b"call_user_func" | b"call_user_func_array")
                })
        });
        let is_closure = f.closure().is_some() || uf.is_closure();
        let is_closure_invoke = is_closure
            && ((*f.magic_name_ref())
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case(b"__invoke"))
                || (*f.this_ref())
                    .as_ref()
                    .is_some_and(|t| object::class_of(t).name.eq_ignore_ascii_case(b"closure")));
        if is_closure_invoke {
            // Called by the `Closure::__invoke` trampoline, an internal
            // function: no call site.
        } else if let Some(site) = self.zend_bridge_site() {
            // Called from a frame on C's ops.
            if let Some((file, line)) = site {
                msg.push_str(&format!(", called in {file} on line {line}"));
            }
        } else if let Some((file, line)) = self.attribute_caller_site() {
            msg.push_str(&format!(", called in {file} on line {line}"));
        } else if (!internal || through_call_user_func)
            && !is_closure_invoke
            && self.frames.len() >= 2
        {
            let caller = self
                .frames
                .iter()
                .rev()
                .skip(1)
                .find(|f| f.kind() != FrameKind::Builtin);
            if let Some(caller) = caller {
                msg.push_str(&format!(
                    ", called in {} on line {}",
                    caller.code().filename,
                    caller.line()
                ));
            }
        }
        self.make_throw("TypeError", &msg)
    }

    fn recv_check(&mut self, n: u32, mut v: Value) -> VmResult<Value> {
        // Fast path: untyped parameter, or a value accepted as-is.
        {
            let f = self.frame();
            let uf = f.ufunc().expect("user frame");
            let p = uf.params.get(n as usize).or_else(|| uf.params.last());
            match p.and_then(|p| p.ty.as_ref()) {
                None => return Ok(v),
                Some(ty) if ty.is_mixed() || accepts_without_coercion(ty.mask, &v) => {
                    return Ok(v);
                }
                Some(_) => {}
            }
        }
        if !self.recv_verify(n, &mut v)? {
            // php-src already holds the rejected value in the CV, so
            // the TypeError's trace shows it: keep it visible.
            if let Some(slot) = self.frame_mut().args_mut().get_mut(n as usize) {
                if slot.is_undef() {
                    *slot = v.clone();
                }
            }
            return Err(self.recv_type_error(n, &v));
        }
        Ok(v)
    }

    /// The typed part of [`Vm::recv_check`] (`zend_verify_recv_arg_type`):
    /// verifies and, where allowed, coerces `v` in place. `false` rejects
    /// it (the caller raises the `TypeError`).
    fn recv_verify(&mut self, n: u32, v: &mut Value) -> VmResult<bool> {
        // The parameter type is read in place from the function
        // (`zend_verify_recv_arg_type` reads `arg_info->type`): the
        // function's `Rc` keeps it alive while the check runs user code (a
        // `__toString()` of a coerced argument), so only that handle is
        // cloned, not the declaration with its class names.
        let uf = self.frame().ufunc().cloned().expect("user frame");
        let p = uf.params.get(n as usize).or_else(|| uf.params.last());
        let Some(ty) = p.and_then(|p| p.ty.as_ref()) else {
            return Ok(true);
        };
        let f = self.frame();
        let (strict, scope, called) = (f.caller_strict(), f.scope().cloned(), f.called().cloned());
        let ctx = TypeCtx {
            scope: scope.as_ref(),
            called: called.as_ref(),
            strict,
            internal_arg: None,
        };
        self.verify_type(ty, v, &ctx)
    }

    /// `ZEND_RECV` / `ZEND_RECV_INIT` of an argument that
    /// [`init_cvs`] already stored in its CV, as php-src's SEND ops store
    /// it in the callee frame: only the type is verified, in place. `false`
    /// when the CV is undefined (a gap left by named arguments).
    fn recv_bound(&mut self, n: u32, cv: u32) -> VmResult<bool> {
        let idx = {
            let f = self.frame();
            let idx = cv as usize;
            let Some(v) = f.slots.cvs().get(idx).and_then(crate::vm::CvSlot::get) else {
                return Ok(false);
            };
            let uf = f.ufunc().expect("user frame");
            let p = uf.params.get(n as usize).or_else(|| uf.params.last());
            match p.and_then(|p| p.ty.as_ref()) {
                None => return Ok(true),
                Some(ty) if ty.is_mixed() || accepts_without_coercion(ty.mask, v) => {
                    return Ok(true);
                }
                Some(_) => idx,
            }
        };
        self.recv_bound_slow(n, idx)
    }

    /// [`Vm::recv_bound`] of a value that needs coercion or is rejected.
    /// Like the RECV of a value not yet in its CV, the value is out of the
    /// CV while it is coerced (a `__toString()` call may run).
    #[cold]
    #[inline(never)]
    fn recv_bound_slow(&mut self, n: u32, idx: usize) -> VmResult<bool> {
        let taken = self
            .frame_mut()
            .slots
            .cvs_mut()
            .get_mut(idx)
            .and_then(|c| c.set(None));
        let Some(mut v) = taken else {
            return Ok(false);
        };
        let accepted = self.recv_verify(n, &mut v)?;
        if accepted {
            self.frame_mut().slots.cvs_mut()[idx].set(Some(v));
            return Ok(true);
        }
        // php-src's CV holds the rejected value: the TypeError's trace
        // shows it.
        self.frame_mut().slots.cvs_mut()[idx].set(Some(v.clone()));
        Err(self.recv_type_error(n, &v))
    }

    #[inline(always)]
    pub(crate) fn op_recv(&mut self, n: u32, cv: u32) -> VmResult<()> {
        let f = self.frame_mut();
        let n_idx = n as usize;
        if let Some(slot) = f.args_mut().get_mut(n_idx) {
            if slot.is_undef() {
                // Bound by init_cvs
                let c_idx = cv as usize;
                if let Some(v) = f.slots.cvs().get(c_idx).and_then(crate::vm::CvSlot::get) {
                    if let Some(uf) = f.ufunc() {
                        let p = uf.params.get(n_idx).or_else(|| uf.params.last());
                        match p.and_then(|p| p.ty.as_ref()) {
                            None => return Ok(()),
                            Some(ty) if ty.is_mixed() || accepts_without_coercion(ty.mask, v) => {
                                return Ok(());
                            }
                            _ => {}
                        }
                    }
                }
                if self.recv_bound(n, cv)? {
                    return Ok(());
                }
                return Err(self.missing_arg_error(n));
            } else if let Some(v) = slot.take() {
                let v = self.recv_check(n, v)?;
                self.cv_bind(cv, v);
                return Ok(());
            }
        }
        Err(self.missing_arg_error(n))
    }

    /// The first old frame of a call made from C's ops: the calling
    /// frame's file and line when it is user code (`None` inside when an
    /// internal function made it); `None` for any other frame.
    #[cold]
    fn zend_bridge_site(&self) -> Option<Option<(ZStr, u32)>> {
        let top = self.frames.len().checked_sub(1)?;
        let ex = self.zend_bridges.iter().rev().find(|b| b.0 == top)?.1;
        // SAFETY: a live frame on C's ops.
        Some(unsafe {
            (!ex.is_null() && crate::zend_execute::is_user_code((*ex).func))
                .then(|| crate::zend_execute::frame_location(ex))
        })
    }

    /// The attribute a constructor frame was called for: the dummy frame
    /// of `zend_get_attribute_object()` is user code at the attribute's
    /// file and line, so argument errors report it as the caller.
    #[cold]
    fn attribute_caller_site(&self) -> Option<(ZStr, u32)> {
        let caller = self.frames.len().checked_sub(2)?;
        self.attribute_call_sites
            .iter()
            .rev()
            .find(|s| s.0 == caller)
            .map(|s| (s.1.clone(), s.2))
    }

    #[cold]
    fn missing_arg_error(&mut self, n: u32) -> Throw {
        let f = self.frame();
        let uf = f.ufunc().cloned().expect("user frame");
        let func = f.func_ref().clone().expect("func");
        let scope = f.scope().cloned();
        let passed = f.num_args();
        let internal = f.called_from_internal();
        let fname = self.func_display(&func, scope.as_ref());
        if passed > n as usize {
            // Skipped by named args.
            let p = &uf.params[n as usize];
            return self.make_throw(
                "ArgumentCountError",
                &format!("{fname}(): Argument #{} (${}) not passed", n + 1, p.name),
            );
        }
        // `required_num_args == num_args`, where `num_args` leaves the
        // variadic parameter out (`f($a, $b, ...$c)` needs "exactly 2").
        let declared = uf.params.len() - usize::from(uf.flags & flags::VARIADIC != 0);
        let exact = uf.required as usize == declared;
        let mut msg = format!("Too few arguments to function {fname}(), {passed} passed");
        let caller = self
            .frames
            .iter()
            .rev()
            .skip(1)
            .find(|caller| caller.kind() != FrameKind::Builtin);
        let through_call_user_func = self.frames.iter().rev().nth(1).is_some_and(|caller| {
            caller.builtin_name().is_none()
                && caller.func_ref().as_ref().is_some_and(|func| {
                    let name = func.name();
                    matches!(name.as_bytes(), b"call_user_func" | b"call_user_func_array")
                })
        });
        if let Some(site) = self.zend_bridge_site() {
            // Called from a frame on C's ops.
            if let Some((file, line)) = site {
                msg.push_str(&format!(" in {file} on line {line}"));
            }
        } else if let Some((file, line)) = self.attribute_caller_site() {
            msg.push_str(&format!(" in {file} on line {line}"));
        } else if !internal || through_call_user_func {
            if let Some(caller) = caller {
                msg.push_str(&format!(
                    " in {} on line {}",
                    caller.code().filename,
                    caller.line()
                ));
            }
        }
        msg.push_str(&format!(
            " and {} {} expected",
            if exact { "exactly" } else { "at least" },
            uf.required
        ));
        self.make_throw("ArgumentCountError", &msg)
    }

    #[inline(always)]
    pub(crate) fn op_recv_init(&mut self, n: u32, cv: u32) -> VmResult<bool> {
        let f = self.frame_mut();
        let n_idx = n as usize;
        if let Some(slot) = f.args_mut().get_mut(n_idx) {
            if slot.is_undef() {
                // Bound by init_cvs, or a named-argument gap (default).
                let c_idx = cv as usize;
                if let Some(v) = f.slots.cvs().get(c_idx).and_then(crate::vm::CvSlot::get) {
                    if let Some(uf) = f.ufunc() {
                        let p = uf.params.get(n_idx).or_else(|| uf.params.last());
                        match p.and_then(|p| p.ty.as_ref()) {
                            None => return Ok(true),
                            Some(ty) if ty.is_mixed() || accepts_without_coercion(ty.mask, v) => {
                                return Ok(true);
                            }
                            _ => {}
                        }
                    }
                }
                return self.recv_bound(n, cv);
            } else if let Some(v) = slot.take() {
                let v = self.recv_check(n, v)?;
                self.cv_bind(cv, v);
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn op_recv_default(&mut self, n: u32, cv: u32, v: Value) -> VmResult<()> {
        // RECV_INIT verifies the (possibly constant-expression) default and
        // coerces it (`float $x = 0` gives float(0)).
        let v = self.recv_check(n, v)?;
        self.cv_bind(cv, v);
        Ok(())
    }

    pub(crate) fn op_recv_variadic(&mut self, n: u32, cv: u32) -> VmResult<()> {
        let passed = self.frame().args().len();
        let mut arr = HashTable::new();
        for i in n as usize..passed {
            let Some(v) = self.frame().args()[i].clone().into_opt() else {
                continue;
            };
            let v = self.recv_check(u32::try_from(i).unwrap_or(n), v)?;
            self.frame_mut().args_mut()[i] = v.clone();
            let _ = arr.push(v);
        }
        for i in 0..self.frame().named().len() {
            let (k, v) = self.frame().named()[i].clone();
            let v = self.recv_check(n, v)?;
            self.frame_mut().cold_mut().named[i].1 = v.clone();
            arr.insert(ArrayKey::Str(k), v);
        }
        self.cv_bind(cv, Value::Array(ZArray::from_table(arr)));
        Ok(())
    }

    /// [`Vm::op_recv_variadic`] of an untyped (or `mixed`) variadic
    /// parameter `n` without named arguments (`ZEND_RECV_VARIADIC`, its
    /// loop over the extra arguments without the type check): the
    /// arguments past the declared parameters, as they are, into a list in
    /// variable `cv` (an empty array when there are none). The tape runs
    /// it in place (`exec/tape.rs`, `run_vm_op`). `false`, having changed
    /// nothing, for any other parameter: the generic op runs.
    #[inline(never)]
    pub(crate) fn recv_variadic_plain(&mut self, n: u32, cv: u32) -> bool {
        let Some(f) = self.frames.last() else {
            std::hint::cold_path();
            return false;
        };
        let Some(uf) = f.ufunc() else {
            std::hint::cold_path();
            return false;
        };
        let Some(p) = uf.params.get(n as usize) else {
            std::hint::cold_path();
            return false;
        };
        if !f.named().is_empty() || !p.variadic {
            std::hint::cold_path();
            return false;
        }
        let extra = f.args().iter().skip(n as usize).filter(|v| v.is_def());
        // A typed variadic parameter (`string ...$ids`): each argument
        // its type takes as it is (no coercion, so the same value in
        // strict and coercive mode); anything else is the generic op's to
        // coerce or refuse.
        if let Some(t) = p.ty.as_ref().filter(|t| !t.is_mixed()) {
            if !extra
                .clone()
                .all(|v| !v.is_reference() && accepts_without_coercion(t.mask, v))
            {
                std::hint::cold_path();
                return false;
            }
        }
        // The list built in one step (`ZEND_HASH_FILL_PACKED`, sized for
        // the arguments).
        let count = f.args().len().saturating_sub(n as usize);
        let arr = if count == 0 {
            ZArray::new()
        } else {
            ZArray::from_list_sized(count, extra.cloned())
        };
        self.cv_bind(cv, Value::Array(arr));
        true
    }

    /// Verifies the return value of the current frame.
    pub(crate) fn verify_return(&mut self, v: Option<Value>) -> VmResult<Value> {
        // Fast path: no return type, or a returned value accepted as-is
        // (skips building the function/type display strings).
        {
            let f = self.frame();
            let Some(uf) = f.ufunc() else {
                return Ok(v.unwrap_or_default());
            };
            match (&uf.return_type, &v) {
                (None, _) => return Ok(v.unwrap_or_default()),
                (Some(rt), Some(val))
                    if !uf.is_generator()
                        && !rt.is_void()
                        && !rt.is_never()
                        && (rt.is_mixed() || accepts_without_coercion(rt.mask, val)) =>
                {
                    return Ok(v.unwrap_or_default());
                }
                _ => {}
            }
        }
        // The return type is read in place from the function
        // (`zend_verify_return_type` reads `func->common.arg_info[-1]`):
        // the function's `Rc` keeps it alive while the check runs user code
        // (a `__toString()` of a coerced value), so only that handle is
        // cloned, not the declaration with its class names.
        let Some(uf) = self.frame().ufunc().cloned() else {
            return Ok(v.unwrap_or_default());
        };
        let Some(rt) = uf.return_type.as_ref() else {
            return Ok(v.unwrap_or_default());
        };
        if uf.is_generator() {
            return Ok(v.unwrap_or_default());
        }
        // `void` and `never` exclude each other: the common `void` return
        // is answered before anything else is fetched from the frame.
        if rt.is_void() {
            return Ok(Value::Null);
        }
        let (strict, func, scope, called) = {
            let f = self.frame();
            (
                f.code().strict_types,
                f.func_ref().clone(),
                f.scope().cloned(),
                f.called().cloned(),
            )
        };
        if rt.is_never() {
            let fname = func.as_ref().map_or_else(String::new, |f| match &scope {
                Some(c) => format!("{}::{}", c.name, f.name()),
                None => f.name().to_string_lossy(),
            });
            let what = if scope.is_some() {
                "method"
            } else {
                "function"
            };
            return Err(self.make_throw(
                "TypeError",
                &format!("{fname}(): never-returning {what} must not implicitly return"),
            ));
        }
        // Return type errors print the scope and function name separately
        // with `%s`. The strings are only built for an error
        // (`zend_verify_return_error`), not for a value that coerces.
        let error_names = || {
            // `get_function_or_method_name()`: both names whole (a closure
            // of an anonymous class carries that class's full name too).
            let fname = func.as_ref().map_or_else(String::new, |f| {
                let name = f.name().to_string_lossy();
                match scope.as_ref() {
                    Some(c) => format!("{}::{name}", c.name.to_string_lossy()),
                    None => name,
                }
            });
            let tyname = rt.display(
                scope.as_ref().map(|s| &s.name),
                scope.as_ref().and_then(|s| s.parent_name()),
                called.as_ref().map(|c| &c.name),
            );
            (fname, tyname)
        };
        let Some(mut v) = v else {
            let (fname, tyname) = error_names();
            return Err(self.make_throw(
                "TypeError",
                &format!("{fname}(): Return value must be of type {tyname}, none returned"),
            ));
        };
        let ctx = TypeCtx {
            scope: scope.as_ref(),
            called: called.as_ref(),
            strict,
            internal_arg: None,
        };
        if !self.verify_type(rt, &mut v, &ctx)? {
            let (fname, tyname) = error_names();
            return Err(self.make_throw(
                "TypeError",
                &format!(
                    "{fname}(): Return value must be of type {tyname}, {} returned",
                    given_type(&v)
                ),
            ));
        }
        Ok(v)
    }

    // ------------------------------------------------------------------
    // Calls from Rust
    // ------------------------------------------------------------------

    /// Runs a prepared call to completion.
    pub(crate) fn call_pending(&mut self, call: PendingCall) -> VmResult<Value> {
        self.call_pending_ex(call, true)
    }

    /// [`Vm::call_pending`]; `from_internal` is false for a call made
    /// straight from the user code running (`zend_error` calling the user
    /// error handler with `EG(current_execute_data)` a user frame), whose
    /// argument errors say "called in ... on line N".
    pub(crate) fn call_pending_ex(
        &mut self,
        call: PendingCall,
        from_internal: bool,
    ) -> VmResult<Value> {
        // `zend_call_function`: `EG(fake_scope)` is not the called code's.
        if self.fake_scope.is_some() && matches!(call.func, Func::User(_)) {
            std::hint::cold_path();
            let saved = self.fake_scope.take();
            let r = self.call_pending_ex(call, from_internal);
            self.fake_scope = saved;
            return r;
        }
        let mut call = call;
        // Named arguments of a call a builtin makes: put in their
        // parameters' places, so that the call is one C's ops take.
        if call.has_named || call.extra.as_ref().is_some_and(|e| !e.named.is_empty()) {
            self.zend_place_named_args(&mut call)?;
        }
        // A `__call`/`__callStatic` trampoline to a user method on C's ops,
        // from code on C's ops: `ZEND_CALL_TRAMPOLINE`, the call made the
        // magic method's with the name and the arguments as sent.
        if !self.current_execute_data.is_null() && call.is_magic_trampoline() {
            if let Func::User(uf) = &call.func {
                if uf.zend_op_array().is_some() && !uf.is_closure() && call.closure.is_none() {
                    zend_call_trampoline(&mut call);
                }
            }
        }
        // A user function on the old ops called from a frame on C's ops:
        // the old frames run with `EG(current_execute_data)` set aside, the
        // boundary recorded for their errors and backtraces.
        if !self.current_execute_data.is_null() {
            if let Func::User(_) = &call.func {
                if self.zend_op_array_for(&call).is_none() {
                    if crate::callstats::enabled() {
                        self.note_old_call(&call);
                    }
                    // The boundary: where the old frames begin, those of user
                    // code already running above C's (a generator a builtin
                    // resumed) included.
                    let at = if self.called_from_old_code() {
                        self.zend_first_old_frame()
                    } else {
                        self.frames.len()
                    };
                    let ex =
                        std::mem::replace(&mut self.current_execute_data, std::ptr::null_mut());
                    self.zend_bridges.push((at, ex));
                    // The main script's variables are the global table's
                    // while the old ops run (`$GLOBALS`, `global`).
                    self.zend_set_main_detached(self.zend_main_detached + 1);
                    let r = self.call_pending_ex_old(call, from_internal);
                    self.zend_set_main_detached(self.zend_main_detached.saturating_sub(1));
                    self.zend_bridges.pop();
                    self.current_execute_data = ex;
                    return r;
                }
            }
        }
        self.call_pending_ex_old(call, from_internal)
    }

    /// Sets how many calls into the old ops are under way, handing the main
    /// script's variables to the global table when it becomes non-zero and
    /// taking them back when it returns to zero (a fiber switch sets the
    /// other context's count).
    pub(crate) fn zend_set_main_detached(&mut self, n: u32) {
        let main = self.zend_main;
        if !main.is_null() && (self.zend_main_detached > 0) != (n > 0) {
            // SAFETY: the live main frame on C's ops; when attaching, its
            // variables are undefined since the detach.
            unsafe {
                if n > 0 {
                    crate::zend_execute::main_detach(self, main);
                } else {
                    crate::zend_execute::main_attach(self, main);
                }
            }
        }
        self.zend_main_detached = n;
    }

    /// The op array on C's ops a user call runs (a plain call of a
    /// function compiled to them, made from code on C's ops or none);
    /// `None` when it runs on the old ops.
    fn zend_op_array_for(&self, call: &PendingCall) -> Option<*const crate::zend_execute::OpArray> {
        let Func::User(uf) = &call.func else {
            return None;
        };
        let mut oa: *const crate::zend_execute::OpArray = &raw const *uf.zend_op_array()?;
        // A closure's call runs its own copy (`&closure->func`): from C's
        // ops only (`ZEND_INIT_DYNAMIC_CALL`) for now; one made from Rust
        // (a fiber, a generator, a shutdown function, a builtin's
        // callback) stays on the old ops until those run on C's.
        if let Some(c) = &call.closure {
            if CLOSURES_FROM_RUST_ON_ZEND
                && crate::closure::closure_call_is_own(c, call.this.as_ref(), call.scope.as_ref())
            {
                oa = crate::closure::zend_closure_call(c)?.oa;
            } else {
                return None;
            }
        }
        // SAFETY: the function's (or the closure's) op array, alive with the call.
        let oa = unsafe { &*oa };
        // (With the old interpreter off nothing runs on the old ops, so no
        // call is "from old code": an idle old main frame does not count.)
        ((!self.called_from_old_code() || !crate::zend_execute::old_ops_allowed())
            && call.extra.is_none()
            && !call.has_named
            // (An undefined argument, an internal caller's "not passed",
            // is `zend_handle_undef_args`'s: the old protocol has it.)
            && !call.args.iter().any(Value::is_undef))
        .then_some(std::ptr::from_ref(oa))
    }

    /// The named arguments of a call a builtin makes, of a user function
    /// on C's ops: each put in its parameter's place, the parameters
    /// skipped given their default values (`zend_handle_named_arg`,
    /// `zend_handle_undef_args`). Left as it is when a name is no declared
    /// parameter's or names one already passed (a variadic's extra named
    /// arguments, and those errors, are not made here yet).
    fn zend_place_named_args(&mut self, call: &mut PendingCall) -> VmResult<()> {
        let Func::User(uf) = &call.func else {
            return Ok(());
        };
        if uf.zend_op_array().is_none() || call.magic_name().is_some() || call.pfa().is_some() {
            return Ok(());
        }
        let uf = uf.clone();
        // The named ones not placed yet: each a declared parameter's, past
        // the positional ones.
        let npos = call.args.len();
        let mut places = Vec::new();
        for (k, _) in call.named() {
            let at = uf
                .params
                .iter()
                .position(|p| !p.variadic && p.name.as_bytes() == k.as_bytes());
            match at {
                Some(i) if i >= npos && !places.contains(&i) => places.push(i),
                _ => return Ok(()),
            }
        }
        let named = match call.extra.as_mut() {
            Some(e) => std::mem::take(&mut e.named),
            None => Vec::new(),
        };
        let mut args: Vec<Value> = call.args.take_vec();
        if let Some(top) = places.iter().copied().max() {
            while args.len() <= top {
                args.push(Value::UNDEF);
            }
        }
        for ((_, v), i) in named.into_iter().zip(places) {
            args[i] = v;
        }
        // The parameters skipped (by this, or by a caller that placed the
        // named ones itself): their defaults.
        let mut failed = None;
        for (i, a) in args.iter_mut().enumerate() {
            if !a.is_undef() {
                continue;
            }
            let Some(p) = uf.params.get(i) else { break };
            match &p.default_expr {
                Some(e) => match self.eval_const_expr(e, call.scope.as_ref()) {
                    Ok(v) => *a = v,
                    Err(t) => {
                        failed = Some(t);
                        break;
                    }
                },
                None => {
                    let fname = self.func_display(&call.func, call.scope.as_ref());
                    failed = Some(self.make_throw(
                        "ArgumentCountError",
                        &format!(
                            "{fname}(): Argument #{} (${}) not passed",
                            i + 1,
                            p.name.to_string_lossy()
                        ),
                    ));
                    break;
                }
            }
        }
        call.args = crate::vm::CallArgs::from(args);
        if let Some(t) = failed {
            return Err(t);
        }
        call.has_named = false;
        call.extra = None;
        Ok(())
    }

    /// `BUZZS_CALL_STATS`: why a call from code on C's ops (or a builtin
    /// it called) runs on the old ops, with the function's name and file
    /// line: the first of [`Vm::zend_op_array_for`]'s conditions it fails.
    #[cold]
    #[inline(never)]
    fn note_old_call(&self, call: &PendingCall) {
        let Func::User(uf) = &call.func else {
            return;
        };
        let reason = match uf.zend_op_array() {
            None => "no-op-array",
            Some(_) => {
                if call.closure.as_ref().is_some_and(|c| {
                    !crate::closure::closure_call_is_own(c, call.this.as_ref(), call.scope.as_ref())
                        || crate::closure::zend_closure_call(c).is_none()
                }) {
                    "closure-not-own"
                } else if self.called_from_old_code() {
                    "from-old-code"
                } else if call.extra.is_some() || call.has_named {
                    "named-or-extra"
                } else if call.args.iter().any(Value::is_undef) {
                    "undef-arg"
                } else {
                    "other"
                }
            }
        };
        let name = self.func_display(&call.func, call.scope.as_ref());
        let line = uf.code.lines.first().copied().unwrap_or(0);
        // (Made with no frame on C's ops current: at startup, at shutdown,
        // or from the old ops.)
        let cx = if self.current_execute_data.is_null() {
            "-nocx"
        } else {
            ""
        };
        crate::callstats::note(format!(
            "oldcall:{reason}{cx}:{name} {}:{line}",
            uf.code.filename
        ));
    }

    /// Whether the innermost user code runs on the old ops (a frame of
    /// user code above where the C-ops code began, or no C-ops code
    /// running at all while old user frames are): a call it makes stays
    /// on the old ops, so a backtrace reaches its callers.
    pub(crate) fn called_from_old_code(&self) -> bool {
        let base = if self.current_execute_data.is_null() {
            0
        } else {
            self.zend_old_base
        };
        self.frames
            .iter()
            .skip(base)
            .any(|f| !matches!(f.kind(), FrameKind::Builtin | FrameKind::ConstExpr))
    }

    /// [`Vm::call_pending_ex`]'s call itself.
    fn call_pending_ex_old(
        &mut self,
        mut call: PendingCall,
        from_internal: bool,
    ) -> VmResult<Value> {
        // `zend_call_function` services pending interrupts (async signals)
        // before entering user code from internal code.
        self.check_interrupt()?;
        // A function whose body is on C's ops runs there (ALIGNING_DATA.md,
        // step 3), when the call is a plain one it takes.
        if let Func::User(_) = &call.func {
            let oa = self.zend_op_array_for(&call);
            if oa.is_none() && self.current_execute_data.is_null() && crate::callstats::enabled() {
                self.note_old_call(&call);
            }
            if let Some(oa) = oa {
                // `zend_call_function`: `zend_deprecated_function`.
                self.check_deprecated_call(&call)?;
                // `zend_call_function`'s arguments: a parameter taken by
                // reference gets the reference (a value warned about and
                // wrapped in a new one), any other the value.
                let mut args: Vec<Value> = Vec::with_capacity(call.args.len());
                for i in 0..call.args.len() {
                    let v = std::mem::take(&mut call.args[i]);
                    let param = call
                        .func
                        .params()
                        .get(i)
                        .or_else(|| call.func.params().last().filter(|p| p.variadic));
                    match param.filter(|p| p.by_ref) {
                        Some(param) if !v.is_reference() => {
                            if param.promote & crate::opcode::PREFER_REF == 0 {
                                let pname = if param.variadic {
                                    String::new()
                                } else {
                                    format!(" (${})", param.name)
                                };
                                let fname = self.func_display(&call.func, call.scope.as_ref());
                                self.warning(&format!(
                                    "{fname}(): Argument #{}{pname} must be passed by reference, value given",
                                    i + 1
                                ))?;
                            }
                            args.push(Value::Reference(PhpRef::new(v)));
                        }
                        Some(_) => args.push(v),
                        None => args.push(v.deref()),
                    }
                }
                let this = call.this.take();
                let closure = call.closure.take();
                // A property hook imported from a trait runs in the using
                // class's scope (C copies it with that scope,
                // `zend_do_traits_property_binding`): the trait's op array
                // takes the call's scope for the run.
                let hook_scope = match (&call.func, &call.scope) {
                    (Func::User(u), Some(s)) if u.hook_prop.is_some() => {
                        Some(Rc::as_ptr(s) as usize)
                    }
                    _ => None,
                };
                // SAFETY: the op array lives as long as its code (or its
                // closure), which the call holds.
                return unsafe {
                    let was = hook_scope.map(|s| (*oa).scope_ptr.replace(s));
                    let r = crate::zend_execute::call_function(
                        self,
                        &*oa,
                        this,
                        call.called.as_ref(),
                        call.strict,
                        &mut args,
                        closure,
                    );
                    if let Some(was) = was {
                        (*oa).scope_ptr.set(was);
                    }
                    r
                };
            }
        }
        if !call.args.is_empty() && !call.args.spilled() && takes_args_inline(&call) {
            // Every parameter by value (`fill_call_args`): the arguments
            // are dereferenced in the inline buffer, and the frame is
            // readied from it by `push_user_call`'s plain entry.
            for slot in &mut *call.args {
                let v = match slot.as_opt_mut().map(Value::kind_mut) {
                    Some(KindMut::Reference(r)) => r.get(),
                    _ => continue,
                };
                *slot = v;
            }
            return self.call_user_inline(call, from_internal);
        }
        if !call.is_magic_trampoline() {
            // Read before the loops borrow the arguments (the `__call` name
            // shares the cold part with the named ones).
            let closure_invoke = call
                .magic_name()
                .is_some_and(|m| m.eq_ignore_ascii_case(b"__invoke"))
                && call.func.is_closure();
            for (i, arg) in call.args.iter_mut().enumerate() {
                let Some(value) = arg.as_opt_mut() else {
                    continue;
                };
                let param = call
                    .func
                    .params()
                    .get(i)
                    .or_else(|| call.func.params().last().filter(|p| p.variadic));
                if let Some(param) = param.filter(|p| p.by_ref) {
                    if !value.is_reference() && param.promote & crate::opcode::PREFER_REF == 0 {
                        let pname = if param.variadic {
                            String::new()
                        } else {
                            format!(" (${})", param.name)
                        };
                        let fname = if closure_invoke {
                            "Closure::__invoke".to_string()
                        } else {
                            self.func_display(&call.func, call.scope.as_ref())
                        };
                        self.warning(&format!(
                            "{fname}(): Argument #{}{pname} must be passed by reference, value given", i + 1
                        ))?;
                        *value = Value::Reference(PhpRef::new(std::mem::take(value)));
                    }
                } else {
                    *value = value.deref();
                }
            }
            let named: &mut [(ZStr, Value)] = match &mut call.extra {
                Some(e) => &mut e.named,
                None => &mut [],
            };
            for (_, value) in named {
                let param = call.func.params().last().filter(|p| p.variadic);
                if let Some(param) = param.filter(|p| p.by_ref) {
                    if !value.is_reference() && param.promote & crate::opcode::PREFER_REF == 0 {
                        let fname = if closure_invoke {
                            "Closure::__invoke".to_string()
                        } else {
                            self.func_display(&call.func, call.scope.as_ref())
                        };
                        self.warning(&format!(
                            "{fname}(): Argument #{} must be passed by reference, value given",
                            call.func.params().len()
                        ))?;
                        *value = Value::Reference(PhpRef::new(std::mem::take(value)));
                    }
                } else {
                    *value = value.deref();
                }
            }
        }
        let r = match &call.func {
            Func::User(_) => {
                self.check_deprecated_call(&call)?;
                let strict = call.strict;
                self.push_user_call(call, RetTarget::Discard, strict, from_internal)?;
                let base = self.frames.len() - 1;
                self.execute(base)
            }
            Func::Builtin(b) => {
                let b = b.clone();
                let strict = call.strict;
                self.call_builtin(&b, call, strict)
            }
        };
        match r {
            Err(Throw::Exception(old)) => self.interrupt_after_throw(old),
            r => r,
        }
    }

    /// [`Vm::call_pending_ex`] of a user function whose arguments are in
    /// the inline buffer, dereferenced: `zend_call_function` /
    /// `zend_call_known_function` pushing one frame, binding the arguments
    /// and calling `execute_ex`. No argument vector is taken from the pool
    /// or given back, the by-reference loop is skipped (no parameter is by
    /// reference), and `push_user_call` takes its plain entry (the
    /// arguments straight into the compiled variables, the `RECV` ops
    /// skipped) instead of `init_cvs`.
    fn call_user_inline(&mut self, call: PendingCall, from_internal: bool) -> VmResult<Value> {
        self.check_deprecated_call(&call)?;
        let strict = call.strict;
        self.push_user_call(call, RetTarget::Discard, strict, from_internal)?;
        let base = self.frames.len() - 1;
        match self.execute(base) {
            Err(Throw::Exception(old)) => self.interrupt_after_throw(old),
            r => r,
        }
    }

    /// Puts `args` into `call` for [`Vm::call_pending`]: in the call's
    /// inline buffer when the callee is a user function that takes every
    /// argument by value and there are at most six (no vector taken from
    /// the pool, and the frame is set up by `push_user_call`'s plain
    /// entry), otherwise in a pooled argument vector as before.
    #[inline]
    pub(crate) fn fill_call_args(&mut self, call: &mut PendingCall, args: Vec<Value>) {
        let n = args.len();
        if n == 0 {
            return;
        }
        if n <= crate::vm::INLINE_ARGS && call.args.is_empty() && takes_args_inline(call) {
            call.args.extend(args);
            return;
        }
        let mut call_args = self.call_bufs.args.pop().unwrap_or_default();
        call_args.clear();
        call_args.reserve(n);
        call_args.extend(args);
        call.args = crate::vm::CallArgs::from(call_args);
    }

    /// [`Vm::fill_call_args`] from a slice, whose values are moved out
    /// (left `null`): the magic methods and interface methods the engine
    /// calls with a fixed argument list (`__get($name)`, `__set($name,
    /// $value)`, `offsetGet($offset)`, ...) build no vector at all for a
    /// plain user method.
    #[inline]
    pub(crate) fn fill_call_args_slice(&mut self, call: &mut PendingCall, args: &mut [Value]) {
        let n = args.len();
        if n == 0 {
            return;
        }
        if n <= crate::vm::INLINE_ARGS && call.args.is_empty() && takes_args_inline(call) {
            call.args.extend(args.iter_mut().map(std::mem::take));
            return;
        }
        let mut call_args = self.call_bufs.args.pop().unwrap_or_default();
        call_args.clear();
        call_args.reserve(n);
        call_args.extend(args.iter_mut().map(std::mem::take));
        call.args = crate::vm::CallArgs::from(call_args);
    }

    /// `zend_call_known_instance_method()`: calls method `m` (known per
    /// class: a magic method from `Class::magic`, an interface method
    /// looked up once) on `o` with a fixed argument list, moved out of
    /// `args`. The same call as [`Vm::call_method`], without its argument
    /// vector.
    pub(crate) fn call_known_method(
        &mut self,
        o: &Obj,
        m: &Rc<Method>,
        args: &mut [Value],
    ) -> VmResult<Value> {
        if let Some(r) = self.enter_method_direct(o, m, args) {
            return r;
        }
        if let Some(r) = self.enter_method_direct_zend(o, m, args) {
            return r;
        }
        let mut call = self.pending_for_method(m, Some(o.clone()), object::class_of(o).clone());
        self.fill_call_args_slice(&mut call, args);
        self.call_pending(call)
    }

    /// [`Vm::call_known_method`] of a plain user method, with the frame
    /// readied in place: what `call_pending` and `push_user_call`'s plain
    /// entry do for that call, without building, moving and taking apart a
    /// `PendingCall` (`zend_call_known_function`: `zend_vm_stack_push_call_frame`,
    /// the arguments copied into the frame's slots, `execute_ex`).
    ///
    /// A plain user method here: an instance method that is no generator,
    /// has no static variables or `finally`, is not deprecated, takes every
    /// parameter by value and none variadic, gets at least its required
    /// argument count and at most its parameter count, each typed
    /// parameter a value its type takes as it is (no coercion to report),
    /// and no observer is active. `None` for any other call, which takes
    /// the `PendingCall` path; the arguments may then have been
    /// dereferenced already, as that path dereferences them for by-value
    /// parameters (every parameter is one when the type test declines).
    fn enter_method_direct(
        &mut self,
        o: &Obj,
        m: &Rc<Method>,
        args: &mut [Value],
    ) -> Option<VmResult<Value>> {
        let Func::User(uf) = &m.func else {
            std::hint::cold_path();
            return None;
        };
        if !self.current_execute_data.is_null() || !crate::zend_execute::old_ops_allowed() {
            // Called from C's ops, or the old interpreter is off: through
            // `call_pending_ex`, which runs a method on C's ops.
            std::hint::cold_path();
            return None;
        }
        let n = args.len();
        // A plain declaration (`CallShape`: no generator, statics,
        // `finally`, deprecation, by-reference or variadic parameter, and
        // a compiled variable per parameter), worked out once.
        let shape = uf.call_shape();
        if shape == crate::func::CallShape::NOT_PLAIN
            || m.is_static()
            || self.has_observers()
            || n < uf.required as usize
            || n > uf.params.len()
        {
            std::hint::cold_path();
            return None;
        }
        // By-value arguments are passed dereferenced (`call_pending`).
        for a in args.iter_mut() {
            if let Some(r) = a.as_php_ref() {
                let v = r.get();
                *a = v;
            }
        }
        if shape == crate::func::CallShape::TYPED
            && !uf.params[..n]
                .iter()
                .zip(args.iter())
                .all(|(p, v)| p.ty.as_ref().is_none_or(|ty| param_accepts(ty, v)))
        {
            std::hint::cold_path();
            return None;
        }
        // `zend_call_function` services pending interrupts before entering
        // user code from internal code.
        if let Err(t) = self.check_interrupt() {
            return Some(Err(t));
        }
        let uf = uf.clone();
        let base =
            crate::exec::tape::calls::push_method_from_native(self, o, m.scope(), &uf, args)?;
        Some(match self.execute(base) {
            Err(Throw::Exception(old)) => self.interrupt_after_throw(old),
            r => r,
        })
    }

    /// [`Vm::enter_method_direct`] for a call made from C's ops
    /// (`EG(current_execute_data)` a live frame): the method runs through
    /// `zend_call_function` on C's ops without building a `PendingCall`
    /// (`call_pending_ex`'s plain user entry, without its argument
    /// vector). The same plain-method gates as [`Vm::enter_method_direct`]
    /// — nothing static, no observer, no `EG(fake_scope)`, plain C-ops
    /// user code, every argument in range and accepted as it is — and
    /// `None` for any other call, which takes the `PendingCall` path.
    fn enter_method_direct_zend(
        &mut self,
        o: &Obj,
        m: &Rc<Method>,
        args: &mut [Value],
    ) -> Option<VmResult<Value>> {
        let Func::User(uf) = &m.func else {
            std::hint::cold_path();
            return None;
        };
        if self.current_execute_data.is_null() {
            // Not called from C's ops: [`Vm::enter_method_direct`]'s path.
            std::hint::cold_path();
            return None;
        }
        let Some(oa) = uf.zend_op_array() else {
            std::hint::cold_path();
            return None;
        };
        let n = args.len();
        let shape = uf.call_shape();
        if shape == crate::func::CallShape::NOT_PLAIN
            || m.is_static()
            || self.has_observers()
            || self.fake_scope.is_some()
            || self.called_from_old_code()
            || n < uf.required as usize
            || n > uf.params.len()
            || args.iter().any(Value::is_undef)
        {
            std::hint::cold_path();
            return None;
        }
        // By-value arguments are passed dereferenced (`call_pending`).
        for a in args.iter_mut() {
            if let Some(r) = a.as_php_ref() {
                let v = r.get();
                *a = v;
            }
        }
        if shape == crate::func::CallShape::TYPED
            && !uf.params[..n]
                .iter()
                .zip(args.iter())
                .all(|(p, v)| p.ty.as_ref().is_none_or(|ty| param_accepts(ty, v)))
        {
            std::hint::cold_path();
            return None;
        }
        // `zend_call_function` services pending interrupts before entering
        // user code from internal code.
        if let Err(t) = self.check_interrupt() {
            return Some(Err(t));
        }
        // SAFETY: the op array lives as long as its code, which `m` holds.
        Some(unsafe {
            crate::zend_execute::call_function(self, oa, Some(o.clone()), None, false, args, None)
        })
    }

    /// `zend_call_function` checks `EG(vm_interrupt)` once the callee has
    /// returned, in the caller's frame, also when the callee threw `old`
    /// (e.g. a tick function raising a signal and throwing): the interrupt
    /// handlers run with the exception set aside (pcntl's dispatcher, master)
    /// and one they throw gets `old` as its previous exception.
    #[cold]
    #[inline(never)]
    fn interrupt_after_throw(&mut self, old: Obj) -> VmResult<Value> {
        match self.check_interrupt() {
            Ok(()) => Err(Throw::Exception(old)),
            Err(Throw::Exception(new)) => {
                crate::exceptions::chain_previous(&new, &old);
                Err(Throw::Exception(new))
            }
            Err(e) => Err(e),
        }
    }

    /// Calls a callable value with arguments: `zend_call_function()` for a
    /// callable an internal function received through `Z_PARAM_FUNC`
    /// (validated with [`Vm::resolve_callable`] or [`Vm::is_callable`],
    /// which is where the `"self"`/`"parent"`/`"static"` and
    /// `["C", "P::m"]` deprecations belong, so none is raised here).
    ///
    /// The callable is resolved by the `zend_is_callable_ex` port in the
    /// calling user frame's scope, like the `zend_fcall_info_cache` php-src
    /// fills at parameter parsing: `"parent::m"` names the frame's parent
    /// class, `"C::m"` and `[$obj, "P::m"]` bind that frame's `$this`, and
    /// method visibility is judged from that frame. A value the port
    /// rejects keeps the dynamic-call resolution for its error ("Call to
    /// undefined function `f()`").
    ///
    /// [`Vm::resolve_callable`]: crate::Vm::resolve_callable
    /// [`Vm::is_callable`]: crate::Vm::is_callable
    pub fn call_value(&mut self, callable: &Value, args: Vec<Value>) -> VmResult<Value> {
        if let Owned::Object(o) = callable.deref().into_owned() {
            if let Some(mut call) = self.closure_user_call(&o) {
                self.fill_call_args(&mut call, args);
                return self.call_pending(call);
            }
        }
        let mut call = match self.zend_is_callable(callable, true)? {
            Ok(call) => call,
            Err(_) => self.resolve_callable_for_call(callable)?,
        };
        self.fill_call_args(&mut call, args);
        self.call_pending(call)
    }

    /// Resolves `callable` once for repeated calls from an internal
    /// function, like the `zend_fcall_info_cache` that `Z_PARAM_FUNC` fills:
    /// the call template [`Vm::call_prepared`] reuses. `Ok(None)` when the
    /// value does not resolve that way; [`Vm::call_value`] then reports the
    /// error on each call, as before.
    ///
    /// The resolution is [`Vm::call_value`]'s: a closure's bound function,
    /// `$this` and scope (fixed for the closure's lifetime), or the
    /// `zend_is_callable_ex` port in the calling frame's scope.
    pub fn prepare_call_value(&mut self, callable: &Value) -> VmResult<Option<PendingCall>> {
        if let Owned::Object(o) = callable.deref().into_owned() {
            if let Some(call) = self.closure_user_call(&o) {
                return Ok(Some(call));
            }
        }
        Ok(self.zend_is_callable(callable, true)?.ok())
    }

    /// [`Vm::prepare_call_value`] of a closure of a plain user function,
    /// without the pending call: what [`Vm::call_plain`] calls.
    #[must_use]
    pub fn prepare_plain_closure(&self, callable: &Value) -> Option<PlainClosure> {
        match callable.kind() {
            Kind::Object(o) => self.closure_plain_call(o),
            _ => None,
        }
    }

    /// [`Vm::call_prepared`] of a [`PlainClosure`].
    pub fn call_plain(&mut self, call: &PlainClosure, args: &mut [Value]) -> VmResult<Value> {
        // (The pending call's inline buffer holds six; more take the
        // generic path.)
        if args.len() <= 6 {
            if let Some(r) = self.native_callback(&call.uf, args) {
                return r;
            }
            if let Some(r) = self.call_user_direct(
                &call.uf,
                call.this.as_ref(),
                call.scope.as_ref(),
                call.called.as_ref(),
                call.closure.as_ref(),
                false,
                args,
            ) {
                return r;
            }
        }
        let template = PendingCall {
            this: call.this.clone(),
            scope: call.scope.clone(),
            called: call.called.clone(),
            closure: call.closure.clone(),
            ..PendingCall::new(Func::User(Rc::clone(&call.uf)))
        };
        self.call_prepared(&template, args)
    }

    /// The resolution `coerce_builtin_arg` made for the callable argument
    /// `callable` of the running builtin (`Z_PARAM_FUNC`'s
    /// `zend_fcall_info_cache`), taken once: the call template
    /// [`Vm::call_prepared`] reuses, without resolving the callable a second
    /// time. `None` when the argument check left none for this very value
    /// (a `"C::m"` or array callable, which resolve in the calling scope
    /// with their deprecations, or a value of another call).
    pub fn take_checked_callable(&mut self, callable: &Value) -> Option<PendingCall> {
        let (v, call) = self.checked_callable.take()?;
        same_callable(&v, callable).then_some(call)
    }

    /// Calls a template from [`Vm::prepare_call_value`] (or
    /// [`Vm::resolve_callable`]) with `args`, which are moved out of the
    /// slice (left `null`) into the callee frame: `zend_call_function` with
    /// a prepared `zend_fcall_info_cache`.
    ///
    /// A user function whose parameters are all by value and that takes at
    /// most six arguments gets them in the pending call's inline buffer, so
    /// no argument vector is allocated and the frame is set up like a
    /// `DO_UCALL` from user code; every other callee takes the generic
    /// [`Vm::call_resolved`] path. Both are observably identical: by-value
    /// arguments are dereferenced either way (`call_pending`).
    ///
    /// [`Vm::resolve_callable`]: crate::Vm::resolve_callable
    pub fn call_prepared(&mut self, template: &PendingCall, args: &mut [Value]) -> VmResult<Value> {
        // A builtin callback: the prepared builtin call first, then, for what
        // it declines, the direct builtin call paths (measured per call of 8
        // elements, JIT off: `array_map('intval')` 13,263 against 14,567,
        // `array_filter(..., 'is_string')` 8,634 against 10,290, `trim`
        // 16,921 against 15,570).
        if let Func::Builtin(b) = &template.func {
            if let Some(r) = self.call_prepared_builtin(template, b, args) {
                return r;
            }
            if let Some(r) = self.call_prepared_builtin_direct(b, template, args) {
                return r;
            }
        }
        let n = args.len();
        let clean = n <= crate::vm::INLINE_ARGS
            && template.args.is_empty()
            && template.named().is_empty()
            && !template.has_named
            && template.pfa().is_none()
            && template.magic_name().is_none();
        // Called from C's ops: through `call_pending_ex` (a callee on C's
        // ops runs there; one on the old ops is bridged into).
        // (Not with the old interpreter off: these entries are its.)
        let old_ops = crate::zend_execute::old_ops_allowed();
        let inline = clean
            && old_ops
            && self.current_execute_data.is_null()
            && match &template.func {
                // (A plain declaration has no by-reference parameter.)
                Func::User(uf) => {
                    uf.call_shape() > crate::func::CallShape::NOT_PLAIN
                        || !uf.params.iter().any(|p| p.by_ref)
                }
                Func::Builtin(_) => false,
            };
        // A callee with by-reference parameters that every such parameter
        // is passed a reference for (`array_walk()`'s callback): its frame
        // is set up directly too; anything else (a value for a by-reference
        // parameter warns) is the pending call's.
        if !inline
            && clean
            && old_ops
            && !template.is_ctor
            && self.current_execute_data.is_null()
            && matches!(&template.func, Func::User(_))
        {
            if let Some(r) = self.call_prepared_direct(template, args) {
                return r;
            }
        }
        if !inline {
            let mut call_args = self.call_bufs.args.pop().unwrap_or_default();
            call_args.clear();
            call_args.reserve(n);
            call_args.extend(args.iter_mut().map(std::mem::take));
            let mut call = if template.args.is_empty()
                && template.named().is_empty()
                && !template.has_named
                && template.pfa().is_none()
                && template.magic_name().is_none()
            {
                // The template's handles only: a derived `clone` would copy
                // six empty inline slots and two empty vectors per call.
                PendingCall {
                    this: template.this.clone(),
                    scope: template.scope.clone(),
                    called: template.called.clone(),
                    closure: template.closure.clone(),
                    direct: template.direct,
                    is_ctor: template.is_ctor,
                    strict: template.strict,
                    dynamic: template.dynamic,
                    ..PendingCall::new(template.func.clone())
                }
            } else {
                template.clone()
            };
            call.args = crate::vm::CallArgs::from(call_args);
            return self.call_pending(call);
        }
        // A pure int function compiled whole, every parameter passed an
        // int (`array_map(fn($x) => $x & 1, $ints)`): the call is made in
        // machine code, as the tape makes it (`exec::tape::calls::compiled`).
        if !template.is_ctor {
            if let Func::User(uf) = &template.func {
                if let Some(r) = self.native_callback(uf, args) {
                    return r;
                }
            }
        }
        if let Some(r) = self.call_prepared_direct(template, args) {
            return r;
        }
        // `call_pending` for a by-value user callee: the interrupt check,
        // dereferenced arguments, the deprecation, then the frame.
        self.check_interrupt()?;
        // The template's handles only (`zend_fcall_info_cache`): its
        // argument buffers, named arguments, `__call` name and placeholders
        // are empty here (tested above), so a derived `clone` would copy
        // six empty inline slots and two empty vectors per call.
        let mut call = PendingCall {
            this: template.this.clone(),
            scope: template.scope.clone(),
            called: template.called.clone(),
            closure: template.closure.clone(),
            direct: template.direct,
            is_ctor: template.is_ctor,
            strict: template.strict,
            dynamic: template.dynamic,
            ..PendingCall::new(template.func.clone())
        };
        for a in args.iter_mut() {
            call.args.push(match std::mem::take(a).try_into_ref() {
                Ok(r) => r.get(),
                Err(v) => v,
            });
        }
        self.check_deprecated_call(&call)?;
        let strict = call.strict;
        self.push_user_call(call, RetTarget::Discard, strict, true)?;
        let base = self.frames.len() - 1;
        match self.execute(base) {
            Err(Throw::Exception(old)) => self.interrupt_after_throw(old),
            r => r,
        }
    }

    /// [`Vm::call_prepared`] of a builtin callback named by a string
    /// (`array_map('trim', $a)`, `array_filter($keys, 'is_string')`), made
    /// as `zend_call_function` makes an internal call: the arguments in a
    /// pending call built here (the template is a bare handle: copying it
    /// whole moved six empty argument slots and two vectors per call), then
    /// the paths a direct call takes, [`Vm::fast_builtin_call`] and
    /// [`Vm::call_builtin_pooled`] (no frameless form applies to a call made
    /// from native code). The general way there (`call_pending`,
    /// `call_builtin_framed`, `call_builtin_impl`) cost ~2,000 instructions
    /// a call. `None`, having changed nothing, for a template with `$this`,
    /// scopes, a closure or a `__call` name, a deprecated or
    /// `#[\NoDiscard]` function, a reference argument or more than six,
    /// and while observers are enabled.
    fn call_prepared_builtin_direct(
        &mut self,
        b: &Rc<Builtin>,
        template: &PendingCall,
        args: &mut [Value],
    ) -> Option<VmResult<Value>> {
        let n = args.len();
        if n > crate::vm::INLINE_ARGS
            || self.observer.enabled
            || b.flags & (flags::DEPRECATED | flags::NODISCARD) != 0
            || !template.args.is_empty()
            || !template.named().is_empty()
            || template.has_named
            || template.pfa().is_some()
            || template.magic_name().is_some()
            || template.this.is_some()
            || template.scope.is_some()
            || template.called.is_some()
            || template.closure.is_some()
            || template.is_ctor
            || template.dynamic
            || args.iter().any(Value::is_reference)
        {
            std::hint::cold_path();
            return None;
        }
        // `zend_call_function` services pending interrupts first, as
        // `call_pending_ex` does.
        if let Err(e) = self.check_interrupt() {
            return Some(Err(e));
        }
        let mut call = PendingCall {
            strict: template.strict,
            ..PendingCall::new(template.func.clone())
        };
        call.args.extend(args.iter_mut().map(std::mem::take));
        if let Some(r) = self.fast_builtin_call(b, &mut call) {
            return Some(r);
        }
        if let Some(r) = self.call_builtin_pooled(b, &mut call, None, false) {
            release_spent_call(call);
            return Some(r);
        }
        // Declined: the arguments go back where the caller keeps them, and
        // the general path makes the call.
        for (a, slot) in args.iter_mut().zip(call.args.iter_mut()) {
            if let Some(v) = slot.take() {
                *a = v;
            }
        }
        None
    }

    /// [`Vm::call_prepared`] of a plain user callee (`usort()`'s comparator,
    /// `array_map()`'s callback when it is not compiled whole), made as the
    /// pending call it builds would be but without it: the interrupt
    /// check, the frame as `push_user_call`'s plain branch sets it up (the
    /// template's `$this`, scope and called class, the arguments in their
    /// compiled variables, the `RECV`s of passed parameters skipped, a
    /// closure's bound variables after them), then the nested execution.
    /// `None`, having changed nothing, for anything that branch does not
    /// take (see [`Vm::enter_method_direct`]; also a constructor) or a
    /// reference argument: the pending call is then made.
    fn call_prepared_direct(
        &mut self,
        template: &PendingCall,
        args: &mut [Value],
    ) -> Option<VmResult<Value>> {
        let Func::User(uf) = &template.func else {
            std::hint::cold_path();
            return None;
        };
        if template.is_ctor {
            std::hint::cold_path();
            return None;
        }
        self.call_user_direct(
            uf,
            template.this.as_ref(),
            template.scope.as_ref(),
            template.called.as_ref(),
            template.closure.as_ref(),
            template.strict,
            args,
        )
    }

    /// [`Vm::call_prepared_direct`] of the call's parts (a non-constructor).
    #[allow(clippy::too_many_arguments)]
    fn call_user_direct(
        &mut self,
        uf: &Rc<UserFunction>,
        this: Option<&Obj>,
        scope: Option<&Rc<Class>>,
        called: Option<&Rc<Class>>,
        closure: Option<&Obj>,
        strict: bool,
        args: &mut [Value],
    ) -> Option<VmResult<Value>> {
        let n = args.len();
        // A plain declaration ([`crate::func::CallShape`], cached) is none
        // of what the other tests below look for.
        let shape = uf.call_shape();
        let plain = shape > crate::func::CallShape::NOT_PLAIN;
        // Called from C's ops: the pending call bridges into the old ops
        // (the main script's variables handed to the global table).
        if !self.current_execute_data.is_null()
            || !crate::zend_execute::old_ops_allowed()
            || self.has_observers()
            || n < uf.required as usize
            || (n > uf.params.len() && !plain)
            || self.frames.len() > 50_000
            || (!plain
                && (uf.flags & flags::DEPRECATED != 0
                    || uf.is_generator()
                    || uf.code.num_statics != 0
                    || uf.code.num_finally != 0
                    || uf.params.iter().any(|p| {
                        p.variadic || (p.by_ref && p.ty.as_ref().is_some_and(|t| !t.is_mixed()))
                    })))
        {
            return None;
        }
        // Arguments of by-value parameters are dereferenced, as
        // `call_pending` does; one of a by-reference parameter must be a
        // reference already (a value warns: the pending call does that).
        if !plain && uf.params.iter().any(|p| p.by_ref) {
            for (i, v) in args.iter_mut().enumerate() {
                let p = uf.params.get(i);
                if p.is_some_and(|p| p.by_ref) {
                    if !v.is_reference() {
                        return None;
                    }
                    continue;
                }
                if let Some(r) = v.as_php_ref() {
                    let d = r.get();
                    *v = d;
                }
                if let Some(ty) = p.and_then(|p| p.ty.as_ref()) {
                    if !param_accepts(ty, v) {
                        return None;
                    }
                }
            }
        } else if shape == crate::func::CallShape::UNTYPED {
            // (No parameter's type to pass: `mixed` or none.)
            for v in args.iter_mut() {
                if let Some(r) = v.as_php_ref() {
                    let d = r.get();
                    *v = d;
                }
            }
        } else {
            for (i, v) in args.iter_mut().enumerate() {
                if let Some(r) = v.as_php_ref() {
                    let d = r.get();
                    *v = d;
                }
                if let Some(ty) = uf.params.get(i).and_then(|p| p.ty.as_ref()) {
                    if !param_accepts(ty, v) {
                        return None;
                    }
                }
            }
        }
        if let Err(e) = self.check_interrupt() {
            return Some(Err(e));
        }
        // A plain declaration: the pooled frame readied in one pass,
        // entered directly and returned plainly
        // (`calls::push_callback_from_native`).
        if plain {
            if let Some(base) = crate::exec::tape::calls::push_callback_from_native(
                self, uf, this, scope, called, closure, strict, args,
            ) {
                return Some(match self.execute(base) {
                    Err(Throw::Exception(old)) => self.interrupt_after_throw(old),
                    r => r,
                });
            }
        }
        // The compiled variables below take no argument past the
        // declared parameters.
        if n > uf.params.len() {
            return None;
        }
        let idx = self.frames.push_in_place(&uf.code, FrameKind::Function);
        let frame = &mut self.frames[idx];
        *frame.this_mut() = this.cloned();
        *frame.scope_mut() = scope.cloned();
        *frame.called_mut() = called.cloned();
        frame.set_ret(RetTarget::Discard);
        frame.set_caller_strict(strict);
        frame.set_called_from_internal(true);
        frame.set_is_ctor(false);
        frame.args_mut().clear();
        frame.args_mut().resize(n, Value::UNDEF);
        for (i, v) in args.iter_mut().enumerate() {
            if let Some(slot) = frame.slots.cvs_mut().get_mut(i) {
                slot.set(Some(std::mem::take(v)));
            }
        }
        let mut first_op = 0;
        for i in 0..n {
            match uf.code.ops.get(first_op) {
                Some(Op::Recv { n, .. }) if *n as usize == i => first_op += 1,
                Some(Op::RecvInit { n, skip, .. }) if *n as usize == i => {
                    first_op = *skip as usize;
                }
                _ => break,
            }
        }
        frame.set_ip(first_op);
        drop(frame.set_func(Some(Func::User(Rc::clone(uf)))));
        if let Some(c) = closure {
            self.bind_closure_vars(idx, c);
            *self.frames[idx].closure_mut() = Some(c.clone());
        }
        let base = self.frames.len() - 1;
        Some(match self.execute(base) {
            Err(Throw::Exception(old)) => self.interrupt_after_throw(old),
            r => r,
        })
    }

    /// [`Vm::call_prepared`] of a user function whose whole body runs as
    /// machine code (`exec::tape::jit::native_call`: a pure int function,
    /// counted and compiled there once it is called often enough): a plain
    /// call that passes every declared parameter an int. Such a body reads
    /// no `$this`, scope or bound variable, so a closure's, a method's and
    /// a function's call are the same call. `None`, nothing changed, when
    /// it does not apply or the native code declined (an overflow, a
    /// pending safe point): the call is then made with its frame.
    #[inline]
    fn native_callback(
        &mut self,
        uf: &Rc<UserFunction>,
        args: &mut [Value],
    ) -> Option<VmResult<Value>> {
        use crate::exec::tape::jit;
        // The arguments past the declared parameters (`array_any()`'s key
        // for a one-parameter callback) are ignored: a body compiled whole
        // reads no `func_get_args()` or backtrace.
        let n = uf.params.len();
        if uf.call_shape.native.get() == jit::NATIVE_REFUSED
            || args.len() < n
            || n > jit::NATIVE_MAX_ARGS
            || self.observer.enabled
            || uf.flags & (flags::DEPRECATED | flags::NODISCARD) != 0
            || uf.call_shape() == crate::func::CallShape::NOT_PLAIN
            || uf.flags & flags::VARIADIC != 0
        {
            std::hint::cold_path();
            return None;
        }
        let mut ints = [0i64; jit::NATIVE_MAX_ARGS];
        let mut sig = 0u8;
        for (k, (slot, a)) in ints.iter_mut().zip(args[..n].iter()).enumerate() {
            match a.kind() {
                Kind::Int(i) => *slot = *i,
                Kind::Float(f) => {
                    *slot = i64::from_ne_bytes(f.to_bits().to_ne_bytes());
                    sig |= 1 << k;
                }
                _ => {
                    std::hint::cold_path();
                    return None;
                }
            }
        }
        // The interrupt check of `call_pending`, before the call.
        if let Err(e) = self.check_interrupt() {
            return Some(Err(e));
        }
        let r = jit::native_call(uf, &ints[..n], sig)?;
        // The arguments are moved out, as the framed call leaves them.
        for a in args.iter_mut() {
            *a = Value::Null;
        }
        Some(Ok(r))
    }

    /// Calls a callable with named arguments too.
    pub(crate) fn call_value_named(
        &mut self,
        callable: &Value,
        args: Vec<Value>,
        named: Vec<(ZStr, Value)>,
    ) -> VmResult<Value> {
        if let Owned::Object(o) = callable.deref().into_owned() {
            if let Some(call) = self.closure_user_call(&o) {
                return self.call_resolved_named(call, args, named);
            }
        }
        let call = match self.zend_is_callable(callable, false)? {
            Ok(call) => call,
            Err(reason) => return Err(self.make_throw("TypeError", &reason)),
        };
        self.call_resolved_named(call, args, named)
    }

    /// [`Vm::call_value_named`] for an already resolved callable.
    pub(crate) fn call_resolved_named(
        &mut self,
        mut call: PendingCall,
        args: Vec<Value>,
        named: Vec<(ZStr, Value)>,
    ) -> VmResult<Value> {
        let mut args = args;
        if named.is_empty() {
            // Positional arguments only, to a resolution that carries
            // nothing else (`call_user_func("f", $x)`):
            // [`Vm::call_prepared`]'s direct frame for a plain user callee.
            if call.args.is_empty()
                && call.named().is_empty()
                && !call.has_named
                && call.pfa().is_none()
                && call.magic_name().is_none()
            {
                if let Some(r) = self.call_prepared_direct(&call, &mut args) {
                    return r;
                }
            }
            // `Vm::call_resolved`: positional arguments only.
            self.fill_call_args(&mut call, args);
            return self.call_pending(call);
        }
        let mut call_args = self.call_bufs.args.pop().unwrap_or_default();
        call_args.clear();
        call_args.reserve(args.len());
        call_args.extend(args);
        call.args = crate::vm::CallArgs::from(call_args);
        for (k, v) in named {
            let pos = if call.is_magic_trampoline() {
                None
            } else {
                call.func
                    .params()
                    .iter()
                    .position(|p| p.name == k && !p.variadic)
            };
            if let Some(p) = pos {
                if call.args.len() <= p {
                    call.args.resize(p + 1, Value::UNDEF);
                } else if call.args[p].is_def() {
                    std::hint::cold_path();
                    return Err(self.make_throw(
                        "Error",
                        &format!(
                            "Named parameter ${} overwrites previous argument",
                            k.to_string_lossy()
                        ),
                    ));
                }
                call.args[p] = v;
            } else {
                if !call.func.is_variadic() && !call.is_magic_trampoline() {
                    std::hint::cold_path();
                    return Err(self.make_throw(
                        "Error",
                        &format!("Unknown named parameter ${}", k.to_string_lossy()),
                    ));
                }
                call.named_mut().push((k, v));
            }
            call.has_named = true;
        }
        self.call_pending(call)
    }

    /// Calls a method on an object.
    pub(crate) fn call_method(
        &mut self,
        o: &Obj,
        m: &Rc<Method>,
        mut args: Vec<Value>,
    ) -> VmResult<Value> {
        if let Some(r) = self.enter_method_direct(o, m, &mut args) {
            return r;
        }
        if let Func::Builtin(b) = &m.func {
            let b = Rc::clone(b);
            match self.call_builtin_method_native(o, m, &b, args) {
                Ok(r) => return r,
                Err(back) => args = back,
            }
        }
        let mut call = self.pending_for_method(m, Some(o.clone()), object::class_of(o).clone());
        self.give_args(&mut call, args);
        self.call_pending(call)
    }

    /// [`Vm::call_method`] with a fixed number of arguments (`__get()`,
    /// `__set()`, `offsetGet()`, `offsetSet()`, ...): they go straight into
    /// the call's inline buffer, without the vector a `vec![...]` of them
    /// allocated and freed on every call; a callee that takes them by
    /// reference or as variadics gets them in the argument buffer.
    pub(crate) fn call_method_n<const N: usize>(
        &mut self,
        o: &Obj,
        m: &Rc<Method>,
        mut args: [Value; N],
    ) -> VmResult<Value> {
        if let Some(r) = self.enter_method_direct(o, m, &mut args) {
            return r;
        }
        let mut call = self.pending_for_method(m, Some(o.clone()), object::class_of(o).clone());
        if inline_args_fit(&call, N) {
            fill_inline_args(&mut call, args);
        } else {
            self.give_args(&mut call, Vec::from(args));
        }
        self.call_pending(call)
    }

    /// Puts the arguments of a call made from native code (`offsetGet()`,
    /// `__get()`, `__toString()`, ...) into `call`: inline, dereferenced
    /// (as `call_pending_ex` dereferences them), for a user function with
    /// neither a by-reference nor a variadic parameter, so that
    /// `push_user_call` takes its plain branch (which only takes inline
    /// arguments); in the argument buffer otherwise.
    fn give_args(&mut self, call: &mut PendingCall, args: Vec<Value>) {
        if inline_args_fit(call, args.len()) {
            fill_inline_args(call, args);
            return;
        }
        self.fill_call_args(call, args);
    }

    /// Calls a method by name (with `__call` fallback), dereferencing the
    /// result.
    pub(crate) fn call_method_name(
        &mut self,
        o: &Obj,
        name: &str,
        args: Vec<Value>,
    ) -> VmResult<Value> {
        Ok(self.call_method_name_raw(o, name, args)?.deref())
    }

    /// Calls a method by name, keeping a returned reference.
    pub(crate) fn call_method_name_raw(
        &mut self,
        o: &Obj,
        name: &str,
        args: Vec<Value>,
    ) -> VmResult<Value> {
        let m = class_method_lc(object::class_of(o), name);
        let mut call = match m {
            // `offsetGet()`, the Iterator methods, ...: the method found
            // takes `call_method`'s entry (its frame readied in place).
            Some(m) => return self.call_method(o, &m, args),
            None => self.method_call(o, &ZStr::from(name))?,
        };
        self.fill_call_args(&mut call, args);
        self.call_pending(call)
    }

    /// [`Vm::call_method_name`] with a fixed number of arguments: a method
    /// the class has goes through [`Vm::call_method_n`] (no argument
    /// vector, the direct path for a plain user method); `__call` takes the
    /// generic call.
    pub(crate) fn call_method_name_n<const N: usize>(
        &mut self,
        o: &Obj,
        name: &str,
        args: [Value; N],
    ) -> VmResult<Value> {
        Ok(self.call_method_name_raw_n(o, name, args)?.deref())
    }

    /// [`Vm::call_method_name_raw`] with a fixed number of arguments (see
    /// [`Vm::call_method_name_n`]).
    pub(crate) fn call_method_name_raw_n<const N: usize>(
        &mut self,
        o: &Obj,
        name: &str,
        args: [Value; N],
    ) -> VmResult<Value> {
        match method_by_name(object::class_of(o), name) {
            Some(m) => self.call_method_n(o, &m, args),
            None => self.call_method_name_raw(o, name, Vec::from(args)),
        }
    }

    /// Calls a method by name with possibly undefined arguments (`None` is
    /// `ZVAL_UNDEF`, e.g. the offset `spl_array_read_dimension_ex` hands
    /// `offsetGet()` for `$o[]`): a user method reports "Argument #n (...)
    /// not passed".
    pub fn call_method_with_undef(
        &mut self,
        o: &Obj,
        name: &str,
        args: Vec<Value>,
    ) -> VmResult<Value> {
        let cls = object::class_of(o).clone();
        let m = class_method_lc(&cls, name);
        let mut call = match m {
            Some(m) => self.pending_for_method(&m, Some(o.clone()), cls),
            None => self.method_call(o, &ZStr::from(name))?,
        };
        call.args = crate::vm::CallArgs::from(args);
        self.call_pending(call)
    }

    /// Calls a static method by name.
    #[allow(dead_code)]
    pub(crate) fn call_static_method(
        &mut self,
        cls: &Rc<Class>,
        name: &str,
        args: Vec<Value>,
    ) -> VmResult<Value> {
        let mut call = self.static_method_call(cls, &ZStr::from(name), false)?;
        self.fill_call_args(&mut call, args);
        self.call_pending(call)
    }

    /// Calls a function by name.
    pub fn call_function(&mut self, name: &str, args: Vec<Value>) -> VmResult<Value> {
        let f = if name.as_bytes().iter().any(u8::is_ascii_uppercase) {
            let lc = name.to_ascii_lowercase();
            self.functions.get(lc.as_bytes()).cloned()
        } else {
            self.functions.get(name.as_bytes()).cloned()
        };
        let Some(f) = f else {
            std::hint::cold_path();
            return Err(self.make_throw("Error", &format!("Call to undefined function {name}()")));
        };
        let quiet = matches!(&f, Func::Builtin(_)) && self.observer.enabled;
        let mut call = PendingCall::new(f);
        self.fill_call_args(&mut call, args);
        if !self.observer.enabled {
            return self.call_pending(call);
        }
        let saved = self.observer.quiet_builtin;
        self.observer.quiet_builtin = quiet;
        let result = self.call_pending(call);
        self.observer.quiet_builtin = saved;
        result
    }
}

/// Whether a call's arguments may go in its inline buffer
/// ([`Vm::fill_call_args`]): a user function (not a `__call` trampoline,
/// whose arguments are packed from `args`) without named arguments or
/// placeholders that takes no parameter by reference, so the arguments
/// only need dereferencing (`call_pending`'s loop does nothing else for
/// such a callee).
#[inline]
fn takes_args_inline(call: &PendingCall) -> bool {
    !call.has_extra()
        && !call.has_named
        && match &call.func {
            Func::User(uf) => !uf.params.iter().any(|p| p.by_ref),
            Func::Builtin(_) => false,
        }
}

/// The method `name` of `cls`, looked up by its lower-case name: a name of
/// up to 64 bytes is lowered on the stack (`offsetGet`, `getIterator`:
/// the engine's own calls), a longer one in a heap buffer.
pub(crate) fn class_method_lc(cls: &Class, name: &str) -> Option<Rc<Method>> {
    let b = name.as_bytes();
    if !b.iter().any(u8::is_ascii_uppercase) {
        return cls.methods.get(b).cloned();
    }
    let mut buf = [0u8; 64];
    if let Some(dst) = buf.get_mut(..b.len()) {
        for (d, s) in dst.iter_mut().zip(b) {
            *d = s.to_ascii_lowercase();
        }
        return cls.methods.get(&*dst).cloned();
    }
    cls.methods
        .get(name.to_ascii_lowercase().as_bytes())
        .cloned()
}

/// The method name a `__call`/`__callStatic` trampoline carries:
/// `zend_get_call_trampoline_func` cuts it at the first NUL byte (kept
/// for compatibility, bug #46238).
pub(crate) fn trampoline_name(name: &ZStr) -> ZStr {
    match name.as_bytes().iter().position(|&b| b == 0) {
        Some(n) => ZStr::from(&name.as_bytes()[..n]),
        None => name.clone(),
    }
}

/// Whether `call` of `uf` with `n` inline arguments takes
/// [`Vm::push_simple_ucall`]: the conditions under which `op_do_call`
/// hands a user function to [`Vm::push_user_call`] and that takes its fast
/// branch (the observer and stack-depth checks are the caller's).
///
/// What depends on the declaration alone (not deprecated, `#[\NoDiscard]`,
/// body-less nor a generator, no static variables, foreach or finally
/// slots, no by-reference or variadic parameter, no more parameters than
/// compiled variables) is the function's cached [`CallShape`]: one load and
/// compare per call. The arguments' types are checked only when a
/// parameter is typed.
///
/// The function's static-variable store (`UserFunction::statics`) is not
/// looked at: without static variables (`num_statics == 0`, the shape) no
/// op of the body reads it (`Vm::static_slot`, `Vm::static_init`), and
/// what a call does never depends on it. It is not empty for a `static`
/// closure declared in a function or method, whose first object is cached
/// in slot 0 (`ZEND_DECLARE_LAMBDA_FUNCTION`'s cache slot,
/// `Vm::make_closure`): testing it sent every call of such a closure down
/// the general path (~425 instructions more per call).
///
/// [`CallShape`]: crate::func::CallShape
#[inline]
fn simple_ucall(uf: &UserFunction, call: &PendingCall, n: usize) -> bool {
    use crate::func::CallShape;
    let shape = uf.call_shape();
    // `n <= params.len() <= cv_names.len()` (the shape),
    // so every argument has its compiled variable, and a trailing variadic
    // parameter gets none (its `RECV_VARIADIC` collects nothing).
    if call.has_extra() || call.has_named || n < uf.required as usize || n > crate::vm::INLINE_ARGS
    {
        return false;
    }
    if shape == CallShape::NOT_PLAIN {
        // Static variables, a trailing variadic parameter, a by-reference
        // parameter past the arguments passed (`near_plain`); typed
        // declared parameters checked here, as the skipped `RECV`s would.
        return near_plain(uf, n) && (!uf.near_typed() || near_args_accepted(uf, &call.args[..n]));
    }
    if n > uf.params.len() {
        return false;
    }
    if shape == CallShape::TYPED {
        // A plain loop: the `Iterator::all` chain it replaces was an
        // out-of-line `try_fold` call per check.
        for (p, arg) in uf.params.iter().zip(&call.args[..n]) {
            if let Some(ty) = &p.ty {
                if !arg.as_opt().is_some_and(|v| param_accepts(ty, v)) {
                    return false;
                }
            }
        }
    }
    true
}

/// A function or method that would make a plain call but for its `static`
/// variables (`function f() { static $n = 0; return ++$n; }`), a trailing
/// variadic parameter (`function f($name, ...$args)`) or a by-reference
/// parameter the call does not reach (`function get($k, &$found = null)`
/// called as `get($k)`), called with `n` arguments: such calls took the
/// generic `InitFCall`/`Send`/`DoCall` (`Vm::push_user_call`), about a
/// thousand instructions more per call. The tape's prepared call
/// (`exec/tape/calls.rs`) and [`Vm::push_simple_ucall`] take them
/// ([`UserFunction::near_plain_limit`] says which, and how many arguments).
///
/// Static variables: a frame of such a function never holds them
/// (`Frame::statics` is only set for a closure, whose variables are its
/// object's, and closures with statics are excluded); `Vm::static_slot`
/// and `Vm::static_init` read the function's own store
/// (`UserFunction::statics`) through `Frame::ufunc`, which the prepared
/// frame holds as the generic call's does. At the return,
/// `Frame::keeps_function` declines a function with statics, so the frame
/// drops its handles as after a generic call.
///
/// A variadic parameter: the arguments past the declared ones go to the
/// frame's argument buffer after a `None` for each declared parameter, as
/// `push_user_call` leaves them, where `RecvVariadic`, `func_get_args()`
/// and backtraces read them.
/// Whether each of `args` (a near-plain call's, in parameter order) is a
/// value its declared parameter's type takes as it is, as the `RECV`s the
/// call skips would check (anything else, a coercion or a `TypeError`, is
/// the generic call's). A trailing variadic parameter's arguments are left
/// to its `RECV_VARIADIC`, which runs in the callee.
pub(crate) fn near_args_accepted(uf: &UserFunction, args: &[Value]) -> bool {
    uf.params.iter().zip(args).all(|(p, arg)| {
        p.variadic
            || p.ty
                .as_ref()
                .is_none_or(|ty| arg.as_opt().is_some_and(|v| param_accepts(ty, v)))
    })
}

#[cold]
#[inline(never)]
pub(crate) fn near_plain(uf: &UserFunction, n: usize) -> bool {
    uf.near_plain_limit().is_some_and(|most| n <= most)
}

/// The arguments of a plain call of a variadic function past its declared
/// parameters (`extra`, moved out), appended to the frame's argument
/// buffer where its `RECV_VARIADIC` collects them (`Vm::op_recv_variadic`).
#[cold]
#[inline(never)]
fn variadic_extras(args: &mut Vec<Value>, extra: &mut [Value]) {
    for a in extra {
        args.push(Value::from_opt(a.take()));
    }
}

/// Whether a value is returned as it is from a function with return type
/// `rt` (`verify_return`'s fast path, [`Vm::return_simple`]): no class
/// context, so an object is accepted only by a class the type names.
#[inline(always)]
#[allow(clippy::inline_always)] // once per return, in three places
fn return_accepts(rt: Option<&crate::types::TypeDecl>, v: &Value) -> bool {
    return_accepts_in(rt, v, None, None)
}

/// [`return_accepts`] in the returning frame's class context: `scope` is
/// its class (`self`, `parent`) and `called` its called class (`static`).
/// An object is accepted, as `zend_check_type_slow` accepts it, when its
/// class is `called` or extends or implements it (`: static`), or is an
/// instance of a class the type names, `self` and `parent` included
/// ([`object_accepts`]). Intersections, `iterable` and `callable` are left
/// to the generic check.
#[inline(always)]
#[allow(clippy::inline_always)] // once per return
fn return_accepts_in(
    rt: Option<&crate::types::TypeDecl>,
    v: &Value,
    scope: Option<&Rc<Class>>,
    called: Option<&Rc<Class>>,
) -> bool {
    match rt {
        None => true,
        Some(rt) => {
            !rt.is_void()
                && !rt.is_never()
                && (rt.is_mixed()
                    || accepts_without_coercion(rt.mask, v)
                    || matches!(v.kind(), Kind::Object(o) if object_accepts(rt, o, scope, called)))
        }
    }
}

/// The object part of `zend_check_type_slow` without its slow steps, for
/// [`return_accepts_in`]: `static` against the called class, then each
/// class the type names, `self` and `parent` resolved through `scope`.
/// `false` (the generic check decides) for intersections and for anything
/// not matched here.
fn object_accepts(
    rt: &crate::types::TypeDecl,
    o: &php_runtime::value::Obj,
    scope: Option<&Rc<Class>>,
    called: Option<&Rc<Class>>,
) -> bool {
    let refs = rt.class_refs();
    if !refs.intersections.is_empty() {
        return false;
    }
    let cls = object::class_of(o);
    // A type with `static` depends on the call's called class: decided
    // each time. Any other takes the class of the last object it took by
    // one of its names: one address to compare.
    let has_static = rt.mask & crate::types::mask::STATIC != 0;
    if has_static {
        if called.is_some_and(|c| cls.is_subclass_of(c)) {
            return true;
        }
    } else if rt.alias_class_is(cls) {
        return true;
    }
    // Only a match by a name the type lists is learned: one through
    // `self` or `parent` depends on the call's scope, which differs for a
    // trait's method in each class using it, or a rebound closure.
    if refs.classes.iter().any(|c| match c {
        crate::types::ClassRef::Named(lc) => cls.instance_of_name(lc.as_bytes()),
        _ => false,
    }) {
        if !has_static {
            rt.learn_class(cls);
        }
        return true;
    }
    let named = |c: &Rc<Class>| Rc::ptr_eq(cls, c) || cls.instance_of_name(c.lc_name.as_bytes());
    refs.classes.iter().any(|c| match c {
        crate::types::ClassRef::Named(_) => false,
        crate::types::ClassRef::Scope => scope.is_some_and(named),
        crate::types::ClassRef::Parent => scope.and_then(|s| s.parent.as_ref()).is_some_and(named),
    })
}

/// A callable whose resolution raises no deprecation, with or without
/// them suppressed: a function name, a closure or invokable object, or an
/// object with a plain method name (`self::`/`parent::`/`static::` forms
/// and `Class::method` strings are left out).
fn plain_callable(v: &Value) -> bool {
    match v.kind() {
        Kind::Str(s) => !s.as_bytes().contains(&b':'),
        Kind::Object(_) => true,
        Kind::Array(a) => {
            a.len() == 2
                && matches!(
                    a.get(&php_runtime::ArrayKey::Int(0)).map(Value::kind),
                    Some(Kind::Object(_))
                )
                && matches!(a.get(&php_runtime::ArrayKey::Int(1)).map(Value::kind),
                    Some(Kind::Str(m)) if !m.as_bytes().contains(&b':'))
        }
        _ => false,
    }
}

/// Whether `a` and `b` are the same callable value (the same handle).
pub(crate) fn same_callable(a: &Value, b: &Value) -> bool {
    match (a.kind(), b.kind()) {
        (Kind::Str(x), Kind::Str(y)) => ZStr::ptr_eq(x, y),
        (Kind::Object(x), Kind::Object(y)) => php_runtime::Obj::ptr_eq(x, y),
        (Kind::Array(x), Kind::Array(y)) => php_runtime::ZArray::ptr_eq(x, y),
        _ => false,
    }
}

/// `v.clone()` with the scalar cases inline: the derived `Clone` of
/// [`Value`] is an out-of-line call even for an integer.
#[inline(always)]
#[allow(clippy::inline_always)] // an argument or result per call
pub(crate) fn clone_value(v: &Value) -> Value {
    if v.is_undef() {
        Value::Null
    } else {
        v.clone()
    }
}

/// The arguments of a returning native call, about to be dropped
/// (`zend_vm_stack_free_args`, `zval_ptr_dtor_nogc`): an array or a
/// reference whose last handle they hold releases its contents
/// (`zend_array_destroy`), buffering the objects still referenced
/// elsewhere as possible roots; the arguments themselves are not buffered.
#[inline]
fn root_released_args(args: &[Value]) {
    for v in args.iter().filter(|v| v.is_def()) {
        let last = match v.kind() {
            Kind::Array(a) => a.refcount() == 1,
            Kind::Reference(r) => r.refcount() == 1,
            _ => false,
        };
        if last {
            crate::gc::possible_root(v);
        }
    }
}

/// Releases the value a caller's result slot held before
/// [`Vm::return_simple`] stored the returned value into it (`set_tmp`'s
/// release of the old value, after the frame). Out of line: the slot
/// almost always held a scalar, which needs no release.
#[cold]
#[inline(never)]
fn release_result_slot(v: Value) {
    drop(v);
}

/// Whether [`Vm::return_plain`]'s value is one its frame's declared return
/// type takes as it is ([`return_accepts_in`]); any value for a function
/// without one. The scopes are read only for a declared type.
#[inline(always)]
#[allow(clippy::inline_always)] // once per plain return
#[allow(clippy::ref_option)] // the frame's fields, read only for a declared type
fn return_plain_takes(
    rt: Option<&crate::types::TypeDecl>,
    v: &Value,
    scope: &Option<Rc<Class>>,
    called: &Option<Rc<Class>>,
) -> bool {
    rt.is_none() || return_accepts_in(rt, v, scope.as_ref(), called.as_ref())
}

/// [`Vm::return_plain`] of a literal that is not a scalar (`return 'x';`;
/// a scalar one is copied in line) or of no operand (`return;`), out of
/// line so that the return of a temporary or a
/// compiled variable tests the operand's kind with two compares instead of
/// a jump table: the value written to the result slot `dst` (a scalar
/// there, tested by the caller), or nothing for an unused result. `false`,
/// nothing changed, for any other operand or a value the declared type
/// must coerce or refuse (`return_simple`'s).
#[inline(never)]
#[allow(clippy::ref_option)] // the frame's fields, read only for a declared type
fn return_plain_other(
    val: Operand,
    lits: &[Value],
    rt: Option<&crate::types::TypeDecl>,
    scope: &Option<Rc<Class>>,
    called: &Option<Rc<Class>>,
    dst: Option<&mut Value>,
) -> bool {
    match val {
        Operand::Lit(l) => match lits.get(l as usize) {
            Some(lit)
                if !lit.ty_in(php_runtime::tymask::REFERENCE)
                    && return_plain_takes(rt, lit, scope, called) =>
            {
                if let Some(d) = dst {
                    std::mem::forget(std::mem::replace(d, clone_value(lit)));
                }
                true
            }
            _ => false,
        },
        Operand::Unused if rt.is_none_or(crate::types::TypeDecl::is_void) => {
            if let Some(d) = dst {
                std::mem::forget(std::mem::replace(d, Value::Null));
            }
            true
        }
        _ => false,
    }
}

/// A value [`Vm::return_simple`] moves out of a compiled variable: a
/// scalar, null or a string (no possible cycle root, nothing for the
/// release to record).
#[inline(always)]
#[allow(clippy::inline_always)] // one test per return
fn returns_directly(v: &Value) -> bool {
    v.ty_in(
        php_runtime::tymask::NULL
            | php_runtime::tymask::BOOL
            | php_runtime::tymask::LONG
            | php_runtime::tymask::DOUBLE
            | php_runtime::tymask::STRING,
    )
}

/// Whether releasing `v`, one handle of a value, may run a destructor: an
/// object or a non-empty array held nowhere else (an array's elements may
/// be the last handles of objects). Anything else only loses a count.
#[inline(always)]
#[allow(clippy::inline_always)] // one tag test per discarded return
fn may_destruct(v: &Value) -> bool {
    match v.kind() {
        Kind::Object(o) => o.refcount() == 1,
        Kind::Array(a) => a.refcount() == 1 && !a.is_empty(),
        _ => false,
    }
}

/// Whether `v` is a scalar, whose release does nothing.
#[inline(always)]
#[allow(clippy::inline_always)] // one tag test per return
fn is_scalar(v: &Value) -> bool {
    v.ty_in(
        php_runtime::tymask::UNDEF
            | php_runtime::tymask::NULL
            | php_runtime::tymask::BOOL
            | php_runtime::tymask::LONG
            | php_runtime::tymask::DOUBLE,
    )
}

/// Releases a pending call [`Vm::call_builtin_pooled`] has made: it owns
/// nothing then but its function handle and possibly its two argument
/// buffer and an emptied cold part (its inline arguments were moved out,
/// and it has no `$this`, scope, closure, `__call` name or partial
/// application, as that function checked), so the rest is forgotten
/// rather than passed through the call's drop glue.
#[inline]
fn release_spent_call(call: PendingCall) {
    let PendingCall {
        func,
        this,
        scope,
        called,
        args,
        extra,
        closure,
        ..
    } = call;
    drop(func);
    debug_assert!(this.is_none() && scope.is_none() && called.is_none());
    debug_assert!(closure.is_none());
    debug_assert!(extra
        .as_ref()
        .is_none_or(|e| e.magic_name.is_none() && e.pfa.is_none()));
    std::mem::forget((this, scope, called, closure));
    drop(args);
    if extra.is_some() {
        std::hint::cold_path();
        drop(extra);
    }
}

/// Stores `v` into an `Option` field of a frame being set up, releasing
/// what it held: the drop glue of the payload runs only when there was
/// one (a recycled frame's fields are empty), where `*slot = v` calls the
/// out-of-line `drop_in_place` of the whole `Option` either way.
#[inline(always)]
#[allow(clippy::inline_always)] // five fields per call
fn set_opt<T>(slot: &mut Option<T>, v: Option<T>) {
    if let Some(old) = std::mem::replace(slot, v) {
        drop(old);
    }
}

/// The builtin frame of a plain call ([`Vm::call_builtin_pooled`],
/// [`Vm::call_prepared_builtin`]), readied for its builtin already
/// (`Frame::ready_builtin`: the function, its name, the frame visible): no
/// named arguments, `$this`, closure, scopes or `__call` name. A released
/// frame holds none of the last four, which `call_info::HELD` says in one
/// test (`Frame::clear_held`); setting them to `None` through their
/// accessors would set that bit and send the release to its full test.
#[inline(always)]
#[allow(clippy::inline_always)] // once per builtin call
fn ready_plain_builtin_frame(frame: &mut Frame) {
    if !frame.named().is_empty() {
        frame.cold_mut().named.clear();
    }
    frame.clear_held();
}

/// [`Vm::push_closure_user_call`] into the pending calls `calls` of the
/// running frame: the call is built in place straight from a shared borrow
/// of the closure's data (one look at the object's header and one type
/// check of its internal state, where `object::internal` looked the object
/// up again and borrowed the state mutably). Returns `false`, having pushed
/// nothing, when `o` is not a closure of a user function.
#[inline]
fn push_closure_user_call_in(calls: &mut Vec<PendingCall>, o: &Obj) -> bool {
    let data = object::data(o);
    if data.class.lc_name.as_bytes() != b"closure" {
        return false;
    }
    let Ok(internal) = data.internal.try_borrow() else {
        return false;
    };
    let Some(d) = internal
        .as_ref()
        .and_then(|x| x.downcast_ref::<crate::closure::ClosureData>())
    else {
        return false;
    };
    if !matches!(&d.func, Func::User(_)) {
        return false;
    }
    push_call_in_place(calls, || PendingCall {
        this: d.this.clone(),
        scope: d.scope.clone(),
        called: d.called.clone(),
        closure: if d.fake { None } else { Some(o.clone()) },
        extra: crate::vm::PendingCallExtra::magic_opt(d.magic_name.clone()),
        dynamic: true,
        ..PendingCall::new(d.func.clone())
    });
    true
}

/// The class a `self`/`parent`/`static` spec names in the running user
/// frame `f` (`static` is its called scope, as `rtcache`'s `spec_class_in`
/// resolves it); `None` for any other spec, or when the frame has no such
/// class.
#[inline]
pub(crate) fn relative_spec_class<'a>(f: &'a Frame, spec: &ClassSpec) -> Option<&'a Rc<Class>> {
    match spec {
        ClassSpec::SelfClass => f.scope(),
        ClassSpec::Parent => f.scope()?.parent.as_ref(),
        ClassSpec::Static => f.called(),
        _ => None,
    }
}

/// [`Vm::init_relative_static_call_cached`] on the running frame `f`, the
/// op at `slot` (its index): `self::name()` / `parent::name()` /
/// `static::name()` on the site's monomorphic cache hit, the pending call
/// pushed in place. Returns `false`, having changed nothing, on a miss.
/// Frame-local, so the dispatch loop's hot block (`exec/hot.rs`) runs it
/// as well.
pub(crate) fn init_relative_static_in(
    f: &mut Frame,
    spec: &ClassSpec,
    lit: u32,
    slot: usize,
) -> bool {
    let Some(cls) = relative_spec_class(f, spec) else {
        std::hint::cold_path();
        return false;
    };
    let scope_addr = f.scope().map_or(0, |s| Rc::as_ptr(s) as usize);
    let hit = match f.code().method_cache.borrow().get(slot) {
        Some(Some(e))
            if e.class_addr == Rc::as_ptr(cls) as usize
                && e.scope_addr == scope_addr
                && e.name_lit == Some(lit) =>
        {
            match (
                e.func.get(),
                e.method_scope.as_ref().and_then(std::rc::Weak::upgrade),
            ) {
                (Some(func), Some(scope)) => Some((func, scope, e.is_static)),
                _ => None,
            }
        }
        _ => None,
    };
    let Some((func, scope, is_static)) = hit else {
        std::hint::cold_path();
        return false;
    };
    let (this, called) = if is_static {
        let called = match f.called() {
            Some(c) if c.is_subclass_of(cls) => Rc::clone(c),
            _ => Rc::clone(cls),
        };
        (None, called)
    } else {
        let Some(this) = f.this() else {
            std::hint::cold_path();
            return false;
        };
        let called = object::class_of(this);
        if !called.is_subclass_of(cls) {
            std::hint::cold_path();
            return false;
        }
        (Some(this.clone()), Rc::clone(called))
    };
    push_call_in_place(f.calls_mut(), move || PendingCall {
        this,
        scope: Some(scope),
        called: Some(called),
        ..PendingCall::new(func)
    });
    true
}

/// [`Vm::init_method_call_fast`] on the running frame `frame`, the op at
/// `slot` (its index): `$obj->name()` on the site's method cache hit, the
/// pending call pushed in place. Returns `false`, having changed nothing,
/// on a miss. Frame-local, so the dispatch loop's hot block
/// (`exec/hot.rs`) runs it as well.
#[inline]
pub(crate) fn init_method_call_in(frame: &mut Frame, obj: Operand, lit: u32, slot: usize) -> bool {
    let o = match obj {
        Operand::Cv(cv) if !frame.symtab_attached() => {
            if let Some(Kind::Object(o)) = frame
                .slots
                .cvs()
                .get(cv as usize)
                .and_then(crate::vm::CvSlot::get)
                .map(Value::kind)
            {
                o
            } else {
                std::hint::cold_path();
                return false;
            }
        }
        Operand::Tmp(t) => {
            if let Some(o) = frame
                .slots
                .tmps()
                .get(t as usize)
                .and_then(Value::as_object)
            {
                o
            } else {
                std::hint::cold_path();
                return false;
            }
        }
        // `$this->name()` (op1 `IS_UNUSED`): the frame's `$this`.
        Operand::Unused => {
            if let Some(o) = frame.this() {
                o
            } else {
                std::hint::cold_path();
                return false;
            }
        }
        _ => {
            std::hint::cold_path();
            return false;
        }
    };
    let cls = object::class_of(o);
    if cls.hooks.as_ref().and_then(|h| h.get_method).is_some() {
        std::hint::cold_path();
        return false;
    }
    let cls_addr = Rc::as_ptr(cls) as usize;
    let scope_addr = frame.scope().map_or(0, |s| Rc::as_ptr(s) as usize);
    let Some((func, scope, is_static)) =
        method_entry_hit(frame.code(), slot, cls_addr, scope_addr, lit)
    else {
        std::hint::cold_path();
        return false;
    };
    let called = Rc::clone(cls);
    // The call's `$this`: a copy of the variable's object, or the
    // temporary's handle itself, moved out as the read's
    // `std::mem::take` moves it (`ZEND_CALL_RELEASE_THIS` without an
    // `addref`/`release` pair: the call owns the operand's reference).
    // A static method's call takes none: the temporary's handle is
    // released after the push (the last handle of the object goes as
    // it goes there, its destructor left to the safe point after the
    // instruction).
    let (this, released) = match obj {
        Operand::Tmp(t) => match frame
            .slots
            .tmps_mut()
            .get_mut(t as usize)
            .map(std::mem::take)
            .map(Value::into_owned)
        {
            Some(Owned::Object(held)) if !is_static => (Some(held), None),
            other => (None, other),
        },
        _ if is_static => (None, None),
        _ => (Some(o.clone()), None),
    };
    push_call_in_place(frame.calls_mut(), move || PendingCall {
        this,
        scope,
        called: Some(called),
        ..PendingCall::new(func)
    });
    drop(released);
    true
}

/// Call site `slot`'s method cache entry at a glance: whether it holds a
/// user function, and its accessor mark
/// ([`MethodCallCacheEntry::accessor`](crate::opcode::MethodCallCacheEntry::accessor);
/// 0 for an unfilled site).
#[inline]
pub(crate) fn method_site_kind(code: &crate::opcode::Code, slot: usize) -> (bool, u8) {
    match code.method_cache.try_borrow() {
        Ok(cache) => match cache.get(slot) {
            Some(Some(e)) => (
                matches!(e.func.func, crate::opcode::CachedFuncKind::User(_)),
                e.accessor.get(),
            ),
            _ => (false, 0),
        },
        Err(_) => (false, 1),
    }
}

/// Call site `slot`'s method cache hit for the class at `cls_addr` in the
/// calling scope `scope_addr` (the first entry only: no promotion of the
/// second), when it holds a non-static user method named by literal `lit`:
/// the method and the address of its class scope (0: none), without the
/// handles [`method_entry_hit`] takes of the function's wrapper and the
/// scope (a count up and down each, which an accessor answered without a
/// frame has no use for).
#[inline(always)]
#[allow(clippy::inline_always)] // the frameless getters' lookup, one caller
pub(crate) fn method_site_user(
    code: &crate::opcode::Code,
    slot: usize,
    cls_addr: usize,
    scope_addr: usize,
    lit: u32,
) -> Option<(Rc<UserFunction>, usize)> {
    let cache = code.method_cache.try_borrow().ok()?;
    let e = cache.get(slot)?.as_ref()?;
    if e.class_addr != cls_addr
        || e.scope_addr != scope_addr
        || e.name_lit != Some(lit)
        || e.is_static
    {
        return None;
    }
    let crate::opcode::CachedFuncKind::User(weak) = &e.func.func else {
        return None;
    };
    let method_scope = e.method_scope.as_ref().map_or(0, |w| w.as_ptr() as usize);
    Some((weak.upgrade()?, method_scope))
}

/// Marks call site `slot`'s current entry as calling an accessor (2) or
/// not (1), for [`method_site_kind`].
#[inline]
pub(crate) fn mark_method_site(code: &crate::opcode::Code, slot: usize, accessor: bool) {
    if let Ok(cache) = code.method_cache.try_borrow() {
        if let Some(Some(e)) = cache.get(slot) {
            e.accessor.set(if accessor { 2 } else { 1 });
        }
    }
}

/// A method call site's cached resolution for an object of the class at
/// `cls_addr` called from the scope at `scope_addr` (the method, its
/// declaring scope, whether it is static), when the site's
/// [`OpArray::method_cache`] entry was filled for them. A site keeps two
/// entries (php-src's is monomorphic; a call site that sees two classes in
/// turn, `$item->render()` over a list of two kinds, missed every time):
/// the first is tested inline; on a class mismatch the second is, and a
/// hit there swaps the two ([`promote_method_entry`]).
///
/// [`OpArray::method_cache`]: crate::opcode::OpArray::method_cache
#[inline(always)]
#[allow(clippy::inline_always)] // the method call start's cache probe
pub(crate) fn method_entry_hit(
    code: &crate::opcode::Code,
    slot: usize,
    cls_addr: usize,
    scope_addr: usize,
    lit: u32,
) -> Option<(Func, Option<Rc<Class>>, bool)> {
    let other_class = {
        let cache = code.method_cache.borrow();
        match cache.get(slot) {
            Some(Some(cached)) if cached.class_addr == cls_addr => {
                return cached_method(cached, scope_addr, lit);
            }
            Some(Some(_)) => true,
            _ => false,
        }
    };
    if other_class && promote_method_entry(code, slot, cls_addr) {
        let cache = code.method_cache.borrow();
        return cached_method(cache.get(slot)?.as_ref()?, scope_addr, lit);
    }
    None
}

/// [`method_entry_hit`]'s test of an entry filled for the right class.
#[inline(always)]
#[allow(clippy::inline_always)]
fn cached_method(
    cached: &crate::opcode::MethodCallCacheEntry,
    scope_addr: usize,
    lit: u32,
) -> Option<(Func, Option<Rc<Class>>, bool)> {
    if cached.magic || cached.scope_addr != scope_addr || cached.name_lit != Some(lit) {
        return None;
    }
    cached.func.get().map(|func| {
        (
            func,
            cached
                .method_scope
                .as_ref()
                .and_then(std::rc::Weak::upgrade),
            cached.is_static,
        )
    })
}

/// Where call site `slot` keeps its second method cache entry: past the
/// first entries of every op.
fn second_method_slot(code: &crate::opcode::OpArray, slot: usize) -> usize {
    code.ops.len() + slot
}

/// Swaps call site `slot`'s two method cache entries when the second one
/// was filled for the class at `cls_addr` (see [`method_entry_hit`]).
#[inline(never)]
fn promote_method_entry(code: &crate::opcode::Code, slot: usize, cls_addr: usize) -> bool {
    let Ok(mut cache) = code.method_cache.try_borrow_mut() else {
        return false;
    };
    let second = second_method_slot(code, slot);
    match cache.get(second) {
        Some(Some(e)) if e.class_addr == cls_addr => {
            cache.swap(slot, second);
            true
        }
        _ => false,
    }
}

/// Appends the pending call `make` builds to `calls`, written straight
/// into the vector's spare slot: `extend` of a one-element trusted-length
/// iterator reserves the room before `make` runs, so the call is not built
/// on the native stack and copied in afterwards (as `Vec::push` of a built
/// value is, with an out-of-line `memcpy` of the whole `PendingCall`).
#[inline(always)]
#[allow(clippy::inline_always)] // the point is building in place
fn push_call_in_place(calls: &mut Vec<PendingCall>, make: impl FnOnce() -> PendingCall) {
    calls.extend(std::iter::once_with(make));
}

/// `ZEND_INIT_NS_FCALL_BY_NAME` on the running frame `frame` (an
/// unqualified function called from namespaced code) when the run-time
/// cache resolves it, looked up as [`Vm::op_init_fcall`] looks it up: the
/// call site's own slot `site` (its global fallback, cached there), else
/// the namespaced name's. The pending call is not a direct one. Returns
/// `false`, having changed nothing, on a miss (the generic op resolves
/// the name and fills the cache). Frame-local, like [`init_fcall_in`], so
/// the tape starts such calls without leaving.
pub(crate) fn init_ns_fcall_in(frame: &mut Frame, name: u32, site: usize) -> bool {
    let cached = {
        let cache = frame.code().fcall_cache.borrow();
        match cache.get(site).and_then(Option::as_ref) {
            Some(entry) => entry.get(),
            None => cache
                .get(name as usize)
                .and_then(|c| c.as_ref().and_then(crate::opcode::CachedFunc::get)),
        }
    };
    let Some(func) = cached else {
        std::hint::cold_path();
        return false;
    };
    push_call_in_place(frame.calls_mut(), move || PendingCall::new(func));
    true
}

/// [`Vm::init_fcall_fast`] on the running frame `frame`: `ZEND_INIT_FCALL`
/// of a call site without a global fallback whose function is in the
/// run-time cache, the pending call built in place in `frame.calls`.
/// Returns `false`, having changed nothing, on a cache miss. Frame-local,
/// so the dispatch loop's hot block (`exec/hot.rs`) runs it as well.
#[inline(always)]
#[allow(clippy::inline_always)] // one cache probe and an in-place push per call site
pub(crate) fn init_fcall_in(frame: &mut Frame, name: u32) -> bool {
    let cached = frame
        .code()
        .fcall_cache
        .borrow()
        .get(name as usize)
        .and_then(|c| c.as_ref().and_then(crate::opcode::CachedFunc::get));
    let Some(func) = cached else {
        std::hint::cold_path();
        return false;
    };
    push_call_in_place(frame.calls_mut(), move || PendingCall {
        direct: true,
        ..PendingCall::new(func)
    });
    true
}

/// The value a by-value `ZEND_SEND_VAR` of compiled variable `cv` sends:
/// its value, dereferenced; `None` when it is undefined (the general
/// path warns).
#[inline]
fn send_cv_value(slots: &crate::vm::FrameSlots, cv: u32) -> Option<Value> {
    slots
        .cvs()
        .get(cv as usize)
        .and_then(crate::vm::CvSlot::get)
        .map(|val| match val.kind() {
            Kind::Reference(r) => r.get(),
            _ => val.clone(),
        })
}

/// [`Vm::send_fast`] on the running frame `frame`: a positional by-value
/// argument (a literal, a temporary or a defined compiled variable of a
/// frame without an attached symbol table) into the pending call's inline
/// buffer. Returns `false`, having changed nothing, otherwise.
/// Frame-local, so the dispatch loop's hot block (`exec/hot.rs`) runs it
/// as well.
#[inline(always)]
#[allow(clippy::inline_always)] // one SEND per argument of every call
pub(crate) fn send_in(frame: &mut Frame, src: &ArgSrc) -> bool {
    let symtab_attached = frame.symtab_attached();
    let (calls, slots, code) = frame.calls_slots_code_mut();
    let Some(call) = calls.last_mut() else {
        std::hint::cold_path();
        return false;
    };
    let idx = call.args.len();
    if call.has_named || call.magic_name().is_some() || sends_by_ref(&call.func, idx) {
        std::hint::cold_path();
        return false;
    }
    let cv = match src {
        ArgSrc::Val(Operand::Lit(i)) => {
            let Some(v) = code.literals.get(*i as usize) else {
                std::hint::cold_path();
                return false;
            };
            call.args.push(clone_value(v));
            return true;
        }
        ArgSrc::Val(Operand::Tmp(t)) | ArgSrc::CallResult(Operand::Tmp(t)) => {
            let Some(slot) = slots.tmps_mut().get_mut(*t as usize) else {
                std::hint::cold_path();
                return false;
            };
            let v = match std::mem::take(slot).try_into_ref() {
                Ok(r) => r.get(),
                Err(v) => v,
            };
            call.args.push(v);
            return true;
        }
        ArgSrc::Val(Operand::Cv(cv)) => *cv,
        ArgSrc::Place(pid) => {
            let plain =
                code.places
                    .get(*pid as usize)
                    .and_then(|p| match (&p.base, p.segs.is_empty()) {
                        (crate::opcode::PlaceBase::Cv(cv), true) => Some(*cv),
                        _ => None,
                    });
            match plain {
                Some(cv) => cv,
                // (A place without segments that is not a variable is no
                // shape `send_place_hit` reads.)
                None => return send_place_in(frame, *pid),
            }
        }
        ArgSrc::TempPlace(pid) => return send_place_in(frame, *pid),
        _ => {
            std::hint::cold_path();
            return false;
        }
    };
    if symtab_attached {
        std::hint::cold_path();
        return false;
    }
    let v = match slots
        .cvs()
        .get(cv as usize)
        .and_then(crate::vm::CvSlot::get)
        .map(|v| (v, v.kind()))
    {
        Some((_, Kind::Reference(r))) => r.get(),
        Some((v, _)) => clone_value(v),
        None => {
            std::hint::cold_path();
            return false;
        }
    };
    call.args.push(v);
    true
}

/// The by-value send of place `pid` of `frame` (a property, an array
/// element, a chain of them, an element of a temporary) as inline
/// argument `idx` of the newest pending call, which [`send_in`] found
/// takes it by value: the specialised fetch ops' hit
/// ([`Frame::send_place_hit`]) instead of the place walk. `false`, having
/// changed nothing, otherwise.
#[inline(never)]
fn send_place_in(frame: &mut Frame, pid: crate::opcode::PlaceId) -> bool {
    let Some(v) = frame.send_place_hit(pid) else {
        std::hint::cold_path();
        return false;
    };
    // `send_in` checked the call and its slot; reading the place changes
    // no pending call.
    let Some(call) = frame.calls_mut().last_mut() else {
        std::hint::cold_path();
        return false;
    };
    call.args.push(v);
    true
}

/// [`Func::arg_by_ref`] made inline for [`send_in`] (`ZEND_SEND_VAL`'s
/// `ARG_MUST_BE_SENT_BY_REF` test, once per argument of every call): the
/// out-of-line call cost ~26 instructions an argument. Same answer: the
/// parameter's by-reference flag, and past the declared parameters that
/// of a by-reference variadic.
#[inline(always)]
#[allow(clippy::inline_always)] // one test per SEND
fn sends_by_ref(func: &Func, n: usize) -> bool {
    let params: &[crate::opcode::ParamInfo] = match func {
        Func::User(u) => &u.params,
        Func::Builtin(b) => &b.params,
    };
    match params.get(n) {
        Some(p) => p.by_ref,
        None => params.last().is_some_and(|l| l.variadic && l.by_ref),
    }
}

/// Entries of a [`MethodCache`] (a power of two).
const METHOD_CACHE_SIZE: usize = 64;

/// Longest method name a [`MethodCache`] entry holds.
const METHOD_CACHE_NAME: usize = 31;

/// The run-time cache of `ZEND_INIT_METHOD_CALL` (`CACHED_POLYMORPHIC_PTR`
/// in `zend_vm_def.h`: the method `zend_std_get_method` found for the
/// object's class), shared by all call sites as a small direct-mapped
/// table keyed by (class of the object, calling scope, method name).
///
/// Classes are held weakly, for their identity only (a `Weak` keeps the
/// address from being reused), and the name as an inline copy, so that
/// the cache owns no PHP-visible string. The table is allocated with the
/// VM and never grows while code runs (`memory_get_usage()` deltas).
#[derive(Debug)]
pub(crate) struct MethodCache {
    entries: Vec<Option<MethodCacheEntry>>,
}

#[derive(Debug)]
struct MethodCacheEntry {
    class: std::rc::Weak<Class>,
    scope: Option<std::rc::Weak<Class>>,
    name_len: u8,
    name: [u8; METHOD_CACHE_NAME],
    method: Rc<Method>,
}

impl Default for MethodCache {
    fn default() -> Self {
        MethodCache {
            entries: (0..METHOD_CACHE_SIZE).map(|_| None).collect(),
        }
    }
}

impl MethodCache {
    #[inline]
    #[allow(clippy::cast_possible_truncation)] // a hash, truncated on purpose
    fn slot(cls: &Rc<Class>, name: &ZStr) -> usize {
        ((Rc::as_ptr(cls) as usize >> 4) ^ name.hash_value() as usize) & (METHOD_CACHE_SIZE - 1)
    }

    /// The method cached for `name` on an object of class `cls` called
    /// from `scope`.
    #[inline]
    pub(crate) fn get(
        &self,
        cls: &Rc<Class>,
        scope: Option<&Rc<Class>>,
        name: &ZStr,
    ) -> Option<Rc<Method>> {
        let e = self.entries.get(Self::slot(cls, name))?.as_ref()?;
        let same_scope = match (scope, &e.scope) {
            (None, None) => true,
            (Some(s), Some(w)) => std::ptr::eq(Rc::as_ptr(s), w.as_ptr()),
            _ => false,
        };
        let hit = std::ptr::eq(Rc::as_ptr(cls), e.class.as_ptr())
            && same_scope
            && e.name
                .get(..usize::from(e.name_len))
                .is_some_and(|n| n.eq_ignore_ascii_case(name.as_bytes()));
        hit.then(|| e.method.clone())
    }

    /// Remembers that `name` on an object of class `cls` called from
    /// `scope` is `method`. Longer names than an entry holds are not
    /// cached.
    pub(crate) fn insert(
        &mut self,
        cls: &Rc<Class>,
        scope: Option<&Rc<Class>>,
        name: &ZStr,
        method: &Rc<Method>,
    ) {
        let bytes = name.as_bytes();
        let Ok(name_len) = u8::try_from(bytes.len()) else {
            return;
        };
        if bytes.len() > METHOD_CACHE_NAME {
            return;
        }
        let mut copy = [0u8; METHOD_CACHE_NAME];
        copy[..bytes.len()].copy_from_slice(bytes);
        let slot = Self::slot(cls, name);
        if let Some(e) = self.entries.get_mut(slot) {
            *e = Some(MethodCacheEntry {
                class: Rc::downgrade(cls),
                scope: scope.map(Rc::downgrade),
                name_len,
                name: copy,
                method: method.clone(),
            });
        }
    }
}

/// The compiled-variable set-up of `i_init_func_execute_data`
/// (`Zend/zend_execute.c`) for a new user frame `f` whose `args` hold the
/// arguments as sent: fills the frame's CV slots in one pass, each passed
/// positional argument of a declared, non-variadic parameter moving
/// straight into its CV (where php-src's SEND ops put it, so
/// `RECV`/`RECV_INIT` only verify it, [`Vm::recv_bound`]) and every other
/// CV undefined (`zend_init_cvs`). A bound argument's `args` entry is left
/// `None` (`func_num_args()` still counts it, `func_get_args()` and
/// backtraces read the CV), as a `RECV` leaves it. Extra arguments and
/// those of a variadic parameter stay in `args`.
///
/// For a function without parameter types or when passed arguments satisfy
/// parameter types without coercion, the `RECV`/`RECV_INIT` ops of
/// the leading passed arguments are skipped ("Skip useless `ZEND_RECV` and
/// `ZEND_RECV_INIT` opcodes"): the returned first op is where executing
/// them would have led. A named-argument gap or type mismatch stops the
/// skipping (its op reports the missing argument, evaluates the default,
/// or executes the coercion/type check).
///
/// The frame's slots may be empty ([`Frame::reinit_for_call`]) or filled
/// with undefined values (a fresh [`Frame::new`]); parameter `i` is CV `i`
/// (the compiler's layout). A frame on a shared, mapped store (never a
/// function frame) is left alone.
/// `ZEND_CALL_TRAMPOLINE` of a `__call`/`__callStatic` trampoline call:
/// the call made the magic method's (`call->func = scope->__call`), its
/// two arguments the name called and the arguments as sent (references
/// kept: bug #50394), the extra named ones added under their names
/// (`ZEND_CALL_HAS_EXTRA_NAMED_PARAMS`).
fn zend_call_trampoline(call: &mut PendingCall) {
    let (named, name) = match call.extra.take() {
        Some(e) => {
            let e = *e;
            (e.named, e.magic_name)
        }
        None => (Vec::new(), None),
    };
    let mut arr = HashTable::new();
    for a in call.args.take_vec().into_iter().filter(Value::is_def) {
        let _ = arr.push(a);
    }
    for (k, v) in named {
        arr.insert(ArrayKey::Str(k), v);
    }
    call.has_named = false;
    call.args = crate::vm::CallArgs::from(vec![
        Value::Str(name.unwrap_or_else(ZStr::empty)),
        Value::Array(ZArray::from_table(arr)),
    ]);
}

fn init_cvs(uf: &UserFunction, f: &mut Frame) -> usize {
    let ncv = uf.code.cv_names.len();
    let ops = &uf.code.ops;
    let mut skipping = true;
    let mut first_op = 0;
    let (slots, args) = f.slots_args_mut();
    for (i, (arg, p)) in args.iter_mut().zip(&uf.params).enumerate() {
        if p.variadic || i == ncv {
            break;
        }
        match arg.take() {
            Some(v) => {
                let ok = match &p.ty {
                    None => true,
                    Some(ty) => ty.is_mixed() || accepts_without_coercion(ty.mask, &v),
                };
                if let Some(slot) = slots.cvs_mut().get_mut(i) {
                    slot.set(Some(v));
                }
                if skipping && ok {
                    match ops.get(first_op) {
                        Some(Op::Recv { n, .. }) if *n as usize == i => first_op += 1,
                        Some(Op::RecvInit { n, skip, .. }) if *n as usize == i => {
                            first_op = *skip as usize;
                        }
                        _ => skipping = false,
                    }
                } else {
                    skipping = false;
                }
            }
            None => {
                skipping = false;
            }
        }
    }
    first_op
}

/// Drops `v`, skipping the out-of-line `drop_in_place` call when it owns
/// no allocation (and so, for a sized element type, no elements).
#[inline]
pub(crate) fn forget_unallocated<T>(v: Vec<T>) {
    if v.capacity() == 0 && std::mem::size_of::<T>() != 0 {
        std::mem::forget(v);
    }
}

fn forwarded_called(cur: Option<Rc<Class>>, cls: &Rc<Class>, forward: bool) -> Rc<Class> {
    if forward {
        cur.filter(|c| c.is_subclass_of(cls))
            .unwrap_or_else(|| cls.clone())
    } else {
        cls.clone()
    }
}

/// What [`Vm::resolve_builtin_default`] made of a builtin parameter's
/// named default.
enum DefaultResolution {
    /// The call supplies no default.
    Absent,
    /// A value that cannot change ([`Builtin::cache_default`] keeps it when
    /// it is a scalar).
    Fixed(Value),
    /// Resolved again on every call (a script's constant, a class not
    /// found yet).
    Varying(Option<Value>),
}

/// Finds `::` in a callable string.
pub(crate) fn find_double_colon(s: &[u8]) -> Option<usize> {
    s.windows(2).position(|w| w == b"::")
}

/// Whether a user function's parameter of type `ty` takes `v` as it is
/// (`zend_check_type` without coercion): [`accepts_without_coercion`], or
/// an object of a class the type names (the class, a parent or an
/// interface, by name: nothing is loaded), for a union of class names
/// without `self`/`parent` and without intersections. The plain call paths
/// take only such arguments; a class-typed parameter (`Request $r`) sent
/// every call of its function the generic way.
#[inline]
pub(crate) fn param_accepts(ty: &crate::types::TypeDecl, v: &Value) -> bool {
    if ty.is_mixed() || accepts_without_coercion(ty.mask, v) {
        return true;
    }
    match v.kind() {
        Kind::Object(o) if ty.intersections.is_empty() => {
            let class = object::class_of(o);
            // The class of the last object this type took: one address to
            // compare.
            if !ty.classes.is_empty() && ty.alias_class_is(class) {
                return true;
            }
            // A closure for `callable`: nothing to resolve.
            if ty.mask & crate::types::mask::CALLABLE != 0
                && crate::typecheck::is_closure_class(class)
            {
                return true;
            }
            // The names lower-cased as the class table keys them
            // (`TypeDecl::classes` keeps them as written).
            let named = ty.class_refs().classes.iter().any(|c| match c {
                crate::types::ClassRef::Named(lc) => class.instance_of_name(lc.as_bytes()),
                crate::types::ClassRef::Scope | crate::types::ClassRef::Parent => false,
            });
            if named {
                ty.learn_class(class);
            }
            named
        }
        _ => false,
    }
}

/// Whether `verify_type` would accept `v` for a type with mask `m` as-is:
/// the side-effect-free subset of `type_accepts` (no callable/class checks).
#[inline(always)]
pub(crate) fn accepts_without_coercion(m: u32, v: &Value) -> bool {
    use crate::types::mask;
    use php_runtime::ty;
    const _: () = assert!(
        mask::NULL == 1 << (ty::NULL - 1)
            && mask::FALSE == 1 << (ty::FALSE - 1)
            && mask::TRUE == 1 << (ty::TRUE - 1)
            && mask::LONG == 1 << (ty::LONG - 1)
            && mask::DOUBLE == 1 << (ty::DOUBLE - 1)
            && mask::STRING == 1 << (ty::STRING - 1)
    );
    // `ZEND_TYPE_CONTAINS_CODE`: null, the booleans, int, float and string
    // have their type's bit, one shift and one `and` on the type byte.
    let t = v.ty();
    if (ty::NULL..=ty::STRING).contains(&t) {
        return m & (1 << (t - 1)) != 0;
    }
    match v.kind() {
        Kind::Undef => m & mask::NULL != 0,
        Kind::Null | Kind::Bool(_) | Kind::Int(_) | Kind::Float(_) | Kind::Str(_) => false,
        Kind::Array(_) => m & (mask::ARRAY | mask::ITERABLE) != 0,
        // A Closure is callable as it is (`zend_is_callable` of a closure
        // checks nothing and has no effect).
        Kind::Object(o) => {
            m & mask::OBJECT != 0
                || (m & mask::CALLABLE != 0
                    && crate::typecheck::is_closure_class(object::class_of(o)))
        }
        Kind::Resource(_) => m & mask::RESOURCE != 0,
        Kind::Reference(_) => false,
    }
}

/// The backtrace copy of a builtin's arguments (a plain loop: the iterator
/// chain this replaces is a dozen non-inlined calls per element in debug).
fn frame_args(values: &[Value], out: &mut Vec<Value>) {
    out.clear();
    for v in values {
        out.push(v.clone());
    }
}

/// The static method a `"Class::name"` string or a `['Class', 'name']`
/// array (`class`, `method`) names at the `ZEND_INIT_USER_CALL` whose
/// method cache slot is `slot` in the running frame `f`, as
/// [`Vm::remember_user_call`] stored it (or as an `[$object, "name"]`
/// array of an object of that class stored it for a static method, which
/// resolves alike): the function, its declaring scope and the class, its
/// called scope. `None` on a miss: another class name (an alias too),
/// method or calling scope, and a calling frame whose `$this` makes the
/// call late-bound (`zend_is_callable_check_class`: a `$this` of the
/// calling scope's class, which is the named class or a subclass of it,
/// is the call's object and called scope).
pub(crate) fn user_call_static_hit(
    f: &Frame,
    slot: usize,
    class: &[u8],
    method: &[u8],
) -> Option<(Func, Option<Rc<Class>>, Rc<Class>)> {
    let class = class.strip_prefix(b"\\").unwrap_or(class);
    let cache = f.code().method_cache.try_borrow().ok()?;
    let e = cache.get(slot)?.as_ref()?;
    let scope_addr = f.scope().map_or(0, |s| Rc::as_ptr(s) as usize);
    if !e.is_static || e.scope_addr != scope_addr || !e.name.as_bytes().eq_ignore_ascii_case(method)
    {
        return None;
    }
    let cls = e.class.upgrade()?;
    if Rc::as_ptr(&cls) as usize != e.class_addr || !cls.name.as_bytes().eq_ignore_ascii_case(class)
    {
        return None;
    }
    if let (Some(fs), Some(t)) = (f.scope_ref(), f.this_ref()) {
        if object::class_of(t).is_subclass_of(fs) && fs.is_subclass_of(&cls) {
            return None;
        }
    }
    let func = e.func.get()?;
    let scope = match &e.method_scope {
        Some(w) => Some(w.upgrade()?),
        None => None,
    };
    Some((func, scope, cls))
}

/// [`user_call_static_hit`] at the running `ZEND_INIT_USER_CALL` (its
/// method cache slot the op's index: the frame's `ip` is past it) as the
/// pending call [`Vm::user_call_cached`] returns.
fn user_call_static_call(f: &Frame, class: &[u8], method: &[u8]) -> Option<PendingCall> {
    let (func, scope, called) = user_call_static_hit(f, f.ip().checked_sub(1)?, class, method)?;
    Some(PendingCall {
        scope,
        called: Some(called),
        dynamic: true,
        ..PendingCall::new(func)
    })
}

/// `sodium_remove_param_values_from_backtrace()`: replaces the `args` of
/// every frame in the exception's `trace` with an empty array.
#[cold]
#[inline(never)]
fn scrub_trace_args(o: &Obj) {
    let class = object::class_of(o);
    let Some(slot) = class
        .props
        .iter()
        .find(|p| p.name.as_bytes() == b"trace")
        .map(|p| p.slot as usize)
    else {
        return;
    };
    let data = object::data(o);
    let mut slots = data.slots.borrow_mut();
    let Some(KindMut::Array(mut trace)) = slots
        .get_mut(slot)
        .and_then(Value::as_opt_mut)
        .map(Value::kind_mut)
    else {
        return;
    };
    let key = ArrayKey::from("args");
    for (_, frame) in trace.make_mut().iter_mut() {
        if let KindMut::Array(mut frame) = frame.kind_mut() {
            if frame.contains_key(&key) {
                frame.make_mut().insert("args", Value::Array(ZArray::new()));
            }
        }
    }
}

// ----------------------------------------------------------------------
// `call_user_func()` / `call_user_func_array()` written by name
// ----------------------------------------------------------------------

impl Vm {
    /// `ZEND_INIT_USER_CALL` (`Zend/zend_vm_def.h`): resolves the callable
    /// `callee` like the builtin's `Z_PARAM_FUNC` (`zend_is_callable`, in
    /// the calling frame's scope, with the callable deprecations) and
    /// starts a dynamic call of it (`ZEND_CALL_DYNAMIC`). A value that is
    /// not callable is the builtin's `TypeError` for argument 1, named
    /// after `call_user_func` or (`array`) `call_user_func_array`.
    ///
    /// The call site remembers a function named by a string and a method
    /// of an `[$object, "name"]` array (by the object's class and the
    /// calling scope), so a site called again with the same kind of
    /// callable skips the resolution.
    pub(crate) fn op_init_user_call(&mut self, callee: Operand, array: bool) -> VmResult<()> {
        let cb = self.read(callee)?;
        if let Some(call) = self.user_call_cached(&cb) {
            self.push_pending(call);
            return Ok(());
        }
        let mut call = self.user_call_resolve(&cb, array)?;
        call.dynamic = true;
        self.push_pending(call);
        Ok(())
    }

    /// [`Vm::op_init_user_call`] run by the tape (`exec/tape.rs`), the op
    /// at `at` in the current frame: the call it would push, returned
    /// instead, for the tape to prepare (or push). The frame's resume point
    /// is stored first (`SAVE_OPLINE()`: the "Use of "self" in callables"
    /// deprecation, an undefined variable's warning and the `TypeError`
    /// report this op's line, and an exception unwinds from it).
    pub(crate) fn user_call_pending(
        &mut self,
        callee: Operand,
        array: bool,
        at: usize,
    ) -> VmResult<PendingCall> {
        self.frame_mut().set_ip(at + 1);
        let cb = self.read(callee)?;
        if let Some(call) = self.user_call_cached(&cb) {
            return Ok(call);
        }
        let mut call = self.user_call_resolve(&cb, array)?;
        call.dynamic = true;
        Ok(call)
    }

    /// The call site's remembered resolution of `cb` ([`Vm::op_init_user_call`]),
    /// as the pending call `zend_is_callable` would make of it: a plain
    /// function named by a string (any case, one leading `\`), or the
    /// method an `[$object, "name"]` array named for the same class and
    /// calling scope. `None` on a miss.
    #[inline]
    fn user_call_cached(&self, cb: &Value) -> Option<PendingCall> {
        let f = self.frame();
        match cb.kind() {
            Kind::Str(s) => {
                let name = s.as_bytes();
                if let Some(p) = find_double_colon(name) {
                    return user_call_static_call(f, &name[..p], &name[p + 2..]);
                }
                let slot = f.code().literals.len() + f.ip();
                let cache = f.code().fcall_cache.borrow();
                let func = cache.get(slot)?.as_ref()?.get()?;
                let name = name.strip_prefix(b"\\").unwrap_or(name);
                if !func.name().as_bytes().eq_ignore_ascii_case(name) {
                    return None;
                }
                let mut call = PendingCall::new(func);
                call.dynamic = true;
                Some(call)
            }
            Kind::Array(a) if a.len() == 2 => {
                let (t0, t1) = (
                    a.get(&ArrayKey::Int(0)).map(Value::deref),
                    a.get(&ArrayKey::Int(1)).map(Value::deref),
                );
                let (Some(Kind::Object(o)), Some(Kind::Str(m))) =
                    (t0.as_ref().map(Value::kind), t1.as_ref().map(Value::kind))
                else {
                    return match (
                        a.get(&ArrayKey::Int(0)).map(Value::kind),
                        a.get(&ArrayKey::Int(1)).map(Value::kind),
                    ) {
                        (Some(Kind::Str(c)), Some(Kind::Str(m))) => {
                            user_call_static_call(f, c.as_bytes(), m.as_bytes())
                        }
                        _ => None,
                    };
                };
                let cls = object::class_of(o);
                let slot = f.ip().checked_sub(1)?;
                let cache = f.code().method_cache.borrow();
                let e = cache.get(slot)?.as_ref()?;
                let scope_addr = f.scope().map_or(0, |s| Rc::as_ptr(s) as usize);
                if e.class_addr != Rc::as_ptr(cls) as usize
                    || e.scope_addr != scope_addr
                    || !e.name.eq_ignore_ascii_case(m.as_bytes())
                {
                    return None;
                }
                let func = e.func.get()?;
                let scope = match &e.method_scope {
                    Some(w) => Some(w.upgrade()?),
                    None => None,
                };
                let mut call = PendingCall {
                    this: (!e.is_static).then(|| o.clone()),
                    scope,
                    called: Some(cls.clone()),
                    ..PendingCall::new(func)
                };
                call.dynamic = true;
                Some(call)
            }
            _ => None,
        }
    }

    /// [`Vm::op_init_user_call`] on a cache miss: `zend_is_callable`, its
    /// failure as the builtin's `TypeError`, and a resolution worth
    /// remembering stored in the call site's cache.
    #[inline(never)]
    fn user_call_resolve(&mut self, cb: &Value, array: bool) -> VmResult<PendingCall> {
        let fname = if array {
            "call_user_func_array"
        } else {
            "call_user_func"
        };
        let call = self.zend_user_call_resolve(cb, fname)?;
        self.remember_user_call(cb, &call);
        Ok(call)
    }

    /// `ZEND_INIT_USER_CALL`'s `zend_is_callable_ex`: the call `cb` names,
    /// or the `TypeError` of `fname` (the op's `op1`) for a value that is
    /// not a valid callback.
    pub(crate) fn zend_user_call_resolve(
        &mut self,
        cb: &Value,
        fname: &str,
    ) -> VmResult<PendingCall> {
        match self.zend_is_callable(cb, false) {
            Ok(Ok(call)) => Ok(call),
            Ok(Err(reason)) => {
                std::hint::cold_path();
                Err(self.make_throw(
                    "TypeError",
                    &format!(
                        "{fname}(): Argument #1 ($callback) must be a valid callback, {reason}"
                    ),
                ))
            }
            // An error handler threw on the "Use of "self" in callables"
            // deprecation: `zend_is_callable_check_class` fails, and the
            // opcode's `TypeError` gets the exception as its previous one.
            Err(Throw::Exception(prev)) if names_callable_keyword(cb) => {
                std::hint::cold_path();
                Err(cuf_keyword_error(self, fname, &prev))
            }
            Err(t) => Err(t),
        }
    }

    /// Stores the resolution `call` of `cb` in the running
    /// `ZEND_INIT_USER_CALL`'s cache slots when [`Vm::user_call_cached`]
    /// can rebuild it: a function found by its name (no class, no `$this`,
    /// no trampoline), or a method an `[$object, "name"]` array found
    /// directly (bound to that object, or static, its called class the
    /// object's).
    pub(crate) fn remember_user_call(&self, cb: &Value, call: &PendingCall) {
        if call.magic_name().is_some() || call.closure.is_some() || call.pfa().is_some() {
            return;
        }
        let f = self.frame();
        match cb.kind() {
            Kind::Str(s) => {
                let name = s.as_bytes();
                if let Some(p) = find_double_colon(name) {
                    self.remember_user_call_static(&name[..p], &name[p + 2..], call);
                    return;
                }
                let name = name.strip_prefix(b"\\").unwrap_or(name);
                if call.this.is_some()
                    || call.scope.is_some()
                    || call.called.is_some()
                    || !call.func.name().as_bytes().eq_ignore_ascii_case(name)
                {
                    return;
                }
                let code = &f.code();
                let slot = code.literals.len() + f.ip();
                let mut cache = code.fcall_cache.borrow_mut();
                if cache.len() <= slot {
                    let size = (code.literals.len() + code.ops.len()).max(slot + 1);
                    crate::rtcache::grow_slots(&mut cache, size, || None);
                }
                cache[slot] = Some(crate::opcode::CachedFunc::new(&call.func));
            }
            Kind::Array(a) if a.len() == 2 => {
                let (t0, t1) = (
                    a.get(&ArrayKey::Int(0)).map(Value::deref),
                    a.get(&ArrayKey::Int(1)).map(Value::deref),
                );
                let (Some(Kind::Object(o)), Some(Kind::Str(m))) =
                    (t0.as_ref().map(Value::kind), t1.as_ref().map(Value::kind))
                else {
                    if let (Some(Kind::Str(c)), Some(Kind::Str(m))) = (
                        a.get(&ArrayKey::Int(0)).map(Value::kind),
                        a.get(&ArrayKey::Int(1)).map(Value::kind),
                    ) {
                        self.remember_user_call_static(c.as_bytes(), m.as_bytes(), call);
                    }
                    return;
                };
                let cls = object::class_of(o);
                if find_double_colon(m.as_bytes()).is_some()
                    || cls.hooks.as_ref().and_then(|h| h.get_method).is_some()
                    || !call
                        .func
                        .name()
                        .as_bytes()
                        .eq_ignore_ascii_case(m.as_bytes())
                    || !call.called.as_ref().is_some_and(|c| Rc::ptr_eq(c, cls))
                    || call.this.as_ref().is_some_and(|t| !Obj::ptr_eq(t, o))
                {
                    return;
                }
                // Only a method of the class itself: one an object's
                // `get_method` adds (a PDO driver's) depends on the object.
                let declared = cls
                    .methods
                    .get(&m.to_ascii_lowercase())
                    .is_some_and(|d| same_func(&d.func, &call.func));
                let Some(slot) = f.ip().checked_sub(1).filter(|_| declared) else {
                    return;
                };
                let entry = MethodCallCacheEntry {
                    class_addr: Rc::as_ptr(cls) as usize,
                    scope_addr: f.scope().map_or(0, |s| Rc::as_ptr(s) as usize),
                    class: Rc::downgrade(cls),
                    method_scope: call.scope.as_ref().map(Rc::downgrade),
                    func: crate::opcode::CachedFunc::new(&call.func),
                    is_static: call.this.is_none(),
                    name_lit: None,
                    name: m.clone(),
                    magic: false,
                    accessor: std::cell::Cell::new(0),
                };
                let Ok(mut cache) = f.code().method_cache.try_borrow_mut() else {
                    return;
                };
                if cache.len() <= slot {
                    let size = f.code().ops.len().max(slot + 1);
                    crate::rtcache::grow_slots(&mut cache, size, || None);
                }
                cache[slot] = Some(entry);
            }
            _ => {}
        }
    }

    /// [`Vm::remember_user_call`] of a static method named by a
    /// `"Class::name"` string or a `['Class', 'name']` array (`class` and
    /// `method` its two parts): remembered in the op's slot of the method
    /// cache, as a static method of the class itself (its name, not an
    /// alias, and a method it declares), when the call has no `$this` and
    /// the class is its called scope. [`user_call_static_hit`] judges a
    /// later call again for the late static binding the calling frame's
    /// `$this` may bring in.
    fn remember_user_call_static(&self, class: &[u8], method: &[u8], call: &PendingCall) {
        let class = class.strip_prefix(b"\\").unwrap_or(class);
        let Some(cls) = call.called.as_ref() else {
            return;
        };
        if call.this.is_some()
            || find_double_colon(method).is_some()
            || !cls.name.as_bytes().eq_ignore_ascii_case(class)
            || !call.func.name().as_bytes().eq_ignore_ascii_case(method)
        {
            return;
        }
        let method = ZStr::from(method);
        let declared = cls
            .methods
            .get(&method.to_ascii_lowercase())
            .is_some_and(|d| d.flags & flags::STATIC != 0 && same_func(&d.func, &call.func));
        let f = self.frame();
        let Some(slot) = f.ip().checked_sub(1).filter(|_| declared) else {
            return;
        };
        let entry = MethodCallCacheEntry {
            class_addr: Rc::as_ptr(cls) as usize,
            scope_addr: f.scope().map_or(0, |s| Rc::as_ptr(s) as usize),
            class: Rc::downgrade(cls),
            method_scope: call.scope.as_ref().map(Rc::downgrade),
            func: crate::opcode::CachedFunc::new(&call.func),
            is_static: true,
            name_lit: None,
            name: method,
            magic: false,
            accessor: std::cell::Cell::new(0),
        };
        let Ok(mut cache) = f.code().method_cache.try_borrow_mut() else {
            return;
        };
        if cache.len() <= slot {
            let size = f.code().ops.len().max(slot + 1);
            crate::rtcache::grow_slots(&mut cache, size, || None);
        }
        cache[slot] = Some(entry);
    }

    /// `ZEND_SEND_USER`: argument `n` (1-based) of the pending
    /// `call_user_func()` call, by value (`GET_OP1_ZVAL_PTR_DEREF`). A
    /// parameter that must be passed by reference gets a reference to a
    /// copy, after the "must be passed by reference, value given" warning
    /// (`zend_param_must_be_ref`); one that prefers a reference gets the
    /// value.
    pub(crate) fn op_send_user(&mut self, src: Operand, n: u32) -> VmResult<()> {
        let v = self.read(src)?;
        let i = (n as usize).saturating_sub(1);
        let (by_ref, must) = {
            let call = self.frame().calls().last().expect("pending call");
            let by_ref = !call.is_magic_trampoline() && call.func.arg_by_ref(i);
            (by_ref, by_ref && !prefers_ref(&call.func, i))
        };
        if !by_ref {
            return self.op_send_val(v);
        }
        let v = if must {
            self.param_must_be_ref(i)?;
            Value::Reference(PhpRef::new(v))
        } else {
            v
        };
        self.push_arg(Some(i), None, v)
    }

    /// `ZEND_SEND_ARRAY`: the elements of the array `src` as the arguments
    /// of the pending `call_user_func_array()` call: string keys are
    /// named arguments (`zend_handle_named_arg`), a reference in the array
    /// is passed as it is to a by-reference parameter and dereferenced for
    /// a by-value one (kept for a `__call` trampoline), and a value for a
    /// parameter that must be passed by reference is passed in a new
    /// reference after the "must be passed by reference, value given"
    /// warning. With `len` not [`Operand::Unused`], the elements are
    /// those `array_slice($args, skip, len)` would give, all positional.
    pub(crate) fn op_send_array(&mut self, src: Operand, len: Operand, skip: u32) -> VmResult<()> {
        let ht = match self.read(src)?.into_owned() {
            Owned::Array(ht) => ht,
            other => {
                // `FREE_OP2`: a temporary length is released unread.
                if let Operand::Tmp(t) = len {
                    drop(std::mem::take(
                        &mut self.frame_mut().slots.tmps_mut()[t as usize],
                    ));
                }
                return Err(self.make_throw(
                    "TypeError",
                    &format!(
                        "call_user_func_array(): Argument #2 ($args) must be of type array, {} given",
                        given_type(&Value::from(other))
                    ),
                ));
            }
        };
        if len != Operand::Unused {
            return self.send_array_slice(&ht, len, skip);
        }
        let mut have_named = false;
        for (k, arg) in &ht {
            let (pos, name) = match k.kind() {
                KeyRef::Str(name) => {
                    have_named = true;
                    (self.arg_position(name)?, Some(name.clone()))
                }
                KeyRef::Int(_) => {
                    if have_named {
                        std::hint::cold_path();
                        return Err(self.make_throw(
                            "Error",
                            "Cannot use positional argument after named argument",
                        ));
                    }
                    let call = self.frame().calls().last().expect("pending call");
                    (Some(call.arg_count()), None)
                }
            };
            let i = pos.unwrap_or_else(|| {
                let call = self.frame().calls().last().expect("pending call");
                call.func.params().len().saturating_sub(1)
            });
            let (v, by_ref) = self.send_array_value(arg, i)?;
            if name.is_none() && !by_ref {
                self.op_send_val(v)?;
            } else {
                self.push_arg(pos, name, v)?;
            }
        }
        Ok(())
    }

    /// The `array_slice($args, skip, len)` form of [`Vm::op_send_array`]
    /// (`zend_compile_func_cufa` with a literal offset): `len` an int, or
    /// `null` for the rest; anything else is converted as `array_slice()`'s
    /// `?int $length` would be, its `TypeError` named after it.
    fn send_array_slice(&mut self, ht: &ZArray, len: Operand, skip: u32) -> VmResult<()> {
        let lv = self.read(len)?;
        let count = ht.len();
        let skip = skip as usize;
        let mut len = match lv.into_owned() {
            Owned::Int(l) => l,
            Owned::Undef | Owned::Null => {
                i64::try_from(count.wrapping_sub(skip)).unwrap_or(i64::MAX)
            }
            other => {
                let other = Value::from(other);
                let parsed = if self.frame().code().strict_types {
                    None
                } else {
                    self.parse_arg_long_weak(&other)?
                };
                if let Some(l) = parsed {
                    l
                } else {
                    std::hint::cold_path();
                    return Err(self.make_throw(
                        "TypeError",
                        &format!(
                            "array_slice(): Argument #3 ($length) must be of type ?int, {} given",
                            given_type(&other)
                        ),
                    ));
                }
            }
        };
        if skip >= count {
            return Ok(());
        }
        let rest = i64::try_from(count - skip).unwrap_or(i64::MAX);
        if len < 0 {
            len += rest;
        }
        if len <= 0 {
            return Ok(());
        }
        let len = usize::try_from(len.min(rest)).unwrap_or(usize::MAX);
        for (i, (_, arg)) in ht.iter().skip(skip).take(len).enumerate() {
            let (v, by_ref) = self.send_array_value(arg, i)?;
            if by_ref {
                self.push_arg(Some(i), None, v)?;
            } else {
                self.op_send_val(v)?;
            }
        }
        Ok(())
    }

    /// The value `ZEND_SEND_ARRAY` passes for array element `arg` as
    /// argument `i` (0-based; the variadic parameter past the declared
    /// ones) of the pending call, and whether the parameter is
    /// by-reference (`ARG_SHOULD_BE_SENT_BY_REF`; never for a `__call`
    /// trampoline).
    fn send_array_value(&mut self, arg: &Value, i: usize) -> VmResult<(Value, bool)> {
        let (trampoline, by_ref, prefer) = {
            let call = self.frame().calls().last().expect("pending call");
            (
                call.is_magic_trampoline(),
                call.func.arg_by_ref(i),
                prefers_ref(&call.func, i),
            )
        };
        if trampoline {
            // "don't separate references for __call"
            return Ok((arg.clone(), false));
        }
        if !by_ref {
            return Ok((arg.deref(), false));
        }
        if arg.is_reference() || prefer {
            return Ok((arg.clone(), true));
        }
        // By-value send is not allowed: a warning, but the call is made.
        self.param_must_be_ref(i)?;
        Ok((Value::Reference(PhpRef::new(arg.clone())), true))
    }

    /// `zend_param_must_be_ref` for argument `i` (0-based) of the pending
    /// call: "`f()`: Argument #1 ($x) must be passed by reference, value
    /// given".
    #[cold]
    fn param_must_be_ref(&mut self, i: usize) -> VmResult<()> {
        let msg = {
            let call = self.frame().calls().last().expect("pending call");
            self.must_be_ref_message(call, i)
        };
        self.warning(&msg)
    }

    /// The text of `zend_param_must_be_ref` for argument `i` (0-based) of
    /// `call`: the function as `get_function_or_method_name` names it
    /// (`Closure::__invoke` for a closure called through `__invoke`), and
    /// the parameter's name unless it is the variadic one.
    fn must_be_ref_message(&self, call: &PendingCall, i: usize) -> String {
        let params = call.func.params();
        let pname = match params.get(i) {
            Some(p) if !p.variadic => format!(" (${})", p.name),
            _ => String::new(),
        };
        let fname = if call
            .magic_name()
            .is_some_and(|m| m.eq_ignore_ascii_case(b"__invoke"))
            && call.func.is_closure()
        {
            "Closure::__invoke".to_string()
        } else {
            self.func_display(&call.func, call.scope.as_ref())
        };
        format!(
            "{fname}(): Argument #{}{pname} must be passed by reference, value given",
            i + 1
        )
    }
}

/// Whether the callable's class part (of `"C::m"` or `["C", "m"]`) is `self`, `parent` or `static`.
fn names_callable_keyword(cb: &Value) -> bool {
    let class = match cb.deref().into_owned() {
        Owned::Str(s) => {
            let b = s.as_bytes();
            match b.windows(2).rposition(|w| w == b"::") {
                Some(p) => b[..p].to_ascii_lowercase(),
                None => return false,
            }
        }
        Owned::Array(a) => match a
            .get(&ArrayKey::Int(0))
            .map(Value::deref)
            .map(Value::into_owned)
        {
            Some(Owned::Str(c)) => c.as_bytes().to_ascii_lowercase(),
            _ => return false,
        },
        _ => return false,
    };
    matches!(class.as_slice(), b"self" | b"parent" | b"static")
}

/// The `TypeError` of `ZEND_INIT_USER_CALL` when the "Use of \"self\" in
/// callables" deprecation threw `prev`.
#[cold]
fn cuf_keyword_error(vm: &mut Vm, fname: &str, prev: &Obj) -> Throw {
    let e = vm.make_throw(
        "TypeError",
        &format!(
            "{fname}(): Argument #1 ($callback) must be a valid callback, \
             cannot use \"self\"/\"parent\"/\"static\" in callables"
        ),
    );
    if let Throw::Exception(o) = &e {
        crate::exceptions::chain_previous(o, prev);
    }
    e
}

/// Whether `a` and `b` are the same function.
fn same_func(a: &Func, b: &Func) -> bool {
    match (a, b) {
        (Func::User(x), Func::User(y)) => Rc::ptr_eq(x, y),
        (Func::Builtin(x), Func::Builtin(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

/// Whether argument `i` (0-based) of `func` is sent by reference only when
/// it can be (`ZEND_SEND_PREFER_REF`, `ARG_MAY_BE_SENT_BY_REF`).
/// The minimum argument count a builtin's zpp asks for, where it is more
/// than its stub's required parameters: the callback variants of
/// `array_diff()` and `array_intersect()` take `array $array, ...$rest` in
/// their stubs and parse with `"+f"` (an array and a callback) or `"+ff"`
/// (an array and two callbacks), so `array_udiff()` "expects at least 2
/// arguments" (ref: ext/standard/array.c `php_array_diff`,
/// `php_array_intersect`, `php_array_diff_key`, `php_array_intersect_key`).
fn zpp_min_args(name: &[u8]) -> Option<usize> {
    match name {
        b"array_udiff"
        | b"array_udiff_assoc"
        | b"array_uintersect"
        | b"array_uintersect_assoc"
        | b"array_diff_ukey"
        | b"array_diff_uassoc"
        | b"array_intersect_ukey"
        | b"array_intersect_uassoc" => Some(2),
        b"array_udiff_uassoc" | b"array_uintersect_uassoc" => Some(3),
        _ => None,
    }
}

/// The exact argument count of a builtin whose zpp depends on how many
/// arguments it got, for a count its stub's range refuses: `strtr()`
/// parses `(2, 2)` for up to two arguments and `(3, 3)` for more, so it
/// "expects exactly 2 arguments, 1 given" and "exactly 3 arguments, 4
/// given" (ref: ext/standard/string.c `PHP_FUNCTION(strtr)`).
fn zpp_exact_count(name: &[u8], given: usize) -> Option<usize> {
    match name {
        b"strtr" => Some(if given <= 2 { 2 } else { 3 }),
        _ => None,
    }
}

/// The type a builtin's argument `TypeError` names. That is the type the
/// function parses with, which for an `array|object` parameter is not the
/// stub's: `Z_PARAM_ARRAY_OR_OBJECT` and the `A`/`H` specifiers report
/// `Z_EXPECTED_ARRAY` ("array", or "?array" when null is accepted), as
/// `key()`, `current()`, `end()`, `array_walk()`, `http_build_query()`,
/// `deflate_init()` and `ArrayObject::__construct()` do
/// (ref: `Zend/zend_API.h` `Z_PARAM_ARRAY_OR_OBJECT_EX`, `Zend/zend_API.c`
/// `zend_parse_arg_impl`).
fn builtin_param_type_name(ty: &crate::types::TypeDecl) -> String {
    use crate::types::mask;
    if !ty.has_classes() && ty.mask & !mask::NULL == mask::ARRAY | mask::OBJECT {
        return if ty.allows_null() { "?array" } else { "array" }.to_owned();
    }
    ty.to_php_string()
}

fn prefers_ref(func: &Func, i: usize) -> bool {
    let params = func.params();
    params
        .get(i)
        .or_else(|| params.last().filter(|p| p.variadic))
        .is_some_and(|p| p.promote & crate::opcode::PREFER_REF != 0)
}

#[cfg(test)]
mod buffer_tests {
    use super::*;
    use crate::VmOptions;

    /// A literal default is the stub's value; `UNKNOWN` (`gen_stub`'s "the
    /// function works it out") is no default, also when a script defined
    /// a constant of that name (php-src never looks it up).
    #[test]
    fn builtin_defaults_literal_and_unknown() {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        assert_eq!(
            vm.run_script(b"<?php define('UNKNOWN', 7);", "unknown.php"),
            0
        );
        let builtin = |vm: &Vm, name: &str| match vm.functions.get(&ZStr::from(name)) {
            Some(Func::Builtin(b)) => b.clone(),
            _ => panic!("{name} is a core builtin"),
        };
        let mt_rand = builtin(&vm, "mt_rand");
        assert!(vm.builtin_default(&mt_rand, 0).is_none());
        assert!(vm.builtin_default(&mt_rand, 1).is_none());
        let round = builtin(&vm, "round");
        assert!(matches!(
            vm.builtin_default(&round, 1).map(Value::into_owned),
            Some(Owned::Int(0))
        ));
        assert!(vm.builtin_default(&round, 0).is_none(), "required");
        assert!(vm.builtin_default(&round, 9).is_none(), "no such parameter");
    }

    /// A default named by an engine constant (`ob_start()`'s
    /// `$flags = PHP_OUTPUT_HANDLER_STDFLAGS`, `str_pad()`'s
    /// `$pad_type = STR_PAD_RIGHT`, `log()`'s `$base = M_E`: 112, 1 and
    /// 2.718281828459045 under php8.5; the stub parser reads none of them
    /// as a literal)
    /// is resolved once and kept with the function, as is `UNKNOWN`'s "no
    /// default"; a parameter past the declared ones keeps nothing.
    #[test]
    fn builtin_named_defaults_are_resolved_once() {
        use crate::func::NamedDefault;
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        let builtin = |vm: &Vm, name: &str| match vm.functions.get(&ZStr::from(name)) {
            Some(Func::Builtin(b)) => b.clone(),
            _ => panic!("{name} is a core builtin"),
        };
        let ob_start = builtin(&vm, "ob_start");
        assert!(matches!(
            ob_start.cached_default(2),
            NamedDefault::Unresolved
        ));
        for _ in 0..2 {
            assert!(matches!(
                vm.builtin_default(&ob_start, 2).map(Value::into_owned),
                Some(Owned::Int(112))
            ));
            assert!(matches!(
                ob_start.cached_default(2),
                NamedDefault::Value(v) if v.as_int() == Some(112)
            ));
        }
        let str_pad = builtin(&vm, "str_pad");
        assert!(matches!(
            vm.builtin_default(&str_pad, 3).map(Value::into_owned),
            Some(Owned::Int(1))
        ));
        assert!(matches!(
            str_pad.cached_default(3),
            NamedDefault::Value(v) if v.as_int() == Some(1)
        ));
        let log = builtin(&vm, "log");
        assert!(matches!(
            vm.builtin_default(&log, 1).map(Value::into_owned),
            Some(Owned::Float(e)) if e.to_bits() == std::f64::consts::E.to_bits()
        ));
        assert!(matches!(
            vm.builtin_default(&log, 1).map(Value::into_owned),
            Some(Owned::Float(e)) if e.to_bits() == std::f64::consts::E.to_bits()
        ));
        let mt_rand = builtin(&vm, "mt_rand");
        for _ in 0..2 {
            assert!(vm.builtin_default(&mt_rand, 1).is_none());
            assert!(matches!(mt_rand.cached_default(1), NamedDefault::Absent));
        }
        assert!(vm.builtin_default(&mt_rand, 7).is_none());
        assert!(
            matches!(mt_rand.cached_default(7), NamedDefault::Unresolved),
            "no such parameter"
        );
    }

    fn capacities(vm: &Vm) -> Vec<usize> {
        let mut capacities: Vec<_> = vm.call_bufs.args.iter().map(Vec::capacity).collect();
        capacities.sort_unstable();
        capacities
    }

    /// After `pop_frames_to` released the only frame, which held one of
    /// the pool's buffers (`before` are the pool's capacities then): the
    /// pooled frame keeps that buffer, emptied, and the pool has the rest.
    fn assert_kept_buffer(vm: &Vm, before: &[usize]) {
        let kept = &vm.frames.pooled_at(0).args();
        assert!(kept.is_empty());
        assert_eq!(kept.capacity(), 8);
        assert_eq!(capacities(vm), before[1..]);
    }

    #[test]
    fn builtin_backtrace_buffers_survive_coercion_named_args_and_callbacks() {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        let before = capacities(&vm);
        let status = vm.run_script(
            br#"<?php
strlen("abc");
strlen(123);
strlen(string: "abc");
set_error_handler(function() { debug_backtrace(); });
trigger_error("callback");
restore_error_handler();
"#,
            "buffers.php",
        );
        assert_eq!(status, 0);
        assert_eq!(capacities(&vm), before);
        assert!(vm.call_bufs.args.iter().all(Vec::is_empty));
    }

    #[test]
    fn builtin_error_cleanup_recycles_backtrace_buffers_and_drops_values() {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        let before = capacities(&vm);
        let held = ZStr::from("backtrace argument");
        let mut frame = Frame::with_vars(
            vm.empty_code.clone(),
            FrameKind::Builtin,
            vm.empty_vars.clone(),
            None,
        );
        *frame.args_mut() = vm.call_bufs.args.pop().expect("prewarmed buffer");
        frame.args_mut().push(Value::Str(held.clone()));
        vm.frames.push(frame);
        let depth = vm.frames.len();
        vm.pop_frames_to(depth);
        assert_eq!(held.refcount(), 1);
        assert!(vm.frames.is_empty());
        // The pooled frame keeps the buffer, emptied, for the next call
        // readied in it; the pool is the one buffer short.
        assert_kept_buffer(&vm, &before);
    }

    #[test]
    fn smaller_callback_buffers_do_not_displace_prewarmed_capacity() {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        let before = capacities(&vm);
        let mut borrowed = vm.call_bufs.args.pop().expect("prewarmed buffer");
        let held = ZStr::from("temporary argument");
        borrowed.push(Value::Str(held.clone()));
        vm.put_arg_vec(vec![Value::Str(held.clone())]);
        vm.put_arg_vec(borrowed);
        assert_eq!(capacities(&vm), before);
        assert_eq!(held.refcount(), 1);
        assert!(vm.call_bufs.args.iter().all(Vec::is_empty));
    }

    #[test]
    fn popping_a_builtin_frame_releases_frame_values_before_arguments() {
        let mut vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        let before = capacities(&vm);
        let arg = ZStr::from("argument");
        let tmp = ZStr::from("temporary");
        let mut frame = Frame::with_vars(
            vm.empty_code.clone(),
            FrameKind::Builtin,
            vm.empty_vars.clone(),
            None,
        );
        *frame.args_mut() = vm.call_bufs.args.pop().expect("prewarmed buffer");
        frame.args_mut().push(Value::Str(arg.clone()));
        frame
            .slots
            .edit_tmps_storage(|t| t.push(Value::Str(tmp.clone())));
        vm.frames.push(frame);
        let depth = vm.frames.len();
        vm.pop_frames_to(depth);
        assert!(vm.frames.is_empty());
        assert_kept_buffer(&vm, &before);
        assert_eq!(arg.refcount(), 1);
        assert_eq!(tmp.refcount(), 1);
    }

    /// `send_in`'s inline by-reference test answers as
    /// [`Func::arg_by_ref`] for every registered function and position,
    /// past the declared parameters too (variadics).
    #[test]
    fn sends_by_ref_matches_arg_by_ref() {
        let vm = Vm::new(&VmOptions::default(), Box::new(std::io::sink()));
        let mut by_ref = 0;
        for f in vm.functions.values() {
            for n in 0..f.params().len() + 2 {
                assert_eq!(sends_by_ref(f, n), f.arg_by_ref(n), "{} #{n}", f.name());
                by_ref += usize::from(sends_by_ref(f, n));
            }
        }
        assert!(by_ref > 0);
        let Some(f) = vm.functions.get(&ZStr::from("str_replace")) else {
            panic!("str_replace is a core builtin");
        };
        assert!(!sends_by_ref(f, 2));
        assert!(sends_by_ref(f, 3));
    }

    #[test]
    fn forget_unallocated_drops_allocated_vectors() {
        let held = ZStr::from("held");
        forget_unallocated(vec![Value::Str(held.clone())]);
        assert_eq!(held.refcount(), 1);
        forget_unallocated(Vec::<Value>::new());
        forget_unallocated(vec![(); 3]);
    }

    #[test]
    fn backtrace_refresh_preserves_capacity_and_releases_old_values() {
        let held = ZStr::from("old argument");
        let mut args = Vec::with_capacity(8);
        args.push(Value::Str(held.clone()));
        let capacity = args.capacity();
        frame_args(&[Value::Int(123)], &mut args);
        assert_eq!(args.capacity(), capacity);
        assert_eq!(held.refcount(), 1);
        assert!(matches!(args.as_slice(), [v] if v.as_int() == Some(123)));
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod fast_builtin_tests {
    use super::fast_builtin_eval;
    use php_runtime::Value;

    fn float(name: &str, v: Value) -> f64 {
        match fast_builtin_eval(name.as_bytes(), &v) {
            Some(r) if r.as_float().is_some() => r.as_float().unwrap_or_default(),
            other => panic!("{name}: {other:?}"),
        }
    }

    /// Expectations from `/usr/bin/php8.5 -n` (`var_dump` of each call).
    #[test]
    fn float_math_matches_the_handlers() {
        assert_eq!(float("sqrt", Value::Int(2)), 1.414_213_562_373_095_1);
        assert!(float("sqrt", Value::Int(-1)).is_nan());
        let z = float("sqrt", Value::Float(-0.0));
        assert!(z == 0.0 && z.is_sign_negative());
        assert_eq!(float("sin", Value::Int(1)), 0.841_470_984_807_896_5);
        assert_eq!(float("cos", Value::Int(3)), -0.989_992_496_600_445_4);
        assert_eq!(float("tan", Value::Float(0.5)), 0.546_302_489_843_790_5);
        assert_eq!(float("exp", Value::Int(1)), std::f64::consts::E);
        assert_eq!(float("atan", Value::Int(1)), std::f64::consts::FRAC_PI_4);
        assert_eq!(float("floor", Value::Float(-2.5)), -3.0);
        assert_eq!(float("ceil", Value::Float(-2.5)), -2.0);
        assert_eq!(float("floor", Value::Int(7)), 7.0);
        let c = float("ceil", Value::Float(-0.5));
        assert!(c == 0.0 && c.is_sign_negative());
        assert_eq!(
            float("asinh", Value::Float(0.044_318_560_479_840_056)),
            0.044_304_065_350_020_95
        );
        assert_eq!(
            float("deg2rad", Value::Int(90)),
            std::f64::consts::FRAC_PI_2
        );
        assert_eq!(float("rad2deg", Value::Int(1)), 57.295_779_513_082_32);
        assert_eq!(float("expm1", Value::Float(1e-10)), 1.000_000_000_05e-10);
        assert_eq!(
            float("log1p", Value::Float(1e-10)),
            9.999_999_999_500_001e-11
        );
        assert_eq!(float("log10", Value::Int(1000)), 3.0);
        assert_eq!(float("tanh", Value::Float(0.5)), 0.462_117_157_260_009_74);
        assert_eq!(float("acos", Value::Float(0.5)), 1.047_197_551_196_597_9);
        // php-src master's `round()` (no pre-rounding; `/usr/bin/php8.5`).
        assert_eq!(float("round", Value::Float(0.499_999_999_999_999_94)), 0.0);
        let r = float("round", Value::Float(-0.4));
        assert!(r == 0.0 && r.is_sign_negative());
        assert_eq!(
            float("round", Value::Int(i64::MAX)),
            9.223_372_036_854_776e18
        );
        assert!(matches!(
            fast_builtin_eval(b"is_finite", &Value::Float(f64::INFINITY)).and_then(|v| v.as_bool()),
            Some(false)
        ));
        assert!(matches!(
            fast_builtin_eval(b"is_infinite", &Value::Float(f64::NEG_INFINITY))
                .and_then(|v| v.as_bool()),
            Some(true)
        ));
    }

    /// Anything needing coercion or a type error takes the full call.
    #[test]
    fn non_numbers_decline() {
        for name in ["sqrt", "sin", "floor", "ceil", "round", "log", "is_nan"] {
            assert!(fast_builtin_eval(name.as_bytes(), &Value::Bool(true)).is_none());
            assert!(fast_builtin_eval(name.as_bytes(), &Value::Null).is_none());
            assert!(fast_builtin_eval(name.as_bytes(), &Value::Str("4".into())).is_none());
        }
    }
}

/// Call-site caches of `INIT_METHOD_CALL`, `INIT_STATIC_METHOD_CALL` with
/// `self`/`parent`/`static`, and closure calls: scripts whose sites run
/// several times (fill, then hit). Expected output from `/usr/bin/php8.5 -n`.
#[cfg(test)]
#[allow(clippy::needless_raw_string_hashes)]
mod method_site_cache_tests {
    use crate::{Vm, VmOptions};
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Sink(Rc<RefCell<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn run(src: &str) -> String {
        let sink = Sink::default();
        let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
        vm.run_script(src.as_bytes(), "t.php");
        drop(vm);
        let out = sink.0.borrow().clone();
        String::from_utf8_lossy(&out).into_owned()
    }

    /// Each `self::`/`parent::`/`static::` site runs several times, so later
    /// runs take the monomorphic slot: late static binding (the forwarded
    /// called scope), private access, `parent::` with `$this`, a trait
    /// method run for two using classes and a closure rebound to several
    /// scopes (the slot's class and scope keys), and the error of an instance
    /// method without `$this`.
    #[test]
    fn relative_static_calls_keep_late_static_binding_and_scope() {
        let src = r###"<?php
class A {
    public static function who() { return static::class; }
    private static function priv() { return "A::priv"; }
    public static function viaSelf() { return self::who() . "/" . self::priv(); }
    public static function viaStatic() { return static::who(); }
    public function inst() { return "inst:" . static::class . ":" . get_class($this); }
    public static function callInst() { return self::inst(); }
}
class B extends A {
    public static function who() { return "B!" . static::class; }
    public static function viaParent() { return parent::who(); }
    public function pinst() { return parent::inst(); }
}
class C extends B {}
trait T {
    public static function t() { return static::class; }
    public static function call() { return self::t() . "," . static::t(); }
}
class U1 { use T; }
class U2 { use T; }
for ($i = 0; $i < 3; $i++) {
    echo A::viaSelf(), " ", B::viaSelf(), " ", C::viaSelf(), "\n";
    echo A::viaStatic(), " ", B::viaStatic(), " ", C::viaStatic(), "\n";
    echo B::viaParent(), " ", C::viaParent(), "\n";
    echo (new B)->pinst(), " ", (new C)->pinst(), "\n";
    echo U1::call(), " ", U2::call(), "\n";
}
$f = function () { return self::who(); };
foreach ([A::class, B::class, C::class, A::class] as $cls) {
    echo Closure::bind($f, null, $cls)(), "\n";
}
for ($i = 0; $i < 3; $i++) {
    try {
        echo A::callInst(), "\n";
    } catch (Error $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
"###;
        let expected = r###"A/A::priv B/A::priv C/A::priv
A B!B B!C
B C
inst:B:B inst:C:C
U1,U1 U2,U2
A/A::priv B/A::priv C/A::priv
A B!B B!C
B C
inst:B:B inst:C:C
U1,U1 U2,U2
A/A::priv B/A::priv C/A::priv
A B!B B!C
B C
inst:B:B inst:C:C
U1,U1 U2,U2
A
B!B
B!C
A
Error: Non-static method A::inst() cannot be called statically
Error: Non-static method A::inst() cannot be called statically
Error: Non-static method A::inst() cannot be called statically
"###;
        assert_eq!(run(src), expected);
    }

    /// A cached `self::inst()` site whose `$this` changes class, then is
    /// missing or unrelated (the generic path raises the error); `$tmp->m()`
    /// and `$tmp->s()` on the last handle of an object (its destructor after
    /// the call, or before a static method's call), chains, and `$this->m()`
    /// in a loop.
    #[test]
    fn relative_instance_calls_and_temporary_receivers() {
        let src = r###"<?php
class D {
    public $n = "d";
    public function inst() { return "D::inst " . get_class($this) . " " . static::class; }
}
class E extends D {}
class X {}
$g = function () { return self::inst(); };
foreach ([new D, new E, new E, new D] as $o) {
    echo Closure::bind($g, $o, D::class)(), "\n";
}
foreach ([null, new X] as $o) {
    try {
        echo Closure::bind($g, $o, D::class)(), "\n";
    } catch (Error $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
class K {
    public function __construct(public $id) {}
    public function __destruct() { echo "dtor {$this->id}\n"; }
    public function m() { echo "m {$this->id}\n"; return $this; }
    public static function s() { echo "s\n"; }
    public function loop() {
        for ($i = 0; $i < 3; $i++) { $this->m(); $this->s(); }
    }
}
function mk($id) { return new K($id); }
for ($i = 0; $i < 3; $i++) {
    mk($i)->m();
    echo "after m\n";
    mk("s$i")->s();
    echo "after s\n";
    mk("c$i")->m()->m();
    echo "after chain\n";
}
(new K("loop"))->loop();
echo "end\n";
"###;
        let expected = r###"D::inst D D
D::inst E E
D::inst E E
D::inst D D
Error: Non-static method D::inst() cannot be called statically
Error: Non-static method D::inst() cannot be called statically
m 0
dtor 0
after m
dtor s0
s
after s
m c0
m c0
dtor c0
after chain
m 1
dtor 1
after m
dtor s1
s
after s
m c1
m c1
dtor c1
after chain
m 2
dtor 2
after m
dtor s2
s
after s
m c2
m c2
dtor c2
after chain
m loop
s
m loop
s
m loop
s
dtor loop
end
"###;
        assert_eq!(run(src), expected);
    }

    /// `$closure()` through the fast path: bound `$this` and scope, a
    /// by-reference `use`, static variables per closure object, recursion
    /// through a captured reference, static arrow functions, first-class
    /// callables of a builtin and of a method, and `func_get_args()`.
    #[test]
    fn closure_calls_bind_this_scope_uses_and_statics() {
        let src = r###"<?php
class P {
    private $secret = "p-secret";
    public function make() {
        $k = 0;
        return function ($x) use (&$k) {
            static $calls = 0;
            $calls++;
            $k += $x;
            return static::class . " " . $this->secret . " k=$k calls=$calls";
        };
    }
}
class Q extends P {}
$c = (new Q)->make();
for ($i = 1; $i <= 3; $i++) { echo $c($i), "\n"; }
$d = (new P)->make();
echo $d(10), "\n";
$fact = function ($n) use (&$fact) { return $n <= 1 ? 1 : $n * $fact($n - 1); };
echo $fact(6), "\n";
$s = static fn($v) => $v * 2;
for ($i = 0; $i < 3; $i++) { echo $s($i); }
echo "\n";
$fc = strlen(...);
echo $fc("abcd"), "\n";
$m = (new Q)->make(...);
echo get_class($m), " ", $m()(5), "\n";
$h = function () { return func_num_args() . ":" . implode(",", func_get_args()); };
for ($i = 0; $i < 2; $i++) { echo $h(1, 2, $i), "\n"; }
"###;
        let expected = r###"Q p-secret k=1 calls=1
Q p-secret k=3 calls=2
Q p-secret k=6 calls=3
P p-secret k=10 calls=1
720
024
4
Closure Q p-secret k=5 calls=1
3:1,2,0
3:1,2,1
"###;
        assert_eq!(run(src), expected);
    }

    /// `$this->m()` with the implicit `$this` operand (a method, closures
    /// nested in one) and with `FETCH_THIS` (a closure in a static method,
    /// a static closure, a static method, a top-level closure bound and
    /// not): cache hits with arguments, by-reference arguments, a private
    /// method, a static method, `__call`, `$this?->m()` and `$this?->m(...)`
    /// (no `JMP_NULL`: allowed with a callable conversion), first-class
    /// callables, generators, `Closure::bind()` refusing to unbind a
    /// closure whose only `$this` is a method call, the error of a nested
    /// closure that lost `$this` (PHP 8.3's error; the handler of 8.5 and
    /// master assumes an object, and `/usr/bin/php8.5` crashes on this
    /// script), and the destructor of an object whose last outside
    /// reference goes while a `$this->m()` call holds it. Expected output
    /// from `/usr/bin/php8.3 -n` with master's warning text.
    #[test]
    fn implicit_this_receivers_match_fetch_this() {
        let src = r###"<?php
class A {
    public $log = "";
    public function __construct(public $id) {}
    public function __destruct() { echo "dtor {$this->id}\n"; }
    public function g($x = 0) { return "g{$this->id}:$x"; }
    private function p() { return "p{$this->id}"; }
    public static function s() { return "s:" . static::class; }
    public function inc(&$r) { $r++; }
    public function __call($n, $a) { return "__call $n(" . implode(",", $a) . ")"; }
    public function run() {
        $out = [];
        $r = 0;
        for ($i = 0; $i < 3; $i++) {
            $out[] = $this->g($i) . " " . $this->p() . " " . $this->s() . " " . $this->nope($i);
            $this->inc($r);
        }
        $out[] = "r=$r";
        $out[] = $this?->g(9);
        $f = $this?->g(...);
        $out[] = $f(8);
        $h = $this->p(...);
        $out[] = $h();
        return implode("\n", $out);
    }
    public function nested() {
        return function () { return fn($y) => $this->g($y); };
    }
    public function direct() {
        return function () { return $this->g(1); };
    }
    public static function fromStatic() {
        return function () { return $this->g(2); };
    }
    public function staticClosure() {
        return static function () { return $this->g(3); };
    }
    public static function sm() { return $this->g(4); }
    public function gen() { for ($i = 0; $i < 2; $i++) { yield $this->g($i); } }
}
class B extends A {
    public function callPrivate() { return $this->p(); }
}
$a = new A("a");
echo $a->run(), "\n";
echo $a->nested()()(5), "\n";
$d = $a->direct();
echo $d(), "\n";
var_dump(Closure::bind($d, null, A::class));
$n = $a->nested();
$u = Closure::bind($n, null, A::class);
var_dump($u === null);
if ($u !== null) {
    try { echo $u()(6), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), " @", $e->getLine(), "\n"; }
}
foreach ([A::fromStatic(), $a->staticClosure()] as $c) {
    try { echo $c(), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), " @", $e->getLine(), "\n"; }
}
try { A::sm(); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), " @", $e->getLine(), "\n"; }
$top = function () { return $this->g(7); };
echo Closure::bind($top, new A("t"), A::class)(), "\n";
try { $top(); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), " @", $e->getLine(), "\n"; }
foreach ($a->gen() as $v) { echo $v, "\n"; }
try { (new B("b"))->callPrivate(); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), " @", $e->getLine(), "\n"; }
class D {
    public function __destruct() { echo "dtor D\n"; }
    public function m() { global $o; $o = null; echo "in m\n"; $this->n(); echo "after n\n"; }
    public function n() { echo "n\n"; }
}
$o = new D;
$o->m();
echo "end\n";
"###;
        let expected = r###"ga:0 pa s:A __call nope(0)
ga:1 pa s:A __call nope(1)
ga:2 pa s:A __call nope(2)
r=3
ga:9
ga:8
pa
ga:5
ga:1

Warning: Cannot unbind $this of closure using $this, this will be an error in PHP 9 in t.php on line 49
NULL
bool(false)
Error: Using $this when not in object context @27
Error: Using $this when not in object context @33
Error: Using $this when not in object context @36
Error: Using $this when not in object context @38
dtor t
gt:7
Error: Using $this when not in object context @60
ga:0
ga:1
dtor b
in m
n
after n
dtor D
end
dtor a
"###;
        assert_eq!(run(src), expected);
    }
}
