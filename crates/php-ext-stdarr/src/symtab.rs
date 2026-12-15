// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The calling function's variables as php-stdarr's [`SymbolTable`]
//! (`zend_rebuild_symbol_table` for `extract()` / `compact()`).

use php_runtime::{Kind, RtResult, Value, ZStr};
use php_stdarr::symbols::{SymbolTable, VarSlot};
use php_vm::Vm;

/// Collects every string name reachable through `v` (stopping at cyclic
/// arrays, matching `compact()`).
fn collect_names(v: &Value, names: &mut Vec<ZStr>, seen: &mut Vec<usize>) {
    let v = v.deref();
    match v.kind() {
        Kind::Str(s) => names.push(s.clone()),
        Kind::Array(a) => {
            let id = a.addr();
            if seen.contains(&id) {
                return;
            }
            seen.push(id);
            for e in a.values() {
                collect_names(e, names, seen);
            }
            seen.pop();
        }
        _ => {}
    }
}

/// Snapshot of the caller's named variables read for `compact()`.
#[derive(Debug)]
pub struct Snapshot {
    vars: Vec<(ZStr, VarSlot)>,
}

impl Snapshot {
    /// Reads the variables `args` name from the C-ops caller's symbol table
    /// (`Vm::zend_caller_var`).
    #[must_use]
    pub fn of_zend_caller(vm: &mut Vm, args: &[Value]) -> Self {
        let mut names = Vec::new();
        let mut seen = Vec::new();
        for a in args {
            collect_names(a, &mut names, &mut seen);
        }
        let vars = names
            .into_iter()
            .map(|n| {
                let slot = zend_var_slot(vm.zend_caller_var(n.as_bytes()));
                (n, slot)
            })
            .collect();
        Snapshot { vars }
    }
}

/// [`VarSlot`] of a variable of a caller on C's ops.
fn zend_var_slot(v: Option<php_vm::zend_execute::ZendCallerVar>) -> VarSlot {
    use php_vm::zend_execute::ZendCallerVar as Z;
    match v {
        Some(Z::Defined(v)) => VarSlot::Defined(v),
        Some(Z::Undefined) => VarSlot::Undefined,
        Some(Z::Missing) | None => VarSlot::Missing,
    }
}

/// The symbol table of a caller on C's ops (`zend_rebuild_symbol_table`),
/// read and written variable by variable where the variables are: a
/// compiled variable in its slot (C's `IS_INDIRECT` entry), any other in
/// the table. Assignments honor typed-reference sources.
#[derive(Debug)]
pub struct ZendSymbols<'a> {
    pub vm: &'a mut Vm,
}

impl SymbolTable for ZendSymbols<'_> {
    fn lookup(&mut self, name: &ZStr) -> VarSlot {
        zend_var_slot(self.vm.zend_caller_var(name.as_bytes()))
    }

    fn assign(&mut self, name: &ZStr, value: Value) -> RtResult<()> {
        if let Some(php_vm::zend_execute::ZendCallerVar::Defined(v)) =
            self.vm.zend_caller_var(name.as_bytes())
        {
            if let Ok(r) = v.try_into_ref() {
                return self
                    .vm
                    .assign_ref_ex(&r, value, Some(false))
                    .map(|_| ())
                    .map_err(|t| self.vm.runtime_error_from(t));
            }
        }
        self.vm.zend_caller_var_set(name.as_bytes(), value, true);
        Ok(())
    }

    fn set(&mut self, name: &ZStr, value: Value) {
        self.vm.zend_caller_var_set(name.as_bytes(), value, false);
    }
}

impl SymbolTable for Snapshot {
    fn lookup(&mut self, name: &ZStr) -> VarSlot {
        self.vars
            .iter()
            .find(|(n, _)| n == name)
            .map_or(VarSlot::Missing, |(_, v)| v.clone())
    }

    // `compact()` only reads.
    fn assign(&mut self, _name: &ZStr, _value: Value) -> RtResult<()> {
        Ok(())
    }

    fn set(&mut self, _name: &ZStr, _value: Value) {}
}
