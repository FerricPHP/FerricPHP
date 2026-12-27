// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! php-cgi's startup errors (an invalid INI value given with `-d`): shown
//! as HTML (the CGI SAPI's `html_errors=1`) and after the response, as C's
//! `php_printf()` before the output layer is active leaves them in the
//! stdio buffer until exit. Expected output: php-src master's php-cgi
//! (cb90f9a2377), without the `X-Powered-By` line.

use std::os::unix::process::CommandExt;
use std::process::Command;

fn cgi(options: &[&str]) -> String {
    let dir = std::env::temp_dir().join(format!(
        "cgi_startup_{}_{}",
        std::process::id(),
        options.len()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let script = dir.join("cg.php");
    std::fs::write(&script, "<?php echo \"out\\n\";").expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .arg0("php-cgi")
        .arg("-n")
        .args(options)
        .arg(&script)
        .output()
        .expect("run php-cgi");
    let _ = std::fs::remove_dir_all(&dir);
    // The header lines end in CRLF; compared with LF (rustfmt keeps no CR
    // in the expected text).
    String::from_utf8_lossy(&out.stdout)
        .replace("\r\n", "\n")
        .split('\n')
        .filter(|l| !l.starts_with("X-Powered-By:"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn html_after_the_response() {
    assert_eq!(
        cgi(&["-d", "pcre.backtrack_limit=xyz"]),
        r#"Content-type: text/html; charset=UTF-8

out
<br />
<b>Warning</b>:  Invalid "pcre.backtrack_limit" setting. Invalid quantity "xyz": no valid leading digits, interpreting as "0" for backwards compatibility in <b>Unknown</b> on line <b>0</b><br />
"#
    );
}

#[test]
fn text_after_the_response() {
    assert_eq!(
        cgi(&["-d", "pcre.backtrack_limit=xyz", "-d", "html_errors=0"]),
        r#"Content-type: text/html; charset=UTF-8

out

Warning: Invalid "pcre.backtrack_limit" setting. Invalid quantity "xyz": no valid leading digits, interpreting as "0" for backwards compatibility in Unknown on line 0
"#
    );
}

/// Without `opcache.preload` nothing is written before the response
/// (php-src's `ext/session/tests/bug71974.phpt`).
#[test]
fn nothing_before_the_response() {
    assert_eq!(
        cgi(&[
            "-d",
            "display_startup_errors=0",
            "-d",
            "session.use_only_cookies=0",
            "-d",
            "session.use_trans_sid=1",
        ]),
        "Content-type: text/html; charset=UTF-8\n\nout\n"
    );
}
