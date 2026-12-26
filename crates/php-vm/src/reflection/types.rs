// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `ReflectionType`, `ReflectionNamedType`, `ReflectionUnionType`,
//! `ReflectionIntersectionType` and the php-src view of type declarations
//! (`zend_type`).

use super::{new_refl, this_refl, Refl, PRIV, PUB};
use crate::builtins::classbuilder::ClassBuilder;
use crate::class::{cflags, Class};
use crate::func::Args;
use crate::types::{mask, TypeDecl, TypeMember};
use crate::vm::{Vm, VmResult};
use php_runtime::{Value, ZArray, ZStr};
use std::rc::Rc;

/// An element of a type list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TypeElem {
    /// A class name.
    Class(ZStr),
    /// An intersection group.
    Inter(Vec<ZStr>),
}

/// A type in php-src form: a builtin type mask plus a list of class names /
/// intersection groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ZType {
    /// `MAY_BE_*` bits (`crate::types::mask`, without `ITERABLE`).
    pub mask: u32,
    /// Class names and intersection groups.
    pub names: Vec<TypeElem>,
    /// A pure intersection type (`A&B`): `names` are its members.
    pub intersection: bool,
    /// `iterable` (BC: displayed as `iterable`).
    pub iterable: bool,
}

impl ZType {
    /// Converts the VM's type declaration.
    pub fn from_decl(t: &TypeDecl) -> Self {
        let mut z = ZType {
            mask: t.mask & !mask::ITERABLE,
            names: Vec::new(),
            intersection: false,
            iterable: false,
        };
        if t.pure_intersection && t.mask & mask::NULL == 0 {
            if let Some(g) = t.intersections.first() {
                z.names = g.iter().map(|n| TypeElem::Class(n.clone())).collect();
            }
            z.intersection = true;
            return z;
        }
        if t.members.is_empty() {
            for g in &t.intersections {
                z.names.push(TypeElem::Inter(g.clone()));
            }
            for c in &t.classes {
                z.names.push(TypeElem::Class(c.clone()));
            }
        } else {
            for member in &t.members {
                z.names.push(match *member {
                    TypeMember::Class(i) => TypeElem::Class(t.classes[i].clone()),
                    TypeMember::Intersection(i) => TypeElem::Inter(t.intersections[i].clone()),
                    TypeMember::Iterable => TypeElem::Class(ZStr::from("Traversable")),
                });
            }
        }
        if t.mask & mask::ITERABLE != 0 {
            if !t.has_classes() && t.mask & !(mask::ITERABLE | mask::NULL) == 0 {
                z.iterable = true;
            }
            if !z
                .names
                .iter()
                .any(|e| matches!(e, TypeElem::Class(c) if c.eq_ignore_ascii_case(b"Traversable")))
            {
                z.names.push(TypeElem::Class(ZStr::from("Traversable")));
            }
            z.mask |= mask::ARRAY;
        }
        z
    }

    /// A builtin-only type.
    pub fn simple(m: u32) -> Self {
        ZType {
            mask: m,
            names: Vec::new(),
            intersection: false,
            iterable: false,
        }
    }

    /// A single class type.
    pub fn class(n: ZStr) -> Self {
        ZType {
            mask: 0,
            names: vec![TypeElem::Class(n)],
            intersection: false,
            iterable: false,
        }
    }

    /// `ZEND_TYPE_ALLOW_NULL`.
    pub fn allows_null(&self) -> bool {
        self.mask & mask::NULL != 0
    }

    /// Whether the type is `mixed`.
    pub fn is_mixed(&self) -> bool {
        self.mask & mask::ANY == mask::ANY
    }

