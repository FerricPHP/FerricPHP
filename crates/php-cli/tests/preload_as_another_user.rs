// buzzs-rust-php-project - Copyright (c) 2026 git001 (Aleks)
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `opcache.preload_user` under root: a child that dropped root preloads,
//! and this process has the declarations from the shared segment. The tests
//! do not run as root, so a small library tells the process it is, and lets
//! it change to another account without doing so. Expected: php 8.5.

use std::path::Path;
use std::process::Command;

/// What the library answers in the place of libc: root until `setuid()`.
pub(super) const AS_ROOT: &str = r#"
#include <pwd.h>
#include <stdio.h>
#include <sys/types.h>
static uid_t uid = 0;
uid_t geteuid(void) { return uid; }
uid_t getuid(void) { return uid; }
int setgid(gid_t gid) { fprintf(stderr, "setgid %d\n", (int) gid); return 0; }
int initgroups(const char *user, gid_t gid) { fprintf(stderr, "initgroups %s\n", user); return 0; }
int setuid(uid_t to) { fprintf(stderr, "setuid %d\n", (int) to); uid = to; return 0; }
struct passwd *getpwnam(const char *name) {
    static struct passwd entry = {.pw_name = "somebody", .pw_uid = 4711, .pw_gid = 4712};
    static struct passwd root = {.pw_name = "root"};
    return name[0] == 's' ? &entry : name[0] == 'r' ? &root : NULL;
}
"#;

/// The output, the errors and the status of `script` after `preload`.
fn run(dir: &Path, user: &str, preload: &str) -> (String, String, Option<i32>) {
    let preload = format!("opcache.preload={}", dir.join(preload).display());
    let user = format!("opcache.preload_user={user}");
    let php = std::env::var_os("PHP_ORACLE").unwrap_or(env!("CARGO_BIN_EXE_php").into());
    let out = Command::new(php)
        .env("LD_PRELOAD", dir.join("as_root.so"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "opcache.enable_cli=1"])
        .args(["-d", &preload, "-d", &user])
        .arg(dir.join("main.php"))
        .output()
        .expect("run php");
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace(dir.to_str().unwrap(), "");
    (text(&out.stdout), text(&out.stderr), out.status.code())
}

#[test]
fn a_child_that_dropped_root_preloads() {
    let dir = std::env::temp_dir().join(format!("preload-user-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("as_root.c", AS_ROOT);
    let made = Command::new("cc")
        .args(["-shared", "-fPIC", "-o"])
        .args([dir.join("as_root.so"), dir.join("as_root.c")])
        .status();
    assert!(made.expect("run cc").success());
    write(
        "preload.php",
        r#"<?php
        interface HasName { const PREFIX = "the name is "; function name(): string; }
        trait Counts { private int $count = 0; function count() { static $calls = 0; return [++$this->count, ++$calls]; } }
        enum Suit: string { case Hearts = "a suit of hearts"; case Spades = "a suit of spades"; }
        class Named implements HasName { use Counts; function name(): string { return self::PREFIX . static::class; } }
        function preloaded_sum(int $a, int $b = 40) { return $a + $b; }
        require __DIR__ . "/more.php"; echo "preloading\n";"#,
    );
    write("more.php", "<?php class Other extends Named {}");
    write("fails.php", "<?php echo \"fails\\n\"; exit(3);");
    write(
        "main.php",
        r#"<?php class Third extends Other {} $o = new Third;
        echo json_encode([$o->name(), $o->count(), $o->count(), (new Other)->count(), preloaded_sum(2), Suit::from("a suit of spades")->name]), "\n";
        $s = opcache_get_status()["preload_statistics"]; $names = array_map(basename(...), $s["scripts"]); sort($names);
        echo json_encode([$s["functions"], $s["classes"], $names]), "\n";"#,
    );
    let changed = "setgid 4712\ninitgroups somebody\nsetuid 4711\n";
    let answer = concat!(
        "preloading\n",
        r#"["the name is Third",[1,1],[2,2],[1,3],42,"Spades"]"#,
        "\n",
        r#"[["preloaded_sum"],["HasName","Counts","Suit","Named","Other"],["more.php","preload.php"]]"#,
        "\n"
    );
    let want = |out: &str, err: &str, status| (out.to_string(), err.to_string(), Some(status));
    assert_eq!(
        run(&dir, "somebody", "preload.php"),
        want(answer, changed, 0)
    );
    assert_eq!(
        run(&dir, "somebody", "fails.php"),
        want("fails\n", changed, 1)
    );
    let (out, err, status) = run(&dir, "nobody at all", "preload.php");
    assert_eq!((out.as_str(), status), ("", Some(254)));
    let message = "Fatal Error Preloading failed to getpwnam(\"nobody at all\")\n";
    assert!(err.ends_with(message), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}
