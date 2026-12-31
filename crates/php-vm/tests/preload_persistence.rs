// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! opcache.preload: declarations promoted from a startup request into the
//! fresh VM of each later request (`Vm::finish_preload`,
//! `Vm::install_persistent_declarations`).
use php_runtime::ZStr;
use php_vm::ext::{Extension, ModuleBuilder};
use php_vm::{Vm, VmOptions};
use std::cell::RefCell;
use std::io::Write;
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

/// Like ext/bcmath's `enum RoundingMode`: declarations an extension
/// compiles from PHP source while every VM is constructed.
struct Prelude;

impl Extension for Prelude {
    fn name(&self) -> &'static str {
        "preload_prelude"
    }

    fn register(&self, m: &mut ModuleBuilder<'_>) {
        let _ = m.vm().run_main(
            b"<?php enum PreludeMode { case Up; } function prelude_helper() { return 40; }",
            &ZStr::from("[prelude]"),
        );
    }
}

fn new_vm(sink: &Sink) -> Vm {
    Vm::with_extensions(&VmOptions::default(), Box::new(sink.clone()), &[&Prelude])
}

/// Runs `preload` as the startup request, then `request` in a fresh VM
/// holding the preloaded declarations; returns both requests' output.
fn preload_then_run(preload: &str, request: &str) -> String {
    let sink = Sink::default();
    let mut startup = new_vm(&sink);
    let result = startup.run_main(preload.as_bytes(), &ZStr::from("preload.php"));
    let image = startup.finish_preload(result).expect("preload request");
    let mut vm = new_vm(&sink);
    vm.install_persistent_declarations(&image)
        .expect("install beside the prelude declarations");
    let result = vm.run_main(request.as_bytes(), &ZStr::from("request.php"));
    assert_eq!(vm.shutdown(result), 0);
    drop(vm);
    let output = sink.0.borrow().clone();
    String::from_utf8(output).expect("UTF-8 output")
}

#[test]
fn preloaded_pfa_factories_run_in_the_request() {
    assert_eq!(
        preload_then_run(
            r"<?php
function f($abc) {
    return $abc + 1;
}
function test() {
    return f(?);
}
var_dump(test()(1));
",
            r"<?php
var_dump(test()(1));
var_dump(prelude_helper() + test()(1));
var_dump(PreludeMode::Up->name);
",
        ),
        "int(2)\nint(2)\nint(42)\nstring(2) \"Up\"\n"
    );
}

#[test]
fn preloaded_constexpr_pfas_evaluate_in_the_request() {
    assert_eq!(
        preload_then_run(
            r"<?php
#[Attribute]
class A {
    function __construct(public mixed $fn) {}
}
#[A(strlen(?))]
class C {
    const CC = strlen(?);
    #[A(strlen(?))]
    function f($arg = strlen(?)) {
        return $arg;
    }
}
",
            r"<?php
var_dump((C::CC)('hello'));
var_dump((new ReflectionClass(C::class)->getAttributes(A::class)[0]->newInstance()->fn)('hello'));
var_dump((new ReflectionMethod(C::class, 'f')->getAttributes(A::class)[0]->newInstance()->fn)('hello'));
var_dump((new C()->f())('hello'));
",
        ),
        "int(5)\nint(5)\nint(5)\nint(5)\n"
    );
}

#[test]
fn destructors_run_in_the_request_after_preloading() {
    assert_eq!(
        preload_then_run(
            r#"<?php
class D {
    function __destruct() { echo "destructed\n"; }
}
echo "preloaded\n";
"#,
            r#"<?php
new D();
echo "done\n";
"#,
        ),
        "preloaded\ndestructed\ndone\n"
    );
}

/// Writes `preload` to a file of its own directory, runs it as the startup
/// preload request, then `request` (with `{DIR}` replaced by that
/// directory) in a fresh VM holding the preloaded declarations. Returns
/// both requests' output, with the directory written as `{DIR}`.
fn preload_file_then_run(name: &str, preload: &str, request: &str) -> String {
    preload_files_then_run(name, preload, &[], request)
}

