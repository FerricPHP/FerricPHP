// Derived from php-src Zend/zend_compile.c. Similarity metric to original: 3%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Nikita Popov <nikic@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The cases of `zend_eval_const_expr` a declaration's constant expression
//! folds beyond literals, constants and arrays ([`DeclMeta::try_fold`]):
//! class constants (`zend_try_ct_eval_class_const`), the binary and unary
//! operators, `>`/`>=`, `&&`/`||`, `??`, `?:`, an offset of a constant
//! array or string, and casts (`zend_try_ct_eval_cast`); and the classes a
//! file's compile binds early (the end of `zend_compile_class_decl`), whose
//! constants the rest of the file's declarations fold.
//! (ref: `Zend/zend_compile.c`)

use super::meta::DeclMeta;
use super::FxMap;
use crate::ast::{BinaryOp, CastKind, ClassRef, Expr, MemberName, NameKind, UnaryOp};
use crate::class::{ClassDecl, ClassKind, ConstDecl, ConstExpr};
use crate::zend_op::op;
use php_runtime::{ArrayKey, CollectingContext, Kind, Value, ZArray, ZStr};
use std::rc::Rc;

/// `CG(class_table)` as `zend_try_ct_eval_class_const` and the early
/// binding at the end of `zend_compile_class_decl` see it: the classes
/// declared before the file is compiled. Absent where the compile may not
/// substitute another class's constant (`ZEND_COMPILE_NO_CONSTANT_SUBSTITUTION`,
/// set while opcache compiles a file), where the file binds no class early
/// either (`ZEND_COMPILE_DELAYED_BINDING`).
#[derive(Clone)]
pub(crate) struct CtClassTable {
    /// The value class `lc`'s constant `name` is substituted by, where
    /// `zend_verify_ct_const_access` allows it and the value is one
    /// ([`substitutable`]).
    pub(crate) constant: ConstantLookup,
    /// Whether class `lc` is in the table.
    pub(crate) has_class: ClassLookup,
    /// Whether a declaration whose parent is in the table is bound early
    /// (`zend_try_early_bind`), with the declaration's index in the unit's
    /// declaration table.
    pub(crate) early_binds: EarlyBindLookup,
}

/// [`CtClassTable::constant`]: (lower-case class name, constant name).
pub(crate) type ConstantLookup = Rc<dyn Fn(&[u8], &[u8]) -> Option<Value>>;
/// [`CtClassTable::has_class`]: a lower-case class name.
pub(crate) type ClassLookup = Rc<dyn Fn(&[u8]) -> bool>;
/// [`CtClassTable::early_binds`]: a declaration and its index.
pub(crate) type EarlyBindLookup = Rc<dyn Fn(&ClassDecl, usize) -> bool>;

impl std::fmt::Debug for CtClassTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CtClassTable")
    }
}

/// An answer of [`CtClassTable`] or of the user constants
/// ([`crate::compiler::CtUserConstants`]) a unit's compile used, kept with
/// the unit:
/// a cache serving the unit again (the VM's script cache in a later
/// request, an include reused in the same one) asks again first, as
/// without opcache C compiles the file again and could fold otherwise.
#[derive(Debug, Clone)]
pub(crate) enum CtAsked {
    /// Whether class `lc` was in the table.
    Class(Box<[u8]>, bool),
    /// The value class `lc`'s constant `name` was substituted by.
    ClassConstant(Box<[u8]>, Box<[u8]>, Option<Value>),
    /// Whether the unit's class declaration at this index (in its
    /// declaration table) links to the classes declared before it.
    EarlyBinds(usize, bool),
    /// The value user constant `name` was substituted by
    /// ([`crate::vm::Vm::ct_user_constant`]).
    Constant(Box<[u8]>, Option<Value>),
}

impl CtAsked {
    /// Whether `self` asks what `other` does.
    fn same_question(&self, other: &CtAsked) -> bool {
        match (self, other) {
            (CtAsked::Class(a, _), CtAsked::Class(b, _))
            | (CtAsked::Constant(a, _), CtAsked::Constant(b, _)) => a == b,
            (CtAsked::ClassConstant(a, n, _), CtAsked::ClassConstant(b, m, _)) => a == b && n == m,
            (CtAsked::EarlyBinds(a, _), CtAsked::EarlyBinds(b, _)) => a == b,
            _ => false,
        }
    }

