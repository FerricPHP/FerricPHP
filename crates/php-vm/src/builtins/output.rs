// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Output functions: `printf` family and output buffering (`ob_*`).

use super::reg;
use super::util::{b, i, sv};
use crate::func::{flags, Args, Func};
use crate::object;
use crate::vm::{PendingCall, Throw, Vm, VmResult};
use php_runtime::string::ZStrBuilder;
use php_runtime::{ArrayKey, HashTable, Value, ZArray, ZStr};
use php_runtime::{Kind, Owned};
use php_support::fmt::{
    php_formatted_print_with, ArgSource, FormatArgs, FormatError, FormatOptions, FormatPrintError,
    FormatSink, StackSink,
};
use php_support::output::{self as ob, StartHandler};

const E_WARNING: i64 = 2;

/// Borrowed argument list for `sprintf`/`printf` (slice of `Args::values`) or
/// `vsprintf`/`vprintf` (stack-collected references into a `ZArray`).
enum ValueList<'a> {
    Slice(&'a [Value]),
    Refs(&'a [&'a Value]),
}

impl<'a> ValueList<'a> {
    #[inline]
    fn len(&self) -> usize {
        match self {
            Self::Slice(s) => s.len(),
            Self::Refs(r) => r.len(),
        }
    }

    #[inline]
    fn get(&self, index: usize) -> &'a Value {
        match self {
            Self::Slice(s) => &s[index],
            Self::Refs(r) => r[index],
        }
    }
}

