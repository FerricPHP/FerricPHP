// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `f()->list[] = 1` where nothing but the statement holds the object: its
//! property's value is taken out before the object goes
//! (`FREE_VAR_PTR_AND_EXTRACT_RESULT_IF_NECESSARY`). Expected output from
//! `/usr/bin/php8.5 -n`.

use std::process::Command;

#[test]
fn a_property_outlives_its_released_object() {
    for jit in ["1", "0"] {
        let out = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "memory_limit=1G"])
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../php-vm/tests/property_of_released_object.php"
            ))
            .env("BUZZS_JIT", jit)
            .output()
            .expect("spawn php");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "wrong: 0\n3 3\n4\n4 in the object\nend\n",
            "BUZZS_JIT={jit}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
