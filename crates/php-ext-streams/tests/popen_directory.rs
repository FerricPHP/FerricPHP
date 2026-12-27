// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A command runs in the directory the script is in after a `chdir()`, also
//! that of `popen()` and the mail program. Expected output from php8.5 -n.

#[test]
fn commands_run_where_the_script_is() {
    let dir = std::env::temp_dir().join(format!("php_popen_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).expect("mkdir");
    let script = r#"chdir('sub');
$p = popen('basename "$PWD"', 'r'); echo stream_get_contents($p); pclose($p);
$p = popen('cat > written', 'w'); fwrite($p, "text\n"); pclose($p);
echo file_get_contents('written'), exec('basename "$PWD"'), "\n";
var_dump(mail('a@example.org', 's', 'm'), file_exists('mail'));
chdir('..');
$p = popen('ls sub', 'r'); echo stream_get_contents($p); pclose($p);"#;
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .args(["-d", "sendmail_path=cat > mail", "-r", script])
        .current_dir(&dir)
        .output()
        .expect("spawn php");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "sub\ntext\nsub\nbool(true)\nbool(true)\nmail\nwritten\n"
    );
}
