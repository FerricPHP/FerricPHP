// Derived from php-src Zend/Optimizer/zend_optimizer.c, Zend/Optimizer/pass1.c. Similarity metric to original: 9%
//   Copyright © The PHP Group and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Stanislav Malyshev <stas@zend.com>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause

//! The class constants pass 1 folds (`case ZEND_FETCH_CLASS_CONSTANT` of
//! `zend_optimizer_pass1`, `zend_fetch_class_const_info`).
//!
//! A script opcache compiles has the constants of other classes left to run
//! time (`ZEND_COMPILE_NO_CONSTANT_SUBSTITUTION`); the optimizer then knows
//! the script's own class table and the internal classes:
//!
//! - a class by name is one of the script bound at compile time, else an
//!   internal one (unless a file cache may keep the script:
//!   `ZEND_COMPILE_IGNORE_INTERNAL_CLASSES`), else the method's own class;
//! - `self`, `static` and `parent` need a method whose class is known: not a
//!   trait's, not a closure (its op array has no scope here), and `parent`
//!   one that is linked;
//! - the constant is not deprecated (each fetch reports it), and public or
//!   declared by the method's own class (`Cannot access private constant`
//!   stays the handler's to throw);
//! - `static::` needs the constant or the class declaring it to be final;
//! - its value is known: not a constant expression left to run time
//!   (`IS_CONSTANT_AST`), nor an enum's case (an object, one per request).
//!
//! What a program can see of a fetch is its value and the error or
//! deprecation of one refused, so nothing else is guarded. `None` is always
//! right: the op stays. (It is the answer for a constant declared further
//! down the file than the method fetching it, which C folds too: methods
//! are optimized here as they are compiled.)

use crate::zend_compile::{CtClass, NsCtx, ZendCompile};
use crate::zend_op::{IS_CONST, IS_UNUSED};
use php_parser::ast::{ClassDecl, ClassKind, ClassMemberKind, Modifiers};
use php_runtime::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// `ZEND_FETCH_CLASS_MASK` and the fetch types under it.
const FETCH_CLASS_MASK: u32 = 0x0f;
const FETCH_CLASS_SELF: u32 = 1;
const FETCH_CLASS_PARENT: u32 = 2;
const FETCH_CLASS_STATIC: u32 = 3;

/// The value of an internal class's constant, by lower-case class name and
/// constant name, where it is public, not deprecated and known.
pub(crate) type InternalConst = Rc<dyn Fn(&[u8], &[u8]) -> Option<Value>>;

/// A constant a class declares (or an enum's case).
struct FoldConst {
    name: Vec<u8>,
    public: bool,
    is_final: bool,
    /// Its value, once compiled and where a fetch may be replaced by it.
    value: Option<Value>,
}

/// A class of the script.
struct FoldClass {
    /// Where its declaration starts, which tells it from every other one.
    start: u32,
    lc: Vec<u8>,
    parent: Option<Vec<u8>>,
    /// In `script->class_table` under its name (and `ZEND_ACC_LINKED`).
    bound: bool,
    is_trait: bool,
    is_final: bool,
    consts: Vec<FoldConst>,
}

/// The class named by a fetch.
#[derive(Clone, Copy)]
enum ClassRef<'a> {
    Named(&'a [u8]),
    SelfClass,
    Parent,
    Static,
}

/// The class constants of the script being compiled.
pub(crate) struct FileConsts {
    classes: RefCell<Vec<FoldClass>>,
    /// The class whose methods are being compiled (`op_array->scope`).
    scope: Cell<Option<usize>>,
    internal: Option<InternalConst>,
}

