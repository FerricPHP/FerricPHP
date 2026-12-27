#!/usr/bin/env bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
#
# Smoke test of the `php-server` binary (crates/servers/single-process) with
# curl: static files, Range, If-Range, the RFC 9110 preconditions, the HTML
# error pages, a PHP script, WebSockets (their messages with node's client,
# ws-client.mjs, when node is installed), the WebSocket demo in the
# repository's site_demo_ws (ws-demo.mjs), worker mode, and a `--router`
# that falls through.
#
#   crates/servers/single-process/tests/smoke.sh target/debug/php-server [PORT]
#
# Build it with `cargo build -p php-cli -p php-shims`. Six servers are
# started on PORT to PORT+5 (a port above 20000 is picked when PORT is not
# given), the demo's in site_demo_ws and the others in a temporary document
# root, and each is killed by its own PID when the script ends. Exit
# status: 0 when every check passes, 1 when one fails, 2 for a usage error.

set -u

BIN=${1:-}
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
    echo "usage: $0 PATH/TO/php-server [PORT]" >&2
    exit 2
fi
BIN=$(readlink -f "$BIN")
command -v curl >/dev/null || { echo "curl is required" >&2; exit 2; }

PORT=${2:-$((20000 + RANDOM % 20000))}
RPORT=$((PORT + 1))
DOC=$(mktemp -d "${TMPDIR:-/tmp}/php-server-smoke.XXXXXX")
LOGS=$(mktemp -d "${TMPDIR:-/tmp}/php-server-smoke-logs.XXXXXX")
PIDS=()
FAILED=0
PASSED=0

cleanup() {
    local pid
    for pid in ${PIDS[@]+"${PIDS[@]}"}; do
        kill "$pid" 2>/dev/null
    done
    for pid in ${PIDS[@]+"${PIDS[@]}"}; do
        wait "$pid" 2>/dev/null
    done
    rm -rf "$DOC"
    if [ "$FAILED" -eq 0 ]; then rm -rf "$LOGS"; else echo "server logs: $LOGS"; fi
}
trap cleanup EXIT
trap 'exit 130' INT TERM

pass() { PASSED=$((PASSED + 1)); echo "ok   $1"; }
fail() { FAILED=$((FAILED + 1)); echo "FAIL $1${2:+: $2}"; }

# check NAME EXPECTED ACTUAL
check() {
    if [ "$2" = "$3" ]; then pass "$1"; else fail "$1" "expected [$2], got [$3]"; fi
}

# contains NAME NEEDLE HAYSTACK
contains() {
    case $3 in
        *"$2"*) pass "$1" ;;
        *) fail "$1" "[$2] not in [${3:0:200}]" ;;
    esac
}

BASE=http://127.0.0.1:$PORT
RBASE=http://127.0.0.1:$RPORT

# code [curl options] URL: the status code.
code() { curl -s -o /dev/null -w '%{http_code}' --max-time 10 "$@"; }
# body [curl options] URL
body() { curl -s --max-time 10 "$@"; }
# headers [curl options] URL: the response head, CRs removed.
headers() { curl -s -o /dev/null -D - --max-time 10 "$@" | tr -d '\r'; }
# header NAME [curl options] URL: one header's value (case-insensitive).
header() {
    local name
    name=$(printf '%s' "$1" | tr 'A-Z' 'a-z')
    shift
    headers "$@" | awk -v n="$name" '
        { i = index($0, ":")
          if (i > 0 && tolower(substr($0, 1, i - 1)) == n) {
              v = substr($0, i + 1); sub(/^[ \t]+/, "", v); print v; exit } }'
}

