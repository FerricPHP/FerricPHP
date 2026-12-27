# php-server: the web server with PHP inside

`php-server` is a high performance web server with PHP in one process, in place of nginx and
php-fpm. HTTP/1.1, HTTP/2, TLS, static files, a response cache and
WebSockets are handled by Rust on tokio and hyper. PHP runs in the same
process, on PHP threads of its own, with one PHP VM each. There is no
FastCGI hop, no proxy and no second daemon. It outperforms nginx+php on everything, including safety.

This page shows how to use it. The code is in
[crates/servers/single-process](crates/servers/single-process). Its design
is in [SERVER_PLAN.md](crates/servers/single-process/SERVER_PLAN.md), and
what is not done yet is in [todo.md](crates/servers/single-process/todo.md).

- [Build and run](#build-and-run)
- [Serving a site](#serving-a-site)
- [Worker mode](#worker-mode)
- [WebSockets](#websockets)
  - [Try the demo](#try-the-demo)
  - [Handler files](#handler-files)
  - [The handshake: `open`](#the-handshake-open)
  - [Per event or persistent](#per-event-or-persistent)
  - [Sending from any PHP code](#sending-from-any-php-code)
  - [The browser side](#the-browser-side)
  - [Close codes](#close-codes)
  - [Limits](#limits)
  - [Not supported yet](#not-supported-yet)

## Build and run

```sh
cargo build -p php-cli -p php-shims         # target/debug/php-server, and php beside it
target/debug/php-server -t /var/www/site    # serves http://127.0.0.1:8080/
target/debug/php-server -t ./site_demo_ws/  # serves http://127.0.0.1:8080/
```

`php-server` is integrated with our `php` binary beside it, when in server
mode, so keep the two together. The debug build is right for trying things.
For speed, build `cargo build --release -p php-cli -p php-shims`
(`target/release/php-server`), or the project's standard optimised build,
`scripts/nopie-build.sh` (`target/nopie/<host>/release/php-server`). The
defaults are the fast settings: no option is needed for speed.

`php-server --help` lists every option. Ctrl-C or SIGTERM stops it
gracefully: requests in flight get `--grace` seconds (10) to finish, and
WebSockets are closed with code 1001 after their `close` handlers have run.

## Serving a site

| What | How |
|---|---|
| Document root | `-t DIR` (default: the current directory) |
| Address | `-l ADDR:PORT` (default `127.0.0.1:8080`; `-l 0.0.0.0:8080` for every interface) |
| PHP scripts | `/x.php` runs `x.php`; `/x.php/more` runs it with `PATH_INFO` `/more`, as nginx's `fastcgi_split_path_info` does; `$_SERVER` is what php-fpm gets behind nginx's `fastcgi_params` |
| Index Page | a path that is no file runs `index.php`, as WordPress and Laravel expect (`--index-page FILE`; `none` answers 404) |
| Directory index | `index.php`, then `index.html` (`--index-files LIST`) |
| A `php -S` router | `--router SCRIPT` runs it for every request; `return false` serves the file asked for |
| INI settings | `-d NAME=VALUE`, repeatable; no php.ini is read yet. opcache is on, and compiled scripts are shared by the PHP threads |
| HTTPS | `--tls-cert FILE --tls-key FILE` (HTTP/2 by ALPN), or `--secure`: `https://127.0.0.1:8443` (443 as root) with the current directory's `cert.pem` and `key.pem`, made self-signed when missing |
| Threads | `--php-threads N` and `--network-threads N` (default: one per available CPU each); `--queue N` requests wait for a PHP thread (512), then 503 |
| Limits | `--max-body BYTES` (64 MiB, then 413), `--max-conns N` (4096, WebSockets included), `--header-timeout` and `--body-timeout` (30 s) |

Static files never reach PHP. The network threads serve them from memory
(16 MiB a file, 128 MiB in all), and an inotify watcher drops changed files.
They answer `ETag`, `Last-Modified`, `Range` and the conditional requests,
and send large files with `sendfile`. Pre-compressed `.br`/`.zst`/`.gz`
siblings (`--static-precompressed`), gzip on the fly (`--static-gzip`) and
`Cache-Control`/`Expires` rules (`--static-cache-control`,
`--static-expires`) are options. Dot files, and what lies below dot
directories, answer 404 (`.well-known` excepted), as does `php.ini`.

The response cache keeps PHP responses that mark themselves cacheable with
`Cache-Control: public`, `s-maxage` or `max-age`. Those are served from the
network threads without running PHP until they go stale. The cache has
64 MiB (`--response-cache BYTES`, and 0 turns it off). A `PURGE` request
from the server's own machine drops an entry.

## Worker mode - not how php-server normally runs, as its not high performance for static data and caching

```sh
php-server -t public --worker worker.php
```

The worker script runs once per PHP thread. It boots the application, then
handles one request after another with `php_server_handle_request()`:

```php
<?php
$app = require __DIR__ . '/../bootstrap.php';   // once per PHP thread
while (php_server_handle_request(function () use ($app): void {
    $app->handle();                             // once per request
})) {
    gc_collect_cycles();
}
```

Between requests, the superglobals, output, headers, the INI settings the
request changed and its shutdown functions are reset. So are its error
handlers, environment, locale, working directory and timezone, which go
back to what the worker script set up. `--max-requests N` replaces a
worker's VM after N requests.
[examples/worker.php](crates/servers/single-process/examples/worker.php) is
a complete example.

## WebSockets - high performance, and with events system so you can choose persistence or not, it does both/either.

php-server serves WebSockets itself (RFC 6455, `ws://` and `wss://`). A
connection is held by the network threads, which do the framing, pings and
back-pressure in Rust. Its events run PHP code on the server's PHP threads:
the connection opening, each message and the close. No PHP thread waits on
a socket, so 10,000 idle connections use no PHP thread at all. There is no
separate WebSocket daemon to run and nothing to proxy, and any PHP code of
the server can send to a connection, pages included.

### Try the demo ws/chat.php is persistent , and ws/echo.php is not persistent, u can do whatever suits you.

```sh
cargo build -p php-cli -p php-shims
target/debug/php-server -t site_demo_ws
```

Open <http://127.0.0.1:8080/>:

| Demo | What it shows | Files |
|---|---|---|
| **Chat** | Rooms, who is in them, and the last 50 messages for whoever joins later. Open it in two tabs. | [chat.html](site_demo_ws/chat.html), [chat.js](site_demo_ws/chat.js), and the handler [ws/chat.php](site_demo_ws/ws/chat.php), which is **persistent**: the chat's state is its PHP variables |
| **Echo** | Text and binary messages sent back, and the server closing the connection (send `bye`). | [echo.html](site_demo_ws/echo.html), [echo.js](site_demo_ws/echo.js), and the handler [ws/echo.php](site_demo_ws/ws/echo.php), which runs **per event**: what lasts is kept with `php_server_ws_set()` |
| **Announce** | An ordinary page sending to every chat connection at once. | [announce.php](site_demo_ws/announce.php); also `curl -d text=hello http://127.0.0.1:8080/announce.php` |

`tests/smoke.sh` in the crate runs the demo and checks it end to end with
node's WebSocket client
([tests/ws-demo.mjs](crates/servers/single-process/tests/ws-demo.mjs)).

### Handler files

WebSockets are 'turned on' when the document root has a `ws` directory. The handler
root can be set elsewhere with `--ws-root DIR` (relative to the document
root), or turned off with `--ws-root none`. The start-up line names the
directory (`WebSockets /var/www/site/ws`).

A WebSocket request runs the handler file its path maps to, as a page's
path maps to its script:

| Request | Handler |
|---|---|
| `ws://host/chat` | `ws/chat.php`, or else `ws/chat/index.php` |
| `ws://host/orders/42` | `ws/orders.php`, with `$_SERVER['PATH_INFO']` `/42` (the deepest file that exists wins) |
| `ws://host/nothing` | none: 404 |

Handler files are never served as pages: a plain `GET /ws/chat.php`
answers 404. A request with the wrong `Sec-WebSocket-Version` gets 426, and
a malformed one gets 400.

A handler file returns its handlers in an array. Each handler is optional:

```php
<?php
// ws/chat.php
return [
    'persistent' => true,   // leave out for per event, the default

    // The handshake. Return false to refuse the connection.
    'open' => function (int $id): bool {
        php_server_ws_join($id, 'lobby');
        return true;
    },

    // A message: text (valid UTF-8) or binary.
    'message' => function (int $id, string $data, bool $binary): void {
        php_server_ws_publish('lobby', $data, $binary, [$id]);   // everyone else
    },

    // The connection is gone: closed by either side, lost, or the server is stopping.
    'close' => function (int $id, int $code, string $reason): void {
    },
];
```

`$id` is the connection's number, which the server gives it when it opens.
A connection's events run one at a time, in the order they came, so a
handler never races with another event of its own connection. An uncaught
exception is logged as PHP logs one (`PHP Fatal error:  Uncaught ...`, on
the server's standard error, as `error_log()` output is). It ends only
that event: the connection stays open.

### The handshake: `open`

The `open` handler runs as the HTTP request the handshake is. `$_GET`,
`$_COOKIE` and `$_SERVER` (its `HTTP_*` headers included) are the
handshake's, and every later event of the connection sees the same request
again. That is where a connection is authorised: by a token in the query, a
cookie, or the `Origin` header.

- `header()` adds headers to the `101 Switching Protocols` response, for
  example `header('Sec-WebSocket-Protocol: chat')` to choose one of the
  subprotocols the client offered in `HTTP_SEC_WEBSOCKET_PROTOCOL`.
- Returning `false` refuses the connection with what the script answered:
  403 if it left the status alone, or the status and body it gave.
  `ws/chat.php` refuses a missing name with a 400 and a line of text.
- Returning anything else accepts the connection, unless the script set an
  error status. The handler may send messages at once: they go out right
  after the `101`.

A browser does not show why a handshake failed: its `WebSocket` gets only
an `error` and a `close` with code 1006. `curl -i` with the upgrade headers
shows the real answer.

### Per event or persistent

A handler file has one of two lifetimes:

| | Per event (the default) | Persistent (`'persistent' => true`) |
|---|---|---|
| How it runs | Every event runs the file afresh, as a request on a clean PHP VM, as a page runs. opcache keeps it compiled | The file runs once, and its handlers stay loaded with what their closures hold, as a worker script does. Each event is a request of that long-running script |
| State between events | None in PHP variables: use `php_server_ws_set()` and `php_server_ws_get()`, a database or the session | PHP variables, shared by every connection to the file |
| Threads | `--ws-threads` PHP threads (default: one per CPU); a connection keeps to one, and connections are spread over them | All connections to the file share the one PHP thread that its path picks, which keeps one consistent state |
| Editing the file | Takes effect from the next event (within 2 s, as for pages) | Needs a restart of the server |
| Good for | Commands and replies, notifications, anything whose state lives elsewhere | Chat rooms, games, presence, live documents, streams: shared live state in memory |

Things to know about persistent files:

- One persistent file gets one thread's worth of PHP, so keep its handlers
  short. A handler that blocks (a slow query, `sleep()`) holds up every
  connection to that file.
- The first connection to a persistent file runs the file's top-level code
  twice: once to learn that it is persistent, then on its own thread.
  Keep side effects out of top-level code, or make them safe to repeat.
- Several persistent files can share a thread. A function, class or
  constant that one of them declares is seen by the others there, so
  declare them in a namespace of the file's own, or use closures as
  `ws/chat.php` does.
- `exit` and an uncaught exception end only the event. A fatal error
  restarts the thread's script, and with it the state of every persistent
  file on that thread: their connections stay open, but their variables
  start again.

### Sending from any PHP code

These functions exist in every PHP thread of the server when WebSockets are
on: in handlers, in ordinary pages (as in `announce.php`) and in worker
scripts. `function_exists('php_server_ws_send')` says whether they are
there.

| Function | Does |
|---|---|
| `php_server_ws_send(int $id, string $data, bool $binary = false): bool` | Queues a message to a connection. `false` when the connection is not open, or when it already has 256 messages waiting (a client too slow to read) |
| `php_server_ws_publish(string $room, string $data, bool $binary = false, array $exclude = []): int` | Sends to everyone in a room except the ids in `$exclude`; returns how many it was queued for |
| `php_server_ws_join(int $id, string $room): bool` | Puts a connection in a room. A room is just a name, and a connection can be in any number of rooms |
| `php_server_ws_leave(int $id, string $room): bool` | Takes it out again. Closing leaves every room |
| `php_server_ws_members(string $room): array` | The ids in a room, in ascending order |
| `php_server_ws_set(int $id, string $key, ?string $value): bool` | Keeps a string with a connection, for its later events and for any page (`null` removes it) |
| `php_server_ws_get(int $id, string $key): ?string` | Reads it back |
| `php_server_ws_close(int $id, int $code = 1000, string $reason = ''): bool` | Closes a connection. The code is 1000, 1001, 1003, 1007 to 1011, or 3000 to 4999; the reason is UTF-8 of at most 123 bytes. The `close` handler follows |

A text message must be valid UTF-8, or a `ValueError` is thrown; send
other bytes as binary (`$binary = true`). Rooms, connection data and queues
live in the server's memory, so they are gone when the server restarts.

To push from outside, for example from a cron job or another program, call
a page that publishes, as `announce.php` does.

### The browser side

The browser's own `WebSocket` is all a page needs:

```js
const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
const ws = new WebSocket(`${scheme}//${location.host}/chat?name=Ann`);
ws.onopen = () => ws.send(JSON.stringify({ type: 'say', text: 'hello' }));
ws.onmessage = (e) => console.log(e.data);
ws.onclose = (e) => console.log('closed', e.code, e.reason);
```

`wss://` works when the server has TLS (`--tls-cert`, or `--secure`). The
messages are whatever the application makes them: the demo sends JSON.

### Close codes

The `close` handler gets the code and reason of the close:

| Code | When |
|---|---|
| what the closing side sent (1000 and so on) | the client closed, or `php_server_ws_close()` did (the handler then gets the server's code and reason) |
| 1005 | the client closed without giving a code |
| 1001 | the server is shutting down (SIGINT or SIGTERM) |
| 1006 | the connection was lost: it dropped without a close, or three pings in a row (30 s) went unanswered |
| 1009 | the client sent a message larger than 16 MiB |
| 1007 | the client sent a text message that is not UTF-8 |
| 1002 | the client broke the protocol |

### Limits

These limits are fixed for now:

| Limit | Value | What happens past it |
|---|---|---|
| Message size | 16 MiB | closed with 1009 |
| Incoming rate per connection | 32 MiB and 2000 messages a second | the connection is read more slowly |
| Events waiting per connection | 64 | the connection is not read until PHP catches up |
| Messages queued to a connection | 256 | `php_server_ws_send()` returns `false` |
| Pings | every 10 s | lost (1006) after 3 unanswered |
| The `open` handler | 60 s | the handshake fails |
| Connections | `--max-conns` (4096), counted with HTTP connections | new connections wait |

Measured on the debug build, with 10,000 idle connections to a persistent
handler:
- each connection takes 29 kB, and no PHP thread;
- a page's `php_server_ws_publish()` reached all 10,000 in 223 ms;
- SIGTERM closed all of them, with code 1001, in 0.6 s.

A message's round trip through a per-event handler takes 0.6 to 0.7 ms on
the same build.

### Not supported yet

- Compression (`permessage-deflate`): the server agrees to no extension.
- WebSockets over HTTP/2 (RFC 8441). Browsers then open their WebSockets
  over HTTP/1.1, which works, over TLS too.
- Timers in a handler, and a `drain` event when a full queue has room again.
  A handler runs only when an event comes; to send on a schedule, have
  something call a page that sends.
- Options for the limits above.
- The Socket.IO and Engine.IO protocols: a Socket.IO client cannot connect.
  A plain `WebSocket`, or any library that speaks plain WebSockets, can.
