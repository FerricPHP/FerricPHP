// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Classes of a cached script are linked once and handed back in later
//! requests (php-src's inheritance cache, `zend_inheritance_cache_get` in
//! Zend/zend_inheritance.c), with nothing a program can see changed: every
//! request starts with fresh static properties, constants and static
//! variables, and a parent declared afresh links its subclasses afresh.
//!
//! The script cache here is a minimal stand-in for opcache: an included
//! file is compiled once and the same unit serves every later include, as
//! `opcache_precompiled_hook` serves it. Expected outputs from
//! `/usr/bin/php8.5 -d opcache.enable=1` through its built-in server, one
//! request after another.

use php_runtime::ZStr;
use php_vm::compiler::CompiledUnit;
use php_vm::include::{CompileOutcome, QuickInclude};
use php_vm::{Vm, VmOptions, VmResult};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::rc::Rc;

#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

thread_local! {
    static UNITS: RefCell<HashMap<Vec<u8>, Rc<CompiledUnit>>> = RefCell::new(HashMap::new());
}

fn compile_and_keep(
    vm: &mut Vm,
    src: Rc<[u8]>,
    filename: &ZStr,
    skip_shebang: bool,
) -> VmResult<CompileOutcome> {
    let out = vm.compile_source_default(src, filename, false, skip_shebang)?;
    if let CompileOutcome::Ok(unit) = &out {
        UNITS.with(|u| {
            u.borrow_mut()
                .insert(filename.as_bytes().to_vec(), unit.clone())
        });
    }
    Ok(out)
}

fn kept_unit(vm: &mut Vm, filename: &ZStr) -> VmResult<Option<Rc<CompiledUnit>>> {
    let Some(unit) = UNITS.with(|u| u.borrow().get(filename.as_bytes()).cloned()) else {
        return Ok(None);
    };
    unit.clear_runtime_caches();
    if !vm.install_cached_unit(&unit, filename) {
        return Ok(None);
    }
    Ok(Some(unit))
}

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tree(name: &str, files: &[(&str, &str)]) -> Tree {
    let dir = std::env::temp_dir().join(format!(
        "php-vm-linked-class-reuse-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    for (f, body) in files {
        std::fs::write(dir.join(f), body).expect("write");
    }
    Tree(dir.canonicalize().expect("canonical temp dir"))
}

const BASE: &str = "<?php\nclass Base { public static $n = 0; public static $arr = [1]; const K = 'k1'; public static function bump() { return ++static::$n; } public function who() { return 'base1'; } }\ninterface Shape { const SIDES = 0; public function area(): float; }\n";

const CHILD: &str = "<?php\nrequire_once __DIR__ . '/base.php';\nclass Child extends Base implements Shape { public static $m = 10; const K2 = self::K . '+'; public function area(): float { return 1.5; } public function __toString(): string { return 'child'; } }\nclass Later extends Early { public static $z = 5; }\nclass Early { public function hi() { return 'early'; } }\nif (!function_exists('cond_fn')) { function cond_fn() { static $c = 0; return ++$c; } }\n";

fn index(dir: &std::path::Path) -> String {
    format!(
        "<?php\necho class_exists('Child', false) ? 'stale ' : 'fresh ';\nrequire_once '{}/child.php';\nBase::$arr[] = 2;\necho Base::bump(), Base::bump(), ' ', Child::$m++, Child::$m, ' ', Child::K2, ' ', (new Child)->who(), ' ', (string) new Child, ' ';\necho Later::$z++, Later::$z, ' ', (new Later)->hi(), ' ', cond_fn(), cond_fn(), ' ', count(Base::$arr), ' ';\necho Child::SIDES, ' ', (new Child) instanceof Stringable ? 'S' : '-', \"\\n\";\n",
        dir.display()
    )
}

fn class_addr(vm: &Vm, lc: &str) -> usize {
    vm.classes
        .get(&ZStr::from(lc))
        .map_or(0, |c| Rc::as_ptr(c) as usize)
}

#[test]
fn a_cached_scripts_classes_start_every_request_fresh() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let t = tree("fresh", &[("base.php", BASE), ("child.php", CHILD)]);
    let main = index(&t.0);
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let mut addrs = Vec::new();
    for _ in 0..3 {
        sink.0.borrow_mut().clear();
        vm.run_script(main.as_bytes(), "index.php");
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            "fresh 12 1011 k1+ base1 child 56 early 12 2 0 S\n"
        );
        addrs.push((class_addr(&vm, "base"), class_addr(&vm, "child")));
        vm.request_reset();
    }
    // Linked in the first request, handed back in the next two.
    assert_ne!(addrs[0].0, 0);
    assert_eq!(addrs[0], addrs[1]);
    assert_eq!(addrs[1], addrs[2]);

    // The parent's file changes and is compiled again (the cache drops
    // it, as opcache does on a newer modification time): the subclass of
    // the unchanged file is linked to the new parent.
    std::fs::write(t.0.join("base.php"), BASE.replace("base1", "base2")).expect("write");
    let base_path = t.0.join("base.php");
    UNITS.with(|u| {
        u.borrow_mut()
            .remove(base_path.to_string_lossy().as_bytes())
    });
    for _ in 0..2 {
        sink.0.borrow_mut().clear();
        vm.run_script(main.as_bytes(), "index.php");
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            "fresh 12 1011 k1+ base2 child 56 early 12 2 0 S\n"
        );
        vm.request_reset();
    }
}