# start NAME PORT [server options]: starts a server, waits until it answers
# (for $PROBE, /a.txt when it is not set).
start() {
    local name=$1 port=$2 probe=${PROBE:-/a.txt}
    shift 2
    "$BIN" -l "127.0.0.1:$port" -t "$DOC" --php-threads 2 --network-threads 1 \
        --grace 1 "$@" >"$LOGS/$name.log" 2>&1 &
    local pid=$!
    PIDS+=("$pid")
    local i
    for i in $(seq 1 150); do
        if ! kill -0 "$pid" 2>/dev/null; then
            echo "the $name server exited early:" >&2
            cat "$LOGS/$name.log" >&2
            FAILED=1
            exit 1
        fi
        if [ "$(code "http://127.0.0.1:$port$probe")" = 200 ]; then return 0; fi
        sleep 0.2
    done
    echo "the $name server did not answer on port $port" >&2
    FAILED=1
    exit 1
}

# The document root.
: >"$DOC/empty.txt"
for _ in 1 2 3 4 5 6 7 8 9 10; do printf '0123456789' >>"$DOC/a.txt"; done # 100 bytes
cat >"$DOC/hello.php" <<'PHP'
<?php
header('X-Smoke: yes');
echo "hello ", 1 + 2, " ", $_GET['x'] ?? '-', "\n";
PHP
cat >"$DOC/router.php" <<'PHP'
<?php
$path = parse_url($_SERVER['REQUEST_URI'], PHP_URL_PATH);
if ($path === '/hello') {
    echo "routed ", $_SERVER['SCRIPT_NAME'], "\n";
    return true;
}
return false;
PHP
mkdir "$DOC/sub"
mkdir "$DOC/.git" "$DOC/.well-known"
echo secret | tee "$DOC/.env" "$DOC/.git/config" "$DOC/php.ini" >/dev/null
echo public >"$DOC/.well-known/x"
echo '<?php echo $_SERVER["HTTP_X_FORWARDED_FOR"];' >"$DOC/xff.php"
cat >"$DOC/worker.php" <<'PHP'
<?php
function boot_error() { return true; }
function boot_exception($e) {}
set_error_handler('boot_error');
set_exception_handler('boot_exception');
date_default_timezone_set('Europe/Zurich');
mb_internal_encoding('ISO-8859-1');
putenv('BOOT=boot');
setlocale(LC_NUMERIC, 'POSIX');
umask(027);
chdir('sub');
libxml_set_external_entity_loader('boot_loader');
function boot_loader() { return null; }
$handler = function () {
    if (str_starts_with($_SERVER['REQUEST_URI'], '/set')) {
        ob_start();
        ini_set('session.use_only_cookies', '0');
        session_start();
        $_SESSION['secret'] = 'S3';
        strtok('one two', ' ');
        file_get_contents('http://127.0.0.1:' . $_SERVER['SERVER_PORT'] . '/a.txt');
        stream_context_set_default(['http' => ['header' => 'Authorization: secret']]);
        libxml_use_internal_errors(true);
        simplexml_load_string('<secret');
        set_error_handler(function ($no, $text) { if (str_contains($text, 'Startup')) echo 'HANDLER'; return true; });
        set_exception_handler(null);
        date_default_timezone_set('Asia/Tokyo');
        date_create('nonsense');
        ini_set('default_charset', 'SJIS');
        mb_internal_encoding('EUC-JP');
        mb_substitute_character(0x3f);
        mb_ereg_search_init('secret');
        putenv('BOOT=request');
        putenv('SECRET=S3');
        setlocale(LC_ALL, 'POSIX');
        umask(0);
        chdir('/');
        libxml_set_external_entity_loader(null);
        ob_end_clean();
        echo 'set';
        flush();
        return;
    }
    if (str_starts_with($_SERVER['REQUEST_URI'], '/slow')) {
        putenv('SECRET=S3');
        umask(0);
        touch($_SERVER['DOCUMENT_ROOT'] . '/slow-started');
        sleep(3);
        echo getenv('SECRET');
        return;
    }
    if (str_starts_with($_SERVER['REQUEST_URI'], '/state')) {
        echo json_encode([get_error_handler(), get_exception_handler(), date_default_timezone_get(),
            date_get_last_errors(), mb_internal_encoding(), mb_ereg_search_getpos(), getenv('BOOT'), getenv('SECRET'),
            getenv()['SECRET'] ?? null, trim(shell_exec('echo $BOOT$SECRET')), setlocale(LC_CTYPE, 0), umask(),
            basename(getcwd()), libxml_get_external_entity_loader(), libxml_use_internal_errors()]);
        return;
    }
    echo json_encode(['session' => $_SESSION ?? null, 'id' => session_id(), 'strtok' => strtok(' '),
        'http' => http_get_last_response_headers(),
        'ctx' => stream_context_get_options(stream_context_get_default()),
        'cookies_only' => ini_get('session.use_only_cookies'), 'xml' => count(libxml_get_errors()),
        'sid' => defined('SID')]);
};
while (php_server_handle_request($handler));
PHP
echo '<?php echo "sub index\n";' >"$DOC/sub/index.php"
# A request with a locale of its own while another one runs in the C locale.
cat >"$DOC/locale.php" <<'PHP'
<?php
error_reporting(E_ALL & ~E_DEPRECATED); // SORT_LOCALE_STRING
function seen(): string {
    $words = ['a', 'B', 'c'];
    sort($words, SORT_LOCALE_STRING);
    return implode(' ', [sprintf('%.1f', 1.5), localeconv()['decimal_point'],
        nl_langinfo(DAY_2) === 'Monday' ? 'C' : 'local', implode($words), dgettext('smoke', 'word')]);
}
function await(string $file): void {
    for ($i = 0; $i < 500 && !file_exists(__DIR__ . "/$file"); $i++) {
        usleep(10_000);
        clearstatcache();
    }
}
if (isset($_GET['other'])) {
    await('locale-set');
    echo setlocale(LC_ALL, 0) === setlocale(LC_ALL, 'C') ? 'all C, ' : 'C but ctype, ', seen();
    touch(__DIR__ . '/locale-read');
    exit;
}
$name = setlocale(LC_ALL, ['de_DE.UTF-8', 'fr_FR.UTF-8', 'es_ES.UTF-8', 'it_IT.UTF-8']);
if ($name === false) {
    touch(__DIR__ . '/locale-set');
    exit('none');
}
// A message catalogue with the one message "word".
$dir = __DIR__ . '/locale/' . substr($name, 0, 2) . '/LC_MESSAGES';
mkdir($dir, recursive: true);
file_put_contents("$dir/smoke.mo",
    pack('V11', 0x950412de, 0, 1, 28, 36, 0, 44, 4, 44, 4, 49) . "word\0Wort\0");
bindtextdomain('smoke', __DIR__ . '/locale');
echo seen(), ', ';
touch(__DIR__ . '/locale-set');
await('locale-read');
echo seen(), ', ', setlocale(LC_ALL, 0) === $name ? 'kept' : 'lost';
PHP

# WebSocket handlers (the document root's ws directory turns them on), and
# the pages ws-client.mjs uses.
mkdir -p "$DOC/ws/rooms"
cat >"$DOC/ws/echo.php" <<'PHP'
<?php
// Per event: each event runs this file afresh.
return [
    'open' => function (int $id): bool {
        php_server_ws_set($id, 'name', $_GET['name'] ?? 'anon');
        if (str_contains($_SERVER['HTTP_SEC_WEBSOCKET_PROTOCOL'] ?? '', 'echo')) {
            header('Sec-WebSocket-Protocol: echo');
        }
        return true;
    },
    'message' => function (int $id, string $data, bool $binary): void {
        if ($data === 'bye') {
            php_server_ws_close($id, 4000, 'bye');
            return;
        }
        php_server_ws_send($id, php_server_ws_get($id, 'name') . ': ' . $data
            . ($binary ? ' (binary)' : '') . ' [' . php_sapi_name() . ' ' . basename(getcwd()) . ' '
            . $_SERVER['SCRIPT_NAME'] . ' ' . ($_SERVER['PATH_INFO'] ?? '-') . ']');
    },
    'close' => function (int $id, int $code, string $reason): void {
        error_log("echo: $id closed $code '$reason'");
    },
];
PHP
cat >"$DOC/ws/chat.php" <<'PHP'
<?php
// Persistent: this runs once per thread; $count lives on.
$count = 0;
error_log('chat: loaded');
return [
    'persistent' => true,
    'open' => function (int $id) use (&$count): bool {
        $count++;
        php_server_ws_join($id, 'lobby');
        return true;
    },
    'message' => function (int $id, string $data) use (&$count): void {
        if ($data === 'count') {
            php_server_ws_send($id, "count=$count members=" . implode(',', php_server_ws_members('lobby')));
            return;
        }
        if ($data === 'throw') {
            throw new RuntimeException('boom');
        }
        if ($data === 'exit') {
            exit;
        }
        php_server_ws_publish('lobby', "$id says $data", false, [$id]);
    },
    'close' => function (int $id) use (&$count): void {
        $count--;
    },
];
PHP
cat >"$DOC/ws/deny.php" <<'PHP'
<?php
return [
    'open' => function (int $id) {
        if (($_GET['token'] ?? '') === 'ok') {
            return true;
        }
        if (isset($_GET['status'])) {
            http_response_code(401);
            echo "no token\n";
            return;
        }
        return false;
    },
];
PHP
cat >"$DOC/ws/broken.php" <<'PHP'
<?php
return [
    'message' => function (int $id, string $d) { undefined_function_here(); },
];
PHP
cat >"$DOC/ws/rooms/index.php" <<'PHP'
<?php
return ['message' => fn (int $id, string $d) => php_server_ws_send($id, "rooms " . ($_SERVER['PATH_INFO'] ?? '-'))];
PHP
cat >"$DOC/send.php" <<'PHP'
<?php
echo 'sent to ', php_server_ws_publish('lobby', 'from page: ' . ($_GET['m'] ?? '')), "\n";
PHP
echo '<?php echo "page\n";' >"$DOC/ws-page.php"

start plain "$PORT"

echo "== static files"
check "static: 200" 200 "$(code "$BASE/a.txt")"
check "static: body" "$(cat "$DOC/a.txt")" "$(body "$BASE/a.txt")"
check "static: Content-Length" 100 "$(header content-length "$BASE/a.txt")"
contains "static: Content-Type" "text/plain" "$(header content-type "$BASE/a.txt")"
check "static: Accept-Ranges" bytes "$(header accept-ranges "$BASE/a.txt")"
check "static: HEAD 200" 200 "$(code -I "$BASE/a.txt")"
check "static: HEAD Content-Length" 100 "$(header content-length -I "$BASE/a.txt")"
check "static: empty file" 200 "$(code "$BASE/empty.txt")"
check "static: POST 200" 200 "$(code -X POST -d x "$BASE/a.txt")"
check "static: trailing path 404" 404 "$(code "$BASE/a.txt/foo")"
ETAG=$(header etag "$BASE/a.txt")
LASTMOD=$(header last-modified "$BASE/a.txt")
if [ -n "$ETAG" ]; then pass "static: ETag sent ($ETAG)"; else fail "static: ETag sent"; fi
if [ -n "$LASTMOD" ]; then pass "static: Last-Modified sent ($LASTMOD)"; else fail "static: Last-Modified sent"; fi

check "TRACE: 405 for a file" 405 "$(code -X TRACE "$BASE/a.txt")"
check "TRACE: 405 for a script" 405 "$(code -X TRACE "$BASE/hello.php")"

echo "== locale"
body "$BASE/locale.php" >"$LOGS/locale" &
LOCALE=$!
OTHER=$(body "$BASE/locale.php?other")
wait "$LOCALE"
if [ "$(cat "$LOGS/locale")" = none ]; then
    echo "skip  locale: no locale with a decimal comma is installed"
else
    check "locale: another request's is not seen" "C but ctype, 1.5 . C Bac word" "$OTHER"
    check "locale: and does not change this one's" \
        "1,5 , local aBc Wort, 1,5 , local aBc Wort, kept" "$(cat "$LOGS/locale")"
fi

echo "== Range"
check "range 0-9: 206" 206 "$(code -H 'Range: bytes=0-9' "$BASE/a.txt")"
check "range 0-9: body" 0123456789 "$(body -H 'Range: bytes=0-9' "$BASE/a.txt")"
check "range 0-9: Content-Range" "bytes 0-9/100" "$(header content-range -H 'Range: bytes=0-9' "$BASE/a.txt")"
check "range 0-9: Content-Length" 10 "$(header content-length -H 'Range: bytes=0-9' "$BASE/a.txt")"
check "range -5: 206" 206 "$(code -H 'Range: bytes=-5' "$BASE/a.txt")"
check "range -5: body" 56789 "$(body -H 'Range: bytes=-5' "$BASE/a.txt")"
check "range -5: Content-Range" "bytes 95-99/100" "$(header content-range -H 'Range: bytes=-5' "$BASE/a.txt")"
check "range 90-: body" 0123456789 "$(body -H 'Range: bytes=90-' "$BASE/a.txt")"
check "range 999-: 416" 416 "$(code -H 'Range: bytes=999-' "$BASE/a.txt")"
check "range 999-: Content-Range" "bytes */100" "$(header content-range -H 'Range: bytes=999-' "$BASE/a.txt")"
check "range past the end is clamped" "bytes 95-99/100" "$(header content-range -H 'Range: bytes=95-5000' "$BASE/a.txt")"
check "range with another unit: whole file" 200 "$(code -H 'Range: items=0-9' "$BASE/a.txt")"
check "range 9-0 (invalid): whole file" 200 "$(code -H 'Range: bytes=9-0' "$BASE/a.txt")"
check "range of several: whole file" 200 "$(code -H 'Range: bytes=0-1,5-6' "$BASE/a.txt")"
check "range on HEAD: whole file" 200 "$(code -I -H 'Range: bytes=0-9' "$BASE/a.txt")"

echo "== If-Range"
check "If-Range ETag matches: 206" 206 "$(code -H 'Range: bytes=0-9' -H "If-Range: $ETAG" "$BASE/a.txt")"
check "If-Range ETag differs: whole file" 200 "$(code -H 'Range: bytes=0-9' -H 'If-Range: "nope"' "$BASE/a.txt")"
check "If-Range date matches: 206" 206 "$(code -H 'Range: bytes=0-9' -H "If-Range: $LASTMOD" "$BASE/a.txt")"
check "If-Range date differs: whole file" 200 "$(code -H 'Range: bytes=0-9' -H 'If-Range: Sun, 06 Nov 1994 08:49:37 GMT' "$BASE/a.txt")"

echo "== conditional requests"
check "If-None-Match: 304" 304 "$(code -H "If-None-Match: $ETAG" "$BASE/a.txt")"
check "If-None-Match list: 304" 304 "$(code -H "If-None-Match: \"x\", $ETAG" "$BASE/a.txt")"
check "If-None-Match *: 304" 304 "$(code -H 'If-None-Match: *' "$BASE/a.txt")"
check "If-None-Match miss: 200" 200 "$(code -H 'If-None-Match: "nope"' "$BASE/a.txt")"
check "If-Modified-Since (same): 304" 304 "$(code -H "If-Modified-Since: $LASTMOD" "$BASE/a.txt")"
check "If-Modified-Since (old): 200" 200 "$(code -H 'If-Modified-Since: Sun, 06 Nov 1994 08:49:37 GMT' "$BASE/a.txt")"
check "If-None-Match wins over If-Modified-Since" 200 "$(code -H 'If-None-Match: "nope"' -H "If-Modified-Since: $LASTMOD" "$BASE/a.txt")"
check "304 has no body" "" "$(body -H "If-None-Match: $ETAG" "$BASE/a.txt")"
check "304 keeps the ETag" "$ETAG" "$(header etag -H "If-None-Match: $ETAG" "$BASE/a.txt")"
check "304 beats Range" 304 "$(code -H "If-None-Match: $ETAG" -H 'Range: bytes=0-9' "$BASE/a.txt")"
check "If-Match mismatch: 412" 412 "$(code -H 'If-Match: "nope"' "$BASE/a.txt")"
check "If-Match match: 200" 200 "$(code -H "If-Match: $ETAG" "$BASE/a.txt")"
check "If-Match *: 200" 200 "$(code -H 'If-Match: *' "$BASE/a.txt")"
check "If-Unmodified-Since (old): 412" 412 "$(code -H 'If-Unmodified-Since: Sun, 06 Nov 1994 08:49:37 GMT' "$BASE/a.txt")"
check "If-Unmodified-Since (same): 200" 200 "$(code -H "If-Unmodified-Since: $LASTMOD" "$BASE/a.txt")"
contains "412 is an HTML page" "<title>412 Precondition Failed</title>" "$(body -H 'If-Match: "nope"' "$BASE/a.txt")"

