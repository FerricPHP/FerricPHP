// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! php-cgi run from the command line: `php_execute_script()` changes into
//! the script's directory and back once the script is done, so shutdown
//! functions run in the directory the request started in and `-T`'s next
//! run finds a relative script again; `opcache.preload` declares for every
//! run. Expected: php-src master's php-cgi (cb90f9a2377).

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

fn cgi(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg0("php-cgi")
        .current_dir(dir)
        .arg("-n")
        .arg("-q")
        .args(args)
        .output()
        .expect("run php-cgi");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn script_directory_preload_and_repeats() {
    let root = std::env::temp_dir().join(format!("cgi-script-dir-{}", std::process::id()));
    let www = root.join("www");
    std::fs::create_dir_all(&www).expect("dirs");
    let root = root.canonicalize().expect("canonical root");
    let www = root.join("www");
    std::fs::write(
        www.join("sd.php"),
        "<?php register_shutdown_function(function () { echo 'sd ', getcwd(), \"\\n\"; }); echo getcwd(), ' ', __FILE__, \"\\n\";\n",
    )
    .expect("write sd.php");
    std::fs::write(
        root.join("preload.php"),
        "<?php\nfunction preloaded_sum($a, $b) { return $a + $b; }\nclass PreA { const X = 5; }\n",
    )
    .expect("write preload.php");
    std::fs::write(
        www.join("r.php"),
        "<?php echo PreA::X, ' ', preloaded_sum(1, 1), \"\\n\";\n",
    )
    .expect("write r.php");
    let (r, w) = (root.display(), www.display());
    assert_eq!(
        cgi(&root, &["-T", "2", "www/sd.php"]),
        format!("{w} {w}/sd.php\nsd {r}\n{w} {w}/sd.php\nsd {r}\n")
    );
    let preload = format!("opcache.preload={r}/preload.php");
    assert_eq!(
        cgi(
            &root,
            &[
                "-d",
                "opcache.enable=1",
                "-d",
                &preload,
                "-T",
                "2",
                "www/r.php"
            ]
        ),
        "5 2\n5 2\n"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// `-T` runs every request on the process's one module startup, and each
/// starts afresh: statics, static properties, object ids, INI changes and
/// superglobals are the request's. Expected: php-src master's php-cgi.
#[test]
fn repeated_runs_start_afresh() {
    let dir = std::env::temp_dir().join(format!("cgi-repeat-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    std::fs::write(
        dir.join("st.php"),
        r#"<?php
class K { static $n = 0; }
function f() { static $c = 0; return ++$c; }
K::$n++;
$o = new stdClass;
echo f(), f(), " ", K::$n, " ", spl_object_id($o), " ", ini_get('precision'), " ", isset($_GET['x']) ? 'x' : '-', " ", count(get_included_files()), "\n";
ini_set('precision', '5'); $_GET['x'] = 1;
register_shutdown_function(function () { echo "sd\n"; });
"#,
    )
    .expect("write st.php");
    assert_eq!(
        cgi(&dir, &["-T", "3", "st.php"]),
        "12 1 1 14 - 1\nsd\n".repeat(3)
    );
    let _ = std::fs::remove_dir_all(&dir);
}