    /// `zend_type_to_string`.
    pub fn to_php(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.intersection {
            let s: Vec<String> = self
                .names
                .iter()
                .map(|e| match e {
                    TypeElem::Class(c) => c.to_string_lossy(),
                    TypeElem::Inter(g) => g
                        .iter()
                        .map(ZStr::to_string_lossy)
                        .collect::<Vec<_>>()
                        .join("&"),
                })
                .collect();
            parts.push(s.join("&"));
        } else {
            for e in &self.names {
                match e {
                    TypeElem::Class(c) => parts.push(c.to_string_lossy()),
                    TypeElem::Inter(g) => {
                        parts.push(format!(
                            "({})",
                            g.iter()
                                .map(ZStr::to_string_lossy)
                                .collect::<Vec<_>>()
                                .join("&")
                        ));
                    }
                }
            }
        }
        let m = self.mask;
        if m & mask::ANY == mask::ANY {
            parts.push("mixed".into());
            return parts.join("|");
        }
        let simple = [
            (mask::STATIC, "static"),
            (mask::CALLABLE, "callable"),
            (mask::OBJECT, "object"),
            (mask::ARRAY, "array"),
            (mask::STRING, "string"),
            (mask::LONG, "int"),
            (mask::DOUBLE, "float"),
        ];
        for (b, n) in simple {
            if m & b != 0 {
                parts.push(n.into());
            }
        }
        if m & mask::BOOL == mask::BOOL {
            parts.push("bool".into());
        } else if m & mask::FALSE != 0 {
            parts.push("false".into());
        } else if m & mask::TRUE != 0 {
            parts.push("true".into());
        }
        if m & mask::VOID != 0 {
            parts.push("void".into());
        }
        if m & mask::NEVER != 0 {
            parts.push("never".into());
        }
        let mut s = parts.join("|");
        if m & mask::NULL != 0 {
            if !s.is_empty() && !s.contains('|') && !s.contains('&') {
                return format!("?{s}");
            }
            if !s.is_empty() {
                s.push('|');
            }
            s.push_str("null");
        }
        s
    }

    /// `zend_named_reflection_type_to_string` (BC for `iterable`).
    pub fn to_named_string(&self) -> String {
        if self.iterable {
            return if self.allows_null() {
                "?iterable".into()
            } else {
                "iterable".into()
            };
        }
        self.to_php()
    }

    /// `get_type_kind`: 0 named, 1 union, 2 intersection.
    pub fn kind(&self) -> u8 {
        if self.intersection {
            return 2;
        }
        let without_null = self.mask & !mask::NULL;
        if self.names.len() > 1 || self.names.iter().any(|e| matches!(e, TypeElem::Inter(_))) {
            return 1;
        }
        if !self.names.is_empty() {
            if self.iterable {
                return 0;
            }
            return u8::from(without_null != 0);
        }
        if without_null == mask::BOOL || self.mask & mask::ANY == mask::ANY {
            return 0;
        }
        u8::from(without_null & without_null.wrapping_sub(1) != 0)
    }
}

/// The declaration a reflection type object holds. Nearly every one is
/// builtin types alone or one class: a [`TypeDecl`] for them was three
/// lists, two of them allocated, and made the state of every reflection
/// object as large as a declaration.
#[derive(Clone)]
pub(crate) enum TypeState {
    /// Builtin types alone (the mask).
    Mask(u32),
    /// One class name, with the mask's types.
    Class(u32, ZStr),
    /// Any other.
    Decl(Box<TypeDecl>),
}

impl TypeState {
    /// The state of declaration `t`.
    fn of(t: TypeDecl) -> Self {
        match plain(&t) {
            Some(Plain::Mask) => TypeState::Mask(t.mask),
            Some(Plain::Class(c)) => TypeState::Class(t.mask, c.clone()),
            None => TypeState::Decl(Box::new(t)),
        }
    }

    /// Its builtin types.
    fn mask(&self) -> u32 {
        match self {
            TypeState::Mask(m) | TypeState::Class(m, _) => *m,
            TypeState::Decl(t) => t.mask,
        }
    }

    /// It in php-src form.
    fn to_ztype(&self) -> ZType {
        let names = match self {
            TypeState::Mask(_) => Vec::new(),
            TypeState::Class(_, c) => vec![TypeElem::Class(c.clone())],
            TypeState::Decl(t) => return ZType::from_decl(t),
        };
        ZType {
            mask: self.mask(),
            names,
            intersection: false,
            iterable: false,
        }
    }
}

/// The current `ZType` of a reflection type object.
fn this_type(vm: &mut Vm, a: &Args) -> VmResult<(ZType, bool)> {
    match this_refl(vm, a)? {
        Refl::Type { ty, legacy, .. } => Ok((ty.to_ztype(), legacy)),
        _ => Err(vm.make_throw(
            "Error",
            "Internal error: Failed to retrieve the reflection object",
        )),
    }
}

/// [`this_type`] read in place: `f` gets the declaration the object holds
/// and its legacy mark borrowed, where `this_type` copies the declaration
/// and converts the copy (some 600 instructions for each getter's call).
/// `f` must not reach the VM.
fn with_this_type<R>(vm: &mut Vm, a: &Args, f: impl FnOnce(&TypeState, bool) -> R) -> VmResult<R> {
    super::with_this_refl(vm, a, |r| match r {
        Refl::Type { ty, legacy, .. } => Some(f(ty, *legacy)),
        _ => None,
    })
}

