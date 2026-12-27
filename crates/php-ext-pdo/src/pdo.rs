// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The `PDO`, `PDOException`, `Pdo\Mysql` and `Pdo\Sqlite` classes and
//! `pdo_drivers()`.

use crate::host::{bind_callable, pdo_of, with_host, with_sqlite};
use php_pdo::consts::{pdo_class_constants, ConstValue, PARAM_STR};
use php_pdo::{ConnectArgs, Pdo};
use php_runtime::{Obj, Value, ZArray, ZStr};
use php_sqlite::pdo::PdoSqliteDbh;
use php_vm::ext::{
    acc, class_flags, native_method, Args, ClassBuilder, ClassHooks, NativeFn, VmResult,
};
use php_vm::func::Method;
use php_vm::Vm;
use std::rc::Rc;

/// The `create_object` handler of `PDO` (`pdo_dbh_new`).
fn pdo_create(_vm: &mut Vm, o: &Obj) -> VmResult<()> {
    let p = Pdo::new();
    p.attach_object(o);
    php_vm::object::set_internal(o, p);
    Ok(())
}

fn this_pdo(a: &Args) -> (Obj, Pdo) {
    let o = a.this_obj();
    let p = pdo_of(&o).unwrap_or_else(|| {
        let p = Pdo::new();
        p.attach_object(&o);
        php_vm::object::set_internal(&o, p.clone());
        p
    });
    (o, p)
}

/// The optional string argument `n` (`?string`).
fn opt_str(a: &Args, n: usize) -> Option<ZStr> {
    a.opt(n).map(|_| a.str(n))
}

fn connect_args<'a>(
    dsn: &'a ZStr,
    user: Option<&'a ZStr>,
    pass: Option<&'a ZStr>,
    options: Option<&'a ZArray>,
) -> ConnectArgs<'a> {
    ConnectArgs {
        dsn: dsn.as_bytes(),
        username: user.map(ZStr::as_bytes),
        password: pass.map(ZStr::as_bytes),
        options,
    }
}

fn construct(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (o, p) = this_pdo(a);
    let dsn = a.str(0);
    let user = opt_str(a, 1);
    let pass = opt_str(a, 2);
    let options = a.opt(3).map(|_| a.array(3));
    let cls = o.class_name();
    with_host(vm, |h| {
        p.construct(
            h,
            &cls,
            connect_args(&dsn, user.as_ref(), pass.as_ref(), options.as_ref()),
        )
    })?;
    Ok(Value::Null)
}

fn connect(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let dsn = a.str(0);
    let user = opt_str(a, 1);
    let pass = opt_str(a, 2);
    let options = a.opt(3).map(|_| a.array(3));
    let cls = a
        .called
        .as_ref()
        .map_or_else(|| ZStr::from("PDO"), |c| c.name.clone());
    with_host(vm, |h| {
        Pdo::connect(
            h,
            &cls,
            connect_args(&dsn, user.as_ref(), pass.as_ref(), options.as_ref()),
        )
    })
}

fn begin_transaction(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    with_host(vm, |h| p.begin_transaction(h)).map(Value::Bool)
}

fn commit(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    with_host(vm, |h| p.commit(h)).map(Value::Bool)
}

fn roll_back(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    with_host(vm, |h| p.roll_back(h)).map(Value::Bool)
}

fn in_transaction(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    with_host(vm, |h| p.in_transaction(h)).map(Value::Bool)
}

fn error_code(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    with_host(vm, |h| p.error_code(h))
}

fn error_info(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    with_host(vm, |h| p.error_info(h)).map(Value::Array)
}

fn exec(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    let sql = a.str(0);
    with_host(vm, |h| p.exec(h, &sql))
}

fn get_attribute(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    let attr = a.int(0);
    with_host(vm, |h| p.get_attribute(h, attr))
}

fn set_attribute(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    let attr = a.int(0);
    let value = a.at(1);
    with_host(vm, |h| p.set_attribute(h, attr, &value)).map(Value::Bool)
}

fn get_available_drivers(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Array(Pdo::get_available_drivers()))
}

fn last_insert_id(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    let name = opt_str(a, 0);
    with_host(vm, |h| p.last_insert_id(h, name.as_ref()))
}

fn prepare(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    let sql = a.str(0);
    let options = a.opt(1).map(|_| a.array(1));
    with_host(vm, |h| p.prepare(h, &sql, options.as_ref()))
}

