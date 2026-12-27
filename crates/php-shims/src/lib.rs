// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Zero-dependency `exec` shim for the multicall `php` binary (`php-cgi`,
//! `php-fpm`, `php-server`).
//!
//! Having no crate dependencies lets release LTO builds produce all four
//! executables while running fat LTO on the PHP engine only once (for `php`),
//! instead of four times.

#![forbid(unsafe_code)]

use std::env;
use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

fn find_php(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    // Sibling `php` (`target/release/php`, `/usr/local/bin/php`,
    // `/tmp/phpt-runner-bin-.../php`).
    let sibling = dir.join("php");
    if sibling.is_file() {
        return Some(sibling);
    }
    // Parent directory (`<snapshot>/fpm/php-fpm` -> `<snapshot>/php`).
    if let Some(parent) = dir.parent() {
        let up = parent.join("php");
        if up.is_file() {
            return Some(up);
        }
    }
    None
}

/// Replaces this shim process with the sibling `php` multicall binary while
/// preserving `argv[0]` and all arguments/descriptors.
///
/// Also passes `mode` in `PHP_MULTICALL_MODE` (which `php` immediately unsets
/// at startup before any PHP code runs) so wrappers like Valgrind that rewrite
/// `argv[0]` to the `execve` target path still dispatch to the right SAPI.
pub fn run(mode: &str) -> ! {
    let mut args = env::args_os();
    let arg0 = args.next().unwrap_or_else(|| OsString::from(mode));
    let php = env::current_exe()
        .ok()
        .and_then(|exe| find_php(&exe))
        .unwrap_or_else(|| PathBuf::from("php"));
    // Set `PHP_MULTICALL_MODE` in the process environment instead of via
    // `Command::env`, because `Command::env` rebuilds `environ` through a
    // `BTreeMap` (sorting all environment variables alphabetically, which
    // breaks order-sensitive callers like FPM's `gh13563-conf-bool-env.phpt`).
    env::set_var("PHP_MULTICALL_MODE", mode);
    let err = Command::new(&php).arg0(&arg0).args(args).exec();
    eprintln!(
        "{}: failed to exec {}: {err}",
        arg0.to_string_lossy(),
        php.display()
    );
    exit(127);
}
