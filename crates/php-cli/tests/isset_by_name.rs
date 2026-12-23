// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `isset($o->$name)` and `empty($o->$name)` of every kind of property and
//! container (`zend_std_has_property`). Expected output: `/usr/bin/php8.5`.

use std::process::Command;

const SCRIPT: &str = r#"<?php
#[AllowDynamicProperties] class A {
    public $a = 1; public $n = null; public ?int $t; protected $p = 3; private $q = 4; public $u = 'x'; static $s = 5; public $r = 0;
    function in($k) { return (isset($this->$k) ? 1 : 0) . (empty($this->$k) ? 1 : 0); }
    function un($k) { unset($this->$k); }
}
class B extends A {}
#[AllowDynamicProperties] class M {
    public $d = 1; private $h = 2;
    function __isset($n) { echo "<isset $n>"; return $n !== 'no'; }
    function __get($n) { echo "<get $n>"; return $n === 'zero' ? 0 : 1; }
}
class H { public $v { get => 0; } public $w = 7 { get => $this->w; } }
function out($o, $k) { return (isset($o->$k) ? 1 : 0) . (empty($o->$k) ? 1 : 0); }
$a = new A; $a->dyn = 'x'; $a->e = ''; $a->{'0'} = '0'; $a->nul = null; $a->f = 0.0; $a->arr = []; $a->o = new B; $a->un('u');
$x = 5; $a->ref = &$x; $z = null; $a->rn = &$z;
$b = new B; $b->q = 9;
$names = ['a', 'n', 't', 'p', 'q', 'u', 's', 'r', 'dyn', 'e', '0', 'nul', 'f', 'arr', 'o', 'ref', 'rn', 'none', 'd', 'h', 'no', 'zero', 'v', 'w', '7', 'k', 7, 1.5, true, ''];
foreach ([$a, $b, new M, new H, new ArrayObject([1]), (object) ['7' => 1, 'k' => 0], function () {}, 'str', null, 5] as $i => $o) {
    echo $i, ':';
    foreach ($names as $k) { echo ' ', out($o, $k), $o instanceof A ? '/' . $o->in($k) : ''; }
    echo "\n";
}
$l = (new ReflectionClass('A'))->newLazyGhost(function ($o) { echo "init "; });
$k = 'a'; echo isset($l->$k) ? 1 : 0, empty($l->$k) ? 1 : 0, "\n";
"#;

const EXPECTED: &str = r#"0: 10/10 01/01 01/01 01/10 01/10 01/01 01/01 11/11 10/10 11/11 11/11 01/01 11/11 11/11 10/10 10/10 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01
1: 10/10 01/01 01/01 01/10 10/10 10/10 01/01 11/11 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01 01/01
2: <isset a><isset a><get a>10 <isset n><isset n><get n>10 <isset t><isset t><get t>10 <isset p><isset p><get p>10 <isset q><isset q><get q>10 <isset u><isset u><get u>10 <isset s><isset s><get s>10 <isset r><isset r><get r>10 <isset dyn><isset dyn><get dyn>10 <isset e><isset e><get e>10 <isset 0><isset 0><get 0>10 <isset nul><isset nul><get nul>10 <isset f><isset f><get f>10 <isset arr><isset arr><get arr>10 <isset o><isset o><get o>10 <isset ref><isset ref><get ref>10 <isset rn><isset rn><get rn>10 <isset none><isset none><get none>10 10 <isset h><isset h><get h>10 <isset no><isset no>01 <isset zero><isset zero><get zero>11 <isset v><isset v><get v>10 <isset w><isset w><get w>10 <isset 7><isset 7><get 7>10 <isset k><isset k><get k>10 <isset 7><isset 7><get 7>10 <isset 1.5><isset 1.5><get 1.5>10 <isset 1><isset 1><get 1>10 <isset ><isset ><get >10
3: 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 11 10 01 01 01 01 01 01
4: 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01
5: 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 10 11 10 01 01 01
6: 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01
7: 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01
8: 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01
9: 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01 01
init 10
"#;

#[test]
fn the_same_with_and_without_the_optimizer() {
    let path = std::env::temp_dir().join(format!("isset_by_name-{}.php", std::process::id()));
    std::fs::write(&path, SCRIPT).expect("write the script");
    for cached in ["0", "1"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "opcache.file_update_protection=0", "-d"])
            .arg(format!("opcache.enable_cli={cached}"))
            .arg(&path)
            .output()
            .expect("run the script");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            EXPECTED,
            "enable_cli={cached}"
        );
    }
    let _ = std::fs::remove_file(&path);
}