fn query(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    let sql = a.str(0);
    let mode = a.opt(1).map(|_| a.int(1));
    let rest: Vec<Value> = a.values.iter().skip(2).map(Value::deref).collect();
    with_host(vm, |h| p.query(h, &sql, mode, &rest))
}

fn quote(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (_, p) = this_pdo(a);
    let s = a.str(0);
    let ty = if a.has(1) { a.int(1) } else { PARAM_STR };
    with_host(vm, |h| p.quote(h, &s, ty))
}

fn pdo_drivers(_vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Ok(Value::Array(Pdo::get_available_drivers()))
}

// ---------------------------------------------------------------------------
// Pdo\Mysql
// ---------------------------------------------------------------------------

/// `Pdo\Mysql::getWarningCount()` (`PDO_CONSTRUCT_CHECK` +
/// `mysql_warning_count()`).
#[cfg(feature = "mysql")]
fn mysql_get_warning_count(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (o, p) = this_pdo(a);
    if let Some(n) = p.mysql_warning_count() {
        return Ok(Value::Int(n));
    }
    let cls = o.class_name();
    Err(vm.throw(
        "Error",
        &format!("{} object is uninitialized", cls.to_string_lossy()),
    ))
}

// ---------------------------------------------------------------------------
// Pdo\Sqlite
// ---------------------------------------------------------------------------

/// `PDO_CONSTRUCT_CHECK` + the `SQLite` driver handle.
fn sqlite_dbh(vm: &mut Vm, a: &Args) -> VmResult<PdoSqliteDbh> {
    let (o, p) = this_pdo(a);
    if let Some(h) = p.sqlite() {
        return Ok(h);
    }
    let cls = o.class_name();
    Err(vm.throw(
        "Error",
        &format!("{} object is uninitialized", cls.to_string_lossy()),
    ))
}

/// The NUL-byte check of a `p` (path) ZPP argument.
fn check_path(vm: &mut Vm, a: &Args, n: usize, s: &ZStr) -> VmResult<()> {
    if s.as_bytes().contains(&0) {
        return Err(crate::host::arg_value_error(
            vm,
            a,
            n + 1,
            "must not contain any null bytes",
        ));
    }
    Ok(())
}

fn create_function(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let h = sqlite_dbh(vm, a)?;
    let name = a.str(0);
    let cb = a.at(1);
    let argc = if a.has(2) { a.int(2) } else { -1 };
    let flags = a.int(3);
    Ok(Value::Bool(h.create_function(
        name.as_bytes(),
        cb,
        argc,
        flags,
    )))
}

fn create_aggregate(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let h = sqlite_dbh(vm, a)?;
    let name = a.str(0);
    let step = a.at(1);
    let fini = a.at(2);
    let argc = if a.has(3) { a.int(3) } else { -1 };
    Ok(Value::Bool(h.create_aggregate(
        name.as_bytes(),
        step,
        fini,
        argc,
    )))
}

fn create_collation(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let h = sqlite_dbh(vm, a)?;
    let name = a.str(0);
    let cb = bind_callable(vm, a.at(1));
    Ok(Value::Bool(h.create_collation(name.as_bytes(), cb)))
}

fn load_extension(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let name = a.str(0);
    check_path(vm, a, 0, &name)?;
    if name.is_empty() {
        return Err(crate::host::arg_value_error(vm, a, 1, "must not be empty"));
    }
    let h = sqlite_dbh(vm, a)?;
    with_sqlite(vm, |host| {
        let mut cx = php_sqlite::Cx::new(host);
        let r = h.load_extension(&mut cx, name.as_bytes());
        match r {
            Ok(()) => cx.finish(()),
            Err(e) => Err(e),
        }
    })?;
    Ok(Value::Null)
}

fn open_blob(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let h = sqlite_dbh(vm, a)?;
    let table = a.str(0);
    check_path(vm, a, 0, &table)?;
    let column = a.str(1);
    check_path(vm, a, 1, &column)?;
    let rowid = a.int(2);
    let dbname = a.opt(3).map_or_else(|| ZStr::from("main"), |_| a.str(3));
    check_path(vm, a, 3, &dbname)?;
    let flags = if a.has(4) {
        a.int(4)
    } else {
        php_sqlite::constants::SQLITE3_OPEN_READONLY
    };
    let blob = with_sqlite(vm, |host| {
        let mut cx = php_sqlite::Cx::new(host);
        let b = h.open_blob(
            &mut cx,
            table.as_bytes(),
            column.as_bytes(),
            rowid,
            dbname.as_bytes(),
            flags,
        );
        cx.finish(b)
    })?;
    Ok(match blob {
        Some(b) => crate::streams::new_stream(b.into_stream()),
        None => Value::Bool(false),
    })
}

