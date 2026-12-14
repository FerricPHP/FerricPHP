// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//
// Test-only code: the oracle helper is deliberately one long function and
// pairs `old_*`/`new_*` bindings so a failing assert names both sides.
#![allow(clippy::too_many_lines, clippy::similar_names)]

//! The stage-2 oracle of the #61 single-compile merge: the C-ops pass's
//! [`DeclRecorder`] must describe the same declarations as the old
//! declarations compiler's [`DeclTable`] — the same functions, closures,
//! classes and anonymous classes, by name, line and join key, and the same
//! set of early-bound classes.
//!
//! Each fixture compiles the same source twice: once through
//! [`compiler::compile`] (the old pass, whose `CompiledUnit` is what
//! production runs on today) and once through
//! [`ZendCompile::compile_script_env`] with the lookups `crate::include`
//! builds from the old unit — the environment the C-ops pass runs in when
//! its declarations come from an old unit. The two declaration records are
//! then compared.
//!
//! Comparison is per multiset of (name, line): the record's order mirrors
//! the table's (nested declarations pushed as they compile, before the
//! enclosing declaration's own record), but a method body's nested
//! declarations may land in a different position between the two compilers,
//! so order is asserted only where both compilers' order is pinned down by
//! the fixtures themselves.

use super::*;
use crate::compiler::{self, CompileOptions, CompiledUnit};
use std::rc::Rc;