/// A class whose link depended on a class that is now another one (an
/// interface declared by a different file in each request) is linked
/// again, and one declared twice in a request is never handed out twice.
#[test]
fn a_kept_link_is_not_reused_when_what_it_looked_up_changed() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let t = tree(
        "deps",
        &[
            ("i1.php", "<?php interface I { function f(); }\n"),
            (
                "i2.php",
                "<?php interface I { function f(); function g(); }\n",
            ),
            (
                "c.php",
                "<?php abstract class C implements I { public static $s = 0; }\n",
            ),
        ],
    );
    let run = |vm: &mut Vm, sink: &Sink, iface: &str| {
        sink.0.borrow_mut().clear();
        let main = format!(
            "<?php\nrequire '{d}/{iface}';\nrequire '{d}/c.php';\nC::$s++; echo C::$s, ' ', implode(',', get_class_methods('C')), \"\\n\";\n",
            d = t.0.display()
        );
        vm.run_script(main.as_bytes(), "index.php");
        let out = String::from_utf8_lossy(&sink.0.borrow()).into_owned();
        vm.request_reset();
        out
    };
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    assert_eq!(run(&mut vm, &sink, "i1.php"), "1 f\n");
    assert_eq!(run(&mut vm, &sink, "i2.php"), "1 f,g\n");
    assert_eq!(run(&mut vm, &sink, "i2.php"), "1 f,g\n");
    assert_eq!(run(&mut vm, &sink, "i1.php"), "1 f\n");
}

/// The constant expressions of a cached script carry no request state
/// either: their run-time caches are cleared with the code's, so a class
/// constant read from a static property's default, a property's default,
/// a parameter's default or an attribute argument resolves its class in
/// each request again (autoloading it there), and the constant's private
/// constants are read from its own class. A cache kept from the first
/// request answered with that request's class, never declared in the
/// next: "Cannot access private constant self::A".
#[test]
fn constant_expressions_of_a_cached_script_resolve_classes_every_request() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let t = tree(
        "constexpr",
        &[
            (
                "Names.php",
                "<?php\nnamespace C;\nfinal class Names { private const A = ['a' => 1]; private const B = ['b' => 2]; public const LIST = self::A + self::B; }\n",
            ),
            (
                "Reader.php",
                "<?php\nnamespace C;\n#[\\Attribute] class Tag { public function __construct(public $v) {} }\n#[Tag(Names::LIST)] class Reader { private static $names = Names::LIST; public $copy = Names::LIST; public static function get() { return self::$names; } public function pick($x = Names::LIST) { return $x; } }\n",
            ),
        ],
    );
    let main = format!(
        "<?php\nspl_autoload_register(function ($c) {{ echo \"load($c) \"; @include '{}/' . substr($c, 2) . '.php'; }});\ntry {{ $r = new C\\Reader; echo count(C\\Reader::get()), count($r->copy), count($r->pick()), count((new ReflectionClass($r))->getAttributes()[0]->newInstance()->v), \"\\n\"; }} catch (Throwable $e) {{ echo get_class($e), ': ', $e->getMessage(), \"\\n\"; }}\n",
        t.0.display()
    );
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    for _ in 0..3 {
        sink.0.borrow_mut().clear();
        vm.run_script(main.as_bytes(), "index.php");
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            "load(C\\Reader) load(C\\Names) 2222\n"
        );
        vm.request_reset();
    }
}

