// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `php-server`: the single-process application server of
//! `crates/servers/single-process` (its `SERVER_PLAN.md`) with every
//! extension the `php` binary links.

// (`with_all_extensions` is the `php` binary's.)
#[allow(dead_code)]
#[path = "../extensions.rs"]
mod extensions;

php_memlimit::install_global_allocator!();

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    std::process::exit(php_server_single::main(&args, extensions::all));
}