echo "== error pages"
check "missing file: 404" 404 "$(code "$BASE/nope.txt")"
contains "404: Content-Type" "text/html" "$(header content-type "$BASE/nope.txt")"
contains "404: HTML page" "<title>404 Not Found</title>" "$(body "$BASE/nope.txt")"
contains "404: names the URI" "/nope.txt" "$(body "$BASE/nope.txt")"
contains "404: X-Powered-By" "PHP/" "$(header x-powered-by "$BASE/nope.txt")"
check "404: HEAD" 404 "$(code -I "$BASE/nope.txt")"
check "PUT on a static file: 405" 405 "$(code -X PUT -d x "$BASE/a.txt")"
check "DELETE on a static file: 405" 405 "$(code -X DELETE "$BASE/a.txt")"
contains "405: Allow" "GET" "$(header allow -X PUT -d x "$BASE/a.txt")"
contains "405: HTML page" "<title>405 Method Not Allowed</title>" "$(body -X PUT -d x "$BASE/a.txt")"
check "path above the root: 400" 400 "$(code --path-as-is "$BASE/../../etc/passwd")"

echo "== PHP"
check "script: 200" 200 "$(code "$BASE/hello.php")"
check "script: output" "hello 3 -" "$(body "$BASE/hello.php")"
check "script: query string" "hello 3 abc" "$(body "$BASE/hello.php?x=abc")"
check "script: header()" yes "$(header x-smoke "$BASE/hello.php")"
check "script: POST" "hello 3 -" "$(body -d a=b "$BASE/hello.php")"
check "script with PATH_INFO" "hello 3 -" "$(body "$BASE/hello.php/extra")"
check "directory index.php" "sub index" "$(body "$BASE/sub/")"

