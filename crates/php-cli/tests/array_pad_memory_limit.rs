// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The block `array_pad()` asks for first when its result passes
//! `memory_limit`. C's `array_init_size(pad_size_abs)` sets the table up
//! at the first insert: a string key (the input's first, padding on the
//! right) makes it a hash of 1M buckets (`HT_SIZE_EX`: 40 MiB), and a
//! next-index insert a packed one (16 MiB + 8, rounded to pages).
//! Expected: `/usr/bin/php8.5 -n -d memory_limit=10M`.

use std::process::Command;

/// What `array_pad($input, $length, 0x4141414141)` tried to allocate.
fn tried(input: &str, length: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=10M", "-r"])
        .arg(format!(
            "var_dump(array_pad({input}, {length}, 0x4141414141));"
        ))
        .output()
        .expect("run the CLI");
    let text = String::from_utf8_lossy(&out.stdout);
    let at = text.find("tried to allocate ").map_or(0, |i| i + 18);
    text[at..].split(' ').next().unwrap_or("").to_string()
}

#[test]
fn a_hash_padded_on_the_right_asks_for_the_whole_hash() {
    assert_eq!(tried("['foo' => 'bar']", "1024*1024"), "41943040");
    assert_eq!(tried("['a' => 1, 5 => 2]", "1024*1024"), "41943040");
}

#[test]
fn every_other_pad_asks_for_a_packed_table() {
    for (input, length) in [
        ("[1,2,3]", "1024*1024"),
        ("[1,2,3]", "-1024*1024"),
        ("['foo' => 'bar']", "-1024*1024"),
        ("[]", "1024*1024"),
        ("[5 => 1, 'a' => 2]", "1024*1024"),
        ("[5 => 1, 'a' => 2]", "-1024*1024"),
    ] {
        assert_eq!(tried(input, length), "16781312", "{input} {length}");
    }
}