/// A hot loop of a cached script calls `strpos()` in a namespace: the
/// global function in a request that does not declare `N\strpos`, the
/// namespaced one in a request that does. The compiled loop (the JIT's
/// frameless call row, which trusts the call site it was planned with) must
/// not keep the first request's answer. Expected outputs from
/// `/usr/bin/php8.5`, a request at a time.
#[test]
fn a_compiled_loops_builtin_call_resolves_again_every_request() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let t = tree(
        "frameless",
        &[
            (
                "loop.php",
                "<?php\nnamespace N;\nfunction run() { $n = 0; for ($i = 0; $i < 20000; $i++) { $n += strpos('abcW', 'W'); } return $n; }\n",
            ),
            (
                "shadow.php",
                "<?php\nnamespace N;\nfunction strpos($h, $n) { return 1; }\n",
            ),
        ],
    );
    let plain = format!(
        "<?php\nrequire_once '{}/loop.php';\necho \\N\\run(), \"\\n\";\n",
        t.0.display()
    );
    let shadowed = format!(
        "<?php\nrequire_once '{0}/shadow.php';\nrequire_once '{0}/loop.php';\necho \\N\\run(), \"\\n\";\n",
        t.0.display()
    );
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    for (main, want) in [
        (&plain, "60000\n"),
        (&shadowed, "20000\n"),
        (&plain, "60000\n"),
        (&plain, "60000\n"),
        (&shadowed, "20000\n"),
    ] {
        sink.0.borrow_mut().clear();
        vm.run_script(main.as_bytes(), "index.php");
        assert_eq!(String::from_utf8_lossy(&sink.0.borrow()), want);
        vm.request_reset();
    }
}

/// A class whose parent, trait and interface are autoloaded while it is
/// declared is kept and handed back like any other: `zend_do_link_class`
/// fetches them first (the parent, the traits, then the interfaces), every
/// request, and asks the inheritance cache after; the link itself runs no
/// loader. The parent, declared while the subclass fetches it, is kept too.
#[test]
fn a_class_whose_dependencies_are_autoloaded_is_handed_back() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let t = tree(
        "autoload",
        &[
            (
                "kid.php",
                "<?php\nclass Kid extends Mom implements Face { use Helper; public function hi(): string { return 'kid ' . $this->mom() . ' ' . $this->help(); } }\n",
            ),
            ("Mom.php", "<?php class Mom { public function mom() { return 'mom'; } }\n"),
            ("Face.php", "<?php interface Face { public function hi(): string; }\n"),
            ("Helper.php", "<?php trait Helper { public function help() { return 'help'; } }\n"),
        ],
    );
    let main = format!(
        "<?php\nspl_autoload_register(function ($c) {{ echo \"load($c) \"; require '{0}/' . $c . '.php'; }});\nrequire_once '{0}/kid.php';\necho (new Kid)->hi(), \"\\n\";\n",
        t.0.display()
    );
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let mut addrs = Vec::new();
    for _ in 0..3 {
        sink.0.borrow_mut().clear();
        vm.run_script(main.as_bytes(), "index.php");
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            "load(Mom) load(Helper) load(Face) kid mom help\n"
        );
        addrs.push((class_addr(&vm, "mom"), class_addr(&vm, "kid")));
        vm.request_reset();
    }
    // Linked in the first request, handed back in the next two.
    assert_ne!(addrs[0].1, 0);
    assert_eq!(addrs[0], addrs[1]);
    assert_eq!(addrs[1], addrs[2]);
}

