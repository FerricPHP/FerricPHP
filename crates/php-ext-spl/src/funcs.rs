// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The SPL functions: `php-spl` implements them; the autoload registry is
//! mirrored into the VM's (`Vm::autoloaders`), which performs autoloading.

use crate::host::VmHost;
use php_runtime::Owned;
use php_runtime::{Value, ZStr};
use php_vm::ext::{Args, ModuleBuilder, NativeFn, VmResult};
use php_vm::vm::PendingCall;
use php_vm::{ClassLoader, Vm};
use std::sync::OnceLock;

/// Calls the `php-spl` implementation of the running function.
fn call(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let Some(f) = a.func.clone() else {
        return Ok(Value::Null);
    };
    // Registered names are lower case already: borrow them.
    let name: std::borrow::Cow<'_, str> = match std::str::from_utf8(f.name.as_bytes()) {
        Ok(n) if !n.bytes().any(|b| b.is_ascii_uppercase()) => std::borrow::Cow::Borrowed(n),
        _ => std::borrow::Cow::Owned(f.name.to_string_lossy().to_ascii_lowercase()),
    };
    if let Some(msg) = php_spl::classes::function_deprecation_message(&name) {
        vm.raise(8192, &msg)?;
    }
    let n = a.passed.iter().rposition(|&p| p).map_or(0, |i| i + 1);
    let mut args: Vec<Value> = a.values.iter().take(n).cloned().collect();
    let mut fcc = None;
    let mut resolved = false;
    if matches!(&*name, "spl_autoload_register" | "spl_autoload_unregister") {
        if let Some(cb) = args.first_mut() {
            if !cb.is_null() {
                // `Z_PARAM_FUNC`: the callable is resolved (and its
                // deprecations raised) in the registering scope.
                fcc = vm.resolve_callable(&*cb)?.ok();
                *cb = scope_keyword_callable(vm, &static_method_callable(cb));
                resolved = true;
            }
        }
    }
    // `zend_fcc_equals`: a call `__call()` answers is not the method itself
    // that a loader was registered with where it is accessible.
    if name == "spl_autoload_unregister" {
        if let (Some(cb), Some(call)) = (args.first(), &fcc) {
            let asked = ClassLoader::unresolved(cb.clone());
            let other = vm.autoloaders.iter().any(|l| {
                l.is_same(&asked)
                    && l.fcc
                        .as_ref()
                        .is_some_and(|f| f.is_magic_trampoline() != call.is_magic_trampoline())
            });
            if other {
                return Ok(Value::Bool(false));
            }
        }
    }
    if matches!(
        &*name,
        "iterator_to_array" | "iterator_count" | "iterator_apply"
    ) && php_streams::wrapper::has_volatile()
    {
        // The iterator may read a directory or file of a user stream
        // wrapper: its steps run with the VM lent to the stream layer.
        let _entry = crate::files::enter();
        return crate::files::run_bridged(vm, |host| {
            php_spl::call_function(host, &name, &args).unwrap_or(Ok(Value::Null))
        });
    }
    let r = {
        let _entry = crate::files::enter();
        // `php-spl` validates the (rewritten) callable again: without
        // raising the deprecations a second time.
        let mut host = if resolved {
            VmHost::callable_checked(vm)
        } else {
            VmHost::new(vm)
        };
        php_spl::call_function(&mut host, &name, &args)
    };
    let Some(r) = r else {
        return Err(vm.throw("Error", &format!("Call to undefined function {name}()")));
    };
    if name.starts_with("spl_autoload_") {
        let registered = if name == "spl_autoload_register" {
            fcc
        } else {
            None
        };
        sync_autoloaders(vm, registered.as_ref());
    }
    crate::iter::finish(vm, r)
}

/// Mirrors the `php-spl` registry into the VM's loader table. Loaders
/// that stay registered keep the call they were resolved to; a newly
/// registered one gets `registered`.
fn sync_autoloaders(vm: &mut Vm, registered: Option<&PendingCall>) {
    let mut old: Vec<Option<ClassLoader>> = std::mem::take(&mut vm.autoloaders)
        .into_iter()
        .map(Some)
        .collect();
    vm.autoloaders = php_spl::functions::autoloaders()
        .into_iter()
        .map(|callable| {
            let loader = ClassLoader::unresolved(callable);
            let kept = old
                .iter()
                .position(|o| o.as_ref().is_some_and(|o| o.is_same(&loader)));
            let fcc = match kept {
                Some(i) => old[i].take().and_then(|o| o.fcc),
                None => registered.cloned(),
            };
            ClassLoader { fcc, ..loader }
        })
        .collect();
    // `zend_fcc_dtor` of the one unregistered: the object of the method or
    // closure, then the closure, are released, and possible roots where
    // they are held elsewhere.
    for call in old.into_iter().flatten().filter_map(|l| l.fcc) {
        for o in [call.this, call.closure].into_iter().flatten() {
            php_vm::gc::possible_root(&Value::Object(o));
        }
    }
}

