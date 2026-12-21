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