/// A kept class's copies of its traits' methods (`zend_add_trait_method`,
/// each with static variables of its own) start every request with their
/// static variables unset, as the class's own methods do; the copies run
/// the trait's code with the class as their scope.
#[test]
fn a_kept_classes_trait_methods_start_every_request_fresh() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let t = tree(
        "traits",
        &[(
            "uses.php",
            "<?php\ntrait Tally { public function n() { static $c = 0; return ++$c . __CLASS__ . self::class; } }\nclass UsesTally { use Tally; public function own() { static $o = 0; return ++$o; } }\nclass AlsoTally { use Tally { n as m; } }\n",
        )],
    );
    let main = format!(
        "<?php\nrequire_once '{}/uses.php';\n$u = new UsesTally; $a = new AlsoTally;\necho $u->n(), $u->n(), ' ', $u->own(), $u->own(), ' ', $a->m(), $a->n(), \"\\n\";\n",
        t.0.display()
    );
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let mut addrs = Vec::new();
    for _ in 0..3 {
        sink.0.borrow_mut().clear();
        vm.run_script(main.as_bytes(), "index.php");
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            "1UsesTallyUsesTally2UsesTallyUsesTally 12 1AlsoTallyAlsoTally1AlsoTallyAlsoTally\n"
        );
        addrs.push(class_addr(&vm, "usestally"));
        vm.request_reset();
    }
    // Linked in the first request, handed back in the next two.
    assert_ne!(addrs[0], 0);
    assert_eq!(addrs[0], addrs[1]);
    assert_eq!(addrs[1], addrs[2]);
}

/// From its third request on, a class bound to the same classes as before is
/// put back without looking any of them up by name. A parent by that name
/// from another file, or a class given the name with `class_alias()`, is
/// still seen, and so is the class's own name being taken.
#[test]
fn a_class_put_back_request_after_request_still_sees_another_parent() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let t = tree(
        "usual",
        &[
            ("base.php", "<?php class Base { public static $n = 0; public function who() { return 'base'; } }\n"),
            ("other.php", "<?php class Base { public static $n = 100; public function who() { return 'other'; } }\n"),
            ("real.php", "<?php class Real { public static $n = 10; public function who() { return 'real'; } }\nclass_alias('Real', 'Base');\n"),
            (
                "kid.php",
                "<?php class Kid extends Base { const A = self::B . '!'; const B = 'b'; public static $k = 1; public function up() { static $c = 0; return ++$c; } }\n",
            ),
        ],
    );
    let run = |vm: &mut Vm, sink: &Sink, parent: &str| {
        sink.0.borrow_mut().clear();
        let main = format!(
            "<?php\nrequire '{d}/{parent}';\nrequire '{d}/kid.php';\n$k = new Kid; Kid::$n++;\necho $k->who(), Kid::$n, Kid::A, ' ', Kid::$k++, Kid::$k, ' ', $k->up(), $k->up(), \"\\n\";\n",
            d = t.0.display()
        );
        vm.run_script(main.as_bytes(), "index.php");
        let out = String::from_utf8_lossy(&sink.0.borrow()).into_owned();
        let kid = class_addr(vm, "kid");
        vm.request_reset();
        (out, kid)
    };
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    for (parent, expected, times) in [
        ("base.php", "base1b! 12 12\n", 4),
        ("other.php", "other101b! 12 12\n", 4),
        ("real.php", "real11b! 12 12\n", 3),
        ("base.php", "base1b! 12 12\n", 3),
    ] {
        let mut kids = Vec::new();
        for _ in 0..times {
            let (out, kid) = run(&mut vm, &sink, parent);
            assert_eq!(out, expected);
            kids.push(kid);
        }
        assert_ne!(kids[0], 0);
        assert!(kids.iter().all(|k| *k == kids[0]), "{parent}: {kids:?}");
    }

    // The name is taken: the declaration of the file is the one that fails.
    sink.0.borrow_mut().clear();
    let main = format!(
        "<?php\nrequire '{d}/base.php';\nif (true) {{ class Kid {{}} }}\necho 'before ';\nrequire '{d}/kid.php';\necho 'after';\n",
        d = t.0.display()
    );
    vm.run_script(main.as_bytes(), "index.php");
    let out = String::from_utf8_lossy(&sink.0.borrow()).into_owned();
    assert!(out.starts_with("before "), "{out}");
    assert!(!out.contains("after"), "{out}");
    vm.request_reset();
    assert_eq!(run(&mut vm, &sink, "base.php").0, "base1b! 12 12\n");
}

