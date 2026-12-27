// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Which streams keep `FG(default_context)`. `php_stream_xport_create()`
//! sets the context it was given on every socket, the default one included
//! (main/streams/transports.c), and an accepted socket takes its server's
//! (`php_tcp_sockop_accept()`, main/streams/xp_socket.c): every socket made
//! without a context, `tcp://` and `ssl://` alike, shares the default
//! context, and an option set through one of them is everyone's. A
//! wrapper's open never keeps the default context
//! (`php_stream_open_wrapper_ex()`, main/streams/streams.c): a file stream
//! gets a context of its own when one is asked for. An explicit context is
//! shared by its server and the sockets it accepts, not by the default
//! one; `fsockopen()` gives no context, and `PHP_FILE_NO_DEFAULT_CONTEXT`
//! leaves a server without one. Expected output from php8.5 -n.

fn php(code: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .output()
        .expect("spawn php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn sockets_share_the_default_context_and_files_do_not() {
    let out = php(
        r#"// tcp: every socket made without a context shares the default one.
$srv = stream_socket_server('tcp://127.0.0.1:0');
$addr = stream_socket_get_name($srv, false);
$c1 = stream_socket_client("tcp://$addr"); $a1 = stream_socket_accept($srv);
stream_context_set_option($a1, 'ssl', 'foo', 1);
$c2 = stream_socket_client("tcp://$addr"); $a2 = stream_socket_accept($srv);
echo json_encode([stream_context_get_options($a2), stream_context_get_options(stream_context_get_default()), stream_context_get_options($srv), stream_context_get_options($c2)]), "\n";
// ssl:// server: the same.
stream_context_set_option(stream_context_get_default(), 'ssl', 'foo', 2);
$ssrv = stream_socket_server('ssl://127.0.0.1:0');
echo json_encode(stream_context_get_options($ssrv)), "\n";
stream_context_set_option($ssrv, 'ssl', 'bar', 3);
echo json_encode(stream_context_get_options(stream_context_get_default())), "\n";
// A file stream does not keep the default context.
$f = fopen(PHP_BINARY, "r");
echo json_encode(stream_context_get_options($f)), "\n";
stream_context_set_option($f, 'ssl', 'baz', 4);
echo json_encode([stream_context_get_options($f), stream_context_get_options(stream_context_get_default())]), "\n";
// An explicit context is the stream's and its accepted peers', not shared.
$ctx = stream_context_create(['socket' => ['backlog' => 5]]);
$esrv = stream_socket_server('tcp://127.0.0.1:0', $no, $str, STREAM_SERVER_BIND | STREAM_SERVER_LISTEN, $ctx);
$eaddr = stream_socket_get_name($esrv, false);
$ec = stream_socket_client("tcp://$eaddr", $no, $str, 5, STREAM_CLIENT_CONNECT, stream_context_create());
$ea = stream_socket_accept($esrv);
stream_context_set_option($ea, 'ssl', 'qux', 5);
echo json_encode([stream_context_get_options($ctx), stream_context_get_options($esrv), stream_context_get_options($ec), stream_context_get_options(stream_context_get_default())]), "\n";
// fsockopen() passes no context; STREAM_CONTEXT-less server with PHP_FILE_NO_DEFAULT_CONTEXT.
$fs = fsockopen('127.0.0.1', (int) explode(':', $addr)[1]);
echo json_encode(stream_context_get_options($fs)), "\n";
$nsrv = stream_socket_server('tcp://127.0.0.1:0', $no, $str, STREAM_SERVER_BIND | STREAM_SERVER_LISTEN | 16);
echo json_encode(stream_context_get_options($nsrv)), "\n";"#,
    );
    assert_eq!(
        out,
        r#"[{"ssl":{"foo":1}},{"ssl":{"foo":1}},{"ssl":{"foo":1}},{"ssl":{"foo":1}}]
{"ssl":{"foo":2}}
{"ssl":{"foo":2,"bar":3}}
[]
[{"ssl":{"baz":4}},{"ssl":{"foo":2,"bar":3}}]
[{"socket":{"backlog":5},"ssl":{"qux":5}},{"socket":{"backlog":5},"ssl":{"qux":5}},[],{"ssl":{"foo":2,"bar":3}}]
[]
[]
"#
    );
}

/// A `unix://` server's accepted socket takes the server's context, the
/// default one or an explicit one.
#[test]
fn an_accepted_unix_socket_takes_its_servers_context() {
    let out = php(
        r#"$p = sys_get_temp_dir() . '/ctx_unix_' . getmypid() . '.sock'; @unlink($p);
$srv = stream_socket_server("unix://$p");
$c = stream_socket_client("unix://$p"); $a = stream_socket_accept($srv);
stream_context_set_option($a, 'socket', 'x', 1);
echo json_encode([stream_context_get_options(stream_context_get_default()), stream_context_get_options($c)]), "\n";
$ctx = stream_context_create();
$q = sys_get_temp_dir() . '/ctx_unix2_' . getmypid() . '.sock'; @unlink($q);
$esrv = stream_socket_server("unix://$q", $no, $str, STREAM_SERVER_BIND | STREAM_SERVER_LISTEN, $ctx);
$ec = stream_socket_client("unix://$q"); $ea = stream_socket_accept($esrv);
stream_context_set_option($ea, 'socket', 'y', 2);
echo json_encode([stream_context_get_options($ctx), stream_context_get_options(stream_context_get_default())]), "\n";
fclose($a); fclose($c); fclose($srv); fclose($ea); fclose($ec); fclose($esrv); @unlink($p); @unlink($q);"#,
    );
    assert_eq!(
        out,
        r#"[{"socket":{"x":1}},{"socket":{"x":1}}]
[{"socket":{"y":2}},{"socket":{"x":1}}]
"#
    );
}
