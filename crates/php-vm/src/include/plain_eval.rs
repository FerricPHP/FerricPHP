// Derived from php-src Zend/zend_language_scanner.l, Zend/zend_execute.c, Zend/zend_vm_def.h.
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! `eval()` of code that declares nothing, as `compile_string()` and
//! `ZEND_INCLUDE_OR_EVAL` do it: the string is parsed where it is, compiled in
//! one pass to an op array, and that is run. No compiled unit is made (its
//! declarations, its host function, the records to use it again): code with a
//! function, a closure, a class, a static variable, a `const` or a `use`, code
//! that warns while it compiles, and code that does not compile go the way of a file
//! ([`Vm::op_include`]), which starts over and is the one that reports.
//!
//! php-src compiles the string each time. Here a string evaluated a second
//! time at the same place is kept as its op array, outside
//! `memory_get_usage()`, and later evals run that as long as a compile would
//! give the same ([`evals::Asked`]).

use super::evals::{self, Asked, Inputs};
use super::{LiteralCompile, OtherFiles};
use crate::compiler::CompiledUnit;
use crate::func::Func;
use crate::vm::{Vm, VmResult};
use crate::zend_execute::OpArray;
use crate::zend_op::{op, rt_constant, IS_CONST};
use php_parser::ast::{Stmt, StmtKind};
use php_runtime::{Kind, Value, ZStr};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// The most evals kept, and the longest source of one: past the first, all
/// are dropped.
const MAX_KEPT: usize = 256;
const MAX_SOURCE: usize = 64 << 10;

/// How many places are remembered for a second eval of the same string.
const SEEN: usize = 256;

/// An op array kept for one string evaluated at one place.
struct Kept {
    file: ZStr,
    line: u32,
    src: ZStr,
    code: Rc<OpArray>,
    inputs: Inputs,
    /// [`php_support::ini::registry::IniRegistry::generation`] as `inputs` was
    /// last compared.
    settings_as_of: Cell<u64>,
    asked: Asked,
}

/// The evals seen and kept, for as long as the VM.
pub(crate) struct PlainEvals {
    /// Hashes of the last evals not kept, each at its low bits.
    seen: Box<[u64]>,
    kept: HashMap<u64, Kept, rustc_hash::FxBuildHasher>,
    /// What the last eval was compiled with.
    ready: Option<Ready>,
    /// What the compiler is told of the builtins, and the generation of the
    /// internal functions it was asked under.
    builtins: Cell<Option<(u64, Builtins)>>,
}

impl Default for PlainEvals {
    fn default() -> Self {
        PlainEvals {
            seen: Box::default(),
            kept: HashMap::default(),
            ready: None,
            builtins: Cell::new(None),
        }
    }
}

/// What all that a [`Ready`] environment was made from is known by.
#[derive(PartialEq, Clone, Copy)]
struct MadeFrom {
    /// Where the VM and its class table are: the lookups read them there.
    vm: usize,
    classes: usize,
    internal_functions: u64,
    constants: (u64, u64),
    settings: u64,
    precision: i64,
    no_builtins: bool,
    strict_types: bool,
    line: u32,
}

/// The environment of the evals at one place, for the next one there.
pub(super) struct Ready {
    from: MadeFrom,
    file: ZStr,
    pub(super) env: crate::zend_compile::OfFile,
    /// The classes there are, for the constant expressions of declarations.
    pub(super) class_table: Option<crate::compiler::ct_eval::CtClassTable>,
    /// The environment of bodies compiled later ([`super::later`]), which is
    /// told of what is there in every script alone.
    pub(super) alone: Rc<crate::zend_compile::ZendCompile>,
    /// What its lookups noted, which nobody asks for.
    asked: Rc<RefCell<Vec<crate::compiler::ct_eval::CtAsked>>>,
}

/// Which of the functions the compiler has ops for are the engine's own.
#[derive(Clone, Copy)]
pub(super) struct Builtins {
    pub(super) sprintf: bool,
    pub(super) array_map: bool,
    pub(super) strlen: bool,
    pub(super) special: u32,
}