fn set_authorizer(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let h = sqlite_dbh(vm, a)?;
    let cb = a.opt(0).map(|cb| bind_callable(vm, cb));
    h.set_authorizer(cb);
    Ok(Value::Null)
}

/// `driver_specific_method_deprecations` (ext/pdo/pdo_dbh.c): the legacy
/// `SQLite` driver methods and their replacements. `pdo_hash_methods()`
/// marks them `ZEND_ACC_DEPRECATED` with a hard-coded
/// `#[\Deprecated(since: "8.5", message: "use X() instead")]`, so the
/// engine reports the call before the method runs (and before observers
/// see it).
const LEGACY_METHODS: [(&str, &str); 3] = [
    ("sqliteCreateAggregate", "Pdo\\Sqlite::createAggregate"),
    ("sqliteCreateCollation", "Pdo\\Sqlite::createCollation"),
    ("sqliteCreateFunction", "Pdo\\Sqlite::createFunction"),
];

/// `get_driver_methods(dbh, PDO_DBH_DRIVER_METHOD_KIND_DBH)` of the
/// `SQLite` driver (`class_PDO_SQLite_Ext_methods`,
/// ext/pdo_sqlite/sqlite_driver.stub.php). The callbacks are `mixed` here
/// because `Z_PARAM_FUNC` runs after the engine's deprecation
/// ([`legacy_callable`]).
const SQLITE_DBH_METHODS: [(&str, NativeFn); 3] = [
    (
        "sqliteCreateFunction(string $name, mixed $callback, int $numArgs = -1, int $flags = 0): bool",
        sqlite_create_function,
    ),
    (
        "sqliteCreateAggregate(string $name, mixed $step, mixed $finalize, int $numArgs = -1): bool",
        sqlite_create_aggregate,
    ),
    (
        "sqliteCreateCollation(string $name, mixed $callback): bool",
        sqlite_create_collation,
    ),
];

/// `dbh_method_get` (ext/pdo/pdo_dbh.c) after `zend_std_get_method` found
/// nothing: the driver's methods, which are not in `PDO`'s method table.
/// `pdo_hash_methods` builds them on that first lookup, once per
/// connection (`dbh->cls_methods[PDO_DBH_DRIVER_METHOD_KIND_DBH]`: shared
/// by the objects of a persistent connection and destroyed with it), as
/// functions with `scope = pdo_dbh_ce`, no module and
/// `ZEND_ACC_DEPRECATED` with the 8.5 message; being distinct function
/// objects per connection, an observer reports their `init` for every
/// connection. Only the `SQLite` driver has any (`get_driver_methods`), so
/// on other `PDO`s the legacy `sqlite*` methods do not exist at all
/// (`method_exists()`, `is_callable()`, "Call to undefined method") and a
/// subclass may declare methods of those names with any signature.
pub(crate) fn pdo_driver_method(vm: &mut Vm, o: &Obj, name: &ZStr) -> Option<Rc<Method>> {
    let p = pdo_of(o)?;
    let pdo = vm.find_class(b"PDO")?;
    let built = p
        .driver_methods()
        .and_then(|t| t.downcast::<Vec<Rc<Method>>>().ok())
        // A persistent connection outlives the VM whose `PDO` class scoped
        // its table: the table is rebuilt for the current one.
        .filter(|t| {
            t.first()
                .is_some_and(|m| m.scope.upgrade().is_some_and(|c| Rc::ptr_eq(&c, &pdo)))
        });
    let table = if let Some(t) = built {
        t
    } else {
        p.sqlite()?;
        let t: Rc<Vec<Rc<Method>>> = Rc::new(
            SQLITE_DBH_METHODS
                .iter()
                .map(|&(sig, h)| {
                    native_method(&pdo, sig, acc::PUBLIC | acc::DEPRECATED | acc::NO_MODULE, h)
                })
                .collect(),
        );
        p.set_driver_methods(t.clone());
        t
    };
    let n = name.as_bytes();
    table
        .iter()
        .find(|m| m.name.as_bytes().eq_ignore_ascii_case(n))
        .cloned()
}