const LOADED: &[(&str, &str)] = &[
    ("Mom.php", "<?php class Mom { public static $n = 0; public static $list = ['a']; const K = 'k'; public $p = self::K; }\n"),
    ("Kid.php", "<?php class Kid extends Mom { public static $own = 5; }\n"),
    ("Lone.php", "<?php\nclass Lone { public static $v = 1; }\n"),
    ("Quiet.php", "<?php class Quiet { public static $v = 1; }\n"),
    ("Six.php", "<?php return 6; class Six {}\n"),
    ("Vars.php", "<?php $x = $c; class Vars {}\n"),
    ("Extra.php", "<?php class Extra extends Quiet {}\n"),
    ("More.php", "<?php class More {}\n"),
    ("nothing.php", "<?php\n"),
];

/// A request that writes to its classes, whose loaders are looked at and
/// changed while they run.
const BUSY: &str = r#"<?php
$log = '';
$load = function ($c) use (&$log) {
    $none = $c === 'ghost' || $c === 'Ghost';
    $r = include __DIR__ . '/' . ($none ? 'nothing' : $c) . '.php';
    $log .= $c . ':' . $r . (isset($x) ? '+' . $x : '') . ' ';
};
spl_autoload_register($load);
$once = function ($c) use (&$once, &$log) {
    spl_autoload_unregister($once);
    $log .= 'once(' . $c . ') ';
    include __DIR__ . '/' . $c . '.php';
};
echo Kid::$own++, Kid::$own, ' ', Kid::$n++, Mom::$n, ' ';
Mom::$list[] = 'b';
echo count(Mom::$list), ' ', (new Kid)->p, ' ';
echo class_exists('ghost') ? 'y' : 'n', class_exists('Ghost') ? 'y' : 'n', ' ';
echo class_exists('\\Lone') ? 'y' : 'n', class_exists('LONE', false) ? 'y' : 'n', ' ';
class_alias('Lone', 'Other');
echo (new other) instanceof lone ? 'y' : 'n', ++Other::$v, Lone::$v, ' ';
new Six;
new Vars;
spl_autoload_register($once, true, true);
Extra::$v = 9;
new More;
echo Quiet::$v, "\n", $log, "\n";
$mine = ['Mom' => 1, 'Kid' => 1, 'Lone' => 1, 'Quiet' => 1, 'Six' => 1, 'Vars' => 1, 'Extra' => 1, 'More' => 1];
foreach (get_declared_classes() as $c) {
    if (isset($mine[$c])) {
        echo $c, ' ';
    }
}
$twice = function ($f) {
    return include_once $f;
};
echo $twice(__DIR__ . '/More.php') === true ? 'once' : 'again', "\n";
"#;

/// One that only reads what [`BUSY`] wrote.
const CALM: &str = r#"<?php
$log = '';
$load = function ($c) use (&$log) {
    $none = $c === 'ghost' || $c === 'Ghost';
    $r = include __DIR__ . '/' . ($none ? 'nothing' : $c) . '.php';
    $log .= $c . ':' . $r . (isset($x) ? '+' . $x : '') . ' ';
};
spl_autoload_register($load);
echo Quiet::$v, Mom::$n, count(Mom::$list), Kid::$own, Lone::$v, ' ', $log, "\n";
"#;