impl FileConsts {
    /// The table of a script declaring `decls`, of which `bound` are in the
    /// class table by name. Every constant's name is known from here on, so
    /// that an inherited one is never taken for one the class overrides
    /// further down.
    pub(crate) fn new<'a>(
        decls: impl Iterator<Item = (&'a ClassDecl, &'a NsCtx)>,
        bound: &[CtClass],
        internal: Option<InternalConst>,
    ) -> Self {
        let classes = decls
            .map(|(d, ns)| {
                let binding = bound.iter().find(|b| b.bound && b.end == d.span.end);
                let mut consts = Vec::new();
                for m in &d.members {
                    match &m.kind {
                        ClassMemberKind::Const(g) => {
                            let public = !g
                                .modifiers
                                .intersects(Modifiers::PRIVATE | Modifiers::PROTECTED);
                            let is_final = g.modifiers.intersects(Modifiers::FINAL);
                            consts.extend(g.consts.iter().map(|c| FoldConst {
                                name: c.name.name.to_vec(),
                                public,
                                is_final,
                                value: None,
                            }));
                        }
                        ClassMemberKind::EnumCase(c) => consts.push(FoldConst {
                            name: c.name.name.to_vec(),
                            public: true,
                            is_final: true,
                            value: None,
                        }),
                        _ => {}
                    }
                }
                FoldClass {
                    start: d.span.start,
                    lc: d.name.as_ref().map_or_else(Vec::new, |n| {
                        let mut lc = ns.prefix_with_ns(&n.name);
                        lc.make_ascii_lowercase();
                        lc
                    }),
                    parent: binding.and_then(|b| b.parent.clone()),
                    bound: binding.is_some(),
                    is_trait: d.kind == ClassKind::Trait,
                    is_final: d.modifiers.intersects(Modifiers::FINAL),
                    consts,
                }
            })
            .collect();
        FileConsts {
            classes: RefCell::new(classes),
            scope: Cell::new(None),
            internal,
        }
    }

    /// The methods compiled from here on are those of the class declared at
    /// `start` (`None`: code outside of a class).
    pub(crate) fn enter(&self, start: Option<u32>) {
        let scope = start.and_then(|s| self.classes.borrow().iter().position(|c| c.start == s));
        self.scope.set(scope);
    }

    /// The constant `name` of the class entered has compiled to `value`
    /// (`None`: evaluated at run time, or deprecated).
    pub(crate) fn declare(&self, name: &[u8], value: Option<&Value>) {
        let Some(scope) = self.scope.get() else {
            return;
        };
        if let Some(c) = self
            .classes
            .borrow_mut()
            .get_mut(scope)
            .and_then(|k| k.consts.iter_mut().find(|c| c.name == name))
        {
            c.value = value.cloned();
        }
    }

    /// `zend_fetch_class_const_info` of `class`'s constant `name` in a
    /// function of class `scope`, and its value.
    fn find(&self, scope: Option<usize>, class: ClassRef<'_>, name: &[u8]) -> Option<Value> {
        let classes = self.classes.borrow();
        let bound = |lc: &[u8]| classes.iter().position(|k| k.bound && k.lc == lc);
        let internal = |lc: &[u8]| self.internal.as_ref().and_then(|f| f(lc, name));
        let method_scope = scope.filter(|&s| !classes[s].is_trait);
        let mut at = match class {
            ClassRef::Named(lc) => match bound(lc) {
                Some(k) => k,
                None => match internal(lc) {
                    Some(v) => return Some(v),
                    None => scope.filter(|&s| classes[s].lc == lc)?,
                },
            },
            ClassRef::SelfClass | ClassRef::Static => method_scope?,
            ClassRef::Parent => {
                let k = &classes[method_scope?];
                let parent = k.parent.as_deref().filter(|_| k.bound)?;
                match bound(parent) {
                    Some(p) => p,
                    None => return internal(parent),
                }
            }
        };
        let is_static = matches!(class, ClassRef::Static);
        loop {
            let k = &classes[at];
            if k.is_trait {
                return None;
            }
            if let Some(c) = k.consts.iter().find(|c| c.name == name) {
                let accessible = c.public || scope == Some(at);
                let is_prototype = is_static && !k.is_final && !c.is_final;
                return c.value.clone().filter(|_| accessible && !is_prototype);
            }
            // Inherited, which only a linked class's table shows.
            let parent = k.parent.as_deref().filter(|_| k.bound)?;
            match bound(parent) {
                Some(p) => at = p,
                None if is_static => return None,
                None => return internal(parent),
            }
        }
    }
}