/// The legacy driver methods, found only on a `PDO` connected to `SQLite`
/// ([`pdo_driver_method`]); the engine has already reported their
/// deprecation. A callable resolved while the connection was `SQLite` may
/// still be called after the handle changed, hence the check.
fn legacy(vm: &mut Vm, a: &Args, name: &str) -> VmResult<PdoSqliteDbh> {
    let (o, p) = this_pdo(a);
    let Some(h) = p.sqlite() else {
        return Err(vm.throw(
            "Error",
            &format!(
                "Call to undefined method {}::{name}()",
                o.class_name().to_string_lossy()
            ),
        ));
    };
    Ok(h)
}

/// `Z_PARAM_FUNC` of the legacy methods (checked after the deprecation,
/// like the engine does for `ZEND_ACC_DEPRECATED` functions).
fn legacy_callable(vm: &mut Vm, a: &Args, n: usize, method: &str) -> VmResult<Value> {
    let cb = a.at(n);
    if vm.is_callable(&cb) {
        return Ok(bind_callable(vm, cb));
    }
    let name = a
        .func
        .as_ref()
        .and_then(|f| f.params.get(n))
        .map_or_else(String::new, |p| p.name.to_string_lossy());
    let why = vm.callable_error_message(&cb);
    Err(vm.throw(
        "TypeError",
        &format!(
            "PDO::{method}(): Argument #{} (${name}) must be a valid callback, {why}",
            n + 1
        ),
    ))
}

fn sqlite_create_function(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let m = "sqliteCreateFunction";
    let h = legacy(vm, a, m)?;
    let cb = legacy_callable(vm, a, 1, m)?;
    let name = a.str(0);
    let argc = if a.has(2) { a.int(2) } else { -1 };
    Ok(Value::Bool(h.create_function(
        name.as_bytes(),
        cb,
        argc,
        a.int(3),
    )))
}

fn sqlite_create_aggregate(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let m = "sqliteCreateAggregate";
    let h = legacy(vm, a, m)?;
    let step = legacy_callable(vm, a, 1, m)?;
    let fini = legacy_callable(vm, a, 2, m)?;
    let name = a.str(0);
    let argc = if a.has(3) { a.int(3) } else { -1 };
    Ok(Value::Bool(h.create_aggregate(
        name.as_bytes(),
        step,
        fini,
        argc,
    )))
}

fn sqlite_create_collation(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let m = "sqliteCreateCollation";
    let h = legacy(vm, a, m)?;
    let cb = legacy_callable(vm, a, 1, m)?;
    let name = a.str(0);
    Ok(Value::Bool(h.create_collation(name.as_bytes(), cb)))
}

fn const_value(v: ConstValue) -> Value {
    match v {
        ConstValue::Int(i) => Value::Int(i),
        ConstValue::Str(s) => Value::from(s),
    }
}

/// `dbh_get_gc`: the default statement constructor arguments.
fn pdo_gc(p: &Pdo, v: &mut php_vm::gc::GcVisitor<'_>) {
    for x in p.gc_values() {
        v.value(&x);
    }
}

