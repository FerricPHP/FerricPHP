// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `stream_wrapper_register()` & co.: user-space wrapper classes, bound to
//! the library's calling protocol through [`UserWrapperClass`] and
//! [`UserHooks`].

use php_runtime::Owned;
use std::cell::{Cell, RefCell};
use std::os::fd::RawFd;
use std::rc::Rc;

use php_runtime::{Obj, PhpRef, Resource, Value, ZArray};
use php_streams::context::ContextRef;
use php_streams::stream::CastAs;
use php_streams::user::{self, RegisterResult, UserHooks, UserObject, UserWrapperClass};
use php_streams::value::{UserCall, Value as SValue};
use php_vm::class::Class;
use php_vm::ext::{Args, ModuleBuilder, VmResult};
use php_vm::Vm;

use crate::bridge;
use crate::res;

thread_local! {
    /// The wrapper object of the user stream opened last (becomes the
    /// stream resource's `wrapper_data`).
    static LAST_OBJECT: RefCell<Option<Obj>> = const { RefCell::new(None) };
    /// Whether [`LAST_OBJECT`] holds an object: asked at the end of every
    /// outermost stream operation (a `Cell`, which needs no destructor
    /// registered, unlike the object's slot).
    static LAST_SET: Cell<bool> = const { Cell::new(false) };
    /// `le_protocols` resources allocated by `stream_wrapper_register()`.
    /// (protocol, resource), released by `stream_wrapper_unregister()`
    /// (GH-8548).
    static PROTOCOL_RESOURCES: RefCell<Vec<(Vec<u8>, Resource)>> = const { RefCell::new(Vec::new()) };
}

/// `zend_close_rsrc_list()` for the `stream factory` resources the
/// request's `stream_wrapper_register()` calls allocated (the request's
/// wrapper registrations themselves go with `php_shutdown_stream_hashes()`):
/// closed in reverse order of creation, as the regular list is. Kept, each
/// request on a long-running worker, or under `php --repeat`, left one more
/// behind.
pub fn shutdown() {
    let held = PROTOCOL_RESOURCES.with(|p| std::mem::take(&mut *p.borrow_mut()));
    for (_, r) in held.into_iter().rev() {
        r.close();
    }
}

/// Forgets the object of the stream opened last.
#[inline]
pub fn clear_last_object() {
    // Every outermost stream operation ends here; most made no object.
    if LAST_SET.with(Cell::get) {
        drop(take_last_object());
    }
}

/// Puts `obj` in the place of the object of the stream opened last.
pub(crate) fn swap_last_object(obj: Option<Obj>) -> Option<Obj> {
    LAST_SET.with(|f| f.set(obj.is_some()));
    LAST_OBJECT.with(|l| l.replace(obj))
}

/// Takes the object of the stream opened last as a value.
pub fn take_last_object() -> Option<Value> {
    LAST_SET.with(|f| f.set(false));
    LAST_OBJECT
        .with(|l| l.borrow_mut().take())
        .map(Value::Object)
}

/// A class registered as a wrapper.
#[derive(Debug)]
struct WrapperClass {
    class: Rc<Class>,
}

/// The calls of wrapper objects.
static WRAPPER_HOOKS: UserHooks = UserHooks {
    call: wrapper_call,
    is_callable: wrapper_is_callable,
    cast_stream: wrapper_cast_stream,
};

impl UserWrapperClass for WrapperClass {
    fn class_name(&self) -> String {
        php_vm::object::display_name(&self.class.name).to_string_lossy()
    }

    fn instantiate(&self, context: Option<&ContextRef>) -> Option<UserObject> {
        bridge::with_vm(|vm| {
            if bridge::has_pending() {
                return None;
            }
            let obj = match vm.new_object(&self.class) {
                Ok(o) => o,
                Err(t) => {
                    bridge::set_pending(t);
                    return None;
                }
            };
            let ctx = context.map_or(Value::Null, res::context_value);
            if let Err(t) = vm.set_property(&obj, "context", ctx) {
                bridge::set_pending(t);
                return None;
            }
            if self.class.magic.construct.is_some() {
                if let Err(t) = vm.call_method_by_name(&obj, "__construct", Vec::new()) {
                    bridge::set_pending(t);
                    return None;
                }
            }
            Some(UserObject::new(obj, &WRAPPER_HOOKS))
        })
        .flatten()
    }

    fn opened(&self, obj: &UserObject) {
        drop(swap_last_object(Some(obj.object().clone())));
    }

    fn release(&self, obj: UserObject) {
        drop(obj);
        bridge::with_vm(|vm| {
            // With what the operation threw in flight.
            let thrown = bridge::take_pending().map_or(Ok(()), Err);
            if let Err(t) = vm.run_destructors_after(thrown) {
                bridge::set_pending(t);
            }
        });
    }
}