/// [`preload_file_then_run`] with more files (name, source) beside the
/// preload script, for it to include.
fn preload_files_then_run(
    name: &str,
    preload: &str,
    others: &[(&str, &str)],
    request: &str,
) -> String {
    let dir = std::env::temp_dir().join(format!("phprust-preload-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let dir = std::fs::canonicalize(&dir).expect("temp dir path");
    let path = dir.join("pre.php");
    std::fs::write(&path, preload).expect("preload file");
    for (file, source) in others {
        std::fs::write(dir.join(file), source).expect("included file");
    }
    let dir_str = dir.to_string_lossy().into_owned();
    let path_z = ZStr::from(path.to_string_lossy().as_ref());
    let sink = Sink::default();
    let mut startup = new_vm(&sink);
    let result = startup.run_preload(preload.as_bytes(), &path_z);
    let image = startup.finish_preload(result).expect("preload request");
    assert!(!Vm::is_preloading());
    let mut vm = new_vm(&sink);
    vm.install_persistent_declarations(&image)
        .expect("install beside the prelude declarations");
    let request = request.replace("{DIR}", &dir_str);
    let result = vm.run_main(request.as_bytes(), &ZStr::from("request.php"));
    let _ = vm.shutdown(result);
    drop(vm);
    let _ = std::fs::remove_dir_all(&dir);
    let output = sink.0.borrow().clone();
    String::from_utf8(output)
        .expect("UTF-8 output")
        .replace(&dir_str, "{DIR}")
}

/// Including a preloaded script again runs its code without redeclaring
/// what it preloaded (`preload_remove_declares`); a declaration preloading
/// did not reach is declared.
#[test]
fn including_a_preloaded_script_skips_its_preloaded_declarations() {
    assert_eq!(
        preload_file_then_run(
            "include",
            r#"<?php
function f1() {}
if (isset($rt)) { function f2() {} }
interface I {}
class C implements I {}
echo "top\n";
"#,
            r"<?php
var_dump(function_exists('f2'));
$rt = true;
include '{DIR}/pre.php';
var_dump(function_exists('f2'), new C instanceof I);
",
        ),
        "top\nbool(false)\ntop\nbool(true)\nbool(true)\n"
    );
}

/// The preloaded classes are declared again in each request, whatever
/// order their file has them in: a class above its parent, and a child of
/// a class that uses a trait with a static variable
/// (ext/opcache/tests/preload_trait_multiple_fixup.phpt). The declaration
/// order is the one `preload_sort_classes()` leaves: a class changes
/// places with a parent or interface listed after it. Expected output
/// from php8.5 with `opcache.preload`.
#[test]
fn preloaded_classes_install_in_dependency_order_and_list_as_php_src_sorts_them() {
    assert_eq!(
        preload_file_then_run(
            "order",
            r#"<?php
class Later extends Base { function who() { return "later"; } }
class Base {}
trait T3 { public function method() { static $x; $str = "Foo"; echo "$str\n"; } }
class C3 { use T3; }
class C4 extends C3 {}
"#,
            r#"<?php
(new C4)->method();
echo (new Later)->who(), "\n";
$on = false;
foreach (get_declared_classes() as $c) { $on = $on || $c === 'Base'; if ($on) { echo $c, ','; } }
echo "\n";
"#,
        ),
        "Foo\nlater\nBase,Later,C3,C4,\n"
    );
    assert_eq!(
        preload_file_then_run(
            "order2",
            r"<?php
class Early {}
class Later extends Base {}
class Mid implements I2 {}
interface I2 {}
class Base {}
class Child extends Later {}
trait T {}
class U { use T; }
class V extends U {}
class W {}
",
            r#"<?php
$on = false;
foreach (get_declared_classes() as $c) { $on = $on || $c === 'Early'; if ($on) { echo $c, ','; } }
echo "\n";
"#,
        ),
        "Early,Base,Mid,Later,Child,U,V,W,\n"
    );
    // A trait listed after the class that uses it: php-src's sort leaves
    // it there, and the class is still declared.
    assert_eq!(
        preload_file_then_run(
            "order3",
            r#"<?php
class U2 { use T2; }
trait T2 { function hi() { return "hi"; } }
"#,
            r#"<?php
echo (new U2)->hi(), "\n";
"#,
        ),
        "hi\n"
    );
}

/// A function declared inside a function while preloading is preloaded,
/// and its declaration is gone from the enclosing function.
#[test]
fn dynamic_definitions_made_while_preloading_are_removed() {
    assert_eq!(
        preload_file_then_run(
            "dynamic",
            r#"<?php
function outer() {
    function inner() { return "inner"; }
}
outer();
class P { function make() { function made() { return "made"; } } }
"#,
            r#"<?php
include '{DIR}/pre.php';
echo inner(), "\n";
(new P)->make();
echo made(), "\n";
"#,
        ),
        "inner\nmade\n"
    );
}

/// `preload_link()`: the classes the preload script compiled but did not
/// declare are linked after it ran, and each top-level or anonymous one
/// left unlinked warns, in source order; one nested in a block does not
/// (expected output from php-src with opcache).
#[test]
fn unlinked_classes_warn_after_preloading() {
    assert_eq!(
        preload_file_then_run(
            "link",
            r"<?php
function g() { return new class extends Gone {}; }
return;
class A {}
class B extends Missing {}
interface K { function m(); }
class L implements K { function m($x) {} }
class M extends A implements K { function m() { return 1; } }
if ($never) { class N extends Nope {} }
",
            r"<?php
var_dump(class_exists('A', false), class_exists('B', false), class_exists('L', false), (new M)->m());
",
        ),
        "\nWarning: Can't preload unlinked class Gone@anonymous: Unknown parent Gone in {DIR}/pre.php on line 2\n\
         \nWarning: Can't preload unlinked class B: Unknown parent Missing in {DIR}/pre.php on line 5\n\
         \nWarning: Can't preload unlinked class L: Declaration of L::m($x) must be compatible with K::m() in {DIR}/pre.php on line 7\n\
         bool(true)\nbool(false)\nbool(false)\nint(1)\n"
    );
}

/// A file that declares one name in both branches of an `if` (how
/// libraries pick between two versions of a class): the branch that ran
/// declared it, and the other declaration, which is not in the file's
/// top-level statement list (`ZEND_ACC_TOP_LEVEL`), is left alone, also
/// when it is the file's last statement (expected output from php-src
/// with opcache).
#[test]
fn a_declaration_in_the_branch_not_taken_is_not_preloaded() {
    assert_eq!(
        preload_file_then_run(
            "branches",
            r"<?php
echo 'preloading', PHP_EOL;
if (! class_exists(Missing::class)) {
    trait Impl
    {
        public function which(): string
        {
            return 'first';
        }
    }
} else {
    trait Impl
    {
        public function which(): string
        {
            return 'second';
        }
    }
}
",
            r"<?php
class User { use Impl; }
var_dump(trait_exists('Impl', false), (new User)->which());
",
        ),
        "preloading\nbool(true)\nstring(5) \"first\"\n"
    );
}

/// A preloaded class whose method returns a class the image lists after
/// it (an autoloader loaded that class while the first was linked): the
/// request, which has no autoloader yet, holds both, in the order
/// `preload_sort_classes()` gives (expected output from php-src with
/// opcache).
#[test]
fn a_preloaded_class_finds_the_later_class_its_return_type_names() {
    assert_eq!(
        preload_files_then_run(
            "variance",
            r#"<?php
spl_autoload_register(function ($c) { require __DIR__ . "/$c.php"; });
interface_exists('Child');
"#,
            &[
                (
                    "Child.php",
                    "<?php interface Child extends Base { function get(): B; }"
                ),
                (
                    "Base.php",
                    "<?php interface Base { function get(): BaseB; }"
                ),
                ("B.php", "<?php interface B extends BaseB {}"),
                ("BaseB.php", "<?php interface BaseB {}"),
            ],
            r"<?php
var_dump(interface_exists('Child', false), interface_exists('B', false));
echo implode(',', array_slice(get_declared_interfaces(), -4)), PHP_EOL;
",
        ),
        "bool(true)\nbool(true)\nBase,Child,BaseB,B\n"
    );
}

/// `opcache_preloading()` holds while the preload script runs, and the
/// request sees what preloading made persistent.
#[test]
fn preloading_state_and_info() {
    let out = preload_file_then_run(
        "info",
        "<?php function pf() {} class PC {} class_alias('Stringable', 'MyStringable');\n",
        "<?php abstract class T implements MyStringable {} var_dump(is_subclass_of('T', 'Stringable'));\n",
    );
    assert_eq!(out, "bool(true)\n");
    let info = Vm::preload_info().expect("installed preload");
    assert!(info.functions.iter().any(|f| f.as_bytes() == b"pf"));
    assert!(info.classes.iter().any(|c| c.as_bytes() == b"PC"));
    assert!(info.scripts[0].as_bytes().ends_with(b"/pre.php"));
}

/// The preload image goes through `bytecode_cache::{encode,decode}_declarations`
/// (what opcache keeps in its shared segment for the processes and threads
/// that did not run the preload script): a request on the decoded image
/// behaves as one on the original, and the listing of what was preloaded
/// is the same.
#[test]
fn a_serialized_preload_image_installs_like_the_original() {
    const PRELOAD: &str = r#"<?php
function pf(int $n = PHP_INT_SIZE): int { static $calls = 0; return $n + ++$calls; }
interface Shape { const SIDES = [3, 4]; public function area(): float; }
trait Named { public function name(): string { return static::class; } }
class Square extends Base implements Shape { use Named;
    public function area(): float { return 4.0; } }
abstract class Base { public static int $made = 0; public function __construct() { static::$made++; } }
enum Suit: string { case Hearts = 'H'; case Spades = 'S'; }
class_alias('Square', 'Box');
echo 'preload ', pf(1), "\n";
"#;
    const REQUEST: &str = r#"<?php
$s = new Box;
echo pf(), ' ', pf(10), ' ', $s->name(), ' ', $s->area(), ' ', Base::$made, ' ', Shape::SIDES[1], ' ', Suit::from('S')->name, ' ', Suit::cases()[1]->value, "\n";
var_dump(function_exists('pf'), class_exists('Square', false), $s instanceof Shape);
"#;
    let run = |through_bytes: bool| {
        let sink = Sink::default();
        let mut startup = new_vm(&sink);
        let path = ZStr::from("/preload/pre.php");
        let result = startup.run_preload(PRELOAD.as_bytes(), &path);
        let image = startup.finish_preload(result).expect("preload request");
        let image = if through_bytes {
            let bytes = php_vm::bytecode_cache::encode_declarations(&image).expect("encode");
            let back = php_vm::bytecode_cache::decode_declarations(&bytes).expect("decode");
            // A decoded image encodes to the same bytes.
            assert_eq!(
                bytes,
                php_vm::bytecode_cache::encode_declarations(&back).expect("re-encode")
            );
            back
        } else {
            image
        };
        let mut vm = new_vm(&sink);
        sink.0.borrow_mut().clear();
        vm.install_persistent_declarations(&image)
            .expect("install beside the prelude declarations");
        let result = vm.run_main(REQUEST.as_bytes(), &ZStr::from("request.php"));
        assert_eq!(
            vm.shutdown(result),
            0,
            "{}",
            String::from_utf8_lossy(&sink.0.borrow())
        );
        // The request ends before the next startup on this thread.
        vm.request_reset();
        drop(vm);
        let info = Vm::preload_info().expect("installed preload");
        let names = |v: &[ZStr]| {
            v.iter()
                .map(|n| String::from_utf8_lossy(n.as_bytes()).into_owned())
                .collect::<Vec<_>>()
        };
        let listed = (
            names(&info.functions),
            names(&info.classes),
            names(&info.scripts),
        );
        let output = String::from_utf8(sink.0.borrow().clone()).expect("UTF-8 output");
        (output, listed)
    };
    let direct = run(false);
    let decoded = run(true);
    assert_eq!(direct, decoded);
    assert!(
        direct.0.starts_with("9 12 Square 4 1 4 Spades S\n"),
        "{}",
        direct.0
    );
    assert!(direct.1 .0.iter().any(|f| f == "pf"));
    assert!(direct.1 .1.iter().any(|c| c == "Square"));
    // An alias is listed by its lowercase key, after the classes.
    assert_eq!(direct.1 .1.last().map(String::as_str), Some("box"));
}

/// A preload image cut short, or with a damaged byte, is refused (the
/// loader then falls back to running the script) rather than panicking.
#[test]
fn a_damaged_preload_image_is_refused_without_panicking() {
    let sink = Sink::default();
    let mut startup = new_vm(&sink);
    let result = startup.run_preload(
        b"<?php function pf() { return 1; } class A { public $x = [1, 2]; } class_alias('A', 'B');",
        &ZStr::from("/preload/pre.php"),
    );
    let image = startup.finish_preload(result).expect("preload request");
    let bytes = php_vm::bytecode_cache::encode_declarations(&image).expect("encode");
    for len in 0..bytes.len() {
        assert!(
            php_vm::bytecode_cache::decode_declarations(&bytes[..len]).is_err(),
            "a {len}-byte prefix of {} decoded",
            bytes.len()
        );
    }
    for at in 0..bytes.len() {
        let mut damaged = bytes.clone();
        damaged[at] ^= 0xff;
        let _ = php_vm::bytecode_cache::decode_declarations(&damaged);
    }
}
