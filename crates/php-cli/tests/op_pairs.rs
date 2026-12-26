// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `BUZZS_OP_PAIRS=<file>`, which the training of `scripts/bolt-build.sh`
//! runs with: the program does what it does without, and the file has a
//! line `<handler before> <handler> <times>` per pair of ops that ran.

#![cfg(all(target_arch = "x86_64", target_os = "linux"))]

use std::process::Command;

#[test]
fn counts_the_pairs_of_ops() {
    const CODE: &str = "function f($n) { return $n < 2 ? $n : f($n - 1) + f($n - 2); } \
        $s = 0; for ($i = 0; $i < 1000; $i++) { $s += $i; } \
        try { throw new Exception('x'); } catch (Exception $e) { echo $e->getMessage(); } \
        foreach ((function () { yield 1; yield 2; })() as $v) { echo $v; } echo ' ', f(10), ' ', $s;";
    let file = std::env::temp_dir().join(format!("op-pairs-{}", std::process::id()));
    let child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", CODE])
        .env("BUZZS_OP_PAIRS", &file)
        .env("BUZZS_JIT", "0")
        .env("BUZZS_JIT_TEMPLATES", "0")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("run php");
    let written = format!("{}.{}", file.display(), child.id());
    let out = child.wait_with_output().expect("its output");
    let pairs = std::fs::read_to_string(&written).expect("the pairs");
    std::fs::remove_file(&written).expect("remove the file");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "x12 55 499500");
    let counts: Vec<u64> = pairs
        .lines()
        .map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            assert_eq!(f.len(), 3, "{l}");
            for address in &f[..2] {
                u64::from_str_radix(address, 16).expect("an address");
            }
            f[2].parse().expect("a count")
        })
        .collect();
    // (The loop's pairs ran a thousand times, nothing ran a million times.)
    let most = counts.iter().max().expect("a pair");
    assert!((900..1_000_000).contains(most), "{most}");
}
