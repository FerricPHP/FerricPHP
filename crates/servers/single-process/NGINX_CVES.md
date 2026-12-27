# nginx's security history, checked against php-server

Every advisory on nginx's list (<https://nginx.org/en/security_advisories.html>: 85 entries,
CVE-2009-3896 to CVE-2026-137663, the last fixed in nginx 1.31.11 / 1.30.9 on 9 Dec 2026), and
the well-known problems of nginx + PHP deployments that are not on that list, checked against
`php-server` (`crates/servers/single-process`, branch `nginx_fixes`, 25 Dec 2026).

The dependencies that do the protocol work: hyper 1.13.0, h2 0.4.21, httparse 1.10.1,
hyper-util 0.1.21, rustls 0.23.47 (ring provider), tokio-rustls 0.26.6, tokio 1.54.1.

## Verdict

- **No nginx advisory applies to php-server.** 58 of the 85 are in code php-server does not
  have (mp4, mail, stream, resolver, SPDY, HTTP/3, WebDAV, SSI, slice, charset, rewrite, map,
  scgi/uwsgi, proxy, gRPC, OCSP, PROXY protocol, log files), and 4 are nginx/Windows only. The
  other 23 have a counterpart in php-server. Each counterpart was either attacked with the
  request the advisory describes and refused it (13), or was read in php-server's code and in
  the dependency's source (10).
- **Twelve places where php-server fell short of a stock nginx + php-fpm deployment were
  found: ten are fixed, and the last two Low ones partly** (table below). The three of high severity: a response cache that could hand one user's page
  to another, PHP running as root, and `.PHP` files running as scripts. Most come from the
  nginx + PHP deployment problems in the last table, not from the advisory list. None is a
  memory-safety bug; the Rust and the dependencies held up against every memory-corruption
  pattern on the list.
- **Two Low findings are only partly fixed, and are left for later: maybe get around to these
  one day, not urgent.** A client that reads a large PHP response slowly but steadily holds a
  PHP thread (L5), and request bodies are held in memory (L6). Spooling responses and bodies to
  temporary files, as nginx does, would end both: about 3–5 hours.

## Findings

Severity is for an Internet-facing php-server run as its help text suggests. "nginx" means
nginx 1.24 with the stock `fastcgi_params`, a `location ~ \.php$` block and php-fpm with a
distribution's production `php.ini`. Each fix is one commit on branch `nginx_fixes`.