/// `zend_get_callable_zval_from_fcc` for `['self' | 'parent' | 'static',
/// 'm']` and `'self::m'`: the registry stores and reports the class the
/// keyword stands for in the registering scope, so the same method name
/// registered from two classes is two loaders.
fn scope_keyword_callable(vm: &Vm, cb: &Value) -> Value {
    match cb.deref().into_owned() {
        Owned::Array(arr) if arr.len() == 2 => {
            let (Some(keyword), Some(method)) = (
                arr.get_int(0).and_then(|v| v.deref().try_into_str().ok()),
                arr.get_int(1).map(Value::deref),
            ) else {
                return cb.clone();
            };
            match vm.callable_keyword_class(keyword.as_bytes()) {
                Some(cls) => Value::Array(php_runtime::ZArray::from_values(vec![
                    Value::Str(cls.name.clone()),
                    method,
                ])),
                None => cb.clone(),
            }
        }
        Owned::Str(s) => {
            let b = s.as_bytes();
            let Some(p) = b.windows(2).position(|w| w == b"::") else {
                return cb.clone();
            };
            match vm.callable_keyword_class(&b[..p]) {
                Some(cls) => {
                    let mut out = cls.name.as_bytes().to_vec();
                    out.extend_from_slice(&b[p..]);
                    Value::Str(ZStr::from(out))
                }
                None => cb.clone(),
            }
        }
        _ => cb.clone(),
    }
}

/// `[$object, 'staticMethod']` resolves to a function call without an
/// object (`zend_is_callable_ex` leaves `fcc.object` NULL), so the
/// autoload registry stores and compares it as `['Class', 'staticMethod']`.
fn static_method_callable(cb: &Value) -> Value {
    let Owned::Array(arr) = cb.deref().into_owned() else {
        return cb.clone();
    };
    if arr.len() != 2 {
        return cb.clone();
    }
    let (Some(o), Some(m)) = (
        arr.get_int(0).and_then(|v| v.deref().try_into_obj().ok()),
        arr.get_int(1).and_then(|v| v.deref().try_into_str().ok()),
    ) else {
        return cb.clone();
    };
    let cls = php_vm::object::class_of(&o).clone();
    let is_static = cls
        .find_method(m.to_ascii_lowercase().as_bytes())
        .is_some_and(|meth| meth.flags & php_vm::func::flags::STATIC != 0);
    if is_static {
        Value::Array(php_runtime::ZArray::from_values(vec![
            Value::Str(cls.name.clone()),
            Value::Str(m),
        ]))
    } else {
        cb.clone()
    }
}

/// Resolves an include path for `spl_autoload()` (`zend_resolve_path`):
/// relative names are looked up along `include_path`, then in the
/// directory of the executing script.
#[must_use]
pub fn resolve_include(vm: &Vm, file: &str) -> Option<String> {
    let p = std::path::Path::new(file);
    let exists = |p: &std::path::Path| p.is_file();
    if p.is_absolute() || file.starts_with("./") || file.starts_with("../") {
        return exists(p).then(|| file.to_string());
    }
    let ip = vm.ini_string("include_path").map_or_else(
        || ".".to_string(),
        |v| php_runtime::message::text(&v).into_owned(),
    );
    for dir in ip.split(':').filter(|d| !d.is_empty()) {
        let cand = std::path::Path::new(dir).join(file);
        if exists(&cand) {
            return Some(cand.to_string_lossy().into_owned());
        }
    }
    let (script, _) = vm.current_location();
    let script = script.to_string_lossy();
    if let Some(dir) = std::path::Path::new(&script).parent() {
        let cand = dir.join(file);
        if exists(&cand) {
            return Some(cand.to_string_lossy().into_owned());
        }
    }
    None
}