/// `eval()`'d code ready to run.
pub(super) enum Plain {
    /// It is `return` of a constant, which is all a run would give (the
    /// `new_op_array->last == 1` case of `ZEND_INCLUDE_OR_EVAL`).
    Constant(Value),
    /// Its op array.
    Code(Rc<OpArray>),
    /// The unit of code that makes closures, which they are declared in.
    Unit(Rc<CompiledUnit>),
}

/// What code declares, going by its words ([`declares`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Declares {
    Nothing,
    Closures,
    More,
}

/// The value of `oa` when all it does is to return a constant.
fn returned_constant(oa: &OpArray) -> Option<Value> {
    let [ret] = oa.block.ops() else { return None };
    if ret.opcode != op::RETURN || ret.op1_type != IS_CONST {
        return None;
    }
    // SAFETY: the op's literal, laid out behind the ops.
    Some(unsafe { (*rt_constant(ret, ret.op1)).clone() })
}

/// Whether running the same op array again shows nowhere: a literal array is
/// held by the op array, which php-src frees after each run
/// (`debug_zval_dump()` shows its count).
fn shows_nothing(oa: &OpArray) -> bool {
    oa.block.literals().iter().all(|v| match v.kind() {
        Kind::Array(a) => a.is_empty_handle(),
        Kind::Object(_) | Kind::Resource(_) | Kind::Reference(_) => false,
        _ => true,
    })
}

/// Whether `src` may declare a closure, or a function, a class or a static
/// variable, by its words: for those [`Vm::compile_plain`] would be work for
/// nothing. (A word in a string or a comment only costs the eval its short
/// way, and a declaration this misses is found when the code is compiled.)
fn declares(src: &[u8]) -> Declares {
    let mut found = Declares::Nothing;
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80;
    let mut at = 0;
    // The last byte that is no blank before the word.
    let mut before = b';';
    while at < src.len() {
        let c = src[at];
        if !word(c) {
            if !c.is_ascii_whitespace() {
                before = c;
            }
            at += 1;
            continue;
        }
        let len = src[at..].iter().take_while(|&&c| word(c)).count();
        let (name, rest) = src[at..].split_at(len);
        at += len;
        // (`$class`, `$o->class`, `X::class` declare nothing.)
        if !matches!(c | 0x20, b'c' | b'e' | b'f' | b'i' | b's' | b't')
            || matches!(before, b'$' | b':' | b'>')
        {
            before = c;
            continue;
        }
        before = c;
        let is = |w: &[u8]| name.eq_ignore_ascii_case(w);
        if is(b"function") || is(b"fn") {
            // `function (`, `function &(`: not `function f(`.
            let mut next = rest.iter().filter(|c| !c.is_ascii_whitespace());
            let first = next.next();
            let first = first.filter(|c| **c != b'&').or_else(|| next.next());
            if first != Some(&b'(') {
                return Declares::More;
            }
            found = Declares::Closures;
        }
        if is(b"class") || is(b"interface") {
            return Declares::More;
        }
        if is(b"trait") || is(b"enum") || is(b"static") {
            // `static $n`, `static fn`, `trait T`: not `static::m()`.
            let next = rest.iter().find(|c| !c.is_ascii_whitespace());
            let closure = is(b"static")
                && rest.trim_ascii_start().get(..2).is_some_and(|w| {
                    w.eq_ignore_ascii_case(b"fn") || w.eq_ignore_ascii_case(b"fu")
                });
            if !closure && next.is_some_and(|&c| c == b'$' || word(c)) {
                return Declares::More;
            }
        }
    }
    found
}

/// Whether there is a `use` or a `const` among `stmts`. What C refuses or warns
/// of in them (a name in use already, reserved or without effect, a value that
/// is no constant expression) is found where the declarations of a file are
/// compiled ([`crate::compiler::DeclMeta`]).
fn has_use_or_const(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|s| match &s.kind {
        StmtKind::Use { .. } | StmtKind::GroupUse { .. } | StmtKind::Const { .. } => true,
        StmtKind::Namespace { body: Some(b), .. } => has_use_or_const(b),
        _ => false,
    })
}