/// Compiles `src` through both compilers and returns the old unit and the
/// C-ops pass's record.
fn oracle(src: &str) -> (CompiledUnit, DeclRecorder) {
    let program =
        php_parser::parse(src.as_bytes(), &php_parser::ParseOptions::default()).expect("parses");
    let opts = CompileOptions {
        filename: "t.php".into(),
        ..CompileOptions::default()
    };
    let unit = compiler::compile(&program, Rc::from(src.as_bytes()), opts).expect("old compiler");

    // The lookups the C-ops pass runs with in production, built from the
    // old unit's table exactly as `crate::include` builds them.
    let class_decl = {
        let table: Vec<(Vec<u8>, u32)> = unit
            .decls
            .classes
            .borrow()
            .iter()
            .map(|d| (d.name.as_bytes().to_ascii_lowercase(), d.line_start))
            .collect();
        // (A name and line two declarations share (`class A {}; class A
        // {}`): told apart by their order, the statements being compiled in
        // the order they were declared.)
        let asked: std::cell::RefCell<Vec<(Vec<u8>, u32, usize)>> =
            std::cell::RefCell::new(Vec::new());
        ClassDeclLookup(Rc::new(move |lc: &[u8], line: u32| {
            let found: Vec<usize> = table
                .iter()
                .enumerate()
                .filter(|(_, (n, l))| n == lc && *l == line)
                .map(|(i, _)| i)
                .collect();
            let i = match found.as_slice() {
                [] => return None,
                [i] => *i,
                many => {
                    let mut asked = asked.borrow_mut();
                    let nth = match asked.iter_mut().find(|(n, l, _)| n == lc && *l == line) {
                        Some(e) => {
                            e.2 += 1;
                            e.2
                        }
                        None => {
                            asked.push((lc.to_vec(), line, 0));
                            0
                        }
                    };
                    many[nth % many.len()]
                }
            };
            u32::try_from(i).ok()
        }))
    };
    let closure_decl = {
        let funcs = unit.decls.functions.borrow();
        let table: Vec<(u32, u32, Vec<(Vec<u8>, bool, bool)>, ZStr)> = unit
            .decls
            .closure_starts
            .borrow()
            .iter()
            .filter_map(|&(start, i)| {
                let f = funcs.get(i as usize)?;
                let uses = f
                    .uses
                    .iter()
                    .map(|u| (u.name.as_bytes().to_vec(), u.by_ref, u.implicit))
                    .collect();
                Some((start, i, uses, f.name.clone()))
            })
            .collect();
        drop(funcs);
        ClosureDeclLookup(Rc::new(move |start: u32| {
            table
                .iter()
                .find(|(s, _, _, _)| *s == start)
                .map(|(_, i, u, n)| (*i, u.clone(), n.clone()))
        }))
    };
    let func_decl = {
        let table: Vec<(Vec<u8>, u32)> = unit
            .decls
            .functions
            .borrow()
            .iter()
            .map(|f| (f.name.as_bytes().to_ascii_lowercase(), f.line_start))
            .collect();
        ClassDeclLookup(Rc::new(move |lc: &[u8], line: u32| {
            let mut found = table
                .iter()
                .enumerate()
                .filter(|(_, (n, l))| n == lc && *l == line);
            let (i, _) = found.next()?;
            if found.next().is_some() {
                return None;
            }
            u32::try_from(i).ok()
        }))
    };
    let anon_class = {
        let classes = unit.decls.classes.borrow();
        let table: Vec<(u32, Vec<u8>, Option<Vec<u8>>)> = unit
            .decls
            .anon_class_starts
            .borrow()
            .iter()
            .filter_map(|&(start, i)| {
                let d = classes.get(i as usize)?;
                let parent = d.parent.as_ref().map(|p| p.as_bytes().to_ascii_lowercase());
                Some((start, d.name.as_bytes().to_vec(), parent))
            })
            .collect();
        drop(classes);
        AnonClassLookup(Rc::new(move |start: u32| {
            table
                .iter()
                .find(|(s, _, _)| *s == start)
                .map(|(_, n, p)| (n.clone(), p.clone()))
        }))
    };
    let early_bound = {
        let classes = unit.decls.classes.borrow();
        let hoisted: Vec<(Vec<u8>, u32)> = unit
            .hoisted_classes
            .iter()
            .filter_map(|&i| classes.get(i as usize))
            .map(|d| (d.name.as_bytes().to_ascii_lowercase(), d.line_start))
            .collect();
        ClassDeclLookup(Rc::new(move |lc: &[u8], line: u32| {
            hoisted
                .iter()
                .position(|(n, l)| n == lc && *l == line)
                .map(|_| 0u32)
        }))
    };

    let mut env = ZendCompile::env(
        None,
        None,
        Some(ZStr::from("t.php")),
        None,
        Some(class_decl),
        None,
    );
    env.closure_decl = Some(closure_decl);
    env.func_decl = Some(func_decl);
    env.anon_class = Some(anon_class);
    env.early_bound = Some(early_bound);

    // The merge hub's method pass (`crate::include`'s `zend_compile_file`):
    // each file class's methods compile in their own env, and every
    // declaration nested in a body merges into the file's record before
    // the top-level statements compile into it. (Property hooks are left
    // out — the fixtures declare none — and so is the op-array building
    // and attachment: only the record matters here.)
    let mut fenv = env.method_env();
    fenv.declared = std::rc::Rc::new(file_functions(&program.statements));
    let anon = file_anon_classes(&program.statements);
    // Each class of the file and its namespace: the file's class
    // statements, the named ones nested in a closure's or method's body
    // (found by a walk of the whole file), then the anonymous ones (each
    // found by its start byte, as `ZEND_DECLARE_ANON_CLASS` finds it).
    let mut classes: Vec<(php_parser::ast::ClassDecl, NsCtx, Option<u32>)> = Vec::new();
    // The file's class statements' nodes (their addresses: which classes
    // `file_inner_classes` must not return again).
    let known: Vec<usize> = file_classes(&program.statements)
        .iter()
        .filter_map(|(st, ..)| match &st.kind {
            php_parser::ast::StmtKind::Class(d) => {
                Some(std::ptr::from_ref::<php_parser::ast::ClassDecl>(&**d) as usize)
            }
            _ => None,
        })
        .collect();
    for (st, ns, _top) in file_classes(&program.statements) {
        if let php_parser::ast::StmtKind::Class(d) = &st.kind {
            classes.push(((**d).clone(), ns, None));
        }
    }
    for (d, ns) in file_inner_classes(&program.statements, &known) {
        classes.push((d, ns, None));
    }
    for (d, ns) in anon {
        let start = d.span.start;
        classes.push((d, ns, Some(start)));
    }
    for (d, ns, anon_start) in classes {
        // A trait's methods are compiled with the scope not known
        // (`self` is the using class).
        let is_trait = d.kind == php_parser::ast::ClassKind::Trait;
        let found = if let Some(start) = anon_start {
            // An anonymous class: its generated name, as the hub finds it.
            unit.decls
                .anon_class_starts
                .borrow()
                .iter()
                .find(|(s, _)| *s == start)
                .and_then(|(_, i)| unit.decls.classes.borrow().get(*i as usize).cloned())
                .map(|decl| decl.name.as_bytes().to_vec())
        } else {
            d.name.as_ref().map(|name| ns.prefix_with_ns(&name.name))
        };
        let Some(full) = found else { continue };
        let lc = full.to_ascii_lowercase();
        let mut menv = fenv.method_env();
        menv.ns = ns;
        menv.class_name = Some(ZStr::from(full));
        menv.in_trait = is_trait;
        // `FC(declarables).ticks` where the class is declared.
        menv.ticks = file_ticks_at(&program.statements, d.span.start);
        // The class's methods and constants as each is declared, as the
        // hub fills them (a call or a constant fetch inside a body binds
        // them).
        let class_methods = ClassMethods::default();
        menv.class_methods = class_methods.clone();
        let class_consts = ClassConsts::default();
        menv.class_consts = class_consts.clone();
        for m in &d.members {
            match &m.kind {
                // (A trait's constants are not substituted: its `self` is
                // not known.)
                php_parser::ast::ClassMemberKind::Const(_) if is_trait => continue,
                php_parser::ast::ClassMemberKind::Const(g) => {
                    let deprecated = menv.has_deprecated_attribute(&g.attributes);
                    for c in &g.consts {
                        let value = menv.class_const_value(&c.value);
                        class_consts.borrow_mut().push(ClassConstCt {
                            name: c.name.name.to_vec(),
                            value,
                            deprecated,
                        });
                    }
                    continue;
                }
                // (An enum case's value is an object: never substituted.)
                php_parser::ast::ClassMemberKind::EnumCase(ec) => {
                    class_consts.borrow_mut().push(ClassConstCt {
                        name: ec.name.name.to_vec(),
                        value: None,
                        deprecated: false,
                    });
                    continue;
                }
                _ => {}
            }
            let php_parser::ast::ClassMemberKind::Method(md) = &m.kind else {
                continue;
            };
            let call_notice = menv.has_call_attribute(&md.attributes);
            class_methods.borrow_mut().push(ClassMethod {
                lc: md.name.name.to_ascii_lowercase(),
                bound: md.modifiers.intersects(
                    php_parser::ast::Modifiers::PRIVATE | php_parser::ast::Modifiers::FINAL,
                ),
                ref_params: (
                    md.params.iter().map(|p| p.by_ref).collect(),
                    md.params.last().is_some_and(|p| p.variadic),
                ),
                on_zend: !call_notice,
            });
            reset_unsupported();
            // A method that does not compile stays on the old ops, and its
            // body records nothing (as the old compiler's does too: the
            // `?` drops the partial child).
            if let Ok(mut mc) = menv.compile_method(&lc, md) {
                fenv.merge_record(mc.take_record());
            }
        }
    }
    env.merge_record(fenv.take_record());

    let mut c = ZendCompile::compile_script_env(&program.statements, env).expect("C-ops compiles");
    (unit, c.take_record())
}