/// A declaration [`ZType::from_decl`] makes no more of than its mask, or
/// its mask and one class name, which nearly every declared type is.
enum Plain<'a> {
    /// Builtin types alone.
    Mask,
    /// One class name, with the mask's types.
    Class(&'a ZStr),
}

/// The [`Plain`] shape of `t`, if it has one: no intersection, no
/// `iterable`, no class or one.
fn plain(t: &TypeDecl) -> Option<Plain<'_>> {
    if t.pure_intersection || t.mask & mask::ITERABLE != 0 || !t.intersections.is_empty() {
        return None;
    }
    match (t.classes.as_slice(), t.members.as_slice()) {
        ([], []) => Some(Plain::Mask),
        ([c], [] | [TypeMember::Class(0)]) => Some(Plain::Class(c)),
        _ => None,
    }
}

/// [`ZType::to_php`] of mask `m` alone when it names one type, nullable
/// or not (`int`, `?string`, `mixed`, `null`).
fn mask_name(m: u32) -> Option<&'static str> {
    if m & mask::ANY == mask::ANY {
        return Some("mixed");
    }
    let (plain, nullable) = match m & !mask::NULL {
        0 if m != 0 => return Some("null"),
        mask::STATIC => ("static", "?static"),
        mask::CALLABLE => ("callable", "?callable"),
        mask::OBJECT => ("object", "?object"),
        mask::ARRAY => ("array", "?array"),
        mask::STRING => ("string", "?string"),
        mask::LONG => ("int", "?int"),
        mask::DOUBLE => ("float", "?float"),
        mask::BOOL => ("bool", "?bool"),
        mask::FALSE => ("false", "?false"),
        mask::TRUE => ("true", "?true"),
        mask::VOID => ("void", "?void"),
        mask::NEVER => ("never", "?never"),
        _ => return None,
    };
    Some(if m & mask::NULL != 0 { nullable } else { plain })
}

/// `zend_named_reflection_type_to_string` of declaration `t`, without its
/// `null` when `strip_null` (the name of a legacy `?T`).
fn type_name(t: &TypeState, strip_null: bool) -> ZStr {
    let kept = if strip_null { !mask::NULL } else { !0 };
    match t {
        TypeState::Mask(m) => {
            if let Some(name) = mask_name(m & kept) {
                return ZStr::from(name);
            }
        }
        TypeState::Class(m, c) if m & kept == 0 => return c.clone(),
        _ => {}
    }
    let mut z = t.to_ztype();
    z.mask &= kept;
    ZStr::from_message(&z.to_named_string())
}

/// The class and the state of the object `reflection_type_factory` makes
/// of declaration `t`: its class by the type's kind, the declaration it
/// holds, and whether it is a legacy `?T` (`legacy`: the caller's types
/// may be). A [`Plain`] declaration is taken as it is; any other goes
/// through [`ZType`], as the types nested in one do.
pub(crate) fn type_state(t: &TypeDecl, legacy: bool) -> (&'static str, TypeState, bool) {
    const NAMED: &str = "ReflectionNamedType";
    const UNION: &str = "ReflectionUnionType";
    match plain(t) {
        Some(Plain::Mask) => {
            let base = t.mask & !mask::NULL;
            let mixed = t.mask & mask::ANY == mask::ANY;
            let one = base == mask::BOOL || mixed || base & base.wrapping_sub(1) == 0;
            let ty = TypeState::Mask(t.mask);
            let legacy = legacy && one && !mixed && t.mask != mask::NULL;
            (if one { NAMED } else { UNION }, ty, legacy)
        }
        Some(Plain::Class(c)) => {
            let one = t.mask & !mask::NULL == 0;
            let ty = TypeState::Class(t.mask, c.clone());
            (if one { NAMED } else { UNION }, ty, legacy && one)
        }
        None => zt_state(&ZType::from_decl(t), legacy),
    }
}

/// [`type_state`] of a type in php-src form.
fn zt_state(z: &ZType, legacy: bool) -> (&'static str, TypeState, bool) {
    let kind = z.kind();
    let cls = match kind {
        2 => "ReflectionIntersectionType",
        1 => "ReflectionUnionType",
        _ => "ReflectionNamedType",
    };
    let is_only_null = z.mask == mask::NULL && z.names.is_empty();
    let legacy = legacy && kind == 0 && !z.is_mixed() && !is_only_null;
    (cls, TypeState::of(to_decl(z)), legacy)
}

