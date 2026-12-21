// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What an op does when it releases a temporary operand (`FREE_OP1()`,
//! `FREE_OP2()`, `FREE_OP_DATA()`): the release happens, and a destructor
//! it starts runs there, before the op answers, as php-src runs it.
//! Expected output from php8.5 (`-n`), except where a case says otherwise.

use std::process::Command;

fn run(args: &[&str], code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .args(args)
        .args(["-r", code])
        .output()
        .expect("run the CLI");
    assert!(out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `isset()`/`empty()` of an element or property of a temporary,
/// `instanceof`, a type check, `::class`, `array_key_exists()` and a bool
/// conversion: the temporary's last handle goes at the op, so its
/// destructor runs before the next statement (and inside a `try` the op
/// is in, when it throws).
#[test]
fn a_destructor_runs_where_the_op_releases_the_temporary() {
    let code = r#"
class D { public $x = 1; public function __destruct() { echo "dtor "; } }
function mk() { return [new D]; }
function o() { return new D; }
echo "a "; empty(mk()[0]); echo "|\n";
echo "b "; isset(mk()["k"]); echo "|\n";
echo "c "; if (isset(mk()[0])) echo "in "; echo "|\n";
echo "d "; $t = isset(mk()[0]); echo "|\n";
echo "e "; $t = isset(o()->x); echo "|\n";
echo "f "; $t = isset(mk()[0]->x); echo "|\n";
echo "g "; $t = o() instanceof D; echo "|\n";
echo "h "; is_array(mk()); echo "|\n";
echo "i "; $t = is_object(o()); echo "|\n";
echo "j "; o()::class; echo "|\n";
echo "k "; $t = array_key_exists(0, mk()); echo "|\n";
echo "l "; (bool) mk(); echo "|\n";
echo "m "; $t = !mk(); echo "|\n";
class T { public function __destruct() { throw new Exception("dtor"); } }
function thrower() { try { empty([new T][0]); } catch (Exception $e) { echo "caught ", $e->getMessage(); } echo "|\n"; }
thrower();
"#;
    assert_eq!(
        run(&[], code),
        "a dtor |\nb dtor |\nc dtor in |\nd dtor |\ne dtor |\nf dtor |\ng dtor |\n\
         h dtor |\ni dtor |\nj dtor |\nk dtor |\nl dtor |\nm dtor |\ncaught dtor|\n"
    );
}

/// `.=` of a temporary string onto an array element or a property
/// releases the temporary: clearing the result gives the memory back
/// (C: 248 and 0 bytes left over).
#[test]
fn a_compound_assignment_releases_its_temporary_operand() {
    let code = r#"
$a = ['x'];
$m0 = memory_get_usage();
for ($i = 1; $i < 20000; $i++) { $a[0] .= ',"k'.$i.'":0'; }
$a[0] = '';
echo memory_get_usage() - $m0 < 4096 ? "dim ok" : "dim leaked", "\n";
class O { public $p = 'x'; public $n = 1.5; }
$o = new O;
$m0 = memory_get_usage();
for ($i = 1; $i < 20000; $i++) { $o->p .= ',"k'.$i.'":0'; }
$o->p = '';
echo memory_get_usage() - $m0 < 4096 ? "prop ok" : "prop leaked", "\n";
$m0 = memory_get_usage();
for ($i = 1; $i < 20000; $i++) { $o->n += (float) "$i"; $a[1] = 2; $a[1] *= (int) "$i"; }
echo memory_get_usage() - $m0 < 4096 ? "arith ok" : "arith leaked", "\n";
"#;
    assert_eq!(run(&[], code), "dim ok\nprop ok\narith ok\n");
}

/// `func_get_arg()` as `array_map()`'s callback is a dynamic call
/// (`zend_forbid_dynamic_call`), refused before the caller's arguments
/// are read: the caller here is `array_map()`, which has none. The
/// partial applications in a function never called change how the call
/// is made (with a user `extract()` declared elsewhere), which once read
/// `array_map()`'s frame as a user one and crashed. Expected: php-src
/// master (8.5 has no partial application).
#[test]
fn func_get_arg_as_a_callback_is_refused_before_it_reads_arguments() {
    let code = r#"
namespace ShadowNs {
    function extract($x) {
        return ['shadow' => $x];
    }

    function run(): void {
        var_dump(\array_map(extract(...), [[1]]));
    }
}

namespace {
    function test_scope(): void {
        try {
            array_map(compact(?), ['x']);
        } catch (Throwable $e) {
            echo $e::class, ': ', $e->getMessage(), "\n";
        }

        try {
            array_map(func_get_args(?), []);
        } catch (Throwable $e) {
            echo $e::class, ': ', $e->getMessage(), "\n";
        }

        try {
            array_map(func_num_args(?), []);
        } catch (Throwable $e) {
            echo $e::class, ': ', $e->getMessage(), "\n";
        }

        try {
            array_map(get_defined_vars(?), []);
        } catch (Throwable $e) {
            echo $e::class, ': ', $e->getMessage(), "\n";
        }
    }

    function test_args($a, $b): void {
        try {
            array_map(func_get_arg(...), [1, 0]);
        } catch (Throwable $e) {
            echo $e::class, ': ', $e->getMessage(), "\n";
        }

        try {
            array_map(func_get_arg(?), [1, 0]);
        } catch (Throwable $e) {
            echo $e::class, ': ', $e->getMessage(), "\n";
        }
    }

    test_args('A', 'B');
}

"#;
    assert_eq!(
        run(&[], code),
        "Error: Cannot call func_get_arg() dynamically\nError: Cannot call func_get_arg() dynamically\n"
    );
}

/// `foreach` over an `ArrayObject` calls its `getIterator()` (ArrayObject
/// has no `get_iterator` handler, spl_array.c: `zend_user_it_new_iterator`
/// calls the method), which an observer sees even where the call is
/// otherwise skipped as unobservable.
#[test]
fn an_observer_sees_array_object_get_iterator_in_foreach() {
    let code = r#"
$ao = new ArrayObject([1, 2]);
foreach ($ao as $v) { echo $v, "\n"; }
"#;
    let out = run(
        &[
            "-d",
            "zend_test.observer.enabled=1",
            "-d",
            "zend_test.observer.show_output=1",
            "-d",
            "zend_test.observer.observe_all=1",
        ],
        code,
    );
    assert!(
        out.contains(
            "  <!-- init ArrayObject::getIterator() -->\n  \
             <ArrayObject::getIterator>\n  \
             </ArrayObject::getIterator>\n1\n2\n"
        ),
        "{out}"
    );
}
