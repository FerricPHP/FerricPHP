// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! opcache's block pass merges consecutive literal `echo`s into the LATER
//! one (`zend_optimize_block()`: `MAKE_NOP(last_op)`), so output started at
//! the last echo's line; any literal but a float merges. A file newer than
//! `opcache.file_update_protection` is compiled by
//! `accelerator_orig_compile_file()`, without the optimizer: its echoes
//! keep their own lines. Expected: php-src master (cb90f9a2377).

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

const SCRIPT: &str = "<?php\necho \"a\";\necho 1;\necho true;\necho null;\necho \"z\\n\";\n\
                      echo headers_sent($f, $l) ? \"$l\\n\" : \"no\\n\";\n";

fn run(name: &str, age: Duration) -> String {
    let dir = std::env::temp_dir().join(format!("echo-merge-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("m.php");
    std::fs::write(&path, SCRIPT).expect("write the script");
    let file = std::fs::File::options()
        .write(true)
        .open(&path)
        .expect("open the script");
    file.set_modified(SystemTime::now() - age)
        .expect("set its mtime");
    drop(file);
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable_cli=1"])
        .arg(&path)
        .output()
        .expect("run the script");
    let _ = std::fs::remove_dir_all(&dir);
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
#[ignore = "master's compiler to C's ops does not merge echoes under opcache yet (zend_optimize_block)"]
fn merged_echo_has_the_last_line() {
    assert_eq!(run("old", Duration::from_secs(60)), "a11z\n6\n");
}

#[test]
fn a_file_too_new_for_opcache_is_not_optimized() {
    assert_eq!(run("new", Duration::ZERO), "a11z\n2\n");
}

/// The CLI compiles standard input as a file (C's `ZEND_HANDLE_FP` named
/// `Standard input code`), timed by `fstat`: a pipe's time is when it was
/// last written, so `opcache.file_update_protection` keeps a piped script
/// out of opcache and the optimizer, though it counts as a miss. With the
/// protection off it is optimized (an `opcache.opt_debug_level` dump),
/// cached under its name, and stored in the file cache beside the system
/// id's directory, as the name is not a path. Expected: `/usr/bin/php8.5`.
#[test]
fn piped_stdin_is_cached_as_a_file_unless_too_new() {
    const STATUS: &[u8] = b"<?php $s = opcache_get_status();\n\
        echo implode(',', array_keys($s['scripts'])), '|', $s['opcache_statistics']['misses'];";
    let dir = std::env::temp_dir().join(format!("stdin-file-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("file cache dir");
    let run = |protection: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
            .args(["-n", "-d", "opcache.enable_cli=1"])
            .args(["-d", "opcache.opt_debug_level=0x10000"])
            .args([
                "-d",
                &format!("opcache.file_update_protection={protection}"),
            ])
            .args(["-d", &format!("opcache.file_cache={}", dir.display())])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start the CLI");
        child
            .stdin
            .take()
            .expect("CLI stdin")
            .write_all(STATUS)
            .expect("write the script");
        let out = child.wait_with_output().expect("run the script");
        let dumped = String::from_utf8_lossy(&out.stderr).contains("$_main:");
        (String::from_utf8_lossy(&out.stdout).into_owned(), dumped)
    };
    let entries = || {
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .expect("list the file cache")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(run("2"), ("|1".to_owned(), false));
    assert_eq!(entries(), Vec::<String>::new());
    assert_eq!(run("0"), ("Standard input code|1".to_owned(), true));
    let names = entries();
    let bin = "Standard input code.bin";
    assert!(
        names.len() == 1
            && names[0].len() == 32 + bin.len()
            && names[0].ends_with(bin)
            && names[0][..32].bytes().all(|b| b.is_ascii_hexdigit()),
        "{names:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// opcache's key of a relative include ends with the including script's
/// directory (`accel_make_persistent_key`), empty for the script on stdin:
/// its include of a file named `Standard input code` compiles that file,
/// not the cached stdin script. Expected: `/usr/bin/php8.5`.
#[test]
fn stdin_including_a_file_of_its_name_gets_the_file() {
    let dir = std::env::temp_dir().join(format!("stdin-include-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("Standard input code"), "<?php echo \"FILE\";").expect("write");
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "opcache.enable_cli=1"])
        .args(["-d", "opcache.file_update_protection=0"])
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(
            b"<?php echo \"STDIN,\"; include \"Standard input code\";\n\
              echo ',', opcache_get_status()['opcache_statistics']['misses'];",
        )
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "STDIN,FILE,2");
    let _ = std::fs::remove_dir_all(&dir);
}