/// Asserts the two compilers recorded the same declarations for `src`.
fn assert_oracle(src: &str) {
    let (unit, rec) = oracle(src);

    // Functions (named, closures; methods live in their `ClassDecl`): the
    // old table's (lower-cased name, first line) against the records'.
    let old_fns: Vec<(Vec<u8>, u32)> = unit
        .decls
        .functions
        .borrow()
        .iter()
        .map(|f| (f.name.as_bytes().to_ascii_lowercase(), f.line_start))
        .collect();
    let new_fns: Vec<(Vec<u8>, u32)> = rec
        .functions
        .iter()
        .map(|r| (r.lc.to_ascii_lowercase(), r.line))
        .collect();
    let mut a = old_fns.clone();
    let mut b = new_fns.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b, "functions differ");

    // Classes: name (declared case), first line, and whether the old unit
    // hoisted it (`hoisted_classes`) — the record's `early_bound`.
    let old_cls: Vec<(Vec<u8>, u32, bool)> = unit
        .decls
        .classes
        .borrow()
        .iter()
        .enumerate()
        .map(|(i, d)| {
            (
                d.name.as_bytes().to_vec(),
                d.line_start,
                unit.hoisted_classes.contains(&(i as u32)),
            )
        })
        .collect();
    let new_cls: Vec<(Vec<u8>, u32, bool)> = rec
        .classes
        .iter()
        .map(|c| (c.name.clone(), c.line, c.early_bound))
        .collect();
    let mut a = old_cls.clone();
    let mut b = new_cls.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b, "classes differ");

    // `closure_starts`: each closure's start byte joined to its name.
    let old_cs: Vec<(u32, Vec<u8>)> = unit
        .decls
        .closure_starts
        .borrow()
        .iter()
        .map(|&(start, i)| {
            (
                start,
                unit.decls.functions.borrow()[i as usize]
                    .name
                    .as_bytes()
                    .to_ascii_lowercase(),
            )
        })
        .collect();
    let new_cs: Vec<(u32, Vec<u8>)> = rec
        .closure_starts
        .iter()
        .map(|&(start, i)| (start, rec.functions[i].lc.to_ascii_lowercase()))
        .collect();
    let mut a = old_cs.clone();
    let mut b = new_cs.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b, "closure_starts differ");

    // `anon_class_starts`: each anonymous class's start byte joined to its
    // (generated) name.
    let old_acs: Vec<(u32, Vec<u8>)> = unit
        .decls
        .anon_class_starts
        .borrow()
        .iter()
        .map(|&(start, i)| {
            (
                start,
                unit.decls.classes.borrow()[i as usize]
                    .name
                    .as_bytes()
                    .to_vec(),
            )
        })
        .collect();
    let new_acs: Vec<(u32, Vec<u8>)> = rec
        .anon_class_starts
        .iter()
        .map(|&(start, i)| (start, rec.classes[i].name.clone()))
        .collect();
    let mut a = old_acs.clone();
    let mut b = new_acs.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b, "anon_class_starts differ");

    // `const_attributes`: one entry per attributed `const` statement in
    // both (the C-ops pass records placeholders; the lists' contents are
    // the AST's, sourced in stage 3).
    assert_eq!(
        unit.decls.const_attributes.borrow().len(),
        rec.const_attributes.len(),
        "const_attributes count differs"
    );
}