/// Hands an iterator of borrowed values to `f` as `&[&Value]`, avoiding heap
/// allocation for up to 16 elements.
fn with_refs<'v, R>(
    len: usize,
    mut values: impl Iterator<Item = &'v Value>,
    f: impl FnOnce(&[&'v Value]) -> R,
) -> R {
    const INLINE: usize = 16;
    let Some(first) = values.next() else {
        return f(&[]);
    };
    if len <= INLINE {
        let mut buf = [first; INLINE];
        let mut n = 1;
        for (slot, v) in buf[1..].iter_mut().zip(values) {
            *slot = v;
            n += 1;
        }
        f(&buf[..n])
    } else {
        let all: Vec<&Value> = std::iter::once(first).chain(values).collect();
        f(&all)
    }
}

/// Lazy [`FormatArgs`] adapter over borrowed VM [`Value`]s: converts each
/// argument on demand only to the type requested by the active format
/// specifier, preserving exact PHP evaluation order, warnings, `__toString()`
/// side effects, and reference dereferencing without pre-allocating tables.
struct VmFormatArgs<'a, 'v> {
    vm: &'a mut Vm,
    vals: ValueList<'v>,
}

impl FormatArgs for VmFormatArgs<'_, '_> {
    type Error = Throw;

    #[inline]
    fn len(&self) -> usize {
        self.vals.len()
    }

    #[inline]
    fn exact_int(&mut self, index: usize) -> Result<Option<i64>, Self::Error> {
        let v = self.vals.get(index);
        Ok(match v.kind() {
            Kind::Int(n) => Some(*n),
            Kind::Reference(r) => r.get().as_int(),
            _ => None,
        })
    }

    #[inline]
    fn get_int(&mut self, index: usize) -> Result<i64, Self::Error> {
        let v = self.vals.get(index);
        match v.kind() {
            Kind::Int(n) => Ok(*n),
            Kind::Bool(b) => Ok(i64::from(*b)),
            Kind::Undef | Kind::Null => Ok(0),
            _ => self.vm.to_long(v),
        }
    }

    #[inline]
    fn get_float(&mut self, index: usize) -> Result<f64, Self::Error> {
        let v = self.vals.get(index);
        match v.kind() {
            Kind::Float(f) => Ok(*f),
            #[allow(clippy::cast_precision_loss)]
            Kind::Int(n) => Ok(*n as f64),
            Kind::Bool(b) => Ok(f64::from(u8::from(*b))),
            Kind::Undef | Kind::Null => Ok(0.0),
            _ => self.vm.to_double(v),
        }
    }

    #[inline]
    fn with_str<R>(&mut self, index: usize, f: impl FnOnce(&[u8]) -> R) -> Result<R, Self::Error> {
        let v = self.vals.get(index);
        match v.kind() {
            Kind::Str(s) => Ok(f(s.as_bytes())),
            Kind::Int(n) => {
                let mut buf = [0u8; php_runtime::string::LONG_MAX_LEN];
                Ok(f(php_runtime::string::format_long(*n, &mut buf)))
            }
            Kind::Bool(&true) => Ok(f(b"1")),
            Kind::Bool(&false) | Kind::Undef | Kind::Null => Ok(f(b"")),
            _ => {
                let z = self.vm.to_zstr(v)?;
                Ok(f(z.as_bytes()))
            }
        }
    }

    fn report_diagnostic(&mut self, d: php_support::Diagnostic) -> Result<(), Self::Error> {
        let lvl = i64::from(d.level.0);
        if d.docref {
            self.vm.docref(lvl, &d.message)
        } else {
            self.vm.error(lvl, &d.message)
        }
    }
}

fn do_format<S: FormatSink + ?Sized>(
    vm: &mut Vm,
    out: &mut S,
    fmt: &[u8],
    vals: ValueList<'_>,
    source: ArgSource,
) -> VmResult<()> {
    let opts = FormatOptions {
        source,
        decimal_point: php_support::fmt::locale::decimal_point(),
    };
    let mut provider = VmFormatArgs { vm, vals };
    match php_formatted_print_with(out, fmt, &mut provider, opts) {
        Ok(()) => Ok(()),
        Err(FormatPrintError::Arg(t)) => Err(t),
        Err(FormatPrintError::Format(FormatError::ValueError(m))) => {
            Err(provider.vm.make_throw("ValueError", &m))
        }
        Err(FormatPrintError::Format(FormatError::ArgumentCountError(m))) => {
            Err(provider.vm.make_throw("ArgumentCountError", &m))
        }
        Err(FormatPrintError::Format(FormatError::Fatal(m))) => Err(provider.vm.fatal(&m)),
    }
}

fn sprintf(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let f = a.zstr(0);
    let vals = a.values.get(1..).unwrap_or(&[]);
    let mut out = ZStrBuilder::with_capacity(f.len());
    do_format(
        vm,
        &mut out,
        f.as_bytes(),
        ValueList::Slice(vals),
        ArgSource::Variadic(1),
    )?;
    Ok(Value::Str(out.finish()))
}

fn printf(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let f = a.zstr(0);
    let vals = a.values.get(1..).unwrap_or(&[]);
    let mut out = StackSink::<512>::new();
    do_format(
        vm,
        &mut out,
        f.as_bytes(),
        ValueList::Slice(vals),
        ArgSource::Variadic(1),
    )?;
    let bytes = out.as_bytes();
    vm.echo(bytes);
    Ok(Value::Int(i64::try_from(bytes.len()).unwrap_or(0)))
}

fn vsprintf(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let f = a.zstr(0);
    let arr = a.array_ref(1);
    let mut out = ZStrBuilder::with_capacity(f.len());
    with_refs(arr.len(), arr.values(), |refs| {
        do_format(
            vm,
            &mut out,
            f.as_bytes(),
            ValueList::Refs(refs),
            ArgSource::Array,
        )
    })?;
    Ok(Value::Str(out.finish()))
}

fn vprintf(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let f = a.zstr(0);
    let arr = a.array_ref(1);
    let mut out = StackSink::<512>::new();
    with_refs(arr.len(), arr.values(), |refs| {
        do_format(
            vm,
            &mut out,
            f.as_bytes(),
            ValueList::Refs(refs),
            ArgSource::Array,
        )
    })?;
    let bytes = out.as_bytes();
    vm.echo(bytes);
    Ok(Value::Int(i64::try_from(bytes.len()).unwrap_or(0)))
}

fn handler_name(vm: &mut Vm, cb: &Value) -> Vec<u8> {
    php_runtime::message::bytes(&vm.callable_name(cb)).into_owned()
}

fn ob_start(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let cb = a.at(0);
    let chunk = i(a, 1);
    let fl = if a.has(2) { i(a, 2) } else { 112 };
    let alias = match cb.kind() {
        Kind::Str(n) => vm
            .output_handler_aliases
            .get(n)
            .copied()
            .map(|alias| (n.as_bytes().to_vec(), alias)),
        _ => None,
    };
    let handler = if cb.is_null() {
        StartHandler::Default
    } else if let Some((name, alias)) = alias {
        if let Some(init) = alias.init {
            let size = usize::try_from(chunk.max(0)).unwrap_or(usize::MAX);
            #[allow(clippy::cast_possible_truncation)]
            let flags = fl as i32;
            init(vm, size, flags)?;
        }
        StartHandler::Alias { name, callback: cb }
    } else {
        // `php_output_handler_create_user()`: `zend_fcall_info_init()`
        // resolves the handler here, raising the callable deprecations, and
        // the handler calls that resolution whenever the buffer is flushed.
        match vm.resolve_kept_callable(&cb)? {
            Ok(callback) => {
                let name = handler_name(vm, &cb);
                StartHandler::User { name, callback }
            }
            Err(err) => {
                if vm.output.status() & ob::status::LOCKED != 0 {
                    // `php_output_handler_create_user()` warns, then
                    // `php_output_handler_start()` hits the lock error (fatal).
                    vm.docref(E_WARNING, &err)?;
                    StartHandler::Default
                } else {
                    StartHandler::Invalid(err)
                }
            }
        }
    };
    let r = ob::ob_start(vm, handler, chunk, fl);
    vm.take_pending_throw()?;
    Ok(Value::Bool(r))
}

fn ob_get_clean(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let r = ob::ob_get_clean_with(vm, |b| sv(b));
    vm.take_pending_throw()?;
    Ok(r.unwrap_or(Value::Bool(false)))
}

fn ob_get_flush(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let r = ob::ob_get_flush_with(vm, |b| sv(b));
    vm.take_pending_throw()?;
    Ok(r.unwrap_or(Value::Bool(false)))
}

fn ob_get_contents(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(ob::ob_get_contents_with(vm, |b| sv(b)).unwrap_or(Value::Bool(false)))
}

fn ob_get_length(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(ob::ob_get_length(vm).map_or(Value::Bool(false), |n| {
        Value::Int(i64::try_from(n).unwrap_or(0))
    }))
}

fn ob_get_level(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Int(i64::try_from(ob::ob_get_level(vm)).unwrap_or(0)))
}