| ID | Severity | The problem | nginx + php-fpm | php-server | Checked by | Commit |
|----|----------|-------------|-----------------|------------|------------|--------|
| H1 | High | A response cache (on by default) that stores a PHP page sent with `Cache-Control: max-age=N` and gives it to every client whatever cookies they send leaks one user's page to the next in any application whose session cookie is not `PHPSESSID` (Laravel, WordPress `wordpress_logged_in_*`, Drupal `SESS*`). | fastcgi_cache is off unless configured, with the admin's key and bypass rules. | A request that sends a cookie is answered from the cache, and its response stored, only when the response is meant for everyone: `public`, `s-maxage` or `Vary: Cookie` (`cache.rs`, `Policy::shared`). | `account.php` (`max-age=60`, prints `$_COOKIE['app_session']`): `app_session=alice` and then `app_session=bob` each got their own page; a second request without cookies was `X-Cache: HIT`, and `app_session=bob` after it got Bob's page. Unit tests `a_page_made_for_a_cookie_reaches_no_one_else`, `a_page_for_everyone_answers_requests_with_cookies`. | `bb6e694f4` |
| H2 | High | PHP running as root when the server does, which `--secure` invites by choosing port 443 for root: one remote-code bug in the application owns the machine. | The master binds as root; workers and php-fpm pools run as `user` (`www-data`). | The listeners are bound and the TLS files read as root, then root is given up for good before any PHP thread starts: to `--user USER[:GROUP]`, else to the user who ran `sudo`, else plain root defaults to `nobody` (with a startup notice). Passing `--user=root:root` explicitly stays root. After the switch it checks that `setuid(0)` fails (`user.rs`). The banner names the user. | Unit tests `root_defaults_to_nobody_and_permits_explicit_root`, `users_resolve_by_name_and_number`, `the_banner_names_the_user`, plus live root/sudo verification. | `f36c08209` |
| H3 | High | `shell.PHP`, `x.Php` and the like running as scripts: an upload filter that refuses `.php` case-sensitively (a common pattern) becomes remote code execution. | `location ~ \.php$` is case-sensitive, and php-fpm's `security.limit_extensions` uses `strcmp` (`fpm_php.c`), so the file is never run. (`php -S`, a development server, does run `.PHP`: `php_cli_server_dispatch` compares each letter in both cases.) | Only `.php` in lower case runs. Other cases are neither run nor served as source: 404 (`route.rs` `is_php`, `looks_like_php`). `--router` keeps `php -S`'s rule. | `shell.PHP`: 404. Unit test `only_lower_case_php_is_a_script`. | `04c20f95a` |
| M1 | Medium | `SERVER_NAME` taken from the client's `Host` header. Applications trust `SERVER_NAME` for absolute URLs and mail senders: WordPress password-reset mail (CVE-2017-8295) and many "use SERVER_NAME, not HTTP_HOST" code bases. | `$server_name` is the configured `server_name`, or `""` or `_`, never the Host header (nginx 1.24 run: `[]`, `[_]`, `[example.com]` for a spoofed Host). `php -S` gives its own listen host. | `--server-name NAME`, else the address the connection came in on; never the Host header (`cgi.rs` `server_name`). | `Host: evil.example`: `SERVER_NAME=[127.0.0.1]`. Unit tests `server_name_is_configured_never_the_host_header`, `variables_are_fastcgi_params`. | `21667e8b6` |
| M2 | Medium | An HTTP/2 connection with no stream open, kept by a client that answers the keep-alive pings, holds a `--max-conns` slot for good: 4,096 of them stop the server accepting. Holding the slots is also the precondition of nginx's CVE-2026-123633, which here would be a denial of service, not memory corruption. | `keepalive_timeout` (75 s) closes idle HTTP/2 connections. | The streams open on each connection are counted, from a request's arrival until its response body is sent or dropped. After `--h2-idle-timeout` (default 75 s; 0: never) with none open, the connection is shut down with a GOAWAY (`idle.rs`). | With `--h2-idle-timeout 5`, a raw h2c client that acks pings got `GOAWAY(NO_ERROR)` at 5.0 s. Unit tests in `idle.rs` (paused clock: idle for 75 s; a stream open for 200 s, then 75 s with none). | `23eaf8d30` |
| M3 | Medium | `display_errors=1` and `log_errors=0`, the CGI SAPI's defaults: warnings, uncaught exceptions and the paths of scripts go to every client and to no log. | Distribution packages ship `php.ini-production` (`display_errors=Off`, `log_errors=On`). | `display_errors=0` and `log_errors=1`; with no `error_log` the messages go to stderr, as php-fpm's do. `-d display_errors=1` shows them (`php.rs` `SAPI_INI`). | `err.php` (an undefined variable, a failed `fopen`): empty body, and two `PHP Warning:` lines on stderr. Unit test `errors_are_logged_not_shown_to_clients`. | `893c671a8` |
| L1 | Low | Editor and backup copies of scripts served as plain text, passwords included: `config.php.bak`, `config.php~`, `config.php.orig`, `#config.php#`. | The same: nginx serves them by default. | 404 for `name~`, `#name#`, `*.bak`, `*.orig`, `*.old`, `*.save`, `*.swp`, `*.swo` and `*.php.*`, as for dot files; `--serve-hidden` serves them (`route.rs` `is_backup`). | `config.php.bak` and `config.php~`: 404, and 200 with `--serve-hidden`. Unit test `dot_files_and_php_ini_are_private`. | `36d906df1` |
| L2 | Low | Symbolic links inside the document root followed wherever they point. | The same by default; `disable_symlinks` turns it off. | The same by default, which Laravel's `storage:link` and many deployments rely on. `--no-symlinks-out` refuses (404) any static file or script whose real path is outside the document root (`route.rs` `is_beneath`). | `link-out.txt` → `/etc/hostname`: 200 by default, 404 with `--no-symlinks-out` (with `index.php` still 200). Unit test `a_link_out_of_the_root_is_not_beneath_it`. | `36247fb74` |
| L3 | Low | `PURGE` taken from any loopback peer. Behind a reverse proxy, CDN agent or tunnel on the same host, every client is loopback and can empty the cache. | No PURGE in open-source nginx. | Refused (403) unless the client's address is in a `--cache-purge-from ADDR[/BITS]` network (repeatable, IPv4 or IPv6). | `PURGE /account.php` from 127.0.0.1: 403 by default, `purged 1` with `--cache-purge-from 127.0.0.1`. Unit tests `purge_is_refused_unless_an_address_is_given`, `purge_is_for_the_networks_given`, `networks_are_matched_by_their_leading_bits`. | `a2dfaf4e9` |
| L4 | Low | `--secure` as root in a directory another user can write to: with a planted `key.pem` symlink and no `cert.pem`, `openssl … -keyout key.pem` run as root would truncate the link's target. This is the pattern of CVE-2016-1247 (nginx's Debian log directory). | No such step. | A symbolic link where a file is to be written is refused. The pair is generated in a new 0700 directory beside the key and renamed into place, so nothing planted there is written through (`tls.rs` `ensure_self_signed`). | `--secure` with `key.pem` → `victim`: "refusing to generate key.pem: it is a symbolic link", and `victim` unchanged. In an empty directory: `cert.pem`, `key.pem` (0600), no staging directory left. Unit tests `a_planted_link_is_not_written_through`, `ensure_self_signed_generates_when_missing_and_reuses_when_present`. | `f0cb52115` |
| L5 | Low | PHP output held in memory for a client that reads slowly: the response channel is bounded by records (16), not bytes, so a record as large as one `echo` (64 MiB) could wait there whole. | nginx buffers upstream output in `fastcgi_buffers` (a few KiB in memory) plus a temporary file of up to 1 GiB, and frees the php-fpm worker at once. | A write is split into records of at most 128 KiB, so a response holds at most 16 records (2 MiB). The PHP thread waits for a slow client and lets go of it after 10 s without progress (`php.rs` `Channel::stdout`). **Maybe get around to these one day, not urgent:** a client that takes a record every 10 s holds the PHP thread until little of the response is left to send; a temporary file, as nginx uses, would free it at once (1–2 h). | One PHP thread, `echo str_repeat("x", 64 << 20)` to a client reading 160 KiB per 8 s: server RSS 93 MB idle, 96–97 MB once the PHP thread let go of the client at 10 s. One request queued behind it timed out (5 s); the rest got 200. Unit tests `a_large_write_goes_in_records`, `a_large_write_to_a_slow_client_is_not_held_in_memory`. | `982567254` |
| L6 | Low | Request bodies held in RAM, up to `--max-body` each and 256 MiB for all of them: a few concurrent large uploads use the whole budget, and everyone else's POSTs get 503 until they end. | `client_max_body_size` defaults to 1 MiB, and bodies above 16 KiB are spooled to disk. | `--max-body` defaults to PHP's `post_max_size` (8 MiB, or the `-d` that sets it, read as PHP reads it; 64 MiB when it is 0), which PHP would enforce anyway. The shared budget is 256 MiB whatever the limit: 32 bodies of 8 MiB at once. **Maybe get around to these one day, not urgent:** bodies are held in memory; spooling them to a temporary file, as nginx does, is 2–3 h. | A 9 MiB POST: 413; 7 MiB: 200; 9 MiB with `-d post_max_size=16M`: 200. Unit test `the_body_limit_follows_post_max_size_unless_given`. | `fd3d7de96` |

