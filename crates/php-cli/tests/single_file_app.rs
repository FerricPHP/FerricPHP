// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `php --build`: the executable it writes runs the application it
//! carries (a directory, one script, an existing phar), hands it every
//! argument, returns its exit status, and can itself be the runtime of
//! another build.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PHP: &str = env!("CARGO_BIN_EXE_php");

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("php-sfa-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(program: &Path, args: &[&str]) -> Output {
    Command::new(program).args(args).output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn build(args: &[&str]) -> Output {
    let mut all = vec!["--build"];
    all.extend_from_slice(args);
    run(Path::new(PHP), &all)
}

#[test]
fn directory_app() {
    let dir = scratch("dir");
    let app = dir.join("app");
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::write(
        app.join("index.php"),
        "<?php\nrequire __DIR__ . '/src/greet.php';\n\
         echo greet($argv[1] ?? 'nobody'), ' ', implode(',', array_slice($argv, 1)), \"\\n\";\n\
         echo file_get_contents(__DIR__ . '/src/data.txt');\n\
         echo php_ini_loaded_file() === false ? \"no ini\\n\" : \"ini\\n\";\n\
         exit(7);\n",
    )
    .unwrap();
    std::fs::write(
        app.join("src/greet.php"),
        "<?php function greet(string $n): string { return \"hello $n\"; }\n",
    )
    .unwrap();
    std::fs::write(app.join("src/data.txt"), "data file\n").unwrap();
    let exe = dir.join("hello");
    let b = build(&[app.to_str().unwrap(), "-o", exe.to_str().unwrap()]);
    assert!(b.status.success(), "{}", text(&b.stderr));
    // The sources are gone: the executable carries them.
    std::fs::remove_dir_all(&app).unwrap();
    // Options go to the application, not to php.
    let o = run(&exe, &["-v", "--x", "y"]);
    assert_eq!(text(&o.stdout), "hello -v -v,--x,y\ndata file\nno ini\n");
    assert_eq!(text(&o.stderr), "");
    assert_eq!(o.status.code(), Some(7));

    // An executable that carries an application is a runtime too: the
    // new build takes its php, not its application.
    let script = dir.join("second.php");
    std::fs::write(&script, "<?php echo basename(__FILE__), \" ok\\n\";\n").unwrap();
    let exe2 = dir.join("second");
    let b = build(&[
        script.to_str().unwrap(),
        "-o",
        exe2.to_str().unwrap(),
        "--runtime",
        exe.to_str().unwrap(),
    ]);
    assert!(b.status.success(), "{}", text(&b.stderr));
    let o = run(&exe2, &[]);
    assert_eq!(text(&o.stdout), "second.php ok\n");
    assert_eq!(o.status.code(), Some(0));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn existing_phar() {
    let dir = scratch("phar");
    let phar = dir.join("tool.phar");
    let make = format!(
        "$p = new Phar('{}'); $p['bin/main.php'] = '<?php echo \"from phar \", $argc, \"\\n\";';\
         $p->setStub(\"#!/usr/bin/env php\\n<?php Phar::mapPhar('tool.phar'); \
         require 'phar://tool.phar/bin/main.php'; __HALT_COMPILER(); ?>\");",
        phar.display()
    );
    let o = run(
        Path::new(PHP),
        &["-n", "-d", "phar.readonly=0", "-r", &make],
    );
    assert!(o.status.success(), "{}", text(&o.stderr));
    let exe = dir.join("tool");
    let b = build(&[phar.to_str().unwrap(), "-o", exe.to_str().unwrap()]);
    assert!(b.status.success(), "{}", text(&b.stderr));
    // Installed without its extension (as `composer` is), it is still
    // taken as the archive it is, not packed as a script.
    let bare = dir.join("bare-tool");
    std::fs::rename(&phar, &bare).unwrap();
    let exe2 = dir.join("tool2");
    let b = build(&[bare.to_str().unwrap(), "-o", exe2.to_str().unwrap()]);
    assert!(b.status.success(), "{}", text(&b.stderr));
    let bare_copy = dir.join("copy");
    std::fs::rename(&bare, &bare_copy).unwrap();
    let o = run(&exe2, &["a"]);
    assert_eq!(text(&o.stdout), "from phar 2\n");
    // An archive whose signature does not match is refused at build
    // time (the executable does not check it again when it starts).
    let mut bytes = std::fs::read(&bare_copy).unwrap();
    let at = bytes.len() - 20;
    bytes[at] ^= 0xff;
    let broken = dir.join("broken.phar");
    std::fs::write(&broken, &bytes).unwrap();
    let b = build(&[
        broken.to_str().unwrap(),
        "-o",
        dir.join("no").to_str().unwrap(),
    ]);
    assert_eq!(b.status.code(), Some(1));
    assert!(text(&b.stderr).contains("signature"), "{}", text(&b.stderr));
    assert!(!dir.join("no").exists());
    let o = run(&exe, &["a", "b"]);
    assert_eq!(text(&o.stdout), "from phar 3\n");
    assert_eq!(o.status.code(), Some(0));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn build_errors() {
    let dir = scratch("err");
    // No entry script in the directory.
    let app = dir.join("empty");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("other.php"), "<?php\n").unwrap();
    let exe = dir.join("out");
    let b = build(&[app.to_str().unwrap(), "-o", exe.to_str().unwrap()]);
    assert_eq!(b.status.code(), Some(1));
    assert!(text(&b.stderr).contains("the entry script \"index.php\" is not in"));
    assert!(!exe.exists());
    // A missing source, and no source at all.
    let b = build(&[dir.join("nope").to_str().unwrap()]);
    assert_eq!(b.status.code(), Some(1));
    assert!(text(&b.stderr).starts_with("php --build: cannot read"));
    let b = build(&[]);
    assert_eq!(b.status.code(), Some(1));
    assert!(text(&b.stdout).starts_with("Usage: php --build"));
    std::fs::remove_dir_all(&dir).unwrap();
}
