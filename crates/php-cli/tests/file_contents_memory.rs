// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `file_get_contents()` reads a file into the string it returns, and
//! `file_put_contents()` writes from the string it is given: neither holds
//! a second copy, which `memory_limit` would see. What was read ahead of the
//! file and what a read filter changes still counts.
//! Expected: `/usr/bin/php8.5 -n`.

use std::process::Command;

fn run(limit: &str, code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", limit, "-d", "display_errors=1"])
        .args(["-d", "zend.exception_ignore_args=1", "-r", code])
        .output()
        .expect("run the CLI");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn one_copy_of_the_contents_is_alive() {
    let out = run(
        "memory_limit=8M",
        r#"
$f = tempnam(sys_get_temp_dir(), 'fcm');
$s = str_repeat('x', 6000000);
echo file_put_contents($f, $s), "\n";
unset($s);
$a = file_get_contents($f);
echo strlen($a), ' ', md5($a), "\n";
unset($a);
register_shutdown_function(fn () => unlink($f));
ini_set('memory_limit', '5M');
file_get_contents($f);
"#,
    );
    assert!(
        out.starts_with("6000000\n6000000 1e17750192abb61e57b2adb7062045ce\n"),
        "{out}"
    );
    assert!(
        out.contains(
            "Allowed memory size of 5242880 bytes exhausted (tried to allocate 6008832 bytes)"
        ),
        "{out}"
    );
}

#[test]
fn bytes_read_ahead_and_read_filters_count() {
    let code = r#"
$f = tempnam(sys_get_temp_dir(), 'fcm');
file_put_contents($f, str_repeat("line of text\n", 9000));
$h = fopen($f, 'r');
echo fgets($h);
$r = stream_get_contents($h);
echo strlen($r), ' ', md5($r), ' ', ftell($h), ' ', var_export(feof($h), true), "\n";
rewind($h);
echo fgets($h);
stream_filter_append($h, 'string.toupper', STREAM_FILTER_READ);
$r = stream_get_contents($h);
echo strlen($r), ' ', md5($r), ' ', ftell($h), "\n";
$r = file_get_contents("php://filter/read=string.toupper/resource=$f");
echo strlen($r), ' ', md5($r), "\n";
$r = file_get_contents($f, false, null, 100000, 40000);
echo strlen($r), ' ', md5($r), "\n";
unlink($f);
"#;
    assert_eq!(
        run("memory_limit=128M", code),
        "line of text
116987 a8a56b998b7831b508096b8336530cce 117000 true
line of text
116987 eacba19fa9489ae5a02a1da92220f04d 117000
117000 3bc22a457be96186c8029e1ea454a028
17000 cd223095e401deb5ce2d57cc4aeaaaf4
"
    );
}