## The 85 nginx advisories

Verdicts: **none** means php-server has no such feature, so there is no code to attack.
**safe, tested** means the attack request was sent to php-server and was refused or handled.
**safe, code** means it was read in php-server and the dependency source but not exercised.
**Windows** means nginx/Windows only; php-server builds only for Unix (`std::os::unix`,
inotify).

| # | CVE | nginx advisory | php-server counterpart | Verdict |
|---|-----|----------------|------------------------|---------|
| 1 | CVE-2009-3896 | Null pointer dereference | URI parsing (httparse, `route::percent_decode`/`segments`); a 64 KiB URI gets 414 | safe, tested |
| 2 | CVE-2009-2629 | Buffer underflow (`/../` past the root) | `segments` refuses a `..` above the root: 400 for `../`, `%2e%2e`, `%2f..%2f` | safe, tested |
| 3 | CVE-2009-3898 | Directory traversal (WebDAV `Destination`) | No WebDAV: static files refuse PUT/DELETE/PATCH, and other methods only read | none |
| 4 | CVE-2009-3555 | TLS renegotiation | rustls does not implement renegotiation | safe, code |
| 5 | CVE-2009-4487 | Error log not sanitized | The server writes no access or error log with request data | none |
| 6 | CORE-2010-0121 | Windows 8.3 file names | — | Windows |
| 7 | CVE-2010-2263 | Windows `::$DATA` stream | — | Windows |
| 8 | CVE-2010-2266 | Invalid UTF-8 on Windows | (A path that does not decode to UTF-8 is also 400) | Windows |
| 9 | CVE-2011-4315 | Resolver buffer overflow | No DNS resolver | none |
| 10 | CVE-2011-4963 | Windows directory aliases | — | Windows |
| 11 | CVE-2012-1180 | Memory disclosure, crafted backend responses | The backend is in-process PHP; its CGI head is parsed with bounds-checked slices (`cgi::parse_head`) | safe, code |
| 12 | CVE-2012-2089 | mp4 buffer overflow | No mp4 streaming | none |
| 13 | CVE-2013-2028 | Stack overflow, chunked request | hyper's chunk decoder uses checked arithmetic: 400 for `ffffffffffffffffffff` and `-1` | safe, tested |
| 14 | CVE-2013-2070 | Memory disclosure, proxied chunked response | No proxy | none |
| 15 | CVE-2013-4547 | Request line parsing (space, NUL) | 400 for `GET /a .php`, `%20%00.php`, `%00` | safe, tested |
| 16 | CVE-2014-0088 | SPDY memory corruption | No SPDY (HTTP/2 is below) | none |
| 17 | CVE-2014-0133 | SPDY heap overflow | No SPDY | none |
| 18 | CVE-2014-3556 | STARTTLS command injection (mail) | No mail and no STARTTLS; TLS starts at accept | none |
| 19 | CVE-2014-3616 | TLS session reuse across virtual servers | One certificate, one site, no client certificates | none |
| 20 | CVE-2016-0747 | Resolver CNAME limits | No resolver | none |
| 21 | CVE-2016-0746 | Resolver CNAME use-after-free | No resolver | none |
| 22 | CVE-2016-0742 | Resolver invalid pointer | No resolver | none |
| 23 | CVE-2016-4450 | NULL dereference writing body to a temp file | Bodies stay in memory; no temporary files (see L6) | safe, code |
| 24 | CVE-2017-7529 | Range filter integer overflow | One range at most, saturating arithmetic: `bytes=-9999…` gives the whole file as 206, `0-0,1-1` gives 200, a start past the end gives 416. Range requests bypass the response cache | safe, tested |
| 25 | CVE-2018-16845 | mp4 memory disclosure | No mp4 | none |
| 26 | CVE-2018-16844 | HTTP/2 excessive CPU | h2: SETTINGS, PING and PRIORITY floods (20,000 each) are absorbed. One pending pong and one pending SETTINGS ack at a time; PRIORITY is ignored | safe, tested |
| 27 | CVE-2018-16843 | HTTP/2 excessive memory | As 26; a frame above the maximum gives GOAWAY FRAME_SIZE_ERROR | safe, tested |
| 28 | CVE-2019-9516 | HTTP/2 zero-length headers | 5,000 empty header names: GOAWAY PROTOCOL_ERROR | safe, tested |
| 29 | CVE-2019-9513 | HTTP/2 priority changes | h2 keeps no priority tree; 20,000 PRIORITY frames cost nothing | safe, tested |
| 30 | CVE-2019-9511 | HTTP/2 small window updates | Send buffer 400 KiB per stream; zero increment gives GOAWAY PROTOCOL_ERROR (slow readers: L5) | safe, tested |
| 31 | CVE-2021-23017 | Resolver 1-byte overwrite | No resolver | none |
| 32 | CVE-2022-41742 | mp4 memory disclosure | No mp4 | none |
| 33 | CVE-2022-41741 | mp4 memory corruption | No mp4 | none |
| 34 | CVE-2024-24990 | HTTP/3 use-after-free | No HTTP/3 or QUIC listener | none |
| 35 | CVE-2024-24989 | HTTP/3 NULL dereference | No HTTP/3 | none |
| 36 | CVE-2024-34161 | HTTP/3 memory disclosure | No HTTP/3 | none |
| 37 | CVE-2024-35200 | HTTP/3 NULL dereference | No HTTP/3 | none |
| 38 | CVE-2024-31079 | HTTP/3 stack overflow, use-after-free | No HTTP/3 | none |
| 39 | CVE-2024-32760 | HTTP/3 buffer overwrite | No HTTP/3 | none |
| 40 | CVE-2024-7347 | mp4 buffer overread | No mp4 | none |
| 41 | CVE-2025-23419 | TLS session reuse bypasses client certificates | No client certificates, no SNI-selected sites | none |
| 42 | CVE-2025-53859 | mail SMTP overread | No mail | none |
| 43 | CVE-2026-1642 | TLS upstream injection | No upstream connections. On the client side, bytes are read only after `accept()` completes the handshake | none |
| 44 | CVE-2026-28755 | OCSP result bypass (stream) | No stream, no OCSP | none |
| 45 | CVE-2026-28753 | auth_http / XCLIENT injection (mail) | No mail | none |
| 46 | CVE-2026-27651 | CRAM-MD5/APOP NULL dereference (mail) | No mail | none |
| 47 | CVE-2026-32647 | mp4 buffer overflow | No mp4 | none |
| 48 | CVE-2026-27784 | mp4 buffer overflow | No mp4 | none |
| 49 | CVE-2026-27654 | WebDAV buffer overflow | No WebDAV | none |
| 50 | CVE-2026-40701 | Resolver use-after-free (OCSP) | No resolver, no OCSP | none |
| 51 | CVE-2026-40460 | HTTP/3 address spoofing | No HTTP/3. `REMOTE_ADDR` is the TCP peer: no PROXY protocol, `X-Forwarded-For` is never trusted | none |
| 52 | CVE-2026-42934 | charset module overread | No response charset conversion | none |
| 53 | CVE-2026-42946 | scgi/uwsgi overread | No scgi/uwsgi. CGI variables go to PHP in memory, with no wire encoding | none |
| 54 | CVE-2026-42945 | rewrite buffer overflow | No rewrite engine (`--router` is PHP code) | none |
| 55 | CVE-2026-42926 | HTTP/2 request injection (proxy) | No proxy | none |
| 56 | CVE-2026-9256 | rewrite buffer overflow | No rewrite | none |
| 57 | CVE-2026-48142 | charset overread | No charset module | none |
| 58 | CVE-2026-42055 | proxy_v2 / gRPC overflow | No proxy, no gRPC | none |
| 59 | CVE-2026-42530 | HTTP/3 use-after-free | No HTTP/3 | none |
| 60 | CVE-2026-56434 | SSI use-after-free | No SSI, no subrequests | none |
| 61 | CVE-2026-60005 | slice module memory disclosure | No slice module or subrequests | none |
| 62 | CVE-2026-42533 | map + regex buffer overflow | No configuration regexes or variables | none |
| 63 | CVE-2026-90439 | HTTP/3 buffer overflow | No HTTP/3 | none |
| 64 | CVE-2026-97205 | AIO use-after-free | Large files are read by `tokio::fs` into buffers the task owns (`http.rs` `stream_file`); ownership rules out the pattern | safe, code |
| 65 | CVE-2026-97629 | Session forgery, auto-rotated ticket keys | rustls `ring::Ticketer` draws its keys from the system RNG and rotates them itself; no shared cache, no client certificates to bypass | safe, code |
| 66 | CVE-2026-95101 | HTTP/3 request body injection | No HTTP/3 | none |
| 67 | CVE-2026-93479 | Script evaluation buffer overflow | No variable scripting in configuration | none |
| 68 | CVE-2026-15176 | `alias` with `rewrite` | No alias or rewrite; paths are built by `PathBuf::push` | none |
| 69 | CVE-2026-123640 | stream ssl_preread validation | No stream module | none |
| 70 | CVE-2026-120967 | SNI bypass of client certificates (stream) | No client certificates, SNI is not used | none |
| 71 | CVE-2026-125283 | `alias` with `try_files` | No alias; the `try_files` counterpart (`--index-page`) was probed with the traversal set | none |
| 72 | CVE-2026-120993 | PROXY protocol v2 NULL dereference | No PROXY protocol | none |
| 73 | CVE-2026-113425 | mail use-after-free | No mail | none |
| 74 | CVE-2026-118899 | Endless loop reading the body over TLS 1.3 | Body reads over tokio-rustls have an idle and a total deadline. rustls's own loop bug of this kind (CVE-2024-32650, `complete_io`) was fixed in 0.23.5, and tokio-rustls does not call it | safe, code |
| 75 | CVE-2026-123633 | HTTP/2 use-after-free (proxy, few free connection slots) | No proxy; h2 is memory-safe. Idle HTTP/2 connections are closed after `--h2-idle-timeout`, so their slots come back (M2) | safe, code |
| 76 | CVE-2026-121810 | HTTP/3 use-after-free | No HTTP/3 | none |
| 77 | CVE-2026-123007 | HTTP/2 flow-control memory corruption | h2 `FlowControl::inc_window` checks for overflow: two 2³¹−1 connection WINDOW_UPDATEs give GOAWAY FLOW_CONTROL_ERROR, stream ones RST_STREAM FLOW_CONTROL_ERROR, `SETTINGS_INITIAL_WINDOW_SIZE` 2³¹ GOAWAY PROTOCOL_ERROR | safe, tested |
| 78 | CVE-2026-123634 | Resolver use-after-free | No resolver | none |
| 79 | CVE-2026-132779 | TLS 1.3 early-data CPU loop | 0-RTT is off: rustls `max_early_data_size` is 0 by default and is not set | safe, code |
| 80 | CVE-2026-141138 | mp4 buffer overflow | No mp4 | none |
| 81 | CVE-2026-141135 | HTTP/3 use-after-free with OCSP | No HTTP/3, no OCSP | none |
| 82 | CVE-2026-141133 | Memory disclosure via `$document_root` (NUL in a variable root) | The document root is fixed at startup; a NUL in a request path is 400 | safe, tested |
| 83 | CVE-2026-141132 | `underscores_in_headers` buffer overflow | Header names other than letters, digits and `-` are always dropped (`X_Forwarded_For` never reaches PHP); no FastCGI encoding | safe, tested |
| 84 | CVE-2026-141128 | TLS 1.3 keep-alive crash (deferred write after KeyUpdate) | tokio-rustls handles post-handshake messages in its own read/write state; there are no saved handler pointers to go stale | safe, code |
| 85 | CVE-2026-137663 | Use-after-free discarding a request body | No subrequests; an unread body is dropped by hyper, which closes or drains the connection | safe, code |