/// Converts a `ZType` back to the VM representation (for nested types).
fn to_decl(z: &ZType) -> TypeDecl {
    let mut t = TypeDecl {
        mask: z.mask,
        ..Default::default()
    };
    if z.iterable {
        t.mask = (z.mask & !mask::ARRAY) | mask::ITERABLE;
        return t;
    }
    if z.intersection {
        t.pure_intersection = true;
        t.intersections.push(
            z.names
                .iter()
                .filter_map(|e| match e {
                    TypeElem::Class(c) => Some(c.clone()),
                    TypeElem::Inter(_) => None,
                })
                .collect(),
        );
        return t;
    }
    for e in &z.names {
        match e {
            TypeElem::Class(c) => {
                t.members.push(TypeMember::Class(t.classes.len()));
                t.classes.push(c.clone());
            }
            TypeElem::Inter(g) => {
                t.members
                    .push(TypeMember::Intersection(t.intersections.len()));
                t.intersections.push(g.clone());
            }
        }
    }
    t
}

/// `reflection_type_factory`.
pub(crate) fn type_value(
    vm: &mut Vm,
    ty: &TypeDecl,
    scope: Option<&Rc<Class>>,
    legacy: bool,
) -> VmResult<Value> {
    let (cls, ty, legacy) = type_state(ty, legacy);
    let scope = scope.cloned();
    new_refl(vm, cls, Refl::Type { ty, scope, legacy }, None, None)
}

fn zt_value(vm: &mut Vm, z: &ZType, scope: Option<&Rc<Class>>, legacy: bool) -> VmResult<Value> {
    let (cls, ty, legacy) = zt_state(z, legacy);
    let scope = scope.cloned();
    new_refl(vm, cls, Refl::Type { ty, scope, legacy }, None, None)
}

fn rt_allows_null(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    // (`ZType::from_decl` leaves the mask's `null` as it is.)
    Ok(Value::Bool(with_this_type(vm, a, |t, _| {
        t.mask() & mask::NULL != 0
    })?))
}

fn rt_to_string(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(Value::Str(with_this_type(vm, a, |t, _| {
        type_name(t, false)
    })?))
}

fn rt_get_name(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(Value::Str(with_this_type(vm, a, type_name)?))
}

fn rt_is_builtin(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    Ok(Value::Bool(with_this_type(vm, a, |t, _| match t {
        TypeState::Mask(m) => m & mask::STATIC == 0,
        TypeState::Class(..) => false,
        TypeState::Decl(t) => {
            let z = ZType::from_decl(t);
            z.iterable || (z.names.is_empty() && z.mask & mask::STATIC == 0)
        }
    })?))
}

fn push_type(
    vm: &mut Vm,
    out: &mut Vec<Value>,
    mut z: ZType,
    scope: Option<&Rc<Class>>,
) -> VmResult<()> {
    z.iterable = false;
    out.push(zt_value(vm, &z, scope, false)?);
    Ok(())
}

fn rt_get_types(vm: &mut Vm, a: &mut Args) -> VmResult<Value> {
    let (z, _) = this_type(vm, a)?;
    let scope = match this_refl(vm, a)? {
        Refl::Type { scope, .. } => scope,
        _ => None,
    };
    let mut out = Vec::new();
    for e in &z.names {
        let t = match e {
            TypeElem::Class(c) => ZType::class(c.clone()),
            TypeElem::Inter(g) => ZType {
                mask: 0,
                names: g.iter().map(|n| TypeElem::Class(n.clone())).collect(),
                intersection: true,
                iterable: false,
            },
        };
        push_type(vm, &mut out, t, scope.as_ref())?;
    }
    if z.intersection {
        return Ok(Value::Array(ZArray::from_values(out)));
    }
    let m = z.mask;
    for b in [
        mask::STATIC,
        mask::CALLABLE,
        mask::OBJECT,
        mask::ARRAY,
        mask::STRING,
        mask::LONG,
        mask::DOUBLE,
    ] {
        if m & b != 0 {
            push_type(vm, &mut out, ZType::simple(b), scope.as_ref())?;
        }
    }
    if m & mask::BOOL == mask::BOOL {
        push_type(vm, &mut out, ZType::simple(mask::BOOL), scope.as_ref())?;
    } else if m & mask::TRUE != 0 {
        push_type(vm, &mut out, ZType::simple(mask::TRUE), scope.as_ref())?;
    } else if m & mask::FALSE != 0 {
        push_type(vm, &mut out, ZType::simple(mask::FALSE), scope.as_ref())?;
    }
    if m & mask::NULL != 0 {
        push_type(vm, &mut out, ZType::simple(mask::NULL), scope.as_ref())?;
    }
    Ok(Value::Array(ZArray::from_values(out)))
}