echo "== what a client must not get or set"
check "dot file: 404" 404 "$(code "$BASE/.env")"
check "below a dot directory: 404" 404 "$(code "$BASE/.git/config")"
check "php.ini: 404" 404 "$(code "$BASE/php.ini")"
check ".well-known is served" 200 "$(code "$BASE/.well-known/x")"
check "ambiguous header names are dropped" "real" "$(body -H 'X_Forwarded_For: evil' -H 'X-Forwarded-For: real' -H 'X.Forwarded.For: evil' "$BASE/xff.php")"
check "malformed Host: 400" 400 "$(code -H 'Host: a/../b' "$BASE/a.txt")"
check "Host with user info: 400" 400 "$(code -H 'Host: a@b' "$BASE/a.txt")"
check "no Host: 400" 400 "$(code -H 'Host:' "$BASE/a.txt")"
check "a target that is no path: 400" 400 "$(code --request-target 'x:admin' "$BASE/")"

echo "== the server's own TLS key"
if command -v openssl >/dev/null; then
    TPORT=$((PORT + 2))
    ln -s key.pem "$DOC/key.txt"
    (cd "$DOC" && exec "$BIN" --secure --listen "127.0.0.1:$TPORT" >"$LOGS/tls.log" 2>&1) &
    PIDS+=($!)
    for _ in $(seq 100); do
        [ "$(code -k "https://127.0.0.1:$TPORT/a.txt")" = 200 ] && break
        sleep 0.1
    done
    check "https: static" 200 "$(code -k "https://127.0.0.1:$TPORT/a.txt")"
    check "the key was made in the document root" yes "$([ -f "$DOC/key.pem" ] && echo yes)"
    check "GET /key.pem: 404" 404 "$(code -k "https://127.0.0.1:$TPORT/key.pem")"
    check "a link to the key: 404" 404 "$(code -k "https://127.0.0.1:$TPORT/key.txt")"
    check "GET /cert.pem: 404" 404 "$(code -k "https://127.0.0.1:$TPORT/cert.pem")"
fi

echo "== WebSockets"
# wsh PATH [VERSION] [curl options]: the opening handshake's response head.
wsh() {
    local path=$1 version=${2:-13}
    shift
    [ $# -gt 0 ] && shift
    curl -s -o /dev/null -D - --max-time 2 -H 'Connection: Upgrade' -H 'Upgrade: websocket' \
        -H "Sec-WebSocket-Version: $version" -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' \
        "$@" "$BASE$path" | tr -d '\r'
}
status() { head -1 | awk '{print $2}'; }
H=$(wsh /echo)
check "ws: 101" 101 "$(printf '%s\n' "$H" | status)"
check "ws: Sec-WebSocket-Accept" "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=" "$(printf '%s\n' "$H" | awk -F': ' 'tolower($1) == "sec-websocket-accept" { print $2 }')"
check "ws: open returning false: 403" 403 "$(wsh /deny | status)"
check "ws: open setting a status: that status" 401 "$(wsh '/deny?status=1' | status)"
check "ws: open setting a status: its body" "no token" "$(curl -s --max-time 2 -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' "$BASE/deny?status=1")"
check "ws: version 8: 426" 426 "$(wsh /echo 8 | status)"
contains "ws: version 8: the version wanted" "sec-websocket-version: 13" "$(wsh /echo 8)"
check "ws: no handler: 404" 404 "$(wsh /nothing | status)"
check "ws: bad key: 400" 400 "$(code -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: short' "$BASE/echo")"
check "ws: POST: 400" 400 "$(code -X POST -H 'Connection: Upgrade' -H 'Upgrade: websocket' -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' "$BASE/echo")"
check "ws: a handler file is no page" 404 "$(code "$BASE/ws/echo.php")"
check "ws: nor through a dot segment" 404 "$(code --path-as-is "$BASE/sub/../ws/echo.php")"
if command -v node >/dev/null && node -e 'process.exit(typeof WebSocket === "function" ? 0 : 1)'; then
    while IFS= read -r line; do
        case $line in
            "ok   "*) pass "ws: ${line#ok   }" ;;
            "FAIL "*) fail "ws: ${line#FAIL }" ;;
        esac
    done < <(node "$(dirname "$0")/ws-client.mjs" "ws://127.0.0.1:$PORT" 2>&1)