    /// Notes `self` in `log`, once per question.
    pub(crate) fn note(self, log: &std::cell::RefCell<Vec<CtAsked>>) {
        let mut log = log.borrow_mut();
        if !log.iter().any(|a| a.same_question(&self)) {
            log.push(self);
        }
    }
}

/// A class of the file being compiled that its compile bound early, as
/// `CG(class_table)` then holds it.
#[derive(Debug, Default)]
pub(crate) struct BoundClass {
    /// Its parent, in lower case.
    parent: Option<Vec<u8>>,
    /// Its own constants: the value each is substituted by, `None` where it
    /// is not (not public, deprecated, or not a [`substitutable`] value).
    consts: Vec<(ZStr, Option<Value>)>,
}

/// `array_is_const`: an array of at most 50 elements, none an object.
/// (`array_is_const_ex` recurses into the array itself rather than the
/// nested one, so one holding an array never is.)
fn array_is_const(a: &ZArray) -> bool {
    a.len() <= 50 && a.values().all(|v| v.ty() < php_runtime::ty::ARRAY)
}

/// The values `zend_try_ct_eval_class_const` substitutes: a scalar
/// (`Z_TYPE_P(c) < IS_ARRAY`) or an array [`array_is_const`] accepts.
pub(crate) fn substitutable(v: &Value) -> bool {
    v.ty() < php_runtime::ty::ARRAY || v.as_array().is_some_and(array_is_const)
}

/// Makes the interned strings of `v`, a value substituted from another
/// unit's constant, permanent ([`ZStr::permanentize`]): the unit compiled
/// now holds them, and a cache may keep it past the request, while they may
/// be literals of a unit that declared nothing, which the request frees.
pub(crate) fn keep_past_request(v: &Value) {
    if let Some(s) = v.as_str() {
        ZStr::permanentize(s);
    } else if let Some(a) = v.as_array() {
        for (k, v) in a {
            if let php_runtime::KeyRef::Str(s) = k.kind() {
                ZStr::permanentize(s);
            }
            if let Some(s) = v.as_str() {
                ZStr::permanentize(s);
            }
        }
    }
}

/// A copy of `v`, a substituted value, sharing nothing counted with it: what
/// a cache keeps to compare a later answer with ([`CtAsked`]) must be no
/// holder of the constant's array or string, as C keeps none
/// (`debug_zval_dump` shows their refcounts).
pub(crate) fn detached(v: &Value) -> Value {
    match v.kind() {
        Kind::Str(s) if s.is_counted() => Value::Str(ZStr::from(s.as_bytes())),
        Kind::Array(a) => {
            let mut t = php_runtime::HashTable::with_capacity(a.len());
            for (k, v) in a {
                t.insert(k.clone(), detached(v));
            }
            Value::Array(ZArray::from_table(t))
        }
        _ => v.clone(),
    }
}

/// `ZEND_ACC_DEPRECATED` of a declared constant (`#[\Deprecated]`).
fn deprecated(c: &ConstDecl) -> bool {
    c.flags & crate::func::flags::DEPRECATED != 0
        || c.attributes
            .iter()
            .any(|a| a.name.eq_ignore_ascii_case(b"Deprecated"))
}

/// The value a fetch of a declared constant is substituted by
/// (`zend_try_ct_eval_class_const` of a public constant): its expression
/// folded to a [`substitutable`] value, unless it is deprecated.
pub(crate) fn declared_const_value(c: &ConstDecl) -> Option<Value> {
    match &c.value {
        ConstExpr::Value(v) if !deprecated(c) && substitutable(v) => Some(v.clone()),
        _ => None,
    }
}

/// `zend_get_class_fetch_type` of a class name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FetchType {
    Default,
    SelfClass,
    Parent,
    Static,
}

impl DeclMeta {
    /// `zend_is_scope_known`: not in a closure (which may be rebound) nor a
    /// trait (whose `self` is the using class).
    fn ct_scope_known(&self) -> bool {
        self.closure_depth == 0
            && !self.in_closure_op_array
            && self.current_class().is_none_or(|c| !c.is_trait)
    }

