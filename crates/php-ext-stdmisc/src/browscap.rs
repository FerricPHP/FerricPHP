// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `get_browser()` (`ext/standard/browscap.c`): loads the `browscap` INI
//! file once and matches user agents with [`php_stdmisc::browscap`].

use php_runtime::{Kind, Owned, Value, ZArray, ZStr};
use php_stdmisc::browscap::{Browscap, LoadDiagnostic};
use php_support::ini::{parse_ini, EnvHooks, IniParserCallback, IniScalar, ScannerMode};
use php_vm::class::Class;
use php_vm::ext::{Args, ModuleBuilder, VmResult};
use php_vm::Vm;
use std::cell::RefCell;
use std::rc::Rc;

/// `E_CORE_ERROR`.
const E_CORE_ERROR: i64 = 16;
/// `E_CORE_WARNING`.
const E_CORE_WARNING: i64 = 32;

/// Cached `browscap` INI path, the `IniRegistry::generation()` it was
/// validated at, and its parsed table (`None` when unset or unreadable).
struct CachedBrowscap {
    generation: u64,
    file: Vec<u8>,
    table: Option<Rc<Browscap>>,
}

thread_local! {
    /// The data read from the `browscap` file (`global_bdata`), cached by
    /// INI generation and file path.
    static DATA: RefCell<Option<CachedBrowscap>> = const { RefCell::new(None) };
    /// Cached `stdClass` descriptor for the current `Vm` / INI generation
    /// (cleared at request shutdown so `Rc<Class>` never outlives a request).
    static STDCLASS: RefCell<Option<(u64, Rc<Class>)>> = const { RefCell::new(None) };
}

/// `php_browscap_parser_cb` over the INI parser callbacks.
struct Loader(Browscap);

impl IniParserCallback for Loader {
    fn section(&mut self, name: &[u8]) {
        self.0.section(name);
    }

    fn entry(&mut self, key: &[u8], value: Option<IniScalar>) {
        if let Some(v) = value {
            self.0.entry_owned(key, v.into_bytes());
        }
    }

    // `ZEND_INI_PARSER_POP_ENTRY` is ignored.
    fn pop_entry(&mut self, _key: &[u8], _value: IniScalar, _offset: &[u8]) {}
}

/// `browscap_read_file` (`ZEND_INI_SCANNER_RAW`); `None` when the file
/// cannot be opened.
fn read_file(vm: &mut Vm, file: &[u8]) -> VmResult<Option<Rc<Browscap>>> {
    let name = php_runtime::message::text(file).into_owned();
    let Ok(data) = std::fs::read(&name) else {
        vm.raise(
            E_CORE_WARNING,
            &format!("Cannot open \"{name}\" for reading"),
        )?;
        return Ok(None);
    };
    let mut table = php_memlimit::persistent(|| {
        let mut loader = Loader(Browscap::new());
        let _ = parse_ini(&data, &name, ScannerMode::Raw, &mut EnvHooks, &mut loader);
        loader.0
    });
    for d in std::mem::take(&mut table.diagnostics) {
        match d {
            LoadDiagnostic::LongPattern(n) => vm.php_warning(&format!(
                "Skipping excessively long pattern of length {n}"
            ))?,
            LoadDiagnostic::SelfParent(section) => vm.raise(
                E_CORE_ERROR,
                &format!(
                    "Invalid browscap ini file: 'Parent' value cannot be same as the section name: {} (in file {name})",
                    php_runtime::message::text(&section)
                ),
            )?,
        }
    }
    Ok(Some(php_memlimit::persistent(|| Rc::new(table))))
}

/// The loaded table for the current `browscap` INI directive, reading it on
/// first use. Cached by `vm.ini.generation()` so repeat calls avoid INI
/// lookup and path comparison.
#[inline]
fn load_table(vm: &mut Vm) -> VmResult<Option<Rc<Browscap>>> {
    let generation = vm.ini.generation();
    let hit = DATA.with(|d| {
        let borrow = d.borrow();
        let cached = borrow.as_ref()?;
        (cached.generation == generation).then(|| cached.table.clone())
    });
    if let Some(table) = hit {
        return Ok(table);
    }
    load_table_slow(vm, generation)
}

