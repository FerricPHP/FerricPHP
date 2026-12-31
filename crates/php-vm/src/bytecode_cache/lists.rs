// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The parameters and return types of a unit's functions, once for all
//! processes (`zend_persist_op_array_ex` of `ext/opcache/zend_persist.c`
//! puts a function's `arg_info` into the segment).
//!
//! The first who reads an image writes them to a block of the segment as
//! they are in memory, with all they point to, and everybody uses them
//! there. Nothing is counted in the block and nothing in it changes: what a
//! type would find out later, its lower-cased names, is made with it, and
//! the classes it took are the thread's ([`crate::taken`]). The block goes
//! as the functions' ops do ([`super::body`]).

use crate::class::ConstExpr;
use crate::few::{Few, One};
use crate::opcode::ParamInfo;
use crate::taken::Number;
use crate::types::{ClassRef, ClassRefs, TypeDecl, TypeMember};
use crate::zend_opcode::Blocks;
use php_runtime::string::{append_uncounted_block, zstr_from_uncounted, INLINE_MAX};
use php_runtime::{Kind, Value, ZArray, ZStr};
use rustc_hash::FxHashMap;
use std::cell::OnceCell;
use std::ptr::{self, NonNull};

/// The lists a unit's functions name by their numbers.
#[derive(Clone, Debug, Default)]
pub(super) struct Lists {
    /// Those [`can_be_shared`] holds for.
    pub(super) params: Few<Few<ParamInfo>>,
    pub(super) returns: Few<One<TypeDecl>>,
}

/// Whether nothing is in the list but strings and plain values: no code of
/// this process, nor an attribute, which remembers its class.
pub(super) fn can_be_shared(params: &[ParamInfo]) -> bool {
    params.iter().all(|p| {
        p.attributes.is_empty()
            && match p.default_expr.as_deref() {
                None => true,
                Some(ConstExpr::Value(v)) => match v.kind() {
                    Kind::Array(a) => a.is_empty(),
                    kind => matches!(
                        kind,
                        Kind::Undef
                            | Kind::Null
                            | Kind::Bool(_)
                            | Kind::Int(_)
                            | Kind::Float(_)
                            | Kind::Str(_)
                    ),
                },
                Some(_) => false,
            }
    })
}

impl Lists {
    /// Those [`share`](Self::share) put at `block`.
    ///
    /// # Safety
    /// They are there, and stay for as long as one of them is looked at.
    pub(super) unsafe fn at(block: NonNull<u8>) -> Lists {
        // SAFETY: the block begins with them.
        unsafe { block.cast::<Lists>().as_ref() }.clone()
    }

    /// These lists where every process that reads the image at `key` of the
    /// segment's `generation` finds them. `None` when there is no room.
    pub(super) fn share(&self, generation: i64, key: usize, memory: Blocks) -> Option<Lists> {
        let mut counted = Parts::new(None, None, memory);
        let _ = counted.lists(self);
        let there = (memory.share)(generation, key, counted.size, &mut |to| {
            let mut parts = Parts::new(Some(to), (memory.numbers)(counted.numbers), memory);
            let lists = parts.lists(self);
            assert_eq!(parts.size, counted.size, "the parts of a block");
            // SAFETY: the start of the block, which `Parts::new` left free.
            unsafe { to.cast::<Lists>().write(lists) };
        })?;
        // SAFETY: just written, or by another process before.
        Some(unsafe { Lists::at(there) })
    }
}

/// The parts of a block one after the other. The same steps are done twice:
/// without a place they only count, and what they return is empty.
struct Parts<'a> {
    to: Option<NonNull<u8>>,
    size: usize,
    memory: Blocks,
    /// The first of the numbers for the types that name a class, and how
    /// many are taken.
    first: Option<u32>,
    numbers: u32,
    /// The strings that are in the block.
    strings: FxHashMap<&'a [u8], ZStr>,
    /// What most types have: no class, or one.
    no_class: Option<One<ClassRefs>>,
    one_class: Option<Few<TypeMember>>,
}

impl<'a> Parts<'a> {
    fn new(to: Option<NonNull<u8>>, first: Option<u32>, memory: Blocks) -> Self {
        Parts {
            to,
            size: size_of::<Lists>(),
            memory,
            first,
            numbers: 0,
            strings: FxHashMap::default(),
            no_class: None,
            one_class: None,
        }
    }

    /// The next `size` bytes.
    fn room(&mut self, size: usize) -> Option<NonNull<u8>> {
        let at = self.size;
        self.size += size.next_multiple_of(8);
        // SAFETY: the block has as many bytes as the first round counted.
        self.to.map(|to| unsafe { to.add(at) })
    }