#[test]
fn oracle_top_level_and_nested_functions() {
    assert_oracle(
        r#"<?php
function Alpha($x) { return $x; }
if (Alpha(1)) { $y = 1; }
function Beta() { return 1; }
{
    function InBlock() { return 2; }
}
function Outer() {
    function Inner() { return 3; }
    return Inner();
}
"#,
    );
}

#[test]
fn oracle_closures_and_arrow_functions() {
    assert_oracle(
        r#"<?php
$a = 1;
$f = function ($x) use ($a) { return $x + $a; };
$g = function () {
    $b = 2;
    return function ($y) use ($b) { return $y; };
};
$h = fn($z) => $z * 2;
$i = static function () { return 4; };
$j = function () { return function () { return 5; }; };
"#,
    );
}

#[test]
fn oracle_classes_and_conditions() {
    assert_oracle(
        r#"<?php
class Base {
    public const C = 1;
    public function m() { return self::C; }
}
class Child extends Base {
    public function m() { return parent::m(); }
}
interface Iface {
    public function im();
}
trait Tr {
    public function tm() { return 5; }
}
class UsesT {
    use Tr;
}
if (true) {
    class Cond {
        public static function s() { return 6; }
    }
}
"#,
    );
}

#[test]
fn oracle_anonymous_classes() {
    assert_oracle(
        r#"<?php
class B {
    public function x() { return 1; }
}
$o = new class extends B {
    public function y() { return 2; }
};
$p = new class {
    public function z() { return 3; }
};
"#,
    );
}