else
    echo "skip the WebSocket messages: no node with a WebSocket client"
fi

echo "== the WebSocket demo (site_demo_ws)"
DEMO=$(readlink -f "$(dirname "$0")/../../../../site_demo_ws")
DPORT=$((PORT + 5))
DBASE="http://127.0.0.1:$DPORT"
PROBE=/style.css start demo "$DPORT" -t "$DEMO"
for page in / /chat.html /chat.js /echo.html /echo.js /announce.php; do
    check "demo: $page" 200 "$(code "$DBASE$page")"
done
check "demo: its handlers are no pages" 404 "$(code "$DBASE/ws/chat.php")"
DH=$(curl -s -D - --max-time 2 -H 'Connection: Upgrade' -H 'Upgrade: websocket' \
    -H 'Sec-WebSocket-Version: 13' -H 'Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==' \
    "$DBASE/chat?room=lobby" | tr -d '\r')
check "demo: a chat without a name: 400" 400 "$(printf '%s\n' "$DH" | status)"
contains "demo: and why" "Give a name of 1 to 20" "$DH"
if command -v node >/dev/null && node -e 'process.exit(typeof WebSocket === "function" ? 0 : 1)'; then
    DOUT=$(node "$(dirname "$0")/ws-demo.mjs" "ws://127.0.0.1:$DPORT" 2>&1)
    DRC=$?
    while IFS= read -r line; do
        case $line in
            "ok   "*) pass "demo: ${line#ok   }" ;;
            "FAIL "*) fail "demo: ${line#FAIL }" ;;
        esac
    done <<<"$DOUT"
    check "demo: the node checks ran to their end" 0 "$DRC"
    [ "$DRC" -eq 0 ] || printf '%s\n' "$DOUT" | grep -v '^ok' | head -20
