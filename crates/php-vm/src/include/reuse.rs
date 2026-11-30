// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The compiled units of included files, kept for the rest of the request
//! so that including the same file again does not compile the same source
//! again.
//!
//! Without opcache php-src compiles a file at every `include` of it; a
//! test suite including a configuration or message file per test compiles
//! it hundreds of times. Compiling is deterministic in what it is given,
//! so a unit compiled from the same bytes of the same file, with the same
//! compiler inputs (the INI settings and builtins of
//! [`Vm::compile_fingerprint`], the same answer to every function the
//! compiler looked up), is the unit compiling it again would produce. It is
//! only kept when compiling it did nothing besides producing it that a
//! later include would have to repeat and cannot: no warning, no
//! `__halt_compiler()`, no anonymous class (named from a counter), no
//! declaration but closures, none of them a static closure that the
//! declaration caches (`ZEND_DECLARE_LAMBDA_FUNCTION`'s slot: the closures
//! of two compiles are two objects, those of one declaration one), no
//! static variable in the top-level code (whose values a new compile
//! starts afresh, and which a nested include of the same file still
//! running would share).
//!
//! Nothing a script can observe changes: the file is still opened and read
//! at every include (its bytes are compared), and the run-time caches a
//! kept unit carries were filled in the same request, whose classes and
//! functions are never removed.

use crate::compiler::{CompiledUnit, FunctionInfo, FunctionTable};
use crate::func::{flags, Func, UserFunction};
use crate::vm::Vm;
use php_runtime::ZStr;
use rustc_hash::FxHashMap;
use std::cell::RefCell;
use std::rc::Rc;

/// The most source bytes the kept units may have been compiled from.
const MAX_BYTES: usize = 32 << 20;

/// A kept unit and what it was compiled from.
struct Entry {
    src: Rc<[u8]>,
    unit: Rc<CompiledUnit>,
    /// [`Vm::compile_fingerprint`] when it was compiled.
    fingerprint: u64,
    skip_shebang: bool,
    ignore_other_files: bool,
    /// Every function the compiler looked up and what it found.
    lookups: Box<[Lookup]>,
}

#[derive(Default)]
struct Cache {
    /// By file name, as the include compiled it.
    entries: FxHashMap<Box<[u8]>, Entry>,
    bytes: usize,
    /// The files compiled once (most files are compiled once a request: a
    /// unit is recorded and kept from a file's second compile on).
    seen: rustc_hash::FxHashSet<Box<[u8]>>,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// Forgets every kept unit (request shutdown: their run-time caches name
/// this request's classes and functions).
pub(crate) fn clear() {
    let entries = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.bytes = 0;
        c.seen = rustc_hash::FxHashSet::default();
        std::mem::take(&mut c.entries)
    });
    drop(entries);
}

/// Whether file `filename` is compiled again in this request (the second
/// time or later), noting that it is compiled.
pub(crate) fn compiled_before(filename: &[u8]) -> bool {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.seen.contains(filename) {
            return true;
        }
        c.seen.insert(filename.into());
        false
    })
}

/// A function the compiler looked up: its lowercase name, whether it was
/// asked for as a preloaded function (all functions are seen then), and
/// what it found ([`identity`]).
pub(crate) type Lookup = (Box<[u8]>, bool, usize);

/// What a function lookup found, as a number: 0 for nothing, else the
/// address of the function.
fn identity(f: Option<&Func>) -> usize {
    match f {
        None => 0,
        Some(Func::User(u)) => Rc::as_ptr(u) as usize,
        Some(Func::Builtin(b)) => Rc::as_ptr(b) as usize,
    }
}

/// The function `lc` the compiler of file `filename` sees: all of them,
/// or with `ignore_other_files` only the user functions that file declared
/// (`ZEND_COMPILE_IGNORE_OTHER_FILES`, `zend_compile_ignore_function`).
pub(crate) fn visible<'v>(
    vm: &'v Vm,
    lc: &[u8],
    filename: &[u8],
    ignore_other_files: bool,
) -> Option<&'v Func> {
    vm.functions.get(lc).filter(|f| match f {
        Func::User(u) if ignore_other_files => u.code.filename.as_bytes() == filename,
        _ => true,
    })
}

/// The function table the compiler sees, recording each lookup.
pub(crate) struct Recording<'v> {
    vm: &'v Vm,
    filename: &'v [u8],
    ignore_other_files: bool,
    pub(crate) lookups: RefCell<Vec<Lookup>>,
}