impl Vm {
    /// What the compiler is told of the builtins: asked again only when an
    /// internal function came or went.
    pub(super) fn compile_builtins(&self) -> Builtins {
        if let Some((_, b)) = (self.plain_evals.builtins.get())
            .filter(|(g, _)| *g == self.internal_fn_gen && !self.compile_no_builtins)
        {
            return b;
        }
        let own = |name: &[u8]| matches!(self.functions.get(name), Some(Func::Builtin(_)));
        let b = Builtins {
            sprintf: own(b"sprintf"),
            array_map: own(b"array_map"),
            strlen: own(b"strlen"),
            special: self.special_builtins(),
        };
        if !self.compile_no_builtins {
            self.plain_evals
                .builtins
                .set(Some((self.internal_fn_gen, b)));
        }
        b
    }

    /// The code of `eval($v)`, if it is the plain kind; `None` for the way of
    /// a file. Nothing has happened then that the other way would not do.
    pub(super) fn plain_eval(&mut self, v: &Value) -> Option<Plain> {
        let src = v.as_str()?;
        if crate::observer::spec_observer() || !self.user_opcode_handlers.is_empty() {
            return None;
        }
        let (file, line) = self.current_location();
        let key = (src.hash_value() ^ file.hash_value().rotate_left(17))
            .wrapping_add(u64::from(line).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let code = match self.kept_plain(key, &file, line, src) {
            Some(code) => code,
            None => {
                match declares(src.as_bytes()) {
                    Declares::Nothing => {}
                    // (Evaluated again it is kept: `Vm::keep_eval`.)
                    Declares::Closures if !self.seen_before(key) => {
                        return self
                            .compile_with_closures(src, &file, line)
                            .map(Plain::Unit);
                    }
                    _ => return None,
                }
                let again = src.len() <= MAX_SOURCE && self.seen_before(key);
                let kept = if again {
                    self.keep_plain(key, &file, line, src)
                } else {
                    None
                };
                match kept {
                    Some(code) => code,
                    None => Rc::from(self.compile_plain(src, &file, line)?),
                }
            }
        };
        Some(match returned_constant(&code) {
            Some(v) => Plain::Constant(v),
            None => Plain::Code(code),
        })
    }

    /// Notes the eval `key`; whether it was the last one noted in its place.
    fn seen_before(&mut self, key: u64) -> bool {
        let seen = &mut self.plain_evals.seen;
        if seen.is_empty() {
            *seen = php_memlimit::cached(|| vec![0; SEEN].into_boxed_slice());
        }
        #[allow(clippy::cast_possible_truncation)] // its low bits
        let place = &mut seen[key as usize % SEEN];
        std::mem::replace(place, key) == key
    }

    fn kept_plain(&self, key: u64, file: &ZStr, line: u32, src: &ZStr) -> Option<Rc<OpArray>> {
        let k = self.plain_evals.kept.get(&key)?;
        if k.line != line || k.file != *file || k.src != *src {
            return None;
        }
        let settings = self.ini.generation();
        if k.settings_as_of.get() != settings || !k.inputs.same_code(self) {
            if self.eval_inputs()? != k.inputs {
                return None;
            }
            k.settings_as_of.set(settings);
        }
        k.asked.holds(self).then(|| k.code.clone())
    }

    /// Compiles `src` to be kept, in memory that is no request's.
    #[cold]
    #[inline(never)]
    fn keep_plain(&mut self, key: u64, file: &ZStr, line: u32, src: &ZStr) -> Option<Rc<OpArray>> {
        let inputs = self.eval_inputs()?;
        let settings = self.ini.generation();
        php_memlimit::cached(|| {
            // (Copies: the strings of the request go with it.)
            let (file, src) = (ZStr::from(file.as_bytes()), ZStr::from(src.as_bytes()));
            let asked = Rc::new(RefCell::new(Vec::new()));
            let (oa, constants) =
                self.compile_plain_told(&src, &file, line, Some(asked.clone()))?;
            let facts = asked.take();
            if !shows_nothing(&oa) || facts.iter().any(evals::Fact::is_of_request) {
                return None;
            }
            let code = Rc::<OpArray>::from(oa);
            let kept = &mut self.plain_evals.kept;
            if kept.len() >= MAX_KEPT {
                kept.clear();
            }
            kept.insert(
                key,
                Kept {
                    file,
                    line,
                    src,
                    code: code.clone(),
                    inputs,
                    settings_as_of: Cell::new(settings),
                    asked: Asked { constants, facts },
                },
            );
            Some(code)
        })
    }

    fn compile_plain(&mut self, src: &ZStr, file: &ZStr, line: u32) -> Option<Box<OpArray>> {
        self.compile_plain_told(src, file, line, None)
            .map(|(oa, _)| oa)
    }

    /// The unit of `src`, which makes closures and declares nothing else.
    fn compile_with_closures(
        &mut self,
        src: &ZStr,
        file: &ZStr,
        line: u32,
    ) -> Option<Rc<CompiledUnit>> {
        if self.ini.get_bool("zend.multibyte") {
            return None;
        }
        let literals = ZStr::begin_literal_generation();
        let compiling = LiteralCompile;
        let program = self.parse_source(src.as_bytes(), true, false).ok()?;
        let (mut c, _) = self.compile_tree(&program, file, line, None)?;
        let declared = c.take_record();
        let anon_counter = self.anon_counter;
        let nothing_else = declared.functions.iter().all(|f| f.uses.is_some())
            && declared.classes.is_empty()
            && declared.const_attributes.is_empty()
            && declared.warnings.is_empty()
            && c.static_variables.is_empty()
            && c.anon_next == anon_counter;
        if !nothing_else {
            return None;
        }
        let options = super::declares::declaration_options(&c.file)?;
        let table = self.plain_evals.ready.as_ref()?.class_table.clone();
        let source = Rc::from(src.as_bytes());
        let built = crate::decl_builder::build_decls(&program, source, options, &declared, table);
        self.forget_asked();
        let built = built.ok()?;
        if !built.warnings.is_empty() || built.main_num_statics != 0 {
            return None;
        }
        let name = c.file.filename.clone()?;
        let main = crate::decl_builder::build_main_host(
            built.table.clone(),
            name.clone(),
            c.file.strict_types,
            0,
        );
        let unit = crate::decl_builder::build_unit_from_decls(built, main, anon_counter);
        crate::zend_execute::attach_unit_op_arrays(c, &name, &unit)?;
        drop(compiling);
        self.activate_compiled_auto_globals();
        // (As a file's: `Vm::compile_source_default`.)
        let unit = Rc::new(unit);
        ZStr::permanentize_literals(literals);
        php_memlimit::lasting(|| self.units.push(unit.clone()));
        Some(unit)
    }

    /// The environment to compile an eval in at `line` of `file`: the one of
    /// the last eval, if that was there too and nothing it was made from is
    /// different.
    pub(super) fn ready(&mut self, file: &ZStr, line: u32, strict_types: bool) -> &Ready {
        let from = MadeFrom {
            vm: std::ptr::from_ref(&*self).addr(),
            classes: std::ptr::from_ref(&*self.classes).addr(),
            internal_functions: self.internal_fn_gen,
            constants: (
                self.constants.version(),
                self.deprecated_constants.version(),
            ),
            settings: self.ini.generation(),
            precision: self.precision,
            no_builtins: self.compile_no_builtins,
            strict_types,
            line,
        };
        let same = |r: &Ready| r.from == from && r.file == *file;
        if !self.plain_evals.ready.as_ref().is_some_and(same) {
            // (Not the request's memory: it stays for the next one.)
            self.plain_evals.ready = Some(php_memlimit::cached(|| self.make_ready(from, file)));
        }
        self.plain_evals.ready.as_ref().expect("made just now")
    }

    /// Drops what the lookups noted for the eval just compiled: the next would
    /// look through it, and it is the request's memory.
    pub(super) fn forget_asked(&self) {
        if let Some(r) = &self.plain_evals.ready {
            drop(r.asked.take());
        }
    }

    fn make_ready(&mut self, from: MadeFrom, file: &ZStr) -> Ready {
        let constants = self.ct_constants();
        let file = ZStr::from(file.as_bytes());
        let found = self.compile_lookups(Some(&constants), false, OtherFiles::Seen);
        let asked = found.ct_asked.clone();
        let class_table = found.ct_class_table.clone();
        let name = eval_name(&file, from.line);
        let env = self.plain_env(found, name.clone(), from.strict_types);
        let alone = crate::zend_compile::FileEnv {
            internal: env.internal.clone(),
            ct_constants: Some(constants),
            filename: Some(name),
            no_builtins: env.no_builtins,
            precision: env.precision,
            assertions: env.assertions,
            strict_types: from.strict_types,
            ..Default::default()
        };
        Ready {
            from,
            file,
            env,
            class_table,
            alone: Rc::new(crate::zend_compile::ZendCompile::of_file(alone.into())),
            asked,
        }
    }

    /// The environment `eval()`'d code named `name` compiles in.
    fn plain_env(
        &self,
        found: super::CompileLookups,
        name: ZStr,
        strict_types: bool,
    ) -> crate::zend_compile::OfFile {
        crate::zend_compile::FileEnv {
            internal: Some(found.internal),
            user_fns: found.user_fns,
            ct_constants: found.ct_constants,
            class_const: found.class_const,
            method_on_zend: Some(crate::zend_compile::static_method_lookup(
                Rc::from([]),
                Some(found.others),
            )),
            filename: Some(name),
            no_builtins: self.compile_no_builtins,
            precision: Some(self.precision),
            assertions: Some(self.ini.get_long("zend.assertions")),
            strict_types,
            ..Default::default()
        }
        .into()
    }

    /// `compile_string()`: `src` as an op array, with the constants it had
    /// substituted when `told` asks what it depends on.
    fn compile_plain_told(
        &mut self,
        src: &ZStr,
        file: &ZStr,
        line: u32,
        told: Option<evals::Told>,
    ) -> Option<(Box<OpArray>, Vec<crate::compiler::CtLookup>)> {
        if self.ini.get_bool("zend.multibyte") {
            return None;
        }
        let _ = ZStr::begin_literal_generation();
        let _compiling = LiteralCompile;
        let program = self.parse_source(src.as_bytes(), true, false).ok()?;
        let (mut c, constants) = self.compile_tree(&program, file, line, told)?;
        let declared = c.take_record();
        if !(declared.functions.is_empty()
            && declared.classes.is_empty()
            && declared.const_attributes.is_empty()
            && declared.warnings.is_empty()
            && c.static_variables.is_empty()
            && c.anon_next == self.anon_counter)
        {
            return None;
        }
        // (The compiler goes with it, and its lookups in the VM's tables.)
        let name = c.file.filename.clone()?;
        let oa = crate::zend_execute::build_op_array(c, &name, &mut Vec::new())?;
        self.activate_compiled_auto_globals();
        Some((oa, constants))
    }

    /// The code of an eval compiled, its declarations noted, if it declares no
    /// function by name and no class.
    fn compile_tree(
        &mut self,
        program: &php_parser::Program,
        file: &ZStr,
        line: u32,
        told: Option<evals::Told>,
    ) -> Option<(
        crate::zend_compile::ZendCompile,
        Vec<crate::compiler::CtLookup>,
    )> {
        if !program.warnings.is_empty()
            || program.halt_compiler_offset.is_some()
            || has_use_or_const(&program.statements)
        {
            return None;
        }
        let strict_types = Vm::file_strict_types(&program.statements).ok()?;
        let scanned = crate::zend_compile::scan_file_decls(&program.statements);
        if !(scanned.functions.is_empty()
            && scanned.file_classes.is_empty()
            && scanned.inner_classes.is_empty()
            && scanned.anon_classes.is_empty())
        {
            return None;
        }
        let (of_file, asked) = match told {
            None => (self.ready(file, line, strict_types).env.clone(), None),
            Some(told) => {
                let (constants, log) = self.ct_constants().recording();
                let found = self.compile_lookups(Some(&constants), false, OtherFiles::Told(told));
                let name = eval_name(file, line);
                (self.plain_env(found, name, strict_types), Some(log))
            }
        };
        let mut env = crate::zend_compile::ZendCompile::of_file(of_file);
        env.anon_base = self.anon_counter;
        env.anon_next = self.anon_counter;
        env.stack_limit = self.compile_stack_limit();
        env.is_eval = true;
        let _persist = crate::zend_opcode::PersistImmutableLiterals::new(false);
        let compiled =
            crate::zend_compile::ZendCompile::compile_script_env(&program.statements, env);
        self.forget_asked();
        let constants = asked.map(|a| a.take()).unwrap_or_default();
        Some((compiled.ok()?, constants))
    }

    /// Runs `eval($v)` from the frame `ex` when it is code that declares
    /// nothing; `None` for the way of a file ([`Vm::plain_eval`]). An empty
    /// string is not compiled (`compile_string()` returns NULL): false.
    ///
    /// # Safety
    /// `ex` is the live frame on C's ops running the eval; `in_function` says
    /// whether it runs on a symbol table of its own.
    pub(crate) unsafe fn eval_plain(
        &mut self,
        v: &Value,
        ex: *mut crate::vm_stack::ExecuteData,
        in_function: bool,
    ) -> Option<VmResult<Value>> {
        if v.as_str().is_some_and(ZStr::is_empty) {
            return Some(Ok(Value::Bool(false)));
        }
        if let Some(r) = self.eval_declares(v) {
            return Some(r);
        }
        let (code, unit);
        let code: &OpArray = match self.plain_eval(v)? {
            Plain::Constant(v) => return Some(Ok(v)),
            Plain::Code(c) => {
                code = c;
                &code
            }
            // (Held while it runs.)
            Plain::Unit(u) => {
                unit = u;
                unit.main.code.zend.get()?
            }
        };
        if !in_function {
            return Some(crate::zend_execute::run_code(self, code, true));
        }
        // As `Vm::include_in_function_full`: the function's frame is attached
        // again when the code took variables over.
        // SAFETY: the caller's; the table lives as long as its function's
        // frame, suspended in this op.
        unsafe {
            let t = crate::zend_execute::function_symbol_table(ex);
            let takeovers = crate::zend_execute::symtab_takeovers();
            let r = crate::zend_execute::run_code_in_table(self, code, t);
            if crate::zend_execute::symtab_takeovers() != takeovers {
                crate::zend_execute::attach_symbol_table(&mut *t, ex);
            }
            Some(r)
        }
    }

    /// How many evals are kept as op arrays.
    #[cfg(test)]
    pub(crate) fn kept_plain_evals(&self) -> usize {
        self.plain_evals.kept.len()
    }
}

/// `zend_make_compiled_string_description()`: the name eval'd code has.
pub(super) fn eval_name(file: &ZStr, line: u32) -> ZStr {
    let mut digits = [0u8; 10];
    let mut at = digits.len();
    let mut n = line;
    loop {
        at -= 1;
        #[allow(clippy::cast_possible_truncation)] // a digit
        {
            digits[at] = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 {
            break;
        }
    }
    let parts: [&[u8]; 4] = [file.as_bytes(), b"(", &digits[at..], b") : eval()'d code"];
    ZStr::fill_exact(parts.iter().map(|p| p.len()).sum(), false, |w| {
        for p in parts {
            w.push(p);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{declares, Declares};

    #[test]
    fn declarations_are_known_by_their_words() {
        for code in [
            "function f() {}",
            "abstract  class A {}",
            "enum E {}",
            "static $n = 1;",
            "interface I {}",
            "new class {};",
            "trait\nT {}",
        ] {
            assert_eq!(declares(code.as_bytes()), Declares::More, "{code}");
        }
        for code in [
            "return 1;",
            "return X::class;",
            "return X :: class;",
            "$class = $o->function;",
            "$enum = 1; return $trait + $static;",
            "return static::m();",
            "return static::$n;",
            "functional(); $a_fn = classes();",
            "enum(1); trait();",
            "",
        ] {
            assert_eq!(declares(code.as_bytes()), Declares::Nothing, "{code}");
        }
        for code in [
            "return fn() => 1;",
            "return FUNCTION &($a) {};",
            "$x = static fn() => 1;",
            "return static function () {};",
        ] {
            assert_eq!(declares(code.as_bytes()), Declares::Closures, "{code}");
        }
    }
}