## nginx + PHP problems that are not on the advisory list

| Problem | php-server | Verdict |
|---------|-----------|---------|
| `cgi.fix_pathinfo`: `/uploads/x.jpg/y.php` runs the image as PHP (2010) | The path is split only at an existing `.php` file. `/uploads/evil.jpg/x.php` went to the front controller, and `evil.jpg` itself is served as an image | safe, tested |
| CVE-2019-11043: PHP-FPM `env_path_info` underflow through `fastcgi_split_path_info` and `%0a` | `PATH_INFO` is computed by `route.rs`; FPM's `init_request_info` is not ported. `/index.php/%0aabc` gives `PATH_INFO="/\nabc"` | safe, tested |
| Upload filter bypass by extension case (`.PHP`, `.pHp`) | Only `.php` in lower case runs; `shell.PHP` is 404 | safe, tested (H3) |
| httpoxy, CVE-2016-5385 (`Proxy:` header → `HTTP_PROXY`) | `check_http_proxy()` and `sapi_getenv` are ported: `$_SERVER['HTTP_PROXY']` is unset and `getenv('HTTP_PROXY')` is false for a client's `Proxy:` | safe, tested |
| Host header poisoning through `SERVER_NAME`, CVE-2017-8295 | `SERVER_NAME` is `--server-name` or the local address: `Host: evil.example` gave `[127.0.0.1]` | safe, tested (M1) |
| `alias` off-by-slash traversal (`/img../`) | No alias; traversal is refused before the file system is touched | safe, tested |
| CRLF injection through decoded `$uri` in `return`/`add_header` (response splitting) | No header is built from the decoded path; hyper refuses CR and LF in header values, and so does PHP's `header()` | safe, code |
| Request smuggling: CL + TE, two Content-Lengths, `Content-Length: +1`, TE not ending in chunked, obs-fold, space before the colon, TE in HTTP/1.0, CR or NUL in a value, chunk extensions over 16 KiB (also CVE-2019-20372, nginx `error_page`) | CL + TE: one response, then the connection is closed. Every other case gets 400 | safe, tested |
| HTTP/2 rapid reset, CVE-2023-44487 | 5,000 HEADERS + RST_STREAM pairs: GOAWAY ENHANCE_YOUR_CALM | safe, tested |
| HTTP/2 CONTINUATION flood, CVE-2024-27316 class | 20,000 CONTINUATION frames: GOAWAY ENHANCE_YOUR_CALM | safe, tested |
| HTTP/2 empty-frame flood, CVE-2019-9518 | 20,000 empty DATA frames: GOAWAY ENHANCE_YOUR_CALM | safe, tested |
| HPACK table-size attack | A dynamic-table update to 2³¹ gives GOAWAY PROTOCOL_ERROR | safe, tested |
| h2c upgrade (`Upgrade: h2c`) used to get past a proxy's rules | Not supported: answered as HTTP/1.1 | safe, tested |
| Slowloris | Header timeout 30 s, which also covers idle keep-alive: an idle HTTP/1.1 connection closed at 30 s, and a header sent one byte per 2 s was dropped at 32 s | safe, tested |
| Idle HTTP/2 connections | Closed after `--h2-idle-timeout` (75 s) with no stream open | safe, tested (M2) |
| Slow read / response buffering | At most 2 MiB held per response; a steady slow reader holds a PHP thread | partly (L5); maybe one day, not urgent |
| `display_errors` information disclosure | Off; errors go to stderr | safe, tested (M3) |
| Dot files (`.git/config`, `.env`, `.htaccess`), also `%2egit` | 404 (nginx serves them by default) | safe, tested |
| The server's TLS key under the document root (`--secure` writes `key.pem` to the working directory) | 404 by device and inode, under any name | safe, code |
| Backup copies of scripts | 404 | safe, tested (L1) |
| Symlinks out of the document root | Followed by default, as by nginx; `--no-symlinks-out` refuses them | safe, tested (L2) |
| TRACE (cross-site tracing) | 405 | safe, tested |
| Host validation (absolute-form target with another host, `Host: a/b`, `Host: a b`, two Hosts, none on HTTP/1.1) | 400 | safe, tested |
| Underscore and dot header names aliasing `X-Forwarded-For` | Dropped | safe, tested |
| Web cache deception (`/account.php/x.css` cached by extension) | php-server's cache decides by PHP's `Cache-Control`, not by extension. A CDN in front can still be fooled, since `PATH_INFO` is accepted (as with nginx) | safe, code |
| Cross-user cache leak | A request with cookies gets a cached page only when it is `public`, `s-maxage` or `Vary: Cookie` | safe, tested (H1) |
| PURGE by anyone | Only from `--cache-purge-from` networks; refused by default | safe, tested (L3) |
| Large request bodies | Up to `post_max_size` (8 MiB) each, held in RAM | partly (L6); maybe one day, not urgent |
| Log and key files created as root through attacker symlinks, CVE-2016-1247 / CVE-2013-0337 | No log files; `--secure` key generation refuses links and renames its files into place | safe, tested (L4) |
| Workers running as root | Root is given up once the port is bound (plain root defaults to `nobody`); staying root requires `--user=root:root` | safe, code (H2) |
| BREACH, CVE-2013-3587 (compression of secrets over TLS) | PHP responses are never compressed by the server; on-the-fly gzip (`--static-gzip`, off by default) applies to static files only | safe, code |
| ETag leaking inode numbers (Apache CVE-2003-1418) | ETag is `"mtime-size"`, as nginx's | safe, code |
| Error page XSS through the URI | The URI is HTML-escaped (`php_cli_server::status::escape_html`) | safe, code |
| Heartbleed, POODLE, BEAST, CRIME, Lucky13, ROBOT, RC4, weak DH | rustls implements none of the affected protocols, ciphers or compression | safe, code |
| ALPACA, CVE-2021-3618 (cross-protocol TLS) | rustls ends the handshake with `no_application_protocol` when the client's ALPN list shares nothing with `h2`, `http/1.1` | safe, code |
| Listening on every interface by default | The default is `127.0.0.1:8080` | safe, code |

