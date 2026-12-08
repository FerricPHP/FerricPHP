// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A cycle-collector run over a large live heap needs no memory of its
//! own in php-src (`zend_gc.c` colours the nodes in their headers and
//! works through its root buffer): it neither raises the peak nor runs
//! into a `memory_limit` set just above the usage. Ours builds a graph,
//! which is left out of the limit and the peak (`php_memlimit::scratch`).
//! Expected: `/usr/bin/php8.5` ("flat ran survived").

use std::process::Command;

#[test]
fn a_collector_run_leaves_the_peak_and_the_limit_alone() {
    let code = r#"
$keep = [];
for ($i = 0; $i < 100000; $i++) { $o = new stdClass; $o->a = [$i]; $o->self = $o; $keep[] = $o; }
$before = memory_get_usage();
memory_reset_peak_usage();
gc_collect_cycles();
echo memory_get_peak_usage() - $before < 1048576 ? 'flat' : 'grew', ' ', gc_status()['runs'] > 0 ? 'ran' : 'idle';
ini_set('memory_limit', (string) (memory_get_usage(true) + 4194304));
gc_collect_cycles();
echo ' survived';
"#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", code])
        .output()
        .expect("run the CLI");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "flat ran survived");
}