#[test]
fn oracle_namespaced_with_attributed_const() {
    assert_oracle(
        r#"<?php
namespace N;
const A = 1;
#[Attr]
const B = 2;
function f() {}
class C {}
if (true) {
    class D {}
}
$x = 1;
$m = function () use ($x) {};
"#,
    );
}

#[test]
fn oracle_class_inside_function_and_method_closure() {
    assert_oracle(
        r#"<?php
function make() {
    class Inner {
        public function q() { return 1; }
    }
    return new Inner();
}
class K {
    public function r() {
        $x = 1;
        return function () use ($x) { return $x; };
    }
}
"#,
    );
}

/// The stage-3 record-order probe: `assert_oracle` above compares a sorted
/// multiset, because the harness replica merges a method body's declarations
/// after the enclosing class's own record, while the old compiler appends a
/// declaration to the unit table the moment its statement finishes — inside
/// the class statement, for a method-body one. The declaration builder
/// (`crate::decl_builder`) has to reproduce the old compiler's table order
/// exactly: a closure's emitted `ZEND_DECLARE_FUNCTION` operand is the unit
/// index the C-ops pass looked up, and the builder's `place_table` asserts
/// each record's `idx` equals its position. This probe prints the two orders
/// side by side (no sorting) on fixtures that exercise every nesting shape,
/// so the builder's contract is decided by observation, not assumption.
fn order_probe(label: &str, src: &str) {
    let (unit, rec) = oracle(src);
    let decls = unit.decls.functions.borrow();
    let old: Vec<String> = decls
        .iter()
        .enumerate()
        .map(|(i, f)| {
            format!(
                "{i}: fn {}",
                String::from_utf8_lossy(&f.name).to_ascii_lowercase()
            )
        })
        .chain(
            unit.decls
                .classes
                .borrow()
                .iter()
                .enumerate()
                .map(|(i, c)| format!("{i}: class {}", String::from_utf8_lossy(&c.name))),
        )
        .collect();
    let new: Vec<String> = rec
        .functions
        .iter()
        .map(|f| format!("fn {}", String::from_utf8_lossy(&f.lc)))
        .chain(
            rec.classes
                .iter()
                .map(|c| format!("class {}", String::from_utf8_lossy(&c.name))),
        )
        .collect();
    println!("[order:{label}] old unit table:\n  {}", old.join("\n  "));
    println!("[order:{label}] records:\n  {}", new.join("\n  "));
    println!(
        "[order:{label}] closure_starts={:?} anon_class_starts={:?}",
        rec.closure_starts, rec.anon_class_starts
    );
}

#[test]
fn oracle_record_order_probe() {
    // Nested functions: post-order (the nested one lands before its
    // enclosing one, decl.rs's add happens after compile_body).
    order_probe(
        "nested",
        r#"<?php
function f() { function g() {} }
"#,
    );
    // Method-body declarations: the order discrepancy the harness header
    // flags. A named class may NOT be declared inside a method (C's
    // `CG(active_class_entry)` check, zend_compile.c:10031), so this uses the
    // shapes that are legal there: a nested fn and an anon class.
    order_probe(
        "method",
        r#"<?php
class K {
    public function r() {
        function q() {}
        return new class {};
    }
}
"#,
    );
    // A top-level anon class plus a closure in statement position.
    order_probe(
        "anon",
        r#"<?php
$a = new class {};
$f = function () {};
"#,
    );
    // A file-level class with a method containing a closure, plus a
    // top-level function after it.
    order_probe(
        "mixed",
        r#"<?php
class K {
    public function r() {
        return function () {};
    }
}
function tail() {}
"#,
    );
}