impl<'v> Recording<'v> {
    pub(crate) fn new(vm: &'v Vm, filename: &'v [u8], ignore_other_files: bool) -> Self {
        Recording {
            vm,
            filename,
            ignore_other_files,
            lookups: RefCell::new(Vec::new()),
        }
    }

    fn note(&self, lc: &[u8], preloaded: bool, found: Option<&Func>) {
        let id = identity(found);
        let mut l = self.lookups.borrow_mut();
        // A name is usually looked up at each of its calls in a row.
        if l.last()
            .is_some_and(|(n, p, i)| **n == *lc && *p == preloaded && *i == id)
        {
            return;
        }
        l.push((lc.into(), preloaded, id));
    }
}

impl FunctionTable for Recording<'_> {
    fn find(&self, lc: &[u8]) -> Option<FunctionInfo> {
        let f = visible(self.vm, lc, self.filename, self.ignore_other_files);
        self.note(lc, false, f);
        f.map(FunctionInfo::of)
    }

    fn preloaded(&self, lc: &[u8]) -> Option<Rc<UserFunction>> {
        let f = self.vm.functions.get(lc);
        self.note(lc, true, f);
        match f {
            Some(Func::User(u)) if Vm::is_preloaded_name(lc) => Some(u.clone()),
            _ => None,
        }
    }
}

/// Whether compiling `unit` did nothing a later include could not repeat
/// (see the module documentation).
fn reusable(unit: &CompiledUnit) -> bool {
    unit.warnings.is_empty()
        && unit.meta.halt_offset.is_none()
        && unit.anon_end == unit.meta.anon_base
        && unit.hoisted_functions.is_empty()
        && unit.hoisted_classes.is_empty()
        && unit.decls.classes.borrow().is_empty()
        && unit.decls.const_attributes.borrow().is_empty()
        && unit.main.code.num_statics == 0
        && unit
            .decls
            .functions
            .borrow()
            .iter()
            .all(|f| f.flags & flags::CLOSURE != 0 && !declaration_cached(f))
}

/// Whether closures of declaration `f` may be cached by it
/// (`Vm::make_closure`: a static closure binding no variable and without
/// static variables).
fn declaration_cached(f: &UserFunction) -> bool {
    f.flags & flags::STATIC != 0 && f.uses.is_empty() && f.code.num_statics == 0
}

impl Vm {
    /// The unit kept for file `filename` compiled from `src`, when every
    /// compiler input is still what it was. What compiling it did besides
    /// producing it is done again.
    pub(crate) fn reuse_unit(
        &mut self,
        src: &Rc<[u8]>,
        filename: &ZStr,
        skip_shebang: bool,
        ignore_other_files: bool,
    ) -> Option<Rc<CompiledUnit>> {
        let known = CACHE.with(|c| c.borrow().entries.contains_key(filename.as_bytes()));
        if !known {
            return None;
        }
        let fingerprint = self.compile_fingerprint()?;
        let unit = CACHE.with(|c| {
            let c = c.borrow();
            let e = c.entries.get(filename.as_bytes())?;
            let same = e.fingerprint == fingerprint
                && e.skip_shebang == skip_shebang
                && e.ignore_other_files == ignore_other_files
                && (Rc::ptr_eq(&e.src, src) || *e.src == **src)
                && e.lookups.iter().all(|(lc, preloaded, id)| {
                    let f = if *preloaded {
                        self.functions.get(&**lc)
                    } else {
                        visible(self, lc, filename.as_bytes(), ignore_other_files)
                    };
                    identity(f) == *id
                });
            same.then(|| e.unit.clone())
        })?;
        for &i in &unit.meta.auto_globals {
            crate::auto_globals::note_compiled_index(i);
        }
        self.activate_compiled_auto_globals();
        if super::declares_anything(&unit) {
            self.units.push(unit.clone());
        }
        Some(unit)
    }

