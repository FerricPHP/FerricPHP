// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Symbol-table behavior (`EG(symbol_table)` / `EX(symbol_table)` with
//! `IS_INDIRECT` entries pointing at CV slots) for dynamic variables,
//! `global`, `$GLOBALS`, `eval`, and `include`. Expected PHP outputs are
//! php-src's (`/usr/bin/php8.5 -n`).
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

#[test]
fn global_symtab_indirect_bind_unset_and_eval() {
    assert_eq!(
        run(r#"<?php
$g = 10;
function bump() {
    global $g, $missing;
    $g += 5;
    $missing = 99;
}
bump();
echo "$g $missing\n";
$GLOBALS['g'] += 2;
$GLOBALS['dyn'] = 'hi';
echo "$g {$GLOBALS['dyn']}\n";
unset($GLOBALS['g']);
var_dump(isset($g), isset($GLOBALS['g']));
bump();
echo "$g\n";
eval('$g = 42; $from_eval = "ok";');
echo "$g $from_eval\n";
"#),
        "15 99\n17 hi\nbool(false)\nbool(false)\n5\n42 ok\n"
    );
}

#[test]
fn dynamic_variables_in_pooled_frames_match_reference() {
    assert_eq!(
        run(r#"<?php
function dyn($n) {
    $a = 1; $b = 2;
    $name = "v$n";
    $$name = $n * 10;
    extract(["e" => $n, "a" => 100]);
    $r = compact("a", "b", "e", $name);
    echo serialize($r), " ", serialize(get_defined_vars()), "\n";
}
for ($i = 0; $i < 3; $i++) { dyn($i); }
function plain($x) { return get_defined_vars(); }
echo serialize(plain(5)), "\n";
function rec($n) { if ($n > 0) { $k = "d$n"; $$k = $n; rec($n - 1); } echo serialize(get_defined_vars()), "\n"; }
rec(2);
function gv() { global $g; $g = 7; $h = &$GLOBALS['g']; return get_defined_vars(); }
echo serialize(gv()), "\n";
function unsetcv($a) { unset($a); $b = 1; return get_defined_vars(); }
echo serialize(unsetcv(1)), "\n";
function ev($x) { eval('$y = $x + 1; $z = "zz";'); echo serialize(get_defined_vars()), "\n"; return $y; }
echo ev(1), ev(2), "\n";
function many($a, $b, $c, $d, $e, $f, $g, $h, $i) { $$a = 1; ${"q$b"} = 2; return serialize(get_defined_vars()); }
echo many("p", 1, 2, 3, 4, 5, 6, 7, 8), "\n";
echo many("r", 1, 2, 3, 4, 5, 6, 7, 8), "\n";
function cl() { $c = function() { $q = 1; $$q = 2; return get_defined_vars(); }; return $c(); }
echo serialize(cl()), serialize(cl()), "\n";
function g1() { $x = 1; yield get_defined_vars(); $y = 2; ${"w"} = 3; yield get_defined_vars(); }
foreach (g1() as $v) echo serialize($v), "\n";
"#),
        r#"a:4:{s:1:"a";i:100;s:1:"b";i:2;s:1:"e";i:0;s:2:"v0";i:0;} a:7:{s:1:"n";i:0;s:1:"a";i:100;s:1:"b";i:2;s:4:"name";s:2:"v0";s:1:"r";a:4:{s:1:"a";i:100;s:1:"b";i:2;s:1:"e";i:0;s:2:"v0";i:0;}s:2:"v0";i:0;s:1:"e";i:0;}
a:4:{s:1:"a";i:100;s:1:"b";i:2;s:1:"e";i:1;s:2:"v1";i:10;} a:7:{s:1:"n";i:1;s:1:"a";i:100;s:1:"b";i:2;s:4:"name";s:2:"v1";s:1:"r";a:4:{s:1:"a";i:100;s:1:"b";i:2;s:1:"e";i:1;s:2:"v1";i:10;}s:2:"v1";i:10;s:1:"e";i:1;}
a:4:{s:1:"a";i:100;s:1:"b";i:2;s:1:"e";i:2;s:2:"v2";i:20;} a:7:{s:1:"n";i:2;s:1:"a";i:100;s:1:"b";i:2;s:4:"name";s:2:"v2";s:1:"r";a:4:{s:1:"a";i:100;s:1:"b";i:2;s:1:"e";i:2;s:2:"v2";i:20;}s:2:"v2";i:20;s:1:"e";i:2;}
a:1:{s:1:"x";i:5;}
a:1:{s:1:"n";i:0;}
a:3:{s:1:"n";i:1;s:1:"k";s:2:"d1";s:2:"d1";i:1;}
a:3:{s:1:"n";i:2;s:1:"k";s:2:"d2";s:2:"d2";i:2;}
a:2:{s:1:"g";i:7;s:1:"h";R:2;}
a:1:{s:1:"b";i:1;}
a:3:{s:1:"x";i:1;s:1:"y";i:2;s:1:"z";s:2:"zz";}
2a:3:{s:1:"x";i:2;s:1:"y";i:3;s:1:"z";s:2:"zz";}
3
a:11:{s:1:"a";s:1:"p";s:1:"b";i:1;s:1:"c";i:2;s:1:"d";i:3;s:1:"e";i:4;s:1:"f";i:5;s:1:"g";i:6;s:1:"h";i:7;s:1:"i";i:8;s:1:"p";i:1;s:2:"q1";i:2;}
a:11:{s:1:"a";s:1:"r";s:1:"b";i:1;s:1:"c";i:2;s:1:"d";i:3;s:1:"e";i:4;s:1:"f";i:5;s:1:"g";i:6;s:1:"h";i:7;s:1:"i";i:8;s:1:"r";i:1;s:2:"q1";i:2;}
a:2:{s:1:"q";i:1;s:1:"1";i:2;}a:2:{s:1:"q";i:1;s:1:"1";i:2;}
a:1:{s:1:"x";i:1;}
a:3:{s:1:"x";i:1;s:1:"y";i:2;s:1:"w";i:3;}
"#
    );
}

#[test]
fn an_include_adds_its_variables_to_the_including_frame() {
    let dir = std::env::temp_dir().join(format!("phprust-var-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let inc = dir.join("inc.php");
    std::fs::write(&inc, b"<?php $from_include = $x + 1; $x = 'changed';").expect("include file");
    let script = format!(
        "<?php\nfunction f($x) {{ include '{}'; return get_defined_vars(); }}\necho serialize(f(1)), serialize(f(2)), \"\\n\";\n",
        inc.display()
    );
    let output = run(&script);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        output,
        "a:2:{s:1:\"x\";s:7:\"changed\";s:12:\"from_include\";i:2;}\
         a:2:{s:1:\"x\";s:7:\"changed\";s:12:\"from_include\";i:3;}\n"
    );
}