    /// `ZEND_AST_CLASS_CONST` of `zend_eval_const_expr`: the class a name,
    /// the constant's name a string, then `zend_try_ct_eval_class_const`.
    pub(super) fn ct_eval_class_const(&self, class: &ClassRef, name: &MemberName) -> Option<Value> {
        // (`ZEND_COMPILE_NO_PERSISTENT_CONSTANT_SUBSTITUTION`, which C checks
        // once the class is known, substitutes none.)
        if self.no_const_subst {
            return None;
        }
        let name = match name {
            MemberName::Ident(id) => ZStr::from(&id.name[..]),
            MemberName::Expr(e) => self.try_fold(e)?.as_str()?.clone(),
        };
        let ClassRef::Name(n) = class else {
            return None;
        };
        let fetch = if n.kind == NameKind::Unqualified {
            let w: &[u8] = &n.name;
            if w.eq_ignore_ascii_case(b"self") {
                FetchType::SelfClass
            } else if w.eq_ignore_ascii_case(b"parent") {
                FetchType::Parent
            } else if w.eq_ignore_ascii_case(b"static") {
                FetchType::Static
            } else {
                FetchType::Default
            }
        } else {
            FetchType::Default
        };
        let resolved = (fetch == FetchType::Default).then(|| self.resolve_class_name(n));
        // `class_name_refers_to_active_ce`: the class's own constants, those
        // declared above (`CG(active_class_entry)->constants_table`); none of
        // a trait's (`zend_verify_ct_const_access`).
        if let Some(active) = self.current_class() {
            let refers = match &resolved {
                None => fetch == FetchType::SelfClass && self.ct_scope_known(),
                Some(r) => r.eq_ignore_ascii_case(active.name.as_bytes()),
            };
            if refers {
                if active.is_trait {
                    return None;
                }
                return active
                    .ct_consts
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| v.clone());
            }
        }
        let resolved = resolved?;
        let table = self.class_table.as_ref()?;
        let lc = resolved.to_ascii_lowercase();
        self.class_table_const(table, &lc, name.as_bytes())
    }

    /// Constant `name` of class `lc` in `CG(class_table)`: one this file
    /// bound early (its own constants, else its parent's), else one
    /// declared before.
    fn class_table_const(&self, table: &CtClassTable, lc: &[u8], name: &[u8]) -> Option<Value> {
        let mut lc = lc;
        while let Some(b) = self.bound_classes.get(lc) {
            if let Some((_, v)) = b.consts.iter().find(|(n, _)| n.as_bytes() == name) {
                return v.clone();
            }
            lc = b.parent.as_deref()?;
        }
        (table.constant)(lc, name)
    }

    /// The end of `zend_compile_class_decl`: a top-level class (or
    /// interface) with no interfaces, no traits and a parent, if any,
    /// already in `CG(class_table)` that `zend_try_early_bind` can link, is
    /// added to the table while compiling, so the declarations after it
    /// substitute its constants. An enum always has an interface; a trait's
    /// constants are never substituted.
    pub(crate) fn note_early_bound(&mut self, decl: &ClassDecl, index: usize, top_level: bool) {
        let Some(table) = &self.class_table else {
            return;
        };
        if !top_level
            || matches!(decl.kind, ClassKind::Trait | ClassKind::Enum)
            || !crate::decl_builder::can_early_bind(decl)
        {
            return;
        }
        let lc = decl.name.as_bytes().to_ascii_lowercase();
        // (A name in use: the class is declared when its statement runs,
        // which fails.)
        if self.bound_classes.contains_key(&lc) || (table.has_class)(&lc) {
            return;
        }
        let parent = decl
            .parent
            .as_ref()
            .map(|p| p.as_bytes().to_ascii_lowercase());
        if let Some(p) = &parent {
            let linked = self.bound_classes.contains_key(p)
                || ((table.has_class)(p) && (table.early_binds)(decl, index));
            if !linked {
                return;
            }
        }
        // `num_hooked_prop_variance_checks`: a `set` hook whose variance
        // waits on a class not declared yet keeps the class unbound.
        let declared = |n: &ZStr| {
            let n = n.as_bytes().to_ascii_lowercase();
            self.bound_classes.contains_key(&n) || (table.has_class)(&n)
        };
        let waits = decl.props.iter().any(|prop| {
            let value = prop
                .hooks
                .as_ref()
                .and_then(|hooks| hooks.set.as_ref())
                .and_then(|setter| setter.params.first())
                .and_then(|p| p.ty.as_ref());
            value.zip(prop.ty.as_ref()).is_some_and(|(value, ty)| {
                crate::classlink::hook_variance_unresolved(
                    ty,
                    value,
                    decl.name.as_bytes(),
                    declared,
                )
            })
        });
        if waits {
            return;
        }
        let consts = decl
            .consts
            .iter()
            .map(|c| {
                let public = c.flags & crate::func::flags::VISIBILITY == crate::func::flags::PUBLIC;
                (
                    c.name.clone(),
                    public.then(|| declared_const_value(c)).flatten(),
                )
            })
            .collect();
        self.bound_classes.insert(lc, BoundClass { parent, consts });
    }

    /// `ZEND_AST_BINARY_OP` (`zend_try_ct_eval_binary_op`), `ZEND_AST_GREATER`
    /// and `ZEND_AST_GREATER_EQUAL` (`zend_ct_eval_greater`), `ZEND_AST_AND`
    /// and `ZEND_AST_OR`, and `ZEND_AST_COALESCE`.
    pub(super) fn ct_eval_binary(&self, bop: BinaryOp, left: &Expr, right: &Expr) -> Option<Value> {
        match bop {
            BinaryOp::BoolAnd | BinaryOp::BoolOr => {
                let or = bop == BinaryOp::BoolOr;
                let a = ct_is_true(&self.try_fold(left)?)?;
                if a == or {
                    return Some(Value::Bool(or));
                }
                let b = ct_is_true(&self.try_fold(right)?)?;
                Some(Value::Bool(if or { a || b } else { a && b }))
            }
            BinaryOp::Coalesce => {
                let a = self.try_fold(left)?;
                if a.ty() == php_runtime::ty::NULL {
                    self.try_fold(right)
                } else {
                    Some(a)
                }
            }
            _ => {
                let (opcode, swap) = crate::zend_compile::binary_opcode(bop)?;
                let a = self.try_fold(left)?;
                let b = self.try_fold(right)?;
                let (a, b) = if swap { (b, a) } else { (a, b) };
                crate::zend_compile::ct_eval_quiet(opcode, &a, &b, self.precision)
            }
        }
    }

    /// `ZEND_AST_UNARY_OP` (`zend_try_ct_eval_unary_op`) and
    /// `ZEND_AST_UNARY_PLUS`/`ZEND_AST_UNARY_MINUS` (`zend_try_ct_eval_unary_pm`:
    /// a multiplication by 1 or -1).
    pub(super) fn ct_eval_unary(&self, uop: UnaryOp, e: &Expr) -> Option<Value> {
        let v = self.try_fold(e)?;
        match uop {
            UnaryOp::Minus | UnaryOp::Plus => {
                let sign = if uop == UnaryOp::Minus { -1 } else { 1 };
                crate::zend_compile::ct_eval_quiet(op::MUL, &v, &Value::Int(sign), self.precision)
            }
            UnaryOp::Not => Some(Value::Bool(!ct_is_true(&v)?)),
            UnaryOp::BitNot => crate::zend_compile::ct_eval_bw_not(&v),
        }
    }

    /// `ZEND_AST_CONDITIONAL`: the branch the condition picks (`?:` its
    /// condition when true), folded.
    pub(super) fn ct_eval_conditional(
        &self,
        cond: &Expr,
        then: Option<&Expr>,
        else_: &Expr,
    ) -> Option<Value> {
        let c = self.try_fold(cond)?;
        if ct_is_true(&c)? {
            match then {
                Some(t) => self.try_fold(t),
                None => Some(c),
            }
        } else {
            self.try_fold(else_)
        }
    }

    /// `ZEND_AST_DIM`: an element of a constant array by an int or a string
    /// key (`zend_symtable_find`), or a byte of a constant string at an int
    /// offset or a numeric string one (`is_numeric_string(..., allow_errors
    /// = 1) == IS_LONG`) in range. Anything else, which may warn, is left to
    /// run time.
    pub(super) fn ct_eval_dim(&self, base: &Expr, index: &Expr) -> Option<Value> {
        let container = self.try_fold(base)?;
        let dim = self.try_fold(index)?;
        match container.kind() {
            Kind::Array(a) => {
                let key = match dim.kind() {
                    Kind::Int(i) => ArrayKey::Int(*i),
                    Kind::Str(s) => ArrayKey::from_zstr(s),
                    _ => return None,
                };
                a.get(&key).cloned()
            }
            Kind::Str(s) => {
                let offset = match dim.kind() {
                    Kind::Int(i) => *i,
                    Kind::Str(d) => {
                        match php_runtime::numeric::is_numeric_string(d.as_bytes(), true) {
                            Some(php_runtime::numeric::Number::Int(i)) => i,
                            _ => return None,
                        }
                    }
                    _ => return None,
                };
                let byte = usize::try_from(offset)
                    .ok()
                    .and_then(|o| s.as_bytes().get(o))?;
                Some(Value::Str(ZStr::from_byte(*byte)))
            }
            _ => None,
        }
    }

    /// `ZEND_AST_CAST` (`zend_try_ct_eval_cast`): not of a NAN (which warns),
    /// nor to int of a float out of range, nor to string of a float (its text
    /// is the run-time `precision`'s) or an array, nor to object.
    pub(super) fn ct_eval_cast(&self, kind: CastKind, e: &Expr) -> Option<Value> {
        let v = self.try_fold(e)?;
        if let Kind::Float(d) = v.kind() {
            if d.is_nan() {
                return None;
            }
        }
        let mut ctx = CollectingContext::new();
        let r = match kind {
            CastKind::Bool => Value::Bool(ct_is_true(&v)?),
            CastKind::Int => {
                if let Kind::Float(d) = v.kind() {
                    // `ZEND_DOUBLE_FITS_LONG`.
                    #[allow(clippy::cast_precision_loss)]
                    if *d >= i64::MAX as f64 || *d < i64::MIN as f64 {
                        return None;
                    }
                }
                Value::Int(v.to_long(&mut ctx).ok()?)
            }
            CastKind::Float => Value::Float(v.to_double(&mut ctx).ok()?),
            CastKind::String => {
                if v.ty_in(php_runtime::tymask::ARRAY | php_runtime::tymask::DOUBLE) {
                    return None;
                }
                Value::Str(v.to_zstr(&mut ctx).ok()?)
            }
            // `convert_to_array`: an array stays, null is the empty array, a
            // scalar its only element.
            CastKind::Array => match v.kind() {
                Kind::Array(_) => v,
                Kind::Null => Value::Array(ZArray::new()),
                _ => {
                    let mut a = ZArray::with_capacity(1);
                    a.make_mut().push(v).ok()?;
                    Value::Array(a)
                }
            },
            CastKind::Object | CastKind::Unset => return None,
        };
        ctx.diagnostics.is_empty().then_some(r)
    }
}

/// `zend_is_true` of a constant: `None` where it would warn (a NAN).
fn ct_is_true(v: &Value) -> Option<bool> {
    let mut ctx = CollectingContext::new();
    let b = v.to_bool(&mut ctx).ok()?;
    ctx.diagnostics.is_empty().then_some(b)
}

/// The early-bound classes of a compile, by lower-case name.
pub(crate) type BoundClasses = FxMap<Vec<u8>, BoundClass>;

#[cfg(test)]
mod tests {
    use super::{array_is_const, substitutable};
    use php_runtime::{Value, ZArray};

    #[test]
    fn array_is_const_takes_up_to_50_scalars_and_no_nested_array() {
        let flat = |n: i64| {
            let mut a = ZArray::new();
            for i in 0..n {
                a.make_mut().push(Value::Int(i)).unwrap();
            }
            a
        };
        assert!(array_is_const(&flat(50)));
        assert!(!array_is_const(&flat(51)));
        let mut nested = flat(1);
        nested.make_mut().push(Value::Array(flat(1))).unwrap();
        assert!(!array_is_const(&nested));
        assert!(substitutable(&Value::Array(flat(2))));
        assert!(substitutable(&Value::Null));
        assert!(!substitutable(&Value::Array(nested)));
    }
}