fn ob_end_clean(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let r = ob::ob_end_clean(vm);
    vm.take_pending_throw()?;
    Ok(Value::Bool(r))
}

fn ob_end_flush(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let r = ob::ob_end_flush(vm);
    vm.take_pending_throw()?;
    Ok(Value::Bool(r))
}

fn ob_clean(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let r = ob::ob_clean(vm);
    vm.take_pending_throw()?;
    Ok(Value::Bool(r))
}

fn ob_flush(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let r = ob::ob_flush(vm);
    vm.take_pending_throw()?;
    Ok(Value::Bool(r))
}

fn ob_implicit_flush(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let on = !a.has(0) || b(a, 0);
    ob::ob_implicit_flush(vm, on);
    Ok(Value::Null)
}

fn ob_list_handlers(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    let l = ob::ob_list_handlers(vm);
    Ok(Value::Array(ZArray::from_values(l.into_iter().map(sv))))
}

fn status_array(st: &php_support::output::HandlerStatus) -> Value {
    let mut t = HashTable::new();
    let k = |s: &str| ArrayKey::Str(ZStr::from(s));
    t.insert(k("name"), sv(st.name.clone()));
    t.insert(k("type"), Value::Int(i64::from(st.kind)));
    t.insert(k("flags"), Value::Int(i64::from(st.flags)));
    t.insert(k("level"), Value::Int(i64::from(st.level)));
    t.insert(
        k("chunk_size"),
        Value::Int(i64::try_from(st.chunk_size).unwrap_or(0)),
    );
    t.insert(
        k("buffer_size"),
        Value::Int(i64::try_from(st.buffer_size).unwrap_or(0)),
    );
    t.insert(
        k("buffer_used"),
        Value::Int(i64::try_from(st.buffer_used).unwrap_or(0)),
    );
    Value::Array(ZArray::from_table(t))
}

fn ob_get_status(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    if b(a, 0) {
        let l = vm.output.full_status();
        return Ok(Value::Array(ZArray::from_values(
            l.iter().map(status_array),
        )));
    }
    Ok(match vm.output.active_status() {
        Some(st) => status_array(&st),
        // `array_init()`, nothing added.
        None => Value::Array(ZArray::init()),
    })
}

fn output_add_rewrite_var(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Bool(true))
}

impl Vm {
    /// Rethrows an exception raised inside an output handler.
    pub(crate) fn take_pending_throw(&mut self) -> VmResult<()> {
        match self.pending_throw.take() {
            Some(t) => Err(t),
            None => Ok(()),
        }
    }

    /// `Z_PARAM_FUNC` / `zend_fcall_info_init()` for a callable that is
    /// kept and called later, possibly from another scope (`ob_start()`'s
    /// handler, a `CallbackFilterIterator`'s callback): it is resolved once,
    /// in the calling user frame's scope, raising the callable deprecations
    /// there, and php-src calls that `zend_fcall_info_cache` afterwards.
    ///
    /// Returns the value to keep and call: `v` itself when calling it again
    /// resolves the same way from any scope (a function name, a closure or
    /// invokable object, a public method of an object or of a class named
    /// outright), else a fake closure of the resolution, so that later
    /// calls neither depend on their scope nor raise the deprecations again
    /// (`'parent::m'`, `[$this, 'privateMethod']`, `[$obj, 'C::m']`, a
    /// `$this` or called class taken from the scope). Unlike the
    /// `zend_fcall_info_cache`, the fake closure takes an object handle;
    /// only those scope-bound forms pay it. `Ok(Err(reason))` when `v` is
    /// not callable here.
    ///
    /// # Errors
    /// An exception thrown while resolving (an autoloader, a user error
    /// handler turning a deprecation into an exception).
    pub fn resolve_kept_callable(&mut self, v: &Value) -> VmResult<Result<Value, String>> {
        let call = match self.resolve_callable(v)? {
            Ok(call) => call,
            Err(reason) => return Ok(Err(reason)),
        };
        Ok(Ok(if scope_bound(v, &call) {
            self.fake_closure(call)
        } else {
            v.deref()
        }))
    }
}