    /// Keeps `unit`, compiled from `src` of file `filename` with the
    /// function lookups `lookups`, when it can be reused.
    pub(crate) fn keep_unit(
        &mut self,
        src: &Rc<[u8]>,
        filename: &ZStr,
        skip_shebang: bool,
        ignore_other_files: bool,
        unit: &Rc<CompiledUnit>,
        lookups: Vec<Lookup>,
    ) {
        if !reusable(unit) {
            return;
        }
        let Some(fingerprint) = self.compile_fingerprint() else {
            return;
        };
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if let Some(old) = c.entries.remove(filename.as_bytes()) {
                c.bytes -= old.src.len();
            }
            if c.bytes + src.len() > MAX_BYTES {
                return;
            }
            c.bytes += src.len();
            c.entries.insert(
                filename.as_bytes().into(),
                Entry {
                    src: src.clone(),
                    unit: unit.clone(),
                    fingerprint,
                    skip_shebang,
                    ignore_other_files,
                    lookups: lookups.into_boxed_slice(),
                },
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::{Vm, VmOptions};
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Sink(Rc<RefCell<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn kept(path: &std::path::Path) -> bool {
        let name = path.to_string_lossy();
        super::CACHE.with(|c| c.borrow().entries.contains_key(name.as_bytes()))
    }

    /// Files included again behave as freshly compiled ones: the closures
    /// of two includes are two objects with statics of their own, the
    /// top-level code's static variables start afresh, a function declared
    /// in between is called, a rewritten file runs its new code. Expected
    /// output from `php8.5 -n`. Only the files that can be reused are kept.
    #[test]
    fn included_again_as_compiled_again() {
        let dir = std::env::temp_dir().join(format!("php-vm-reuse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let write = |name: &str, src: &str| std::fs::write(dir.join(name), src).expect("write");
        write(
            "sc.php",
            "<?php return function () { return static fn () => 1; };",
        );
        write("mainstatic.php", "<?php static $n = 0; return ++$n;");
        write(
            "cst.php",
            "<?php return function () { static $c = 0; return ++$c; };",
        );
        write(
            "call.php",
            "<?php $v = 1; try { byref($v); } catch (Error $e) { return $e->getMessage(); } return $v;",
        );
        write(
            "cfg.php",
            "<?php return ['a' => 1, 'f' => fn ($x) => $x * 2];",
        );
        write("warn.php", "<?php return (integer) 1;");
        let main = format!(
            "<?php $d = '{}';\n\
             $o1 = include \"$d/sc.php\"; $o2 = include \"$d/sc.php\"; var_dump($o1() === $o2());\n\
             for ($i = 0; $i < 3; $i++) {{ echo include \"$d/mainstatic.php\"; }} echo \"\\n\";\n\
             $c1 = include \"$d/cst.php\"; $c2 = include \"$d/cst.php\";\n\
             echo $c1(), $c1(), $c2(), $c2(), \"\\n\";\n\
             echo include \"$d/call.php\", \"\\n\";\n\
             eval('function byref(&$x) {{ $x = 2; }}');\n\
             echo include \"$d/call.php\", include \"$d/call.php\", \"\\n\";\n\
             for ($i = 0; $i < 3; $i++) {{ $c = include \"$d/cfg.php\"; echo $c['a'], $c['f']($i); }}\n\
             echo \"\\n\";\n\
             error_reporting(0); for ($i = 0; $i < 3; $i++) {{ echo include \"$d/warn.php\"; }}\n",
            dir.display()
        );
        let sink = Sink::default();
        let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
        vm.run_script(main.as_bytes(), "main.php");
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            "bool(false)\n111\n1212\nCall to undefined function byref()\n22\n101214\n111"
        );
        // The file rewritten: its new code runs.
        write(
            "cfg.php",
            "<?php return ['a' => 7, 'f' => fn ($x) => $x * 3];",
        );
        sink.0.borrow_mut().clear();
        let again = format!(
            "<?php $d = '{}';\n\
             for ($i = 0; $i < 2; $i++) {{ $c = include \"$d/cfg.php\"; echo $c['a'], $c['f']($i); }}\n\
             $f1 = include \"$d/cfg.php\"; $f2 = include \"$d/cfg.php\"; var_dump($f1['f'] === $f2['f']);\n",
            dir.display()
        );
        vm.run_script(again.as_bytes(), "again.php");
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            "7073bool(false)\n"
        );
        assert!(kept(&dir.join("cfg.php")), "a file without declarations");
        assert!(kept(&dir.join("cst.php")), "closures with static variables");
        assert!(kept(&dir.join("call.php")), "a call by name");
        assert!(
            !kept(&dir.join("sc.php")),
            "a closure the declaration caches"
        );
        assert!(
            !kept(&dir.join("mainstatic.php")),
            "static variables at the top"
        );
        assert!(!kept(&dir.join("warn.php")), "a compile warning");
        vm.request_reset();
        assert!(!kept(&dir.join("cfg.php")), "kept past the request");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