thread_local! {
    /// The constants of the script being compiled for the cache.
    static ACTIVE: RefCell<Option<Rc<FileConsts>>> = const { RefCell::new(None) };
}

/// Guard: [`fold`] knows the class constants of a script until it is
/// dropped.
pub(crate) struct ActiveConsts(Option<Rc<FileConsts>>);

impl ActiveConsts {
    pub(crate) fn new(consts: Option<Rc<FileConsts>>) -> Self {
        ActiveConsts(ACTIVE.with(|a| a.replace(consts)))
    }
}

impl Drop for ActiveConsts {
    fn drop(&mut self) {
        ACTIVE.with(|a| *a.borrow_mut() = self.0.take());
    }
}

/// The value the `ZEND_FETCH_CLASS_CONSTANT` at op `i` of `c` is replaced
/// by, if it is known.
pub(super) fn fold(c: &ZendCompile, i: usize) -> Option<Value> {
    let consts = ACTIVE.with(|a| a.borrow().clone())?;
    let o = &c.ops[i];
    // (A constant expression is an AST in C, evaluated at run time.)
    let at = u32::try_from(i).ok()?;
    if o.op2_type != IS_CONST
        || c.const_expr_ranges
            .iter()
            .any(|&(from, to)| (from..to).contains(&at))
    {
        return None;
    }
    let name = c.literals.get(o.op2 as usize)?.as_str()?;
    let class = match o.op1_type {
        // The lower-case name follows the name.
        IS_CONST => ClassRef::Named(c.literals.get(o.op1 as usize + 1)?.as_str()?.as_bytes()),
        IS_UNUSED => match o.op1 & FETCH_CLASS_MASK {
            FETCH_CLASS_SELF => ClassRef::SelfClass,
            FETCH_CLASS_PARENT => ClassRef::Parent,
            FETCH_CLASS_STATIC => ClassRef::Static,
            _ => return None,
        },
        _ => return None,
    };
    // `op_array->scope`: only a method has one before it runs.
    let scope = consts
        .scope
        .get()
        .filter(|_| c.class_name.is_some() && !c.in_closure);
    consts.find(scope, class, name.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::{ActiveConsts, ClassRef, FileConsts};
    use crate::zend_compile::{ct_bound_classes, scan_file_decls, ZendCompile};
    use php_runtime::Value;
    use std::rc::Rc;

    /// The table of `src`, each constant's value its position in its class.
    fn table(src: &str) -> FileConsts {
        let p = php_parser::parse(src.as_bytes(), &php_parser::ParseOptions::default())
            .expect("parses");
        let scanned = scan_file_decls(&p.statements);
        let bound = ct_bound_classes(
            scanned.file_classes.iter().map(|(d, ns, ..)| (*d, ns)),
            None,
        );
        let t = FileConsts::new(
            scanned.file_classes.iter().map(|(d, ns, ..)| (*d, ns)),
            &bound,
            Some(Rc::new(|c: &[u8], n: &[u8]| {
                (c == b"internal" && n == b"I").then_some(Value::Int(100))
            })),
        );
        for k in t.classes.borrow_mut().iter_mut() {
            for (i, c) in (0..).zip(k.consts.iter_mut()) {
                c.value = Some(Value::Int(i));
            }
        }
        t
    }

    fn int(t: &FileConsts, scope: Option<usize>, class: ClassRef<'_>, name: &str) -> Option<i64> {
        t.find(scope, class, name.as_bytes())
            .and_then(|v| v.as_int())
    }

    #[test]
    fn conditions_of_zend_fetch_class_const_info() {
        let t = table(
            "<?php
            class P { const A = 1; protected const B = 1; private const C = 1; final const D = 1; }
            class K extends P { const E = 1; private const F = 1; const A = 2; }
            final class L extends P { }
            trait T { const A = 1; }
            class U implements X { const A = 1; private const G = 1; }
            class V extends Unknown { const A = 1; }",
        );
        let (p, k, l, tr, u, v) = (Some(0), Some(1), Some(2), Some(3), Some(4), Some(5));
        // By name: a class bound at compile time, public constants only.
        assert_eq!(int(&t, None, ClassRef::Named(b"p"), "A"), Some(0));
        assert_eq!(int(&t, None, ClassRef::Named(b"k"), "A"), Some(2));
        assert_eq!(int(&t, None, ClassRef::Named(b"l"), "A"), Some(0));
        assert_eq!(int(&t, None, ClassRef::Named(b"p"), "B"), None);
        assert_eq!(int(&t, None, ClassRef::Named(b"p"), "nope"), None);
        assert_eq!(int(&t, None, ClassRef::Named(b"t"), "A"), None);
        assert_eq!(int(&t, None, ClassRef::Named(b"u"), "A"), None);
        assert_eq!(int(&t, None, ClassRef::Named(b"v"), "A"), None);
        assert_eq!(int(&t, None, ClassRef::Named(b"internal"), "I"), Some(100));
        // A class not bound is still its own methods' class.
        assert_eq!(int(&t, u, ClassRef::Named(b"u"), "G"), Some(1));
        assert_eq!(int(&t, u, ClassRef::SelfClass, "G"), Some(1));
        assert_eq!(int(&t, v, ClassRef::Parent, "A"), None);
        // The class's own private constants, not its parent's.
        assert_eq!(int(&t, k, ClassRef::SelfClass, "F"), Some(1));
        assert_eq!(int(&t, p, ClassRef::SelfClass, "C"), Some(2));
        assert_eq!(int(&t, k, ClassRef::SelfClass, "B"), None);
        assert_eq!(int(&t, k, ClassRef::SelfClass, "C"), None);
        assert_eq!(int(&t, k, ClassRef::Parent, "A"), Some(0));
        // `static` only where no child can override the constant.
        assert_eq!(int(&t, k, ClassRef::Static, "E"), None);
        assert_eq!(int(&t, k, ClassRef::Static, "D"), Some(3));
        assert_eq!(int(&t, l, ClassRef::Static, "D"), Some(3));
        assert_eq!(int(&t, l, ClassRef::Static, "A"), None);
        // A trait's `self` is the class using it.
        assert_eq!(int(&t, tr, ClassRef::SelfClass, "A"), None);
        assert_eq!(int(&t, tr, ClassRef::Named(b"p"), "A"), Some(0));
    }

    #[test]
    fn a_constant_not_compiled_yet_hides_the_inherited_one() {
        let t = table("<?php class P { const A = 1; } class K extends P { const A = 2; }");
        let start = t.classes.borrow()[1].start;
        t.enter(Some(start));
        t.declare(b"A", None);
        assert_eq!(int(&t, Some(1), ClassRef::SelfClass, "A"), None);
        t.declare(b"A", Some(&Value::Int(7)));
        assert_eq!(int(&t, Some(1), ClassRef::SelfClass, "A"), Some(7));
    }

    /// The fetch of a constant known becomes its value in the op array.
    #[test]
    fn pass_1_replaces_the_fetch() {
        let fetches = |src: &str| {
            let p = php_parser::parse(src.as_bytes(), &php_parser::ParseOptions::default())
                .expect("parses");
            let mut c = ZendCompile::compile_script(&p.statements).expect("compiles");
            let mut f = c.functions.remove(0).1;
            crate::zend_opt::optimize(&mut f, 0x7FFE_BFFF, &[]);
            f.ops
                .iter()
                .any(|o| o.opcode == crate::zend_op::op::FETCH_CLASS_CONSTANT)
        };
        let public = "<?php function f() { return Q::B; }";
        assert!(fetches(public), "nothing is known without a table");
        let t = table("<?php class Q { const A = 1; const B = 1; private const C = 1; }");
        let _active = ActiveConsts::new(Some(Rc::new(t)));
        assert!(!fetches(public));
        assert!(fetches("<?php function f() { return Q::C; }"));
        assert!(fetches("<?php function f() { return Unknown::A; }"));
    }
}
