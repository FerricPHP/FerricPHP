// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! A stream operation PHP code runs from inside `stream_socket_enable_crypto()`'s
//! TLS hook is an error operation of its own: a `cafile` object whose
//! `__toString()` calls `fopen()` on a missing file gets fopen's warning at
//! once, under `fopen()` and the line of the call, before the code after it
//! runs (`php_stream_error_operation_begin/end()`, main/streams/stream_errors.c),
//! and the hook's own warning comes after it. Expected output from php8.5 -n,
//! except that master's `php_stream_report_errors()` names the function
//! without the path (`fopen(): `, where 8.5 has `fopen(<path>): `).

fn php(code: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args([
            "-n",
            "-d",
            "memory_limit=1G",
            "-d",
            "default_socket_timeout=2",
            "-r",
            code,
        ])
        .output()
        .expect("spawn php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_cafile_to_string_reports_its_own_fopen_warning() {
    let out = php(r#"$l = stream_socket_server('tcp://127.0.0.1:0');
[, $port] = explode(':', stream_socket_get_name($l, false));
$ca = new class implements Stringable { public function __toString(): string { fopen(__FILE__ . '.missing', 'r'); echo "after fopen\n"; return __FILE__; } };
set_error_handler(function ($t, $m, $f, $line) { echo "warn line $line: ", $m, "\n"; return true; });
$ctx = stream_context_create(['ssl' => ['cafile' => $ca]]);
$plain = stream_socket_client("tcp://127.0.0.1:$port", $no, $str, 1, STREAM_CLIENT_CONNECT, $ctx);
var_dump(stream_socket_enable_crypto($plain, true, STREAM_CRYPTO_METHOD_TLS_CLIENT));"#);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines.first().copied(),
        Some("warn line 3: fopen(): Failed to open stream: No such file or directory"),
        "{out}"
    );
    assert_eq!(lines.get(1).copied(), Some("after fopen"), "{out}");
    // php_error(), without a function prefix (xp_ssl.c).
    assert_eq!(
        lines.get(2).copied(),
        Some("warn line 7: failed loading cafile stream: `Command line code'"),
        "{out}"
    );
    assert_eq!(lines.get(3).copied(), Some("bool(false)"), "{out}");
    assert_eq!(lines.len(), 4, "{out}");
}