else
    echo "skip the demo's WebSocket messages: no node with a WebSocket client"
fi

echo "== worker mode: nothing of one client's request reaches the next"
WPORT=$((PORT + 3))
WBASE="http://127.0.0.1:$WPORT"
start worker "$WPORT" --worker "$DOC/worker.php" --php-threads 1 -d "session.save_path=$LOGS"
check "worker: first client" "set" "$(body "$WBASE/set")"
check "worker: second client" '{"session":null,"id":"","strtok":false,"http":null,"ctx":[],"cookies_only":"1","xml":0,"sid":false}' "$(body "$WBASE/probe")"
STATE='["boot_error","boot_exception","Europe\/Zurich",false,"ISO-8859-1",0,"boot",false,null,"boot","C.UTF-8",23,"sub","boot_loader",false]'
body "$WBASE/set" >/dev/null
check "worker: what the worker script set up is back" "$STATE" "$(body "$WBASE/state")"
check "worker: and stays" "$STATE" "$(body "$WBASE/state")"
start worker2 "$((PORT + 4))" --worker "$DOC/worker.php" --php-threads 2 -d "session.save_path=$LOGS"
body "http://127.0.0.1:$((PORT + 4))/slow" >"$LOGS/slow" &
SLOW=$!
for _ in $(seq 50); do [ -e "$DOC/slow-started" ] && break; sleep 0.1; done
check "worker: another thread's request is not seen" "$STATE" "$(body "http://127.0.0.1:$((PORT + 4))/state")"
wait "$SLOW"
check "worker: which sees its own" S3 "$(cat "$LOGS/slow")"
check "worker: startup warnings skip the error handler" no "$(body -H 'Content-Type: multipart/form-data' -d abc "$WBASE/probe" | grep -q HANDLER && echo yes || echo no)"

echo "== router (php -S style)"
start router "$RPORT" --router "$DOC/router.php"
check "router: handled request" "routed /hello" "$(body "$RBASE/hello")"
check "router: falls through to a static file" "$(cat "$DOC/a.txt")" "$(body "$RBASE/a.txt")"
check "router: static file keeps its headers" bytes "$(header accept-ranges "$RBASE/a.txt")"
check "router: Range on a fallen-through file" 206 "$(code -H 'Range: bytes=0-9' "$RBASE/a.txt")"
check "router: falls through to a PHP script" "hello 3 abc" "$(body "$RBASE/hello.php?x=abc")"
check "router: directory runs its index" "sub index" "$(body "$RBASE/sub")"
check "router: nothing maps: 404" 404 "$(code "$RBASE/nothing/here")"
contains "router: 404 page" "<title>404 Not Found</title>" "$(body "$RBASE/nothing/here")"

echo
echo "$PASSED passed, $FAILED failed"
[ "$FAILED" -eq 0 ]