#[cold]
#[inline(never)]
fn load_table_slow(vm: &mut Vm, generation: u64) -> VmResult<Option<Rc<Browscap>>> {
    let file = vm.ini.get("browscap").unwrap_or_default();
    if file.is_empty() {
        DATA.with(|d| {
            let mut b = d.borrow_mut();
            if let Some(c) = b.as_mut() {
                if c.file.is_empty() {
                    c.generation = generation;
                    return;
                }
            }
            php_memlimit::persistent(|| {
                *b = Some(CachedBrowscap {
                    generation,
                    file: Vec::new(),
                    table: None,
                });
            });
        });
        return Ok(None);
    }
    let same_file = DATA.with(|d| {
        let mut b = d.borrow_mut();
        if let Some(c) = b.as_mut() {
            if c.file.as_slice() == file {
                c.generation = generation;
                return Some(c.table.clone());
            }
        }
        None
    });
    if let Some(table) = same_file {
        return Ok(table);
    }
    let file_owned = file.to_vec();
    let table = read_file(vm, &file_owned)?;
    DATA.with(|d| {
        php_memlimit::persistent(|| {
            *d.borrow_mut() = Some(CachedBrowscap {
                generation,
                file: file_owned,
                table: table.clone(),
            });
        });
    });
    Ok(table)
}

/// Cached `stdClass` lookup for direct `ObjectData.dynamic` materialization.
#[inline]
fn stdclass(vm: &mut Vm) -> VmResult<Rc<Class>> {
    let generation = vm.ini.generation();
    if let Some(cls) = STDCLASS.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|(g, _)| *g == generation)
            .map(|(_, cls)| Rc::clone(cls))
    }) {
        return Ok(cls);
    }
    let Some(cls) = vm.classes.get(b"stdclass").cloned() else {
        return Err(vm.throw("Error", "Class \"stdClass\" not found"));
    };
    STDCLASS.with(|c| *c.borrow_mut() = Some((generation, Rc::clone(&cls))));
    Ok(cls)
}

/// `$_SERVER['HTTP_USER_AGENT']`.
fn server_user_agent(vm: &Vm) -> Option<Value> {
    match vm.globals.symtab_get(b"_SERVER")?.deref().into_owned() {
        Owned::Array(a) => a.get_str(b"HTTP_USER_AGENT").map(Value::deref),
        _ => None,
    }
}

/// `get_browser(?string $user_agent = null, bool $return_array = false)`.
///
/// # Observability invariants
/// - Checks `browscap` INI directive and file readability before inspecting
///   `$user_agent` or arming JIT `$_SERVER`, matching `php_get_browser()`.
/// - `Browscap::lookup_table` builds a raw-string-keyed `HashTable` directly
///   (preserving numeric string keys, `browser_name_pattern` original case,
///   `browser_name_regex` lowercased form, parent-chain cycle cap, and
///   child-overrides-parent key order).
/// - When `!$return_array`, attaches the string-keyed `HashTable` directly to
///   a fresh `stdClass`'s `ObjectData.dynamic` (`object_and_properties_init`),
///   which is safe because `stdClass` has no declared properties, hooks, or
///   visibility restrictions.
#[allow(clippy::single_match_else)] // php_get_browser's two-level fallback
fn get_browser(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let return_array = a.has(1) && a.bool(1);
    let Some(table) = load_table(vm)? else {
        vm.php_warning("browscap ini directive not set")?;
        return Ok(Value::Bool(false));
    };
    let opt_agent = a.opt_ref(0);
    let owned_agent: ZStr;
    let agent_bytes: &[u8] = match opt_agent.as_deref() {
        Some(v) => match v.kind() {
            Kind::Str(s) => s.as_bytes(),
            _ => {
                owned_agent = vm.value_to_string(v)?;
                owned_agent.as_bytes()
            }
        },
        None => {
            // `php_get_browser()`: `zend_is_auto_global()` creates a
            // still-armed JIT `$_SERVER` first.
            vm.is_auto_global(b"_SERVER");
            match server_user_agent(vm) {
                Some(v) => {
                    owned_agent = vm.value_to_string(&v)?;
                    owned_agent.as_bytes()
                }
                None => {
                    vm.php_warning(
                        "HTTP_USER_AGENT variable is not set, cannot determine user agent name",
                    )?;
                    return Ok(Value::Bool(false));
                }
            }
        }
    };
    let Some(caps) = table.lookup_table(agent_bytes) else {
        return Ok(Value::Bool(false));
    };
    if return_array {
        return Ok(Value::Array(ZArray::from_table(caps)));
    }
    let cls = stdclass(vm)?;
    let o = php_vm::object::new_object_from_defaults_fast(cls, &[], true);
    *php_vm::object::data(&o).dynamic.borrow_mut() = Some(ZArray::from_table(caps));
    Ok(Value::Object(o))
}

/// Registers `get_browser()`.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.function_static(
        "get_browser(?string $user_agent = null, bool $return_array = false): object|array|false",
        get_browser,
    )
    .on_request_shutdown(|_| {
        STDCLASS.with(|c| *c.borrow_mut() = None);
    });
}
