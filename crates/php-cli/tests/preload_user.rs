// buzzs-rust-php-project - Copyright (c) 2026 git001 (Aleks)
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `opcache.preload` in a web SAPI that is root (`php -S`, `php-cgi`,
//! `php-fpm`, and our own `php-server`, which follows them): refused without `opcache.preload_user`, else run by a child
//! that became that user, whose declarations every request has. As
//! `preload_as_another_user`, a small library plays the root.
//!
//! Expected: C's php 8.5, by running these tests on it: `PHP_ORACLE`,
//! `PHP_CGI_ORACLE` and `PHP_FPM_ORACLE` name its binaries, `PHP_ORACLE_ARGS`
//! is `-d extension=posix` where that is a module.

use super::fastcgi::{fcgi, wait_for, Proc, TempDir};
use super::preload_as_another_user::AS_ROOT;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// A web SAPI: its binary, the variable that names C's, `PHP_SAPI`, and the
/// status of a module startup that fails.
#[derive(Clone, Copy)]
struct Sapi(&'static str, &'static str, &'static str, i32);

const SERVER: Sapi = Sapi("php", "PHP_ORACLE", "cli-server", 1);
const CGI: Sapi = Sapi("php-cgi", "PHP_CGI_ORACLE", "cgi-fcgi", 255);
const FPM: Sapi = Sapi("php-fpm", "PHP_FPM_ORACLE", "fpm-fcgi", 70);
const THREADS: Sapi = Sapi("php-server", "PHP_ORACLE", "fpm-fcgi", 1);

/// The SAPIs to test: C's alone when they are.
fn sapis() -> Vec<Sapi> {
    let mut sapis = vec![SERVER, CGI, FPM];
    if std::env::var_os("PHP_ORACLE").is_none() {
        sapis.push(THREADS);
    }
    sapis
}

/// Who starts the SAPI, and the `opcache.preload_user` they set.
#[derive(Clone, Copy)]
enum Who {
    Root(&'static str),
    Ordinary(&'static str),
}

/// What the library writes when a process becomes `somebody`.
const DROPPED: &str = "setgid 4712\ninitgroups somebody\nsetuid 4711\n";

/// The files of a test.
struct Site(TempDir);

impl Site {
    fn new(tag: &str) -> Site {
        let site = Site(TempDir::new(&format!("preload-user-{tag}")));
        site.write("as_root.c", AS_ROOT);
        let made = Command::new("cc")
            .args(["-shared", "-fPIC", "-o"])
            .args([site.path("as_root.so"), site.path("as_root.c")])
            .status();
        assert!(made.expect("run cc").success());
        site.write(
            "preload.php",
            r#"<?php
            function preloaded_sapi() { return PHP_SAPI; }
            class Preloaded { const SAPI = PHP_SAPI; function twice($n) { return 2 * $n; } }
            file_put_contents(__DIR__ . "/ran.txt", posix_geteuid() . "\n", FILE_APPEND);
            echo "preloading\n";"#,
        );
        site.write("fails.php", "<?php echo \"fails\\n\"; exit(3);");
        site.write(
            "page.php",
            r#"<?php echo preloaded_sapi(), " ", Preloaded::SAPI, " ", (new Preloaded)->twice(21), " ",
            implode(",", opcache_get_status()["preload_statistics"]["functions"]);"#,
        );
        site
    }

    fn path(&self, name: &str) -> String {
        self.0 .0.join(name).to_str().unwrap().to_string()
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.path(name), text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    /// `sapi` started as `who`, with `script` to preload, for requests on
    /// `port` (`php-cgi`: the one of the command line). It writes to the
    /// files `out` and `err`.
    fn command(&self, sapi: Sapi, who: Who, script: &str, port: u16) -> Command {
        let Sapi(name, oracle, ..) = sapi;
        let php = std::env::var_os(oracle).unwrap_or(env!("CARGO_BIN_EXE_php").into());
        let file = |name| std::fs::File::create(self.path(name)).unwrap();
        let mut c = Command::new(php);
        c.arg0(name)
            .env_remove("PHP_CLI_SERVER_WORKERS")
            .stdin(Stdio::null())
            .stdout(file("out"))
            .stderr(file("err"));
        if name != "php-server" {
            c.arg("-n");
        }
        c.args(["-d", "memory_limit=1G"]);
        c.args(["-d", "opcache.log_verbosity_level=2"]);
        let more = std::env::var("PHP_ORACLE_ARGS").unwrap_or_default();
        c.args(more.split_whitespace());
        c.arg("-d")
            .arg(format!("opcache.preload={}", self.path(script)));
        let (Who::Root(user) | Who::Ordinary(user)) = who;
        c.arg("-d").arg(format!("opcache.preload_user={user}"));
        if let Who::Root(_) = who {
            c.env("LD_PRELOAD", self.path("as_root.so"));
        }
        let _ = std::fs::remove_file(self.path("ran.txt"));
        match name {
            "php" => c.args(["-S", &format!("127.0.0.1:{port}"), "-t", &self.path("")]),
            "php-cgi" => c.args(["-q", &self.path("page.php")]),
            "php-server" => c.args([
                "--user=root:root",
                "-l",
                &format!("127.0.0.1:{port}"),
                "-t",
                &self.path(""),
                "--php-threads",
                "3",
            ]),
            _ => {
                let log = self.path("fpm.log");
                let conf = format!("[global]\nerror_log = {log}\ndaemonize = no\n[www]\nlisten = 127.0.0.1:{port}\npm = static\npm.max_children = 2\n");
                self.write("fpm.conf", &conf);
                c.args(["-R", "-F", "-y", &self.path("fpm.conf")])
            }
        };
        c
    }

    /// The answer of `page.php`, by a server started with `c` (all of its
    /// processes, each of which `php -S` announces).
    fn page(&self, sapi: Sapi, mut c: Command, port: u16) -> String {
        if sapi.0 == "php-cgi" {
            assert_eq!(status_of(c), Some(0), "{}", self.read("err"));
            return self.read("out").replacen("preloading\n", "", 1);
        }
        let workers = c.get_envs().find(|(k, _)| *k == "PHP_CLI_SERVER_WORKERS");
        let workers = workers.and_then(|(_, n)| n?.to_str()?.parse().ok());
        let announced = workers.map_or(0, |n: usize| n + 1);
        let mut child = c.spawn().unwrap();
        let up = wait_for(&mut child, sapi.0, || {
            TcpStream::connect(("127.0.0.1", port)).is_ok()
                && self.read("err").matches("Development Server").count() >= announced
        });
        let mut child = Proc(child);
        up.unwrap_or_else(|e| panic!("{e}{}", self.read("err")));
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let answer = if sapi.0 == "php-fpm" {
            let script = self.path("page.php");
            let params = [("SCRIPT_FILENAME", &*script), ("REQUEST_METHOD", "GET")];
            fcgi(&mut s, 1, false, &params, b"").body().to_string()
        } else {
            // HTTP/1.0: `php-server` sends no chunks then.
            s.write_all(b"GET /page.php HTTP/1.0\r\nHost: x\r\n\r\n")
                .unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).unwrap();
            answer
                .split_once("\r\n\r\n")
                .map_or(answer.clone(), |(_, body)| body.to_string())
        };
        // The server ends its workers, which it could not when killed.
        // SAFETY: the process is our child, not waited for yet.
        unsafe { libc::kill(child.0.id().cast_signed(), libc::SIGTERM) };
        let _ = child.0.wait();
        answer
    }

    /// Whether the preload script's `line` came out: on standard output, or
    /// in `php-server`'s log.
    fn said(&self, sapi: Sapi, line: &str) -> bool {
        let file = if sapi.0 == "php-server" { "err" } else { "out" };
        self.read(file).lines().any(|l| l == line)
    }

    /// `err` without the console log of `php -S`, what `php-server` logs and
    /// the time and process id in opcache's lines.
    fn errors(&self) -> String {
        let text = self.read("err");
        let lines = text.lines().filter(|l| {
            !l.starts_with('[')
                && !l.starts_with("php-server: ")
                && !matches!(*l, "preloading" | "fails")
        });
        let message = |l: &str| match l.split_once("): ") {
            Some((head, message)) if head.contains(" (") => message.to_string(),
            _ => l.to_string(),
        };
        lines.map(|l| message(l) + "\n").collect()
    }
}

/// A port nothing listens on, below those the system gives to connections: a
/// server cannot listen on one that a client of anybody's just had.
fn free_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        let n = std::process::id() * 32 + NEXT.fetch_add(1, Ordering::Relaxed);
        let port = u16::try_from(20_000 + n % 12_000).unwrap();
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            return port;
        }
    }
}

/// The page every request answers with.
fn answer(sapi: Sapi) -> String {
    format!("{0} {0} 42 preloaded_sapi", sapi.2)
}

/// The status `c` ends with; `None` when it goes on (a server that started).
fn status_of(mut c: Command) -> Option<i32> {
    let mut child = Proc(c.spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(status) = child.0.try_wait().unwrap() {
            return status.code();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

#[test]
fn root_does_not_preload_without_a_user() {
    let site = Site::new("missing");
    for sapi in sapis() {
        let c = site.command(sapi, Who::Root(""), "preload.php", free_port());
        assert_eq!(status_of(c), Some(254), "{}", sapi.0);
        let message = "Fatal Error \"opcache.preload\" requires \"opcache.preload_user\" when running under uid 0\n";
        assert_eq!(site.errors(), message, "{}", sapi.0);
        assert_eq!((site.read("out"), site.read("ran.txt")), Default::default());
    }
}

#[test]
fn root_does_not_preload_as_an_unknown_user() {
    let site = Site::new("unknown");
    for sapi in sapis() {
        let c = site.command(sapi, Who::Root("nobody at all"), "preload.php", free_port());
        assert_eq!(status_of(c), Some(254), "{}", sapi.0);
        let message = "Fatal Error Preloading failed to getpwnam(\"nobody at all\")\n";
        assert_eq!(site.errors(), message, "{}", sapi.0);
        assert_eq!((site.read("out"), site.read("ran.txt")), Default::default());
    }
}

#[test]
fn root_preloads_as_the_user() {
    let site = Site::new("somebody");
    for sapi in sapis() {
        let port = free_port();
        let c = site.command(sapi, Who::Root("somebody"), "preload.php", port);
        assert_eq!(site.page(sapi, c, port), answer(sapi));
        assert_eq!(site.read("ran.txt"), "4711\n", "{}", sapi.0);
        assert!(site.errors().starts_with(DROPPED), "{}", site.errors());
        assert!(site.said(sapi, "preloading"), "{}", sapi.0);
    }
}

/// The child's failure is the startup's, with the SAPI's own status.
#[test]
fn a_script_that_fails_as_the_user_stops_the_startup() {
    let site = Site::new("fails");
    for sapi in sapis() {
        let c = site.command(sapi, Who::Root("somebody"), "fails.php", free_port());
        assert_eq!(status_of(c), Some(sapi.3), "{}", sapi.0);
        assert_eq!(site.errors(), DROPPED, "{}", sapi.0);
        assert!(site.said(sapi, "fails"), "{}", sapi.0);
    }
}

/// Root named as the user is what it takes to preload as root.
#[test]
fn root_preloads_as_root_when_told_so() {
    let site = Site::new("root");
    for sapi in sapis() {
        let port = free_port();
        let c = site.command(sapi, Who::Root("root"), "preload.php", port);
        assert_eq!(site.page(sapi, c, port), answer(sapi));
        assert_eq!(site.read("ran.txt"), "0\n", "{}", sapi.0);
    }
}

#[test]
fn the_user_is_ignored_when_not_root() {
    let site = Site::new("ordinary");
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    for sapi in sapis() {
        let port = free_port();
        let c = site.command(sapi, Who::Ordinary("somebody"), "preload.php", port);
        assert_eq!(site.page(sapi, c, port), answer(sapi));
        assert_eq!(site.read("ran.txt"), format!("{uid}\n"), "{}", sapi.0);
        let message = "Warning \"opcache.preload_user\" is ignored because the current user is not \"root\"\n";
        assert_eq!(site.errors(), message, "{}", sapi.0);
    }
}

/// The workers of `php -S` are forked after the script ran, once.
#[test]
fn the_built_in_servers_workers_share_what_the_user_preloaded() {
    let site = Site::new("workers");
    let port = free_port();
    let mut c = site.command(SERVER, Who::Root("somebody"), "preload.php", port);
    c.env("PHP_CLI_SERVER_WORKERS", "3");
    assert_eq!(site.page(SERVER, c, port), answer(SERVER));
    assert_eq!(site.read("ran.txt"), "4711\n");
    assert_eq!(site.errors(), DROPPED);
}

#[test]
fn the_built_in_servers_workers_share_what_it_preloaded() {
    let site = Site::new("workers-ordinary");
    let port = free_port();
    let mut c = site.command(SERVER, Who::Ordinary(""), "preload.php", port);
    c.env("PHP_CLI_SERVER_WORKERS", "3");
    assert_eq!(site.page(SERVER, c, port), answer(SERVER));
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    assert_eq!(site.read("ran.txt"), format!("{uid}\n"));
}