    fn list<T>(&mut self, of: &'a [T], part: impl Fn(&mut Self, &'a T) -> T) -> Few<T> {
        if of.is_empty() {
            return Few::new();
        }
        let room = self.room(Few::<T>::size(of.len()));
        let parts = of.iter().map(|t| part(self, t));
        if let Some(to) = room {
            // SAFETY: room for as many, 8-byte aligned as the block is, which
            // stays as long as the lists are used.
            unsafe { Few::write_to(to, parts) }
        } else {
            parts.for_each(drop);
            Few::new()
        }
    }

    fn one<T>(&mut self, of: &'a T, part: impl Fn(&mut Self, &'a T) -> T) -> One<T> {
        let list = self.list(std::slice::from_ref(of), part);
        // SAFETY: a list of one, or, while the parts are counted, one that
        // is thrown away.
        unsafe { One::of(list) }
    }

    fn string(&mut self, s: &'a ZStr) -> ZStr {
        if s.is_same_at(&self.memory.same) {
            return s.clone();
        }
        let bytes = s.as_bytes();
        if bytes.len() <= INLINE_MAX {
            // (In the word.)
            return ZStr::intern(bytes);
        }
        if let Some(there) = self.strings.get(bytes) {
            return there.clone();
        }
        let mut block = Vec::new();
        append_uncounted_block(&mut block, bytes, s.is_valid_utf8());
        let copy = match self.room(block.len()) {
            // SAFETY: room for the block, 8-byte aligned; its string is at
            // the next byte.
            Some(to) => unsafe {
                ptr::copy_nonoverlapping(block.as_ptr(), to.as_ptr(), block.len());
                zstr_from_uncounted(to.add(1).as_ptr())
            },
            None => ZStr::default(),
        };
        self.strings.insert(bytes, copy.clone());
        copy
    }

    fn lists(&mut self, of: &'a Lists) -> Lists {
        Lists {
            params: self.list(&of.params, |s, l| s.list(l, Self::param)),
            returns: self.list(&of.returns, |s, t| s.one(&**t, Self::ty)),
        }
    }

    fn param(&mut self, p: &'a ParamInfo) -> ParamInfo {
        ParamInfo {
            name: self.string(&p.name),
            by_ref: p.by_ref,
            variadic: p.variadic,
            ty: p.ty.as_ref().map(|t| self.ty(t)),
            has_default: p.has_default,
            default_text: p.default_text.as_ref().map(|t| self.string(t)),
            promote: p.promote,
            sensitive: p.sensitive,
            default_expr: p.default_expr.as_ref().map(|e| self.one(&**e, Self::value)),
            doc_comment: p.doc_comment.as_ref().map(|c| self.string(c)),
            attributes: Few::new(),
        }
    }

    /// A value [`can_be_shared`] lets through.
    fn value(&mut self, e: &'a ConstExpr) -> ConstExpr {
        let ConstExpr::Value(v) = e else {
            unreachable!("code in a shared list");
        };
        ConstExpr::Value(match v.kind() {
            Kind::Str(s) => Value::Str(self.string(s)),
            Kind::Array(_) => Value::Array(ZArray::new()),
            _ => v.clone(),
        })
    }

    fn ty(&mut self, ty: &'a TypeDecl) -> TypeDecl {
        let taken = if ty.has_classes() {
            self.numbers += 1;
            Number::of_shared(self.first.map(|n| n + self.numbers - 1))
        } else {
            Number::of_shared(None)
        };
        TypeDecl {
            mask: ty.mask,
            taken,
            classes: self.list(&ty.classes, Self::string),
            intersections: self.list(&ty.intersections, |s, g| s.list(g, Self::string)),
            members: self.members(&ty.members),
            lc_cache: OnceCell::from(self.class_refs(ty)),
        }
    }

    fn members(&mut self, of: &'a [TypeMember]) -> Few<TypeMember> {
        if *of != [TypeMember::Class(0)] {
            return self.list(of, |_, m| m.clone());
        }
        if self.one_class.is_none() {
            self.one_class = Some(self.list(of, |_, m| m.clone()));
        }
        self.one_class.clone().unwrap_or_default()
    }

    fn class_refs(&mut self, ty: &'a TypeDecl) -> One<ClassRefs> {
        if let Some(refs) = self.no_class.as_ref().filter(|_| !ty.has_classes()) {
            return refs.clone();
        }
        let refs = self.one(ty.class_refs(), |s, r| ClassRefs {
            classes: s.list(&r.classes, Self::class_ref),
            intersections: s.list(&r.intersections, |s, g| s.list(g, Self::class_ref)),
        });
        if !ty.has_classes() {
            self.no_class = Some(refs.clone());
        }
        refs
    }

    fn class_ref(&mut self, r: &'a ClassRef) -> ClassRef {
        match r {
            ClassRef::Named(name) => ClassRef::Named(self.string(name)),
            ClassRef::Scope => ClassRef::Scope,
            ClassRef::Parent => ClassRef::Parent,
        }
    }
}