/// A script cache's quick answer (`opcache_quick_include`): the unit, not
/// installed yet.
fn quick_unit(vm: &mut Vm, name: &ZStr, once: bool) -> QuickInclude {
    let Some(unit) = UNITS.with(|u| u.borrow().get(name.as_bytes()).cloned()) else {
        return QuickInclude::No;
    };
    if !vm.note_included(name) && once {
        return QuickInclude::Included;
    }
    QuickInclude::Unit(unit)
}

/// A file with nothing in it but a class linked in an earlier request is
/// included by handing the class out: the include's value, the order of
/// declaration, what the loaders see and the classes' fresh static
/// properties are those of a file that runs.
#[test]
fn files_of_one_class_are_loaded_the_same_in_every_request() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    Vm::set_quick_include_hook(quick_unit);
    let t = tree("quick", LOADED);
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let mut kid = 0;
    for (i, main) in [BUSY, CALM, BUSY, BUSY, CALM].into_iter().enumerate() {
        sink.0.borrow_mut().clear();
        // (Of a file with an absolute path, as the quick includes are.)
        vm.run_script(main.as_bytes(), &t.0.join("index.php").to_string_lossy());
        let expected = if main == BUSY { BUSY_OUT } else { CALM_OUT };
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            expected,
            "request {i}"
        );
        let addr = class_addr(&vm, "kid");
        assert!(kid == 0 || kid == addr, "linked once");
        kid = addr;
        vm.request_reset();
    }
    assert_ne!(kid, 0);
}

const BUSY_OUT: &str = "56 01 2 k nn yy y22 9\nMom:1 Kid:1 ghost:1 Ghost:1 Lone:1 Six:6 Vars:1+Vars once(Extra) Quiet:1 More:1 \nKid Mom Lone Six Vars Extra Quiet More once\n";
const CALM_OUT: &str = "10151 Quiet:1 Mom:1 Kid:1 Lone:1 \n";

const KEPT_STATICS: &str = "<?php\nclass Held { public static $a = 1; public static $b = ['x']; public static ?int $c = null; public static int $d; public static $e = self::K . PHP_VERSION_ID; const K = 'k'; }\nclass Heir extends Held { public static $b = []; public $p = self::K; }\n";

/// A VM dropped in the middle of a request leaves its static properties to
/// no later VM of the thread, which is handed the same classes: here in its
/// second request (its first is in the epoch of the dropped one, where they
/// are linked anew unless it does not use them, as every other time).
#[test]
fn a_dropped_vm_leaves_its_static_properties_to_nobody() {
    Vm::set_compile_hook(compile_and_keep);
    Vm::set_precompiled_hook(kept_unit);
    let t = tree("dropped", &[("held.php", KEPT_STATICS)]);
    let main = format!(
        "<?php require '{}/held.php'; new Heir; echo Held::$a, count(Heir::$b), json_encode_(Held::$b), Held::$c ?? 'n', isset(Heir::$d) ? 'set' : 'unset', strlen(Heir::$e), \"\\n\"; Heir::$a = 'old'; Heir::$b[] = 1; $r = &Held::$b; $r = ['old', 'old']; Held::$c = 7; Heir::$d = 8; Held::$e = 'older one'; function json_encode_($a) {{ return implode(',', $a); }}",
        t.0.display()
    );
    let mut first = 0;
    for round in 0..4 {
        let sink = Sink::default();
        let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
        if round % 2 == 0 {
            vm.run_script(b"<?php echo '';", "quiet.php");
        } else {
            vm.run_script(main.as_bytes(), "index.php");
        }
        vm.request_reset();
        sink.0.borrow_mut().clear();
        vm.run_script(main.as_bytes(), "index.php");
        assert_eq!(
            String::from_utf8_lossy(&sink.0.borrow()),
            "10xnunset6\n",
            "round {round}"
        );
        let addr = class_addr(&vm, "heir");
        if round == 2 {
            assert_eq!(addr, first, "handed to another VM");
        }
        first = addr;
    }
}