/// Registers `PDOException`, `PDO`, `Pdo\Sqlite` and `pdo_drivers()`.
#[allow(clippy::too_many_lines)] // one declarative class table
pub fn register(vm: &mut Vm) {
    php_vm::gc::register_traverse_with::<Pdo>(pdo_gc);
    ClassBuilder::new("PDOException")
        .extends(vm, "RuntimeException")
        .prop("code", acc::PROTECTED, None, Some(Value::Int(0)))
        .prop("errorInfo", acc::PUBLIC, Some("?array"), Some(Value::Null))
        .register(vm);

    let mut pdo = ClassBuilder::new("PDO")
        .flags(class_flags::NOT_SERIALIZABLE | class_flags::NO_CLONE)
        .hooks(ClassHooks {
            create: Some(pdo_create),
            extra_method: Some(pdo_driver_method),
            ..Default::default()
        });
    for (name, v) in pdo_class_constants() {
        pdo = pdo.constant(name, const_value(v));
    }
    #[cfg(feature = "mysql")]
    for &(name, v) in php_pdo::mysql::PDO_MYSQL_CLASS_CONSTANTS {
        let msg = format!("use Pdo\\Mysql::{name} instead");
        pdo = pdo.deprecated_untyped_constant(&format!("MYSQL_{name}"), Value::Int(v), "8.5", &msg);
    }
    for &(name, new, v) in php_sqlite::constants::PDO_SQLITE_DEPRECATED_ALIASES {
        let msg = format!("use Pdo\\Sqlite::{new} instead");
        pdo = pdo.deprecated_untyped_constant(name, Value::Int(v), "8.5", &msg);
    }
    let pub_ = acc::PUBLIC;
    pdo.method(
        "__construct(#[\\SensitiveParameter] string $dsn, ?string $username = null, #[\\SensitiveParameter] ?string $password = null, ?array $options = null)",
        pub_,
        construct,
    )
    .method(
        "connect(#[\\SensitiveParameter] string $dsn, ?string $username = null, #[\\SensitiveParameter] ?string $password = null, ?array $options = null): static",
        pub_ | acc::STATIC,
        connect,
    )
    .method("beginTransaction(): bool", pub_, begin_transaction)
    .method("commit(): bool", pub_, commit)
    .method("errorCode(): ?string", pub_, error_code)
    .method("errorInfo(): array", pub_ | acc::PURE, error_info)
    .method("exec(string $statement): int|false", pub_, exec)
    .method("getAttribute(int $attribute): mixed", pub_, get_attribute)
    .method(
        "getAvailableDrivers(): array",
        pub_ | acc::STATIC,
        get_available_drivers,
    )
    .method("inTransaction(): bool", pub_, in_transaction)
    .method(
        "lastInsertId(?string $name = null): string|false",
        pub_,
        last_insert_id,
    )
    .method(
        "prepare(string $query, array $options = []): PDOStatement|false",
        pub_,
        prepare,
    )
    .method(
        "query(string $query, ?int $fetchMode = null, mixed ...$fetchModeArgs): PDOStatement|false",
        pub_,
        query,
    )
    .method(
        "quote(string $string, int $type = PDO::PARAM_STR): string|false",
        pub_,
        quote,
    )
    .method("rollBack(): bool", pub_, roll_back)
    .method(
        "setAttribute(int $attribute, mixed $value): bool",
        pub_,
        set_attribute,
    )
    .register(vm);
    for (name, replacement) in LEGACY_METHODS {
        vm.builtin_deprecations.insert(
            ZStr::from(name.to_ascii_lowercase()),
            format!(" since 8.5, use {replacement}() instead").into_bytes(),
        );
    }

    #[cfg(feature = "mysql")]
    {
        let mut my = ClassBuilder::new("Pdo\\Mysql")
            .extends(vm, "PDO")
            .flags(class_flags::NOT_SERIALIZABLE | class_flags::NO_CLONE);
        for &(name, v) in php_pdo::mysql::PDO_MYSQL_CLASS_CONSTANTS {
            my = my.constant(name, Value::Int(v));
        }
        my.method("getWarningCount(): int", pub_, mysql_get_warning_count)
            .register(vm);
    }

    let mut sq = ClassBuilder::new("Pdo\\Sqlite")
        .extends(vm, "PDO")
        .flags(class_flags::NOT_SERIALIZABLE | class_flags::NO_CLONE);
    for &(name, v) in php_sqlite::constants::PDO_SQLITE_CLASS_CONSTANTS {
        sq = sq.constant(name, Value::Int(v));
    }
    sq.method(
        "createAggregate(string $name, callable $step, callable $finalize, int $numArgs = -1): bool",
        pub_,
        create_aggregate,
    )
    .method(
        "createCollation(string $name, callable $callback): bool",
        pub_,
        create_collation,
    )
    .method(
        "createFunction(string $function_name, callable $callback, int $num_args = -1, int $flags = 0): bool",
        pub_,
        create_function,
    )
    .method("loadExtension(string $name): void", pub_, load_extension)
    .method(
        "openBlob(string $table, string $column, int $rowid, ?string $dbname = \"main\", int $flags = Pdo\\Sqlite::OPEN_READONLY)",
        pub_,
        open_blob,
    )
    .method("setAuthorizer(?callable $callback): void", pub_, set_authorizer)
    .register(vm);

    vm.register_function("pdo_drivers(): array", pdo_drivers);
}
