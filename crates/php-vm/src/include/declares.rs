// Derived from php-src Zend/zend_language_scanner.l, Zend/zend_compile.c, Zend/zend_vm_def.h.
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `eval()` of code that only declares functions and classes.
//!
//! All that running such code does is to declare them, which
//! `zend_compile_top_stmt()` does as it compiles them, so nothing is compiled
//! here to be run: the declarations are made from the tree and bound, and the
//! bodies wait for their first call ([`super::later`]). Code with anything else
//! in it, or that does not compile, goes the way of a file
//! ([`super::Vm::op_include`]), which starts over and is the one that reports.

use super::later::{function_waits, hand_over, method_waits, LeftOut};
use super::LiteralCompile;
use crate::compiler::meta::DeclMeta;
use crate::compiler::{CompileOptions, CompiledUnit};
use crate::decl_builder::{build_fn_host, build_main_host, build_unit_from_decls, FnAst};
use crate::opcode::DeclTable;
use crate::vm::{Vm, VmResult};
use crate::zend_compile::{FileEnv, FnRecord, ZendCompile};
use php_parser::ast::{ClassDecl, ClassKind, ClassMemberKind, NameKind, Program, StmtKind};
use php_runtime::{Value, ZStr};
use std::rc::Rc;

/// Whether `src` starts as a declaration does.
fn starts_with_declaration(src: &[u8]) -> bool {
    let src = src.trim_ascii_start();
    let word = src
        .iter()
        .position(|c| !c.is_ascii_alphabetic())
        .map_or(src, |n| &src[..n]);
    match word.len() {
        5 => word.eq_ignore_ascii_case(b"class") || word.eq_ignore_ascii_case(b"final"),
        8 => {
            word.eq_ignore_ascii_case(b"function")
                || word.eq_ignore_ascii_case(b"abstract")
                || word.eq_ignore_ascii_case(b"readonly")
        }
        9 => word.eq_ignore_ascii_case(b"interface"),
        _ => false,
    }
}

/// A class of properties and methods alone whose bodies can wait.
fn plain_class(c: &ClassDecl) -> bool {
    matches!(c.kind, ClassKind::Class | ClassKind::Interface)
        && c.attributes.is_empty()
        && c.name.is_some()
        && (c.extends.iter())
            .chain(&c.implements)
            .all(|n| n.kind != NameKind::Relative)
        && c.members.iter().all(|m| match &m.kind {
            ClassMemberKind::Property(p) => {
                p.attributes.is_empty() && p.props.iter().all(|p| p.hooks.is_none())
            }
            ClassMemberKind::Method(m) => {
                if m.body.is_some() {
                    method_waits(m)
                } else {
                    m.attributes.is_empty()
                }
            }
            _ => false,
        })
}

/// Whether nothing but functions and classes this file knows is in `program`.
fn only_declares(program: &Program) -> bool {
    !program.multibyte
        && program.warnings.is_empty()
        && program.halt_compiler_offset.is_none()
        && !program.statements.is_empty()
        && program.statements.iter().all(|s| match &s.kind {
            StmtKind::Function(d) => function_waits(d),
            StmtKind::Class(c) => plain_class(c),
            StmtKind::Nop => true,
            _ => false,
        })
}

/// What declarations of the code `env` is for are made with.
pub(super) fn declaration_options(env: &FileEnv) -> Option<CompileOptions> {
    Some(CompileOptions {
        filename: env.filename.clone()?,
        is_eval: true,
        eval_class: None,
        assertions: env.assertions.unwrap_or_default(),
        eval_parent: None,
        closure_name: None,
        strict_types: env.strict_types,
        sprintf_builtin: false,
        array_map_builtin: false,
        strlen_builtin: false,
        special_builtins: 0,
        no_builtins: env.no_builtins,
        precision: env.precision,
        anon_base: 0,
        ct_constants: env.ct_constants.clone(),
        body_class_consts: Vec::new(),
        stack_limit: None,
        user_opcodes: Vec::new(),
        optimization_level: 0,
    })
}

impl Vm {
    /// `eval($v)` when that only declares; `None`, with nothing done, for the
    /// other ways.
    pub(super) fn eval_declares(&mut self, v: &Value) -> Option<VmResult<Value>> {
        let src = v.as_str()?;
        if !starts_with_declaration(src.as_bytes())
            || crate::observer::spec_observer()
            || !self.user_opcode_handlers.is_empty()
            || self.ini.get_bool("zend.multibyte")
        {
            return None;
        }
        let (file, line) = self.current_location();
        let literals = ZStr::begin_literal_generation();
        let compiling = LiteralCompile;
        let mut program = self.parse_source(src.as_bytes(), true, false).ok()?;
        if !only_declares(&program) {
            return None;
        }
        let made = self.make_declarations(&mut program, src, &file, line);
        self.forget_asked();
        drop(compiling);
        let unit = made?;
        // (As a file's: `Vm::compile_source_default`.)
        ZStr::permanentize_literals(literals);
        php_memlimit::lasting(|| self.units.push(unit.clone()));
        Some(self.declare_all(&unit).map(|()| Value::Null))
    }