/// Calls `method` on `obj` with library arguments, converting by-ref
/// arguments (`by_ref[i]`) back. Shared with user filters. While a throw
/// unwinds the stack the method is not called ([`Vm::is_unwinding`]).
pub fn call_method(obj: &Obj, method: &str, args: &mut [SValue], by_ref: &[usize]) -> UserCall {
    bridge::with_vm(|vm| {
        if bridge::has_pending() || vm.is_unwinding() {
            return UserCall::Threw;
        }
        if !method_exists(vm, obj, method) {
            return UserCall::NotImplemented;
        }
        let mut refs: Vec<(usize, PhpRef)> = Vec::new();
        let vals: Vec<Value> = args
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let v = bridge::from_lib(a);
                if by_ref.contains(&i) {
                    let r = PhpRef::new(v);
                    refs.push((i, r.clone()));
                    Value::Reference(r)
                } else {
                    v
                }
            })
            .collect();
        match vm.call_method_by_name(obj, method, vals) {
            Ok(v) if v.is_object() && method == user::methods::READ => {
                // convert_to_string() of the returned value.
                match vm.value_to_string(&v) {
                    Ok(s) => UserCall::Returned(SValue::Str(s.as_bytes().to_vec())),
                    Err(t) => {
                        bridge::set_pending(t);
                        UserCall::Threw
                    }
                }
            }
            Ok(v) => {
                for (i, r) in refs {
                    args[i] = bridge::to_lib(&r.get());
                }
                UserCall::Returned(bridge::to_lib(&v))
            }
            Err(t) => {
                bridge::set_pending(t);
                UserCall::Threw
            }
        }
    })
    .unwrap_or(UserCall::Threw)
}

/// `zend_is_callable_ex()` for a method name on an object.
pub fn method_exists(vm: &mut Vm, obj: &Obj, method: &str) -> bool {
    let mut cb = ZArray::new();
    let _ = cb.make_mut().push(Value::Object(obj.clone()));
    let _ = cb.make_mut().push(Value::Str(method.into()));
    vm.is_callable(&Value::Array(cb))
}

fn wrapper_call(obj: &Obj, method: &str, args: &mut [SValue]) -> UserCall {
    let by_ref: &[usize] = if method == user::methods::OPEN {
        &[3]
    } else {
        &[]
    };
    call_method(obj, method, args, by_ref)
}

fn wrapper_is_callable(obj: &Obj, method: &str) -> bool {
    bridge::with_vm(|vm| method_exists(vm, obj, method)).unwrap_or(false)
}

fn wrapper_cast_stream(stream_id: u64, kind: CastAs) -> Option<RawFd> {
    let Owned::Resource(r) = res::stream_value_by_id(stream_id)?.into_owned() else {
        return None;
    };
    let cell = res::cell_of(&r)?;
    let mut s = cell.get()?;
    s.cast(kind, true)
}

fn stream_wrapper_register(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let protocol = res::str_arg(a, 0);
    let name = a.str(1);
    let Some(class) = vm.lookup_class(&name)? else {
        return Err(a.type_error(
            vm,
            2,
            &format!(
                "must be a valid class name, \"{}\" given",
                name.to_string_lossy()
            ),
        ));
    };
    if class.is_interface() || class.is_trait() || class.is_abstract() || class.is_enum() {
        return Err(a.value_error(vm, 2, "must be a concrete class"));
    }
    let flags = a.int(2);
    let r = Resource::new("stream factory", None);
    let wc: Rc<dyn UserWrapperClass> = Rc::new(WrapperClass { class });
    let result = bridge::run(vm, || user::register(&protocol, wc, flags))?;
    if result == RegisterResult::Ok {
        PROTOCOL_RESOURCES.with(|p| p.borrow_mut().push((protocol.clone(), r)));
        Ok(Value::Bool(true))
    } else {
        r.close();
        Ok(Value::Bool(false))
    }
}

fn stream_wrapper_unregister(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let protocol = res::str_arg(a, 0);
    let r = bridge::run(vm, || user::unregister(&protocol))?;
    if r {
        let released = PROTOCOL_RESOURCES.with(|p| {
            let mut p = p.borrow_mut();
            p.iter()
                .rposition(|(name, _)| *name == protocol)
                .map(|i| p.remove(i))
        });
        if let Some((_, res)) = released {
            res.close();
        }
    }
    Ok(Value::Bool(r))
}

fn stream_wrapper_restore(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let protocol = res::str_arg(a, 0);
    let r = bridge::run(vm, || user::restore(&protocol))?;
    Ok(Value::Bool(r))
}

/// Registers the functions of this module.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.function_static(
        "stream_wrapper_register(string $protocol, string $class, int $flags = 0): bool",
        stream_wrapper_register,
    )
    .function_static(
        "stream_register_wrapper(string $protocol, string $class, int $flags = 0): bool",
        stream_wrapper_register,
    )
    .function_static(
        "stream_wrapper_unregister(string $protocol): bool",
        stream_wrapper_unregister,
    )
    .function_static(
        "stream_wrapper_restore(string $protocol): bool",
        stream_wrapper_restore,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The request's `stream factory` resources are closed at its end, and
    /// the next request holds none of them.
    #[test]
    fn shutdown_closes_the_requests_factories() {
        let a = Resource::new("stream factory", None);
        let b = Resource::new("stream factory", None);
        PROTOCOL_RESOURCES.with(|p| {
            p.borrow_mut().push((b"a".to_vec(), a.clone()));
            p.borrow_mut().push((b"b".to_vec(), b.clone()));
        });
        assert_eq!(PROTOCOL_RESOURCES.with(|p| p.borrow().len()), 2);
        shutdown();
        assert!(a.is_closed() && b.is_closed());
        assert!(PROTOCOL_RESOURCES.with(|p| p.borrow().is_empty()));
    }
}