/// Whether calling `v` from another scope could resolve differently from
/// `call`, its resolution in the calling scope: the `self`/`parent`/
/// `static` keywords and `[$obj, "C::m"]` names, a `$this` or called class
/// that `"C::m"` / `["C", "m"]` took from the scope, and methods only some
/// scopes may call.
fn scope_bound(v: &Value, call: &PendingCall) -> bool {
    let (class, method) = match v.deref().into_owned() {
        Owned::Str(s) => {
            let b = s.as_bytes();
            match b.windows(2).rposition(|w| w == b"::") {
                Some(p) => (Some(ZStr::from(&b[..p])), ZStr::from(&b[p + 2..])),
                // A function.
                None => return false,
            }
        }
        Owned::Array(a) => {
            let Some(Owned::Str(method)) = a
                .get(&ArrayKey::Int(1))
                .map(Value::deref)
                .map(Value::into_owned)
            else {
                return true;
            };
            if method.as_bytes().windows(2).any(|w| w == b"::") {
                return true;
            }
            match a
                .get(&ArrayKey::Int(0))
                .map(Value::deref)
                .map(Value::into_owned)
            {
                Some(Owned::Str(c)) => (Some(c), method),
                Some(Owned::Object(_)) => (None, method),
                _ => return true,
            }
        }
        // A closure or an object with `__invoke`.
        _ => return false,
    };
    if let Some(class) = class {
        let name = class.as_bytes();
        let name = name.strip_prefix(b"\\").unwrap_or(name);
        if matches!(
            name.to_ascii_lowercase().as_slice(),
            b"self" | b"parent" | b"static"
        ) {
            return true;
        }
        let named = call
            .called
            .as_ref()
            .is_some_and(|c| c.name.eq_ignore_ascii_case(name));
        if call.this.is_some() || !named {
            return true;
        }
    }
    restricted_method(call, &method)
}

/// Whether `call` is a method only some scopes may call: private or
/// protected, or a `__call`/`__callStatic` trampoline standing in for a
/// method `name` the resolving scope could not call.
fn restricted_method(call: &PendingCall, name: &ZStr) -> bool {
    if call.magic_name().is_some() {
        let class = match &call.this {
            Some(o) => Some(object::class_of(o).clone()),
            None => call.called.clone(),
        };
        return class.is_some_and(|c| c.find_method(name.as_bytes()).is_some());
    }
    // `scope` is the declaring class of a method (none for a function).
    call.scope.as_ref().is_some_and(|scope| {
        scope
            .methods
            .values()
            .any(|m| Func::ptr_eq(&m.func, &call.func) && m.visibility() != flags::PUBLIC)
    })
}

/// Registers the output functions.
pub(crate) fn register(vm: &mut Vm) {
    reg(
        vm,
        "sprintf(string $format, mixed ...$values): string",
        sprintf,
    );
    reg(vm, "printf(string $format, mixed ...$values): int", printf);
    reg(
        vm,
        "vsprintf(string $format, array $values): string",
        vsprintf,
    );
    reg(vm, "vprintf(string $format, array $values): int", vprintf);
    reg(vm, "ob_start($callback = null, int $chunk_size = 0, int $flags = PHP_OUTPUT_HANDLER_STDFLAGS): bool", ob_start);
    reg(vm, "ob_get_clean(): string|false", ob_get_clean);
    reg(vm, "ob_get_flush(): string|false", ob_get_flush);
    reg(vm, "ob_get_contents(): string|false", ob_get_contents);
    reg(vm, "ob_get_length(): int|false", ob_get_length);
    reg(vm, "ob_get_level(): int", ob_get_level);
    reg(vm, "ob_end_clean(): bool", ob_end_clean);
    reg(vm, "ob_end_flush(): bool", ob_end_flush);
    reg(vm, "ob_clean(): bool", ob_clean);
    reg(vm, "ob_flush(): bool", ob_flush);
    reg(
        vm,
        "ob_implicit_flush(bool $enable = true): void",
        ob_implicit_flush,
    );
    reg(vm, "ob_list_handlers(): array", ob_list_handlers);
    reg(
        vm,
        "ob_get_status(bool $full_status = false): array",
        ob_get_status,
    );
    reg(
        vm,
        "output_add_rewrite_var(string $name, string $value): bool",
        output_add_rewrite_var,
    );
    reg(
        vm,
        "output_reset_rewrite_vars(): bool",
        output_add_rewrite_var,
    );
}