/// Registers the SPL functions (replacing the VM's simplified versions).
pub fn register(m: &mut ModuleBuilder<'_>) {
    static SIGS: OnceLock<Vec<String>> = OnceLock::new();
    let sigs = SIGS.get_or_init(|| {
        php_spl::classes::function_table()
            .iter()
            // The VM's autoload trigger and object id are authoritative.
            .filter(|f| !matches!(f.name, "spl_autoload_call" | "spl_object_id"))
            .map(crate::dispatch::function_signature)
            .collect()
    });
    for sig in sigs {
        // The commonest ones answered without the generic dispatch (their
        // unusual arguments still take it).
        let handler: NativeFn = match sig.split('(').next() {
            Some("spl_object_hash") => spl_object_hash,
            Some("class_uses" | "class_implements" | "class_parents") => class_list,
            Some("iterator_to_array") => iterator_to_array,
            Some("iterator_count") => iterator_count,
            _ => call,
        };
        m.function_static(sig.as_str(), handler);
    }
    let names: Vec<&str> = php_spl::classes::function_table()
        .iter()
        .map(|f| f.name)
        .collect();
    m.own_functions(&names);
}

/// The state of an `ArrayObject` passed first, with whether user code
/// overrides its `getIterator()`.
fn array_object_arg(a: &Args) -> Option<(std::rc::Rc<php_spl::SplObject>, bool)> {
    let php_runtime::Kind::Object(o) = a.values.first()?.kind() else {
        return None;
    };
    let st = crate::host::spl_state_of(o)?;
    if st.base() != "ArrayObject" {
        return None;
    }
    let overridden = crate::host::is_user_method(php_vm::object::class_of(o), "getIterator");
    Some((st, overridden))
}

/// `iterator_to_array()` of an `ArrayObject` that iterates its own array
/// (`php_spl::iter::array_object_to_array`), else the generic call.
fn iterator_to_array(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let use_keys = match a.values.get(1).map(Value::kind) {
        None => Some(true),
        Some(php_runtime::Kind::Bool(b)) => Some(*b),
        Some(_) => None,
    };
    if let Some(v) = use_keys
        .zip(array_object_arg(a))
        .and_then(|(k, (st, o))| php_spl::iter::array_object_to_array(&st, o, k))
    {
        return Ok(v);
    }
    call(vm, a)
}

/// `iterator_count()` likewise.
fn iterator_count(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    if a.values.len() == 1 {
        if let Some(v) =
            array_object_arg(a).and_then(|(st, o)| php_spl::iter::array_object_count(&st, o))
        {
            return Ok(v);
        }
    }
    call(vm, a)
}

/// `spl_object_hash($object)` of an object (`php_spl::object_hash`), else
/// the generic call (its type error).
fn spl_object_hash(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    match a.at(0).into_owned() {
        Owned::Object(o) if a.values.len() == 1 => {
            // (Deprecated since 8.6, as the generic call reports.) The
            // message is made once: the function is called per object in
            // loops, with the deprecation usually not shown.
            thread_local! {
                static MSG: Option<String> =
                    php_spl::classes::function_deprecation_message("spl_object_hash");
            }
            if let Some(r) = MSG.with(|m| m.as_deref().map(|msg| vm.raise(8192, msg))) {
                r?;
            }
            Ok(Value::Str(php_spl::observer::object_hash(&o)))
        }
        _ => call(vm, a),
    }
}

/// `class_uses()`, `class_implements()`, `class_parents()` of an object or
/// of the name of a loaded class (written without a leading backslash), as
/// `php_spl` lists them (the traits, interfaces or parents of the class's
/// `ClassInfo`, keyed by name); anything else (an unloaded class to
/// autoload or report, a type error) is the generic call's.
fn class_list(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let Some(f) = a.func.clone() else {
        return call(vm, a);
    };
    let cls = match a.at(0).into_owned() {
        Owned::Object(o) => php_vm::object::class_of(&o).clone(),
        Owned::Str(s) if !s.as_bytes().starts_with(b"\\") => match vm.find_class(s.as_bytes()) {
            Some(c) => c,
            None => return call(vm, a),
        },
        _ => return call(vm, a),
    };
    let name = f.name.as_bytes();
    let names: Vec<php_runtime::ZStr> = if name.eq_ignore_ascii_case(b"class_uses") {
        cls.traits.iter().map(|t| t.name.clone()).collect()
    } else if name.eq_ignore_ascii_case(b"class_implements") {
        cls.interfaces.iter().map(|i| i.name.clone()).collect()
    } else {
        std::iter::successors(cls.parent.clone(), |c| c.parent.clone())
            .map(|c| c.name.clone())
            .collect()
    };
    let mut out = php_runtime::HashTable::new();
    for n in names {
        let _ = out.add(php_runtime::ArrayKey::Str(n.clone()), Value::Str(n));
    }
    Ok(Value::Array(php_runtime::ZArray::from_table(out)))
}
