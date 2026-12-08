// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! End-to-end test: starts `target/debug/php -S` on a free port and talks
//! HTTP to it.  Ignored by default (needs `cargo build -p php-cli`):
//!
//! ```sh
//! cargo build -p php-cli
//! cargo test -p php-cli-server --test server -- --ignored
//! ```

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn php_binary() -> PathBuf {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../php-cli-server")).join("../..");
    std::env::var_os("TEST_PHP_EXECUTABLE")
        .map_or_else(|| root.join("target/debug/php"), PathBuf::from)
}

struct ServerProc {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl Drop for ServerProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn start(name: &str, files: &[(&str, &str)], router: Option<&str>) -> ServerProc {
    start_with(name, files, router, &[])
}

/// [`start`] with extra `php` arguments (`-d` settings) before `-S`.
fn start_with(
    name: &str,
    files: &[(&str, &str)],
    router: Option<&str>,
    extra: &[&str],
) -> ServerProc {
    let root =
        std::env::temp_dir().join(format!("php-cli-server-it-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    for (f, content) in files {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
    let mut cmd = Command::new(php_binary());
    cmd.arg("-n")
        .args(extra)
        .arg("-t")
        .arg(&root)
        .args(["-S", "127.0.0.1:0"])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(r) = router {
        cmd.arg(r);
    }
    let mut child = cmd.spawn().expect("spawn php -S");
    let stderr = child.stderr.take().unwrap();
    let mut lines = BufReader::new(stderr).lines();
    let banner = lines.next().unwrap().unwrap();
    let port: u16 = banner
        .rsplit(':')
        .next()
        .and_then(|s| s.strip_suffix(") started"))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("bad banner {banner}"));
    // Drain the log in the background.
    std::thread::spawn(move || for _ in lines {});
    ServerProc { child, port, root }
}

fn request(port: u16, raw: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut s = loop {
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(s) => break s,
            Err(e) if Instant::now() < deadline => {
                let _ = e;
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => panic!("connect: {e}"),
        }
    };
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    s.write_all(raw.as_bytes()).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

fn split(resp: &str) -> (&str, &str) {
    resp.split_once("\r\n\r\n").unwrap_or((resp, ""))
}

#[test]
#[ignore = "needs target/debug/php"]
fn scripts_static_files_and_errors() {
    let srv = start(
        "basic",
        &[
            (
                "index.php",
                "<?php header('X-Test: yes'); setcookie('c', 'v'); echo $_SERVER['REQUEST_METHOD'], ' ', $_GET['a'] ?? '-', ' ', $_POST['p'] ?? '-', ' ', $_COOKIE['k'] ?? '-', ' ', $_SERVER['PATH_INFO'] ?? '-';",
            ),
            ("status.php", "<?php http_response_code(418); echo 'tea';"),
            ("hello.txt", "hello\n"),
            ("style.css", "a{}"),
        ],
        None,
    );
    let r = request(
        srv.port,
        "GET /?a=1 HTTP/1.1\r\nHost: x\r\nCookie: k=v\r\n\r\n",
    );
    let (head, body) = split(&r);
    assert!(head.starts_with("HTTP/1.1 200 OK\r\nDate: "), "{head}");
    assert!(head.contains("\r\nConnection: close\r\nX-Powered-By: PHP/"));
    assert!(head
        .contains("\r\nX-Test: yes\r\nSet-Cookie: c=v\r\nContent-type: text/html; charset=UTF-8"));
    assert_eq!(body, "GET 1 - v -");

    let r = request(
        srv.port,
        "POST /index.php/extra/path HTTP/1.0\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 3\r\n\r\np=2",
    );
    let (head, body) = split(&r);
    assert!(head.starts_with("HTTP/1.0 200 OK"), "{head}");
    assert_eq!(body, "POST - 2 - /extra/path");

    let r = request(srv.port, "GET /status.php HTTP/1.1\r\n\r\n");
    assert!(
        r.starts_with("HTTP/1.1 418 I'm a teapot") || r.starts_with("HTTP/1.1 418 Unknown"),
        "{r}"
    );
    assert!(r.ends_with("tea"));

    let r = request(srv.port, "GET /hello.txt HTTP/1.1\r\n\r\n");
    let (head, body) = split(&r);
    assert!(
        head.contains("Content-Type: text/plain; charset=UTF-8\r\nContent-Length: 6"),
        "{head}"
    );
    assert_eq!(body, "hello\n");

    let r = request(srv.port, "HEAD /style.css HTTP/1.1\r\n\r\n");
    let (head, body) = split(&r);
    assert!(head.contains("Content-Type: text/css; charset=UTF-8\r\nContent-Length: 3"));
    assert_eq!(body, "");

    let r = request(srv.port, "DELETE /hello.txt HTTP/1.1\r\n\r\n");
    assert!(r.starts_with("HTTP/1.1 405 Method Not Allowed"));
    assert!(r.contains("Allow: GET, HEAD, POST\r\n"));

    let r = request(srv.port, "SMURF / HTTP/1.1\r\n\r\n");
    assert!(r.starts_with("HTTP/1.1 501 Not Implemented"));

    // Falls back to index.php with PATH_INFO.
    let r = request(srv.port, "GET /no/such HTTP/1.1\r\n\r\n");
    assert!(split(&r).1.ends_with("/no/such"), "{r}");

    // Malformed request: the connection is closed without a response.
    let r = request(srv.port, "garbage\r\n\r\n");
    assert_eq!(r, "");
}

#[test]
#[ignore = "needs target/debug/php"]
fn router_and_404() {
    let srv = start(
        "router",
        &[
            (
                "router.php",
                "<?php if (str_ends_with($_SERVER['REQUEST_URI'], '.txt')) return false; echo 'routed ', $_SERVER['SCRIPT_NAME'];",
            ),
            ("file.txt", "static"),
            ("page.php", "<?php echo 'page';"),
        ],
        Some("router.php"),
    );
    let r = request(srv.port, "GET /anything HTTP/1.1\r\n\r\n");
    assert_eq!(split(&r).1, "routed /anything");
    let r = request(srv.port, "GET /file.txt HTTP/1.1\r\n\r\n");
    assert!(r.starts_with("HTTP/1.1 200 OK"));
    assert_eq!(split(&r).1, "static");
    let r = request(srv.port, "GET /missing.txt HTTP/1.1\r\n\r\n");
    assert!(r.starts_with("HTTP/1.1 404 Not Found"), "{r}");
    assert!(r.contains("<code class=\"url\">/missing.txt</code>"));
    let r = request(srv.port, "GET /page.php HTTP/1.1\r\n\r\n");
    assert_eq!(split(&r).1, "routed /page.php");
}

#[test]
#[ignore = "needs target/debug/php"]
fn idle_connection_does_not_block_others() {
    let srv = start("idle", &[("index.php", "<?php echo 'ok';")], None);
    let idle = TcpStream::connect(("127.0.0.1", srv.port)).unwrap();
    let r = request(srv.port, "GET / HTTP/1.1\r\n\r\n");
    assert_eq!(split(&r).1, "ok");
    drop(idle);
    // Chunked request body.
    let r = request(
        srv.port,
        "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n",
    );
    assert_eq!(split(&r).1, "ok");
}

/// The start-up path of `ext/curl/tests/server.inc`: a relative router
/// (`.inc`), stderr closed by the parent right after the banner, then an
/// immediate connect probe and a request.
#[test]
#[ignore = "needs target/debug/php"]
fn curl_server_inc_startup() {
    let root = std::env::temp_dir().join(format!("php-cli-server-it-curl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("responder")).unwrap();
    std::fs::write(
        root.join("responder/get.inc"),
        "<?php header('Content-Type: text/plain'); echo 'Hello World!', $_GET['x'] ?? '';",
    )
    .unwrap();
    let mut child = Command::new(php_binary())
        .arg("-t")
        .arg(&root)
        .args(["-n", "-S", "localhost:0", "responder/get.inc"])
        .current_dir(&root)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let stderr = child.stderr.take().unwrap();
    let mut lines = BufReader::new(stderr).lines();
    let banner = lines.next().unwrap().unwrap();
    drop(lines); // closes the pipe: later log lines must not kill the server
    let port: u16 = banner
        .rsplit(':')
        .next()
        .and_then(|s| s.strip_suffix(") started"))
        .and_then(|s| s.parse().ok())
        .unwrap();
    // Connect probe, closed without a request.
    drop(TcpStream::connect(("localhost", port)).unwrap());
    let r = request(port, "GET /?x=1 HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert!(r.starts_with("HTTP/1.1 200 OK"), "{r:?}");
    assert!(
        r.contains("Content-type: text/plain;charset=UTF-8\r\n"),
        "{r}"
    );
    assert!(r.ends_with("\r\n\r\nHello World!1"), "{r}");
    // Repeated requests stay fast once the server is up.
    let t = Instant::now();
    for _ in 0..5 {
        let r = request(port, "GET / HTTP/1.1\r\n\r\n");
        assert!(r.ends_with("Hello World!"), "{r}");
    }
    eprintln!(
        "startup+first request {:?}, 5 requests {:?}",
        started.elapsed(),
        t.elapsed()
    );
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&root);
}

/// The banner reaches a piped stderr within 3 s (idle box), and the
/// console log keeps working afterwards: module startup must not close
/// descriptors 0-2 (the CLI's STDIN/STDOUT/STDERR resources own them).
#[test]
#[ignore = "needs target/debug/php"]
fn banner_on_pipes_and_log_survives_startup() {
    let root =
        std::env::temp_dir().join(format!("php-cli-server-it-banner-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("index.php"), "<?php echo 'up';").unwrap();
    let mut child = Command::new(php_binary())
        .arg("-n")
        .arg("-t")
        .arg(&root)
        .args(["-S", "127.0.0.1:0"])
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let limit = std::env::var("PHP_CLI_SERVER_BANNER_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let banner = rx
        .recv_timeout(Duration::from_secs(limit))
        .expect("no startup banner on stderr");
    assert!(
        banner.contains("Development Server (http://127.0.0.1:"),
        "{banner}"
    );
    let port: u16 = banner
        .rsplit(':')
        .next()
        .and_then(|s| s.strip_suffix(") started"))
        .and_then(|s| s.parse().ok())
        .unwrap();
    let r = request(port, "GET / HTTP/1.1\r\n\r\n");
    assert!(r.ends_with("up"), "{r}");
    let accepted = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("no log line");
    assert!(accepted.ends_with(" Accepted"), "{accepted}");
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_dir_all(&root);
}

/// `php_cli_server_dispatch_script()` names the script by file, so
/// compiling it opens it as resource #1 (mode "rb", the script's path as
/// URI), open while it runs, and leaves its path in the realpath cache:
/// php8.5 -S prints this body for every request.
#[test]
#[ignore = "needs target/debug/php"]
fn script_handle_and_realpath_cache() {
    let srv = start(
        "handle",
        &[(
            "b.php",
            "<?php foreach (get_resources() as $k => $r) { echo $k, ' ', get_resource_type($r), ' ', stream_get_meta_data($r)['mode'], ' ', stream_get_meta_data($r)['uri'] === __FILE__ ? 'self' : 'other', \"\\n\"; } echo (int) fopen('php://memory', 'r'), \"\\n\"; var_dump(isset(realpath_cache_get()[__FILE__]), isset(realpath_cache_get()[__DIR__]));",
        )],
        None,
    );
    for _ in 0..2 {
        let r = request(srv.port, "GET /b.php HTTP/1.1\r\nHost: x\r\n\r\n");
        let (_, body) = split(&r);
        assert_eq!(body, "1 stream rb self\n3\nbool(true)\nbool(true)\n");
    }
}

/// Requests served from the opcache's scripts, one after another on the
/// server's VM: the classes and functions they declare (a class extending
/// one of another file, one whose parent comes later in its file, an
/// interface with a constant, `__toString()`'s Stringable, a conditional
/// function) start every request fresh, static properties and static
/// variables included, and a changed parent is seen by the next request's
/// subclass. Expected bodies from php8.5's own server.
#[test]
#[ignore = "needs target/debug/php"]
fn cached_scripts_declare_fresh_classes_in_every_request() {
    let base = "<?php\nclass Base { public static $n = 0; public static $arr = [1]; const K = 'k1'; public static function bump() { return ++static::$n; } public function who() { return 'base1'; } }\ninterface Shape { const SIDES = 0; public function area(): float; }\n";
    let srv = start_with(
        "linkcache",
        &[
            ("base.php", base),
            (
                "child.php",
                "<?php\nrequire_once __DIR__ . '/base.php';\nclass Child extends Base implements Shape { public static $m = 10; const K2 = self::K . '+'; public function area(): float { return 1.5; } public function __toString(): string { return 'child'; } }\nclass Later extends Early { public static $z = 5; }\nclass Early { public function hi() { return 'early'; } }\nif (!function_exists('cond_fn')) { function cond_fn() { static $c = 0; return ++$c; } }\n",
            ),
            (
                "index.php",
                "<?php\necho class_exists('Child', false) ? 'stale ' : 'fresh ';\nrequire_once __DIR__ . '/child.php';\nBase::$arr[] = 2;\necho Base::bump(), Base::bump(), ' ', Child::$m++, Child::$m, ' ', Child::K2, ' ', (new Child)->who(), ' ', (string) new Child, ' ';\necho Later::$z++, Later::$z, ' ', (new Later)->hi(), ' ', cond_fn(), cond_fn(), ' ', count(Base::$arr), ' ';\necho Child::SIDES, ' ', (new Child) instanceof Stringable ? 'S' : '-', \"\\n\";\n",
            ),
        ],
        None,
        &[
            "-d",
            "opcache.enable=1",
            "-d",
            "opcache.revalidate_freq=0",
            "-d",
            "opcache.file_update_protection=0",
        ],
    );
    let get = || {
        let r = request(srv.port, "GET /index.php HTTP/1.1\r\nHost: x\r\n\r\n");
        split(&r).1.to_string()
    };
    for _ in 0..3 {
        assert_eq!(get(), "fresh 12 1011 k1+ base1 child 56 early 12 2 0 S\n");
    }
    // The parent changes (another modification time): its subclass in the
    // unchanged file is linked to the new one.
    let path = srv.root.join("base.php");
    std::fs::write(&path, base.replace("base1", "base2")).unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|f| f.set_modified(later))
        .unwrap();
    for _ in 0..2 {
        assert_eq!(get(), "fresh 12 1011 k1+ base2 child 56 early 12 2 0 S\n");
    }
}

/// What a request changes is gone in the next one, with the opcache on
/// and repeated: a session directive changed with `ini_set()` and
/// `session_name()`, a core directive, a declared function with a static
/// variable; and every request header is in `$_SERVER`, in order. The
/// request-end shortcuts (the session's INI sync, the reset's pass over
/// the function table, the heap collection) must not keep any of it.
/// Expected output from php8.5's own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn request_changes_do_not_reach_the_next_request() {
    let srv = start_with(
        "nextreq",
        &[
            (
                "a.php",
                "<?php\nob_start();\nini_set('session.gc_maxlifetime', '77');\nsession_name('first');\nini_set('precision', '5');\nfunction only_in_a() { static $n = 0; return ++$n; }\necho only_in_a(), only_in_a(), ' ', ini_get('session.gc_maxlifetime'), ' ', session_name(), ' ', 1/3, \"\\n\";\n",
            ),
            (
                "b.php",
                "<?php\necho function_exists('only_in_a') ? 'stale' : 'none', ' ', ini_get('session.gc_maxlifetime'), ' ', session_name(), ' ', ini_get('session.name'), ' ', 1/3, \"\\n\";\n$h = array_filter(array_keys($_SERVER), fn($k) => str_starts_with($k, 'HTTP_'));\necho implode(',', $h), ' ', $_SERVER['HTTP_X_ONE'], $_SERVER['HTTP_X_TWO'], \"\\n\";\n",
            ),
        ],
        None,
        &["-d", "opcache.enable=1"],
    );
    for _ in 0..2 {
        let a = request(
            srv.port,
            "GET /a.php HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(split(&a).1, "12 77 first 0.33333\n");
        let b = request(
            srv.port,
            "GET /b.php HTTP/1.1\r\nHost: x\r\nX-One: 1\r\nX-Two: 2\r\nConnection: close\r\n\r\n",
        );
        assert_eq!(
            split(&b).1,
            "none 1440 PHPSESSID PHPSESSID 0.33333333333333\nHTTP_HOST,HTTP_X_ONE,HTTP_X_TWO,HTTP_CONNECTION 12\n"
        );
    }
}

/// The response headers of a header with the given name (case-insensitive).
fn header_values<'a>(head: &'a str, name: &str) -> Vec<&'a str> {
    head.split("\r\n")
        .filter_map(|l| l.split_once(": "))
        .filter(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v)
        .collect()
}

/// `sapi_send_headers()` builds the default `Content-Type` from
/// `default_charset` and `default_mimetype` as the script left them, and
/// runs the `header_register_callback()` callable when output first
/// reaches the SAPI (its own output comes first); a later request starts
/// from the startup values again. Expected values from php8.5's own
/// built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn header_callback_and_runtime_default_charset() {
    let srv = start(
        "hdrcb",
        &[(
            "cb.php",
            "<?php\nheader_register_callback(function () { header('X-Callback: ' . ini_get('default_charset')); echo '[cb]'; });\nini_set('default_charset', $_GET['cs'] ?? 'UTF-8');\nif (isset($_GET['ct'])) header('Content-Type: ' . $_GET['ct']);\nif (isset($_GET['mime'])) ini_set('default_mimetype', $_GET['mime']);\necho \"body\\n\";\n",
        )],
        None,
    );
    let get = |q: &str| {
        request(
            srv.port,
            &format!("GET /cb.php{q} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
        )
    };
    let r = get("");
    let (head, body) = split(&r);
    assert_eq!(
        header_values(head, "Content-type"),
        ["text/html; charset=UTF-8"]
    );
    assert_eq!(header_values(head, "X-Callback"), ["UTF-8"]);
    assert_eq!(body, "[cb]body\n");
    let r = get("?cs=ISO-8859-1");
    let (head, _) = split(&r);
    assert_eq!(
        header_values(head, "Content-type"),
        ["text/html; charset=ISO-8859-1"]
    );
    assert_eq!(header_values(head, "X-Callback"), ["ISO-8859-1"]);
    let r = get("?cs=&ct=text/plain");
    assert_eq!(header_values(split(&r).0, "Content-Type"), ["text/plain"]);
    let r = get("?mime=text/plain");
    assert_eq!(
        header_values(split(&r).0, "Content-type"),
        ["text/plain; charset=UTF-8"]
    );
    let r = get("?ct=application/xml&cs=KOI8-R");
    assert_eq!(
        header_values(split(&r).0, "Content-Type"),
        ["application/xml"]
    );
    let r = get("");
    assert_eq!(
        header_values(split(&r).0, "Content-type"),
        ["text/html; charset=UTF-8"]
    );
}

/// A HEAD request to a script gets its headers, with the header callback's
/// header, and no body: `php_header()` returns `!headers_only` and the
/// output layer disables output (`main/output.c`). Expected from php8.5's
/// own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn head_request_to_a_script_has_no_body() {
    let srv = start(
        "headreq",
        &[(
            "h.php",
            "<?php\nheader_register_callback(function () { header('X-Cb: 1'); });\nheader('X-A: 1');\necho \"body\\n\";\nheader('X-B: 1');\n",
        )],
        None,
    );
    for _ in 0..2 {
        let r = request(
            srv.port,
            "HEAD /h.php HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        );
        let (head, body) = split(&r);
        assert_eq!(header_values(head, "X-A"), ["1"]);
        assert_eq!(header_values(head, "X-Cb"), ["1"]);
        assert!(header_values(head, "X-B").is_empty());
        assert_eq!(body, "");
        let r = request(
            srv.port,
            "GET /h.php HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        );
        assert!(split(&r).1.starts_with("body\n"));
    }
}

/// `http_response_code()` after output names where output started, and
/// truncates its argument to 32 bits as C's `(int)` cast does. Expected
/// from php8.5's own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn http_response_code_after_output_and_truncation() {
    let srv = start(
        "rcode",
        &[
            (
                "late.php",
                "<?php\necho \"x\\n\";\nvar_dump(http_response_code(500));\n",
            ),
            (
                "wide.php",
                "<?php\nvar_dump(http_response_code(4294967496), http_response_code(-4294967000), http_response_code());\n",
            ),
        ],
        None,
    );
    let r = request(
        srv.port,
        "GET /late.php HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    );
    let path = srv.root.join("late.php");
    let path = path.display();
    assert_eq!(
        split(&r).1,
        format!(
            "x\n<br />\n<b>Warning</b>:  http_response_code(): Cannot set response code - headers already sent (output started at {path}:2) in <b>{path}</b> on line <b>3</b><br />\nbool(false)\n"
        )
    );
    let r = request(
        srv.port,
        "GET /wide.php HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    );
    assert!(r.starts_with("HTTP/1.1 296 "), "{r}");
    assert_eq!(split(&r).1, "int(200)\nint(200)\nint(296)\n");
}

/// Under `auto_globals_jit` (the default) `$_SERVER`, `$_ENV` and
/// `$_REQUEST` exist only once compiled code names them, after the other
/// auto-globals; without it they are created in registration order. Every
/// request starts armed again. Expected from php8.5's own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn jit_auto_globals_appear_when_named() {
    let files = [
        (
            "a.php",
            "<?php echo json_encode(array_keys(get_defined_vars())), \"\\n\";",
        ),
        (
            "b.php",
            "<?php echo json_encode(array_keys(get_defined_vars())), \" \", $_SERVER[\"REQUEST_URI\"], \"\\n\"; include \"c.inc\";",
        ),
        (
            "c.inc",
            "<?php echo json_encode(array_keys($GLOBALS)), \" \", count($_ENV) >= 0 ? \"env\" : \"\", \"\\n\";",
        ),
    ];
    let get = |port: u16, f: &str| {
        let r = request(
            port,
            &format!("GET /{f}.php HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"),
        );
        split(&r).1.to_string()
    };
    let srv = start("jitag", &files, None);
    assert_eq!(
        get(srv.port, "a"),
        "[\"_GET\",\"_POST\",\"_COOKIE\",\"_FILES\"]\n"
    );
    assert_eq!(
        get(srv.port, "b"),
        "[\"_GET\",\"_POST\",\"_COOKIE\",\"_FILES\",\"_SERVER\"] /b.php\n[\"_GET\",\"_POST\",\"_COOKIE\",\"_FILES\",\"_SERVER\",\"_ENV\"] env\n"
    );
    assert_eq!(
        get(srv.port, "a"),
        "[\"_GET\",\"_POST\",\"_COOKIE\",\"_FILES\"]\n"
    );
    drop(srv);
    let srv = start_with("jitoff", &files, None, &["-d", "auto_globals_jit=0"]);
    let all = "[\"_GET\",\"_POST\",\"_COOKIE\",\"_SERVER\",\"_ENV\",\"_REQUEST\",\"_FILES\"]";
    assert_eq!(get(srv.port, "a"), format!("{all}\n"));
    assert_eq!(get(srv.port, "b"), format!("{all} /b.php\n{all} env\n"));
}

/// An exception thrown by the `header_register_callback()` callable when
/// output sends the headers is the script's: uncaught, it is a fatal
/// error after that output, and the script ends. Expected from php8.5's
/// own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn header_callback_exception_reaches_the_script() {
    let srv = start(
        "cbthrow",
        &[(
            "t.php",
            "<?php\nheader_register_callback(function () { throw new Exception(\"cb\"); });\necho \"body\\n\";\necho \"end\\n\";\n",
        )],
        None,
    );
    let r = request(
        srv.port,
        "GET /t.php HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
    );
    assert!(r.starts_with("HTTP/1.1 200 OK\r\n"), "{r}");
    let path = srv.root.join("t.php");
    let body = split(&r).1;
    assert!(
        body.starts_with(&format!(
            "body\n<br />\n<b>Fatal error</b>:  Uncaught Exception: cb in {}:2\nStack trace:\n",
            path.display()
        )),
        "{body}"
    );
    assert!(!body.contains("end"), "{body}");
}

/// A JIT `$_REQUEST` is merged when a script first names it, from the
/// `$_GET`, `$_POST` and `$_COOKIE` that `filter.default` filtered
/// (`php_auto_globals_create_request()`), each source once however often
/// `request_order` names it. Expected from php8.5's own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn jit_request_merges_the_filtered_inputs_once() {
    let files = [(
        "r.php",
        "<?php echo $_GET['a'], ' ', $_REQUEST['a'], ' ', $_REQUEST['p'] ?? '-', ' ', json_encode(array_keys($_REQUEST)), \"\\n\";\n",
    )];
    let body = "p=%22x%22&q=1";
    let post = |port: u16| {
        let r = request(
            port,
            &format!(
                "POST /r.php?a=%3Cb%3E&p=g HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        split(&r).1.to_string()
    };
    let filtered = [
        "-d",
        "filter.default=special_chars",
        "-d",
        "error_reporting=24575",
    ];
    let srv = start_with("reqflt", &files, None, &filtered);
    assert_eq!(
        post(srv.port),
        "&#60;b&#62; &#60;b&#62; &#34;x&#34; [\"a\",\"p\",\"q\"]\n"
    );
    drop(srv);
    let mut pgp = filtered.to_vec();
    pgp.extend(["-d", "request_order=PGP"]);
    let srv = start_with("reqpgp", &files, None, &pgp);
    assert_eq!(
        post(srv.port),
        "&#60;b&#62; &#60;b&#62; g [\"p\",\"q\",\"a\"]\n"
    );
}

/// `filter.default` filters a JIT `$_SERVER` too, and `INPUT_SERVER`
/// keeps the raw value. Expected from php8.5's own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn filter_default_reaches_a_jit_server() {
    let files = [(
        "s.php",
        "<?php echo $_SERVER[\"HTTP_X_FOO\"], \"|\", json_encode(array_keys($GLOBALS)), \"|\", filter_input(INPUT_SERVER, \"HTTP_X_FOO\"), \"\\n\";\n",
    )];
    let args = [
        "-d",
        "filter.default=special_chars",
        "-d",
        "error_reporting=24575",
    ];
    let srv = start_with("srvflt", &files, None, &args);
    let r = request(
        srv.port,
        "GET /s.php HTTP/1.1\r\nHost: x\r\nX-Foo: <b>\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(
        split(&r).1,
        "&#60;b&#62;|[\"_GET\",\"_POST\",\"_COOKIE\",\"_FILES\",\"_SERVER\"]|<b>\n"
    );
}

/// `sapi_send_headers()` adds the default Content-Type before it runs the
/// `header_register_callback()` callable: the callable's headers follow
/// it, and a Content-Type of its own replaces it (as PHP 8.5's `php -S`).
#[test]
#[ignore = "needs target/debug/php"]
fn header_callback_runs_after_the_default_content_type() {
    let srv = start(
        "header-callback-order",
        &[
            (
                "cb.php",
                "<?php header_register_callback(function () { header('X-From-Callback: 1'); }); echo \"body\\n\";",
            ),
            (
                "cb2.php",
                "<?php header_register_callback(function () { header('Content-Type: text/plain'); }); echo \"body\\n\";",
            ),
        ],
        None,
    );
    let resp = request(srv.port, "GET /cb.php HTTP/1.0\r\n\r\n");
    let (head, body) = split(&resp);
    let ct = head
        .find("Content-type: text/html; charset=UTF-8")
        .expect(head);
    let cb = head.find("X-From-Callback: 1").expect(head);
    assert!(ct < cb, "{head}");
    assert_eq!(body, "body\n");
    let resp = request(srv.port, "GET /cb2.php HTTP/1.0\r\n\r\n");
    let (head, _) = split(&resp);
    // `header()` writes it `Content-type: text/plain;charset=UTF-8`.
    assert!(head.contains("Content-type: text/plain;"), "{head}");
    assert!(!head.contains("text/html"), "{head}");
}

/// `headers_sent($file, $line)` gives where output started once it sent
/// the headers (`php_get_output_start_filename()`), as PHP 8.5's `php -S`.
#[test]
#[ignore = "needs target/debug/php"]
fn headers_sent_reports_where_output_started() {
    let srv = start(
        "headers-sent-location",
        &[(
            "sent.php",
            "<?php\necho \"a\\n\";\n@header('X-Late: 1');\nvar_dump(headers_sent($f, $l), basename($f), $l);\n",
        )],
        None,
    );
    let resp = request(srv.port, "GET /sent.php HTTP/1.0\r\n\r\n");
    let (_, body) = split(&resp);
    assert_eq!(body, "a\nbool(true)\nstring(8) \"sent.php\"\nint(2)\n");
}

/// A client that goes away mid-response: the next write fails, the
/// connection is marked aborted and, unless `ignore_user_abort()` is on,
/// the script is bailed out (`php_handle_aborted_connection()`); shutdown
/// functions run either way and see `connection_aborted()`. As php8.5's
/// and php-src master's own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn aborted_connection_bails_out_unless_ignored() {
    let script = "<?php\nignore_user_abort(isset($_GET['ig']));\n$log = __DIR__ . '/log-' . $_GET['t'];\nregister_shutdown_function(function () use ($log) { file_put_contents($log, 'shutdown aborted=' . connection_aborted() . ' status=' . connection_status() . \"\\n\", FILE_APPEND); });\nfor ($i = 0; $i < 200; $i++) {\n    echo str_repeat('x', 8192), \"\\n\";\n    flush();\n    usleep(20000);\n}\nfile_put_contents($log, \"end\\n\", FILE_APPEND);\n";
    let srv = start("user-abort", &[("a.php", script)], None);
    for (t, query) in [("plain", "t=plain"), ("ignored", "t=ignored&ig=1")] {
        let mut s = TcpStream::connect(("127.0.0.1", srv.port)).expect("connect");
        write!(
            s,
            "GET /a.php?{query} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n"
        )
        .expect("send");
        let mut first = [0u8; 4096];
        let _ = s.read(&mut first).expect("first bytes");
        drop(s);
        let log = srv.root.join(format!("log-{t}"));
        let deadline = Instant::now() + Duration::from_secs(20);
        let text = loop {
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            if text.contains("shutdown") || Instant::now() > deadline {
                break text;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let expected = if t == "plain" {
            "shutdown aborted=1 status=1\n"
        } else {
            "end\nshutdown aborted=1 status=1\n"
        };
        assert_eq!(text, expected, "{t}");
    }
}

/// `filter.default` under `php -S`: the request's variables (headers,
/// `QUERY_STRING`) go through the input filter and into `INPUT_SERVER`,
/// the server's own (`DOCUMENT_ROOT`) do not (`sapi_cli_server_register_variable`
/// against `_known_var_char`). Expected from php8.5's own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn filter_default_scope_under_the_server() {
    let files = [(
        "h.php",
        "<?php echo $_SERVER[\"HTTP_X_FOO\"], \"|\", var_export(filter_input(INPUT_SERVER, \"HTTP_X_FOO\"), true), \"|\", var_export(filter_input(INPUT_SERVER, \"DOCUMENT_ROOT\") !== null, true), \"|\", var_export(filter_input(INPUT_SERVER, \"QUERY_STRING\"), true), \"\\n\";\n",
    )];
    let args = [
        "-d",
        "filter.default=special_chars",
        "-d",
        "error_reporting=24575",
    ];
    let srv = start_with("srvscope", &files, None, &args);
    let r = request(
        srv.port,
        "GET /h.php?a=%3Cq%3E HTTP/1.1\r\nHost: x\r\nX-Foo: <b>\r\nConnection: close\r\n\r\n",
    );
    assert_eq!(split(&r).1, "&#60;b&#62;|'<b>'|false|'a=%3Cq%3E'\n");
}

/// `opcache.preload` under `php -S`: opcache runs for the `cli-server`
/// SAPI whatever `opcache.enable_cli` says, the preload script runs once
/// at startup and what it declared is every request's, also after the
/// VM's reset between requests. As php-src master's own built-in server.
#[test]
#[ignore = "needs target/debug/php"]
fn preloaded_declarations_reach_every_request() {
    let dir = std::env::temp_dir().join(format!("php-cli-server-preload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("preload dir");
    let preload = dir.join("preload.php");
    std::fs::write(
        &preload,
        "<?php\nfunction preloaded_sum($a, $b) { return $a + $b; }\nclass PreA { const X = 5; }\n",
    )
    .expect("write the preload script");
    let setting = format!("opcache.preload={}", preload.display());
    let args = ["-d", "opcache.enable=1", "-d", setting.as_str()];
    let files = [(
        "p.php",
        "<?php echo preloaded_sum(2, 3), ' ', PreA::X, ' ', function_exists('late') ? 'late' : '-', \"\\n\"; function late() {}\n",
    )];
    let srv = start_with("preload", &files, None, &args);
    for _ in 0..3 {
        let r = request(
            srv.port,
            "GET /p.php HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n",
        );
        // `late` is the request's own (hoisted), declared again each time.
        assert_eq!(split(&r).1, "5 5 late\n");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
