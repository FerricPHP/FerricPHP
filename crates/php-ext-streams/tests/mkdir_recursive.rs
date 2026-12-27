// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A recursive `mkdir()` expands its path with `CWD_EXPAND`
//! (`php_plain_files_mkdir()`, main/streams/plain_wrapper.c): a dangling
//! symbolic link is not resolved to its target first, so the link is the
//! component it creates, and `mkdir(2)` fails with "File exists" as a
//! non-recursive `mkdir()` does. A link to a directory is created through,
//! and `..` is collapsed before anything is made. Expected output from
//! php8.5 -n.

fn php(code: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .output()
        .expect("spawn php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_recursive_mkdir_creates_through_a_link_unresolved() {
    let out = php(
        r#"$t = sys_get_temp_dir() . '/mkdir_rec_' . getmypid(); @mkdir($t); @rmdir("$t/target"); @unlink("$t/link");
symlink("$t/target", "$t/link");
set_error_handler(function ($no, $msg) use ($t) { echo "handler: $msg\n"; return mkdir("$t/target"); });
var_dump(file_exists("$t/link"));
$r = @mkdir("$t/link", 0777, true);
var_dump($r, is_dir("$t/link"));
restore_error_handler();
@rmdir("$t/target"); @unlink("$t/link");
symlink("$t/target", "$t/link");
set_error_handler(function ($no, $msg) use ($t) { echo "handler2: $msg\n"; return mkdir("$t/target"); });
$r = @mkdir("$t/link", 0777, false);
var_dump($r, is_dir("$t/link"));
restore_error_handler();
@rmdir("$t/target"); @unlink("$t/link");
@mkdir("$t/a"); symlink("$t/a", "$t/l2");
var_dump(mkdir("$t/l2/b/c", 0777, true), is_dir("$t/a/b/c"));
rmdir("$t/a/b/c"); rmdir("$t/a/b"); unlink("$t/l2"); rmdir("$t/a");
var_dump(mkdir("$t/x/../y/z", 0777, true), is_dir("$t/y/z"), file_exists("$t/x"));
rmdir("$t/y/z"); rmdir("$t/y");
rmdir($t);"#,
    );
    assert_eq!(
        out,
        "bool(false)
handler: mkdir(): File exists
bool(false)
bool(true)
handler2: mkdir(): File exists
bool(false)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(false)
"
    );
}