fn clone_error(vm: &mut Vm, _a: &mut Args) -> VmResult<Value> {
    Err(super::rexc(vm, "Cannot clone object using __clone()"))
}

/// Registers the type classes.
pub(crate) fn register(vm: &mut Vm) {
    ClassBuilder::new("ReflectionType")
        .flags(
            cflags::ABSTRACT
                | cflags::EXPLICIT_ABSTRACT
                | cflags::NOT_SERIALIZABLE
                | cflags::NO_CLONE
                | cflags::NATIVE_STATE,
        )
        .implements(vm, &["Stringable"])
        .method("__clone(): void", PRIV, clone_error)
        .method(
            "allowsNull(): bool",
            PUB | crate::func::flags::PURE,
            rt_allows_null,
        )
        .method("__toString(): string", PUB, rt_to_string)
        .register(vm);
    ClassBuilder::new("ReflectionNamedType")
        .extends(vm, "ReflectionType")
        .flags(cflags::NOT_SERIALIZABLE | cflags::NO_CLONE | cflags::NATIVE_STATE)
        .method(
            "getName(): string",
            PUB | crate::func::flags::PURE,
            rt_get_name,
        )
        .method(
            "isBuiltin(): bool",
            PUB | crate::func::flags::PURE,
            rt_is_builtin,
        )
        .register(vm);
    ClassBuilder::new("ReflectionUnionType")
        .extends(vm, "ReflectionType")
        .flags(cflags::NOT_SERIALIZABLE | cflags::NO_CLONE | cflags::NATIVE_STATE)
        .method("getTypes(): array", PUB, rt_get_types)
        .register(vm);
    ClassBuilder::new("ReflectionIntersectionType")
        .extends(vm, "ReflectionType")
        .flags(cflags::NOT_SERIALIZABLE | cflags::NO_CLONE | cflags::NATIVE_STATE)
        .method("getTypes(): array", PUB, rt_get_types)
        .register(vm);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(m: u32, classes: &[&str]) -> TypeDecl {
        TypeDecl {
            mask: m,
            classes: classes.iter().map(|c| ZStr::from(*c)).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn nullable_and_union_rendering() {
        assert_eq!(
            ZType::from_decl(&decl(mask::LONG | mask::NULL, &[])).to_php(),
            "?int"
        );
        assert_eq!(
            ZType::from_decl(&decl(mask::LONG | mask::STRING | mask::NULL, &[])).to_php(),
            "string|int|null"
        );
        assert_eq!(
            ZType::from_decl(&decl(mask::NULL, &["Foo"])).to_php(),
            "?Foo"
        );
        assert_eq!(ZType::from_decl(&decl(mask::ANY, &[])).to_php(), "mixed");
        assert_eq!(
            ZType::from_decl(&decl(mask::FALSE | mask::LONG, &[])).to_php(),
            "int|false"
        );
    }

    #[test]
    fn iterable_bc() {
        let z = ZType::from_decl(&decl(mask::ITERABLE, &[]));
        assert_eq!(z.to_named_string(), "iterable");
        assert_eq!(z.to_php(), "Traversable|array");
        assert_eq!(z.kind(), 0);
        let z = ZType::from_decl(&decl(mask::ITERABLE | mask::NULL, &[]));
        assert_eq!(z.to_named_string(), "?iterable");
    }

    #[test]
    fn kinds() {
        assert_eq!(
            ZType::from_decl(&decl(mask::BOOL | mask::NULL, &[])).kind(),
            0
        );
        assert_eq!(
            ZType::from_decl(&decl(mask::LONG | mask::STRING, &[])).kind(),
            1
        );
        assert_eq!(ZType::from_decl(&decl(mask::LONG, &["A"])).kind(), 1);
        assert_eq!(ZType::from_decl(&decl(mask::NULL, &["A"])).kind(), 0);
        assert_eq!(ZType::from_decl(&decl(0, &["A", "B"])).kind(), 1);
    }
}
