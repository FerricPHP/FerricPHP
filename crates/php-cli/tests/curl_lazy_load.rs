// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! libcurl is bound lazily (php-curl's build.rs), so a script that makes no
//! curl call never loads it or its dependency tree, about 6 M instructions
//! of every `php -r 'echo 1;'`. ext/curl's constant registration used to ask
//! the loaded library for its version, for the `#if LIBCURL_VERSION_NUM`
//! gates, which loaded libcurl at every start-up. The gates now read the
//! version built against, as php-src's do.

use std::process::Command;

#[test]
#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
fn startup_leaves_libcurl_unloaded_until_a_curl_call() {
    let code = r#"
        $loaded = fn() => (int) str_contains(file_get_contents('/proc/self/maps'), 'libcurl');
        echo $loaded(), ' ', CURLOPT_URL, ' ', $loaded(), ' ';
        curl_version();
        echo $loaded();
    "#;
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .output()
        .expect("spawn php");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "0 10002 0 1");
}
