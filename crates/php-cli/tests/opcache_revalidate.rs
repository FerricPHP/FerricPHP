// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A script opcache has just compiled is not checked against its file again
//! until `opcache.revalidate_freq` seconds after the request's start
//! (`ZendAccelerator.c:2037` sets `dynamic_members.revalidate` to
//! `ZCG(request_time) + revalidate_freq`): a file rewritten later in the same
//! CLI run is served from the cache, unless the frequency is 0. Without
//! `validate_timestamps` the field stays 0. Expected: `/usr/bin/php8.5`.

use std::process::Command;

const SCRIPT: &str = r#"
$f = sys_get_temp_dir() . '/reval_' . getmypid() . '.php';
$t = $_SERVER['REQUEST_TIME'];
file_put_contents($f, '<?php return 1;'); touch($f, $t - 100);
$a = require $f;
$s = opcache_get_status(true)['scripts'][$f];
file_put_contents($f, '<?php return 22;'); touch($f, $t - 50); clearstatcache();
$b = require $f;
unlink($f);
echo $a, ' ', $b, ' ', $s['revalidate'] ? $s['revalidate'] - $t : 'none', "\n";
"#;

fn run(directive: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args([
            "-n",
            "-d",
            "opcache.enable_cli=1",
            "-d",
            directive,
            "-r",
            SCRIPT,
        ])
        .output()
        .expect("run php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_new_script_is_revalidated_after_revalidate_freq() {
    assert_eq!(run("opcache.revalidate_freq=2"), "1 1 2\n");
    assert_eq!(run("opcache.revalidate_freq=7"), "1 1 7\n");
    assert_eq!(run("opcache.revalidate_freq=0"), "1 22 0\n");
    assert_eq!(run("opcache.validate_timestamps=0"), "1 1 none\n");
}