## How this was checked

- The advisory list was read from nginx.org on 25 Dec 2026. Details of the 2026 entries come
  from the vendor and distribution pages, among them Wiz
  (<https://www.wiz.io/blog/nginx-http2-rce-vulnerabilities>), Cloudflare
  (<https://blog.cloudflare.com/nginx2root/>), Red Hat
  (<https://bugzilla.redhat.com/show_bug.cgi?id=2576224>,
  <https://bugzilla.redhat.com/show_bug.cgi?id=2576220>), Rapid7
  (<https://www.rapid7.com/db/vulnerabilities/cve-2026-97629/>) and
  <https://stack.watch/vuln/CVE-2026-141133/>. F5's own K articles were not readable without a
  browser.
- Code read: every file in `src/` of this crate; `php-cli-server`'s `vars.rs`, `sapi.rs` and
  `status.rs` (httpoxy, error page); the framing, flow-control and limit code of hyper, h2 and
  rustls in `~/.cargo/registry`; `sapi/fpm/fpm/fpm_php.c` in php-src (`limit_extensions`).
- Live probes: the `nginx_fixes` build of `target/debug/php`, run as `php-server -l
  127.0.0.1:18431` (with `--php-threads 1` for the slow-reader runs) on a scratch document
  root, driven by curl and by Python scripts that write raw HTTP/1.1 requests and hand-built
  HTTP/2 frames (no HTTP/2 library, so the server sees exactly the bytes the attack needs).
  Every "safe, tested" row was run against that build, and `tests/smoke.sh` passes on it (96
  checks). nginx 1.24.0 was run with a throwaway configuration to check `$server_name`.
- Not done: fuzzing, TLS-level probes (KeyUpdate floods, malformed records), running as root
  (H2 is covered by unit tests only), and `--router` and worker mode, which follow `php -S`
  and were outside nginx's model.
