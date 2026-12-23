// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Conditions of `&&`, `||` and `!`: the optimizer makes plain jumps of them
//! (`zend_jmp_optimization`), with the same calls, assignments and answers.
//! Expected output: `/usr/bin/php8.5` with and without opcache.

use std::process::Command;

const SCRIPT: &str = r#"<?php
function t($v) { echo '.'; return $v; }
function plain($a, $b, $c) { if ($a && $b || $c) { return 1; } return 0; }
function nested($a, $b, $c) { if (!($a && !$b) && ($c || $a === 1) || $b === null) { return 1; } return 0; }
function valued($a, $b, $c) { $v = $a && $b; $w = $b || $c; return ($v ? 'v' : '-') . ($w ? 'w' : '-') . (($a || $b) && $c ? 'x' : '-'); }
function calls($a, $b, $c) { if (t($a) && (t($b) || t($c))) { echo 'T'; } else { echo 'F'; } return !t($a) || isset($b) && !empty($c); }
function loops($a, $b, $c) { $n = 0; while ($n < 3 && ($a || $b)) { $n++; if ($b && $n > 1 || $c) { continue; } $a = $a && $n < 2; } return $n; }
function assigns($a, $b, $c) { if (($x = $a) && ($y = $b) !== null || ($x = $c)) { return json_encode([$x, $y ?? 'u']); } return 'n'; }
function chosen($a, $b, $c) { return ($a && $b ?: $c && !$a) ? ($b || $c ? 1 : 2) : ($a and $c or $b); }
function caught($a, $b, $c) { try { if ($a && $b || !$c) { throw new Exception('e'); } $r = 'r'; } catch (Exception $e) { $r = $a || $c ? 'c' : 'd'; } finally { if ($a && $c) { $r .= 'f'; } } return $r; }
function undefined($a) { if ($a) { $u = 1; } if (@$u && $a || !@$u) { return 1; } return 0; }
foreach (['plain', 'nested', 'valued', 'calls', 'loops', 'assigns', 'chosen', 'caught', 'undefined'] as $f) {
    echo $f, ':';
    foreach ([0, 1, null, 'x'] as $a) foreach ([false, 1, null] as $b) foreach ([[], 2] as $c) echo ' ', json_encode($f($a, $b, $c));
    echo "\n";
}
"#;

const EXPECTED: &str = r#"plain: 0 1 0 1 0 1 0 1 1 1 0 1 0 1 0 1 0 1 0 1 1 1 0 1
nested: 0 1 0 1 1 1 0 0 1 1 1 1 0 1 0 1 1 1 0 0 0 1 1 1
valued: "---" "-w-" "-w-" "-wx" "---" "-w-" "---" "-wx" "vw-" "vwx" "---" "-wx" "---" "-w-" "-w-" "-wx" "---" "-w-" "---" "-wx" "vw-" "vwx" "---" "-wx"
calls: .F.true .F.true .F.true .F.true .F.true .F.true ...F.false ...T.true ..T.false ..T.true ...F.false ...T.false .F.true .F.true .F.true .F.true .F.true .F.true ...F.false ...T.true ..T.false ..T.true ...F.false ...T.false
loops: 0 0 3 3 0 0 2 3 3 3 2 3 0 0 3 3 0 0 2 3 3 3 2 3
assigns: "n" "[2,\"u\"]" "n" "[2,\"u\"]" "n" "[2,\"u\"]" "[1,false]" "[1,false]" "[1,1]" "[1,1]" "n" "[2,\"u\"]" "n" "[2,\"u\"]" "n" "[2,\"u\"]" "n" "[2,\"u\"]" "[\"x\",false]" "[\"x\",false]" "[\"x\",1]" "[\"x\",1]" "n" "[2,\"u\"]"
chosen: false 1 true 1 false 1 false true 1 1 false true false 1 true 1 false 1 false true 1 1 false true
caught: "d" "r" "d" "r" "d" "r" "c" "rf" "c" "cf" "c" "rf" "d" "r" "d" "r" "d" "r" "c" "rf" "c" "cf" "c" "rf"
undefined: 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1
"#;

#[test]
fn the_same_with_and_without_the_optimizer() {
    let path = std::env::temp_dir().join(format!(
        "short_circuit_conditions-{}.php",
        std::process::id()
    ));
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
