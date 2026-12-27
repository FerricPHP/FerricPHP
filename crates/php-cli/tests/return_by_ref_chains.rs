// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A function with a return type that returns an array's element by
//! reference leaves the array's hash chains whole (ref:
//! `ZEND_VERIFY_RETURN_TYPE`, which checks the element in place): the
//! elements beside it stay findable.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(source.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Expected output: PHP 8.5.
#[test]
fn elements_returned_by_reference_stay_on_their_chains() {
    assert_eq!(run(SOURCE), EXPECTED);
}

const SOURCE: &str = r#"<?php
// 3, 11 and 19 share a hash chain of an array of eight; 16, the first element, is on another.
function show(array $a): void {
    foreach ([16, 3, 11, 19, 27] as $k) echo isset($a[$k]) ? '1' : '0';
    echo ' ', json_encode($a), "\n";
}
const KEYS = [16 => '1', 3 => '2', 11 => '3', 19 => '4'];

function &element(array &$a, int $k): string { return $a[$k]; }
$a = KEYS; $r = &element($a, 11); $r .= 'x'; unset($r); show($a);
$a[3] = '5'; show($a);

function &nullable(array &$a, int $k): ?string { return $a[$k]; }
$a = KEYS; $r = nullable($a, 11); show($a);

function &coerced(array &$a, int $k): int { return $a[$k]; }
$a = KEYS; coerced($a, 11); show($a);

class Sets {
    public static array $all = KEYS;
    private array $own = KEYS;
    public static function &of(int $k): string { return self::$all[$k]; }
    public function &__get(string $k): string { return $this->own[(int) $k]; }
    public function show(): void { show($this->own); }
}
$r = &Sets::of(11); unset($r); show(Sets::$all);
$s = new Sets; $r = &$s->{'11'}; $r .= 'y'; unset($r); $s->show();

// The last element is unlinked from its chain, which must hold it.
$a = [16 => 'a', 3 => 'b', 11 => 'c']; $r = &element($a, 11); unset($r, $a[11]);
var_dump(array_pop($a)); show($a);
"#;

const EXPECTED: &str = r#"11110 {"16":"1","3":"2","11":"3x","19":"4"}
11110 {"16":"1","3":"5","11":"3x","19":"4"}
11110 {"16":"1","3":"2","11":"3","19":"4"}
11110 {"16":"1","3":"2","11":3,"19":"4"}
11110 {"16":"1","3":"2","11":"3","19":"4"}
11110 {"16":"1","3":"2","11":"3y","19":"4"}
string(1) "b"
10000 {"16":"a"}
"#;
