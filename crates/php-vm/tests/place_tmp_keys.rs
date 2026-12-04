// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A place whose name or offset is a temporary (`$GLOBALS[$this->v]`,
//! `A::$s[$this->k]`) leaves nothing in that temporary: the op that reads
//! it frees it (`FREE_OP1`/`FREE_OP2` in `ZEND_FETCH_R`,
//! `ZEND_FETCH_DIM_R`, `ZEND_ISSET_ISEMPTY_VAR`, `ZEND_ASSIGN_DIM_OP`,
//! `ZEND_UNSET_VAR`, ..., `Zend/zend_vm_def.h`), once, compound ops
//! included, and on a throw mid-op. A return frees no temporary
//! (`zend_leave_helper`), and a debug build panics at the return of a
//! function that left a counted value in one
//! (`Frame::debug_assert_tmps_released`), so running each function is the
//! check; the output is php-src's besides.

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

fn run(source: &str) -> String {
    let sink = Sink::default();
    let mut vm = Vm::new(&VmOptions::default(), Box::new(sink.clone()));
    let status = vm.run_script(source.as_bytes(), "t.php");
    drop(vm);
    let output = sink.0.borrow().clone();
    let output = String::from_utf8(output).expect("UTF-8 output");
    assert_eq!(status, 0, "{output}");
    output
}

/// Reads (found, `??`, silenced undefined), reads passed to builtins,
/// `isset()`/`empty()`, `.=`, `??=` twice, `++` both ways, an assignment,
/// a nested dimension, `unset()`, a static property's element, an
/// assignment op that throws, the same functions called from a builtin
/// (`array_map`: the frames `Vm::run` runs) and in a loop long enough
/// for the tape and the JIT. Expected output: php-src's (PHP 8.5 CLI).
#[test]
#[allow(clippy::too_many_lines)] // the script and its expected output
fn temporary_place_names_and_offsets_are_freed() {
    let src = r#"<?php
class C {
    public $v = "g";
    public $n = "nope";
    public static $s = ["g" => "static"];
    function read() { $x = $GLOBALS[$this->v]; return $x; }
    function readMissing() { $x = $GLOBALS[$this->n] ?? "dflt"; return $x; }
    function readWarn() { $x = @$GLOBALS[$this->n]; return $x; }
    function len() { return strlen($GLOBALS[$this->v]); }
    function sub() { $l = substr($GLOBALS[$this->v], 0, 2); return $l; }
    function iss() { $a = isset($GLOBALS[$this->v]); $b = isset($GLOBALS[$this->n]); return [$a, $b]; }
    function emp() { $a = empty($GLOBALS[$this->v]); $b = empty($GLOBALS[substr("xnope", 1)]); return [$a, $b]; }
    function cat() { $GLOBALS[$this->v] .= "x"; return 1; }
    function coalesce() { $GLOBALS[$this->n . "2"] ??= "set"; $GLOBALS[$this->n . "2"] ??= "again"; return 1; }
    function inc() { $GLOBALS["i" . $this->v]++; ++$GLOBALS["i" . $this->v]; return 1; }
    function assign() { $GLOBALS[$this->v . "w"] = "written"; return 1; }
    function dim() { $GLOBALS["arr"][$this->v] = 5; $y = $GLOBALS["arr"][$this->v]; return $y; }
    function unsetIt() { unset($GLOBALS[$this->v . "w"]); return 1; }
    function stat() { $y = self::$s[$this->v]; $z = isset(self::$s[$this->v]); return [$y, $z]; }
    function thrown() {
        try { $GLOBALS[$this->v] += [1]; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        return 1;
    }
}
$g = "abc";
$ig = 1;
$arr = [];
$c = new C;
var_dump($c->read(), $c->readMissing(), $c->readWarn(), $c->len(), $c->sub(), $c->iss(), $c->emp());
$c->cat(); $c->coalesce(); $c->inc(); $c->assign(); var_dump($c->dim()); $c->unsetIt(); var_dump($c->stat());
$c->thrown();
var_dump($g, $nope2, $ig, isset($gw), $arr);
var_dump(array_map([$c, 'read'], [1]), array_map([$c, 'len'], [1]), array_map([$c, 'iss'], [1])[0][0]);
$t = 0;
for ($i = 0; $i < 3000; $i++) { $t += $c->len() + strlen($c->read()); }
var_dump($t);
"#;
    let expected = r#"string(3) "abc"
string(4) "dflt"
NULL
int(3)
string(2) "ab"
array(2) {
  [0]=>
  bool(true)
  [1]=>
  bool(false)
}
array(2) {
  [0]=>
  bool(false)
  [1]=>
  bool(true)
}
int(5)
array(2) {
  [0]=>
  string(6) "static"
  [1]=>
  bool(true)
}
Unsupported operand types: string + array
string(4) "abcx"
string(3) "set"
int(3)
bool(false)
array(1) {
  ["g"]=>
  int(5)
}
array(1) {
  [0]=>
  string(4) "abcx"
}
array(1) {
  [0]=>
  int(4)
}
bool(true)
int(24000)
"#;
    assert_eq!(run(src), expected);
}

/// The minimal case the debug PHPT run found: a property read into a
/// temporary, then the `$GLOBALS[...]` fetch of that name.
#[test]
fn globals_fetch_by_property_name() {
    let src = r#"<?php
class C { public $v = "g"; function t() { $x = $GLOBALS[$this->v]; return $x; } }
$g = "abc"; var_dump((new C)->t());
"#;
    assert_eq!(run(src), "string(3) \"abc\"\n");
}