    /// The unit of `program`, which only declares, with nothing declared yet;
    /// `None` when that is for the full way.
    fn make_declarations(
        &mut self,
        program: &mut Program,
        src: &ZStr,
        file: &ZStr,
        line: u32,
    ) -> Option<Rc<CompiledUnit>> {
        let ready = self.ready(file, line, false);
        let options = declaration_options(&ready.env)?;
        let (class_table, alone) = (ready.class_table.clone(), ready.alone.clone());
        let mut meta = DeclMeta::new(program, Rc::from(src.as_bytes()), &options);
        meta.class_table = class_table;
        let table = DeclTable::default();
        let mut left = Vec::new();
        let (mut hoisted_functions, mut hoisted_classes) = (Vec::new(), Vec::new());
        for s in &program.statements {
            match &s.kind {
                StmtKind::Function(d) => {
                    let record = FnRecord {
                        lc: d.name.name.to_ascii_lowercase(),
                        name: d.name.name.to_vec(),
                        line: d.span.line,
                        idx: None,
                        uses: None,
                        start: d.span.start,
                        nested: false,
                    };
                    let mut functions = table.functions.borrow_mut();
                    // (Declared twice, or declared before: an error.)
                    if self.functions.contains_key(record.lc.as_slice())
                        || functions
                            .iter()
                            .any(|f| f.name.as_bytes().eq_ignore_ascii_case(&record.lc))
                    {
                        return None;
                    }
                    let host =
                        build_fn_host(&record, &FnAst::Func(d), Rc::default(), None, &mut meta)
                            .ok()?;
                    left.push(LeftOut {
                        host: host.clone(),
                        start: d.span.start,
                        env: alone.clone(),
                    });
                    hoisted_functions.push(u32::try_from(functions.len()).ok()?);
                    functions.push(host);
                }
                StmtKind::Class(c) => {
                    let mut classes = table.classes.borrow_mut();
                    let decl = meta.build_class_decl(c, false, true, None).ok()?;
                    let index = classes.len();
                    if self.classes.contains_key(&decl.lc_name)
                        || classes.iter().any(|d| d.lc_name == decl.lc_name)
                        || !self.can_early_bind(&decl)
                    {
                        return None;
                    }
                    meta.note_early_bound(&decl, index, true);
                    let bodies = c.members.iter().filter_map(|m| match &m.kind {
                        ClassMemberKind::Method(m) => Some(m),
                        _ => None,
                    });
                    let mut env = None;
                    for (m, made) in bodies.zip(&decl.methods) {
                        debug_assert!(made.name.as_bytes().eq_ignore_ascii_case(&m.name.name));
                        if m.body.is_none() {
                            continue;
                        }
                        let env = env.get_or_insert_with(|| {
                            let mut env = ZendCompile::of_file(alone.file.clone());
                            env.class_name = Some(decl.name.clone());
                            env.class_lc = Some(decl.lc_name.as_bytes().to_vec());
                            Rc::new(env)
                        });
                        left.push(LeftOut {
                            host: made.func.clone(),
                            start: m.span.start,
                            env: env.clone(),
                        });
                    }
                    if crate::decl_builder::can_early_bind(&decl) {
                        hoisted_classes.push(u32::try_from(index).ok()?);
                    }
                    classes.push(Rc::new(decl));
                }
                _ => {}
            }
        }
        if !meta.warnings.is_empty() {
            return None;
        }
        let table = Rc::new(table);
        let main = build_main_host(table.clone(), options.filename, false, 0);
        let unit = Rc::new(build_unit_from_decls(
            crate::decl_builder::BuiltDecls {
                table,
                hoisted_functions,
                hoisted_classes,
                functions: Vec::new(),
                classes: Vec::new(),
                warnings: Vec::new(),
                main_num_statics: 0,
            },
            main,
            self.anon_counter,
        ));
        hand_over(program, left);
        Some(unit)
    }

    /// Declares what `unit` has: before its code would run what can be, then
    /// what its code would.
    fn declare_all(&mut self, unit: &Rc<CompiledUnit>) -> VmResult<()> {
        self.declare_hoisted(unit)?;
        let classes = unit.decls.classes.borrow();
        for d in classes.iter() {
            self.declare_class_stmt(d)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::starts_with_declaration;

    #[test]
    fn declarations_start_with_their_words() {
        for code in [
            "class A {}",
            "\n  final class A {}",
            "abstract class A {}",
            "FUNCTION f() {}",
            "interface I {}",
            "readonly class A {}",
        ] {
            assert!(starts_with_declaration(code.as_bytes()), "{code}");
        }
        for code in [
            "return 1;",
            "",
            "  ",
            "classes();",
            "$class = 1;",
            "if (1) {}",
        ] {
            assert!(!starts_with_declaration(code.as_bytes()), "{code}");
        }
    }
}
