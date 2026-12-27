# FerricPHP CVE Register

This file tracks upstream PHP (`php/php-src`) security advisories (`CVE-*` / `GHSA-*`) and records their audited status in FerricPHP.

Because FerricPHP is a clean-room Rust implementation of PHP rather than a fork of C `php-src`, upstream CVEs fall into distinct categories: C memory-safety bugs (use-after-free, heap buffer over-reads, double-frees, `longjmp` corruption) are generally prevented structurally by Rust, whereas protocol, escaping, validation, and algorithmic DoS bugs must be checked and fixed independently.

> **Upstream reference:** `php/php-src` publishes advisories at [github.com/php/php-src/security/advisories](https://github.com/php/php-src/security/advisories) and in each release branch's `NEWS` file.  
> **Last audited against upstream:** `2026-12-27` (all 98 advisories GitHub lists, through PHP `8.6.1` / `8.5.14` / `8.4.29` / `8.3.38` / `8.2.37`; re-audited after replacing the C engines with Rust implementations).

## Status Legend

| Status | Meaning |
|---|---|
| **`open`** | Confirmed applicable/vulnerable in FerricPHP; patch pending. |
| **`needs-review`** | Partially mitigated or requires targeted verification across SAPIs/code paths. |
| **`fixed`** | Applicable issue fixed in FerricPHP (with code reference / regression test). |
| **`not-vulnerable (rust)`** | Upstream C vulnerability (e.g. UAF, OOB read/write, double-free, `longjmp`, stale ZTS state) does not exist in FerricPHP due to Rust memory safety or design. |
| **`not-applicable`** | Component, extension, platform, or artifact is not shipped by FerricPHP. |

Evidence in the notes column: **Test** names a test that runs the advisory's input and passes on the release build (the php-src `.phpt` results are verified against `27-DEC-2026.full-test-run.log` and post-hardening targeted runs). **Audited** means the code was read against the C fix, and, where noted, a proof of concept gave the same output as C PHP; no test in the repo replays it yet.

## Summary (every php-src GitHub advisory, February 2023 to December 2026)

GitHub lists 98 published advisories for `php/php-src`, the first from February 2023; all 98 are below.

| Upstream Batch | Total | `open` | `needs-review` | `fixed` | `not-vulnerable (rust)` | `not-applicable` |
|---|---:|---:|---:|---:|---:|---:|
| 2026-12-17 (`8.6.1`, `8.5.14`, `8.4.29`, `8.3.38`, `8.2.37`) | 15 | 0 | 0 | 10 | 2 | 3 |
| 2026-11-19 (`8.6.0`, `8.5.13`, `8.4.28`, `8.3.37`, `8.2.36`) | 17 | 0 | 0 | 8 | 9 | 0 |
| 2026-10-21 | 2 | 0 | 0 | 1 | 1 | 0 |
| 2026-09-24 | 12 | 0 | 0 | 4 | 7 | 1 |
| 2026-07-30 | 2 | 0 | 0 | 1 | 0 | 1 |
| 2026-07-02 | 2 | 0 | 0 | 1 | 1 | 0 |
| 2026-05-07 | 8 | 0 | 0 | 4 | 3 | 1 |
| 2025-12-18 | 4 | 0 | 0 | 2 | 2 | 0 |
| 2025-07-03 | 3 | 0 | 0 | 1 | 1 | 1 |
| 2025-03-13 | 7 | 0 | 0 | 6 | 1 | 0 |
| 2024 | 18 | 0 | 0 | 9 | 3 | 6 |
| 2023 | 5 | 0 | 0 | 4 | 1 | 0 |
| Under "Earlier Notable" (GHSA-x692, GHSA-74r9, GHSA-m33r) | 3 | 0 | 0 | 2 | 1 | 0 |
| **Total** | **98** | **0** | **0** | **53** | **32** | **13** |

Of the 85 entries that apply (`fixed` or `not-vulnerable (rust)`), 74 name a passing test. The 11 that rest on an audit alone: CVE-2026-129438, CVE-2026-7568, CVE-2025-6491 and CVE-2025-14181 (their php-src tests need multi-gigabyte inputs and are not run); CVE-2026-129291, CVE-2026-127960 and CVE-2026-109618 (no php-src test, and no unit test reaches them); CVE-2026-7263, CVE-2024-8927, CVE-2024-2408 and CVE-2023-3247 (no php-src test; checked against C's output or code by hand).

Of the 32 `not-vulnerable (rust)` entries, 26 name a passing test. The other 6 rest on an audit of the code: CVE-2026-129291 (the FPM event loop), CVE-2026-127960 (a quadratic-time pattern) and CVE-2026-109618 (the out-of-memory path) have no php-src test and no unit test; CVE-2026-7568, CVE-2025-6491 and CVE-2025-14181 have php-src tests that need multi-gigabyte inputs and are not run.

---

## 2026-12-17 Release (`8.6.1`, `8.5.14`, `8.4.29`, `8.3.38`, `8.2.37`)

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2026-128988 | GHSA-8w5p-3fr7-83xp | CRITICAL | `ext-standard` | `fixed` | `escape_cmd_with` / `escape_arg_with` in [`crates/php-stdmisc/src/exec.rs`](crates/php-stdmisc/src/exec.rs) port upstream `7c60ed3bb20`: a multibyte character holding a byte the shell reads as syntax is escaped byte by byte (`mb_has_syntax`), an impossible one is dropped (`mb_is_bogus`), and an empty quoted string keeps a lead byte or a digit from joining the escape (`cmd_sync`, `split_digit`). Test: unit tests in that file replay the upstream cases; `ext/standard/tests/general_functions/ghsa-wxf2-5vpc-9r32{,-output,-utf8,-bash,-reverse,-reverse-gb18030}.phpt` pass where the `zh_CN.GBK` / `zh_CN.GB18030` locales exist (without them they skip, as under C PHP). |
| CVE-2026-151070 | GHSA-2pc2-jj6q-5rph | CRITICAL | `ext-mysqlnd` | `fixed` | `mb_charlen(CharLen::Gb18030, ..)` in [`crates/php-mysqlnd/src/charset.rs`](crates/php-mysqlnd/src/charset.rs) returns 2 for every `gb18030` lead byte (upstream `af41f331a23`), so `escape_slashes` escapes a lead byte that starts no valid character instead of leaving it to swallow the backslash added before a quote. Test: unit test `escape_gb18030_broken_lead_byte_is_escaped`; `ext/pdo_mysql/tests/ghsa-2pc2-jj6q-5rph.phpt` passes (the mysqli twin skips: MariaDB has no `gb18030` for `SET NAMES`). |
| CVE-2026-150739 | GHSA-2cjx-4p9f-p5vq | HIGH | `ext-date` | `fixed` | `TzInfo::transitions_with_stop` in [`crates/php-date/src/tz/mod.rs`](crates/php-date/src/tz/mod.rs) ports upstream `192115f55f4`: the POSIX-rule years start at the requested begin year rather than at the last stored transition, the year counter cannot overflow, and the walk stops once the caller reports a pending `memory_limit` violation ([`crates/php-ext-date/src/timezone.rs`](crates/php-ext-date/src/timezone.rs)). Test: `ext/date/tests/timezone_transitions_get_{extreme_period,near_max}.phpt` pass. |
| CVE-2026-150728 | GHSA-8mvj-9vcm-2r68 | MEDIUM | `ext-session` | `fixed` | `FilesHandler::path_for` in [`crates/php-session/src/files.rs`](crates/php-session/src/files.rs) rejects a session ID that fails `valid_key` before it builds any path (upstream `8d80d694eba`), so `validate_sid`, `key_exists`, `update_timestamp` and `destroy` no longer stat or unlink outside `save_path`. Test: `ext/session/tests/GHSA-8mvj-9vcm-2r68{,-cookie,-destroy}.phpt` pass. |
| CVE-2026-151055 | GHSA-m3cq-rxj5-32q9 | MEDIUM | `ext-soap` | `fixed` | The attribute fix-up in [`crates/php-soap/src/schema.rs`](crates/php-soap/src/schema.rs) rejects a self-referential or cyclic `ref` chain (upstream `12f967b634d`) instead of recursing. Test: `ext/soap/tests/GHSA-m3cq-rxj5-32q9{,-ref,-server}.phpt` pass, in the phpt runner and in the crate's own suite ([`crates/php-soap/tests/phpt.rs`](crates/php-soap/tests/phpt.rs)). |
| CVE-2026-151056 | GHSA-2j6r-mvv5-p6pf | MEDIUM | `ext-soap` | `fixed` | `check_fixup_depth` in [`crates/php-soap/src/schema.rs`](crates/php-soap/src/schema.rs) caps the `xsd:group` / `xsd:attributeGroup` fix-up at `SOAP_MAX_XML_DEPTH` and fails with "Parsing Schema: nesting level too deep" (upstream `76dfbba2f65`). Test: `ext/soap/tests/GHSA-2j6r-mvv5-p6pf{,-attrgroup}.phpt` pass, in the phpt runner and in the crate's own suite. |
| CVE-2024-8928 | GHSA-626f-5vcj-8h2p | HIGH | `engine` (SAPIs) | `fixed` | Every SAPI deletes the request's uploaded files when the request startup fails (out of memory, a fatal error, a client that is gone): CGI/FastCGI/FPM in [`crates/php-cli/src/cgi/request.rs`](crates/php-cli/src/cgi/request.rs), `php -S` (`cleanup_uploads` in [`crates/php-cli-server/src/sapi.rs`](crates/php-cli-server/src/sapi.rs)) and mod_php (`RequestScopeGuard` in [`crates/php-sapi-apache2/src/request.rs`](crates/php-sapi-apache2/src/request.rs)); temporary files are also unlinked before a hard `memory_limit` exit (`track_temp_file` in [`crates/php-memlimit/src/lib.rs`](crates/php-memlimit/src/lib.rs)). Test: `tests/basic/GHSA-626f-5vcj-8h2p{,_hard_memory_limit}.phpt` and `sapi/fpm/tests/ghsa-626f-5vcj-8h2p-client-abort{,-urlencoded}.phpt` pass; `_hard_timeout.phpt` skips (it is for non-ZTS builds, and `PHP_ZTS` is true here). |
| CVE-2026-150690 | GHSA-846w-7xwm-8x7c | MEDIUM | `ext-opcache` | `fixed` | The shared hash table in [`crates/php-opcache/src/shm.rs`](crates/php-opcache/src/shm.rs) follows upstream `6b6b3980094` (GH-24319): an entry's kind (direct or indirect) and its value are one tagged word published by a single atomic store, so a reader that holds no lock never sees one without the other. Test: `ext/opcache/tests/gh24319_{001,002}.phpt` pass. |
| CVE-2026-151113 | GHSA-6mvj-rw88-vq2q | CRITICAL | `sapi-apache2handler` | `fixed` | Upstream `4d95c49ba64` is ported to mod_php ([`crates/php-sapi-apache2/csrc/mod_phprust.c`](crates/php-sapi-apache2/csrc/mod_phprust.c), [`crates/php-sapi-apache2/src/request.rs`](crates/php-sapi-apache2/src/request.rs)): an `ErrorDocument` (or `mod_cache` redirect) that Apache raises while a PHP request is active is deferred until that request has ended (`php_apache_defer_request`, the `PHP_RESPONSE` / `PHP_REQUEST_ERROR` / `PHP_DEFERRED_REQUEST` output filters) instead of re-entering the handler. Rust rules out the use-after-free, but before the port the re-entry was wrong all the same: 10 of the 20 upstream Apache tests failed, one with a `RefCell already borrowed` panic. Test: `sapi/apache2handler/tests/ghsa-6mvj-rw88-vq2q-{body-script,body-startup,cache,header,late-body}.phpt`, `include-ssi-virtual.phpt`, `internal-filter-names.phpt` and `virtual-client-disconnect.phpt` pass (run with `TEST_APACHE_MODULE`, `TEST_APACHE_MPM=prefork`). |
| CVE-2026-150630 | GHSA-q3c8-9r63-7m6r | CRITICAL | `sapi-apache2handler` | `fixed` | Upstream `cebb1f92c0f` is ported: a script included through `virtual()` or an SSI sub-request runs with `Vm::execute_script_as_include` ([`crates/php-vm/src/include.rs`](crates/php-vm/src/include.rs)), and a fatal error in it ends the including request too (`ScriptEnd::BailoutRunning`, `RequestCtx::resume_bailout` in [`crates/php-sapi-apache2/src/request.rs`](crates/php-sapi-apache2/src/request.rs)) instead of resuming it. No memory is corrupted in Rust, but before the port the including script went on after the fatal error. Test: `sapi/apache2handler/tests/{virtual-fatal-error,virtual-fatal-variables,include-ssi-fatal-error,include-ssi-compile-error}.phpt` pass; [`crates/php-vm/tests/script_as_include.rs`](crates/php-vm/tests/script_as_include.rs) covers the VM side. |
| CVE-2026-150185 | GHSA-m3cg-vcm6-v2vc | HIGH | `ext-standard` | `not-vulnerable (rust)` | C kept a `mbstate_t` in process state, so a pending multibyte lead byte from one request or thread leaked into the next `mblen` call. [`crates/php-stdmisc/src/sys.rs`](crates/php-stdmisc/src/sys.rs) makes a fresh zeroed `mbstate_t` on the stack for each call. Test: `ext/standard/tests/general_functions/ghsa-m3cg-vcm6-v2vc.phpt` passes; `-hang.phpt` needs the `zh_CN.GBK` locale and skips without it, as under C PHP. |
| CVE-2026-151083 | GHSA-588p-2r25-9crr | MEDIUM | `ext-mysqlnd` | `not-vulnerable (rust)` | `parse_greeting_inner` and `parse_field` in [`crates/php-mysqlnd/src/protocol.rs`](crates/php-mysqlnd/src/protocol.rs) read bounds-checked Rust slices (no heap over-read or memory disclosure). The stricter checks of upstream `b2563a1de2c` are ported as well (a short second scramble part or a missing length byte is "Premature end of data", not padding). Test: `ext/mysqli/tests/ghsa-588p-2r25-9crr-*.phpt` (4 tests) pass. |
| CVE-2026-150691 | GHSA-72xx-jh52-448m | CRITICAL | `ext-opcache` (JIT) | `not-applicable` | FerricPHP does not ship a C shared-memory JIT compiler. |
| CVE-2026-151112 | GHSA-jh9v-8282-q3w8 | MEDIUM | `ext-pdo_firebird` | `not-applicable` | FerricPHP does not ship `pdo_firebird`. |
| CVE-2026-150387 | GHSA-q8fm-p8fx-h6r6 | MEDIUM | `sapi-fpm` | `not-applicable` | FerricPHP does not ship PHP-FPM's sample `status.html`; its built-in Rust FPM HTML status page escapes all fields in [`crates/php-cli/src/fpm/status.rs`](crates/php-cli/src/fpm/status.rs). |

---

## 2026-11-19 Release (`8.6.0`, `8.5.13`, `8.4.28`, `8.3.37`, `8.2.36`)

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2026-129289 | GHSA-qc49-hpvq-g2w6 | CRITICAL | `sapi-fpm` / FastCGI | `fixed` | Unread HTTP request body drained / enforced against `CONTENT_LENGTH` in [`crates/php-cli/src/cgi/fastcgi.rs`](crates/php-cli/src/cgi/fastcgi.rs). Test: the unit test `unread_body_is_not_a_second_request` in that file sends a body record whose rest is a whole second request on a kept connection, and the next read refuses it. |
| CVE-2026-126714 | GHSA-fm2m-fjf5-v3cp | CRITICAL | `ext-session` | `fixed` | Session files handler truncates (`set_len(0)`) before writing in [`crates/php-session/src/files.rs`](crates/php-session/src/files.rs). Test: `dirdepth_layout_and_mode` in [`crates/php-session/tests/files_handler.rs`](crates/php-session/tests/files_handler.rs) writes a shorter session over a longer one and reads back only the new data. |
| CVE-2026-115560 | GHSA-658j-r8rw-q6mx | CRITICAL | `ext-session` | `fixed` | `session.upload_progress.enabled` defaults to off and prevents serializer mismatch in [`crates/php-session/src/ini.rs`](crates/php-session/src/ini.rs) and [`crates/php-ext-session/tests/script.rs`](crates/php-ext-session/tests/script.rs). Test: `ext/session/tests/session_ini_set_upload_progress_enabled.phpt` passes (session INI changes are refused at run time while the feature is on); `ini_get('session.upload_progress.enabled')` gives master's default, `"0"`. |
| CVE-2026-128090 | GHSA-68fq-fh7h-f8gr | HIGH | `ext-phar` | `fixed` | Rejects OpenSSL signature algorithm downgrade in [`crates/php-phar/src/signature.rs`](crates/php-phar/src/signature.rs). Test: `ext/phar/tests/ghsa-68fq-fh7h-f8gr.phpt` passes. |
| CVE-2026-128064 | GHSA-f6gg-rchx-xw8j | HIGH | `ext-standard` (streams) | `fixed` | Case-insensitive scheme checks for both `https` ([`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs)) and `ftps` ([`crates/php-streams/src/ftp.rs`](crates/php-streams/src/ftp.rs)). Test: `ext/standard/tests/http/ghsa-f6gg-rchx-xw8j.phpt` and `ext/standard/tests/streams/ghsa-f6gg-rchx-xw8j.phpt` pass. |
| CVE-2026-129438 | GHSA-mg3p-mxj9-g2mm | MEDIUM | `ext-uri` | `fixed` | Oversized RFC 3986 URI serialization handled in [`crates/php-ext-uri/src/rfc3986.rs`](crates/php-ext-uri/src/rfc3986.rs). Audited. The php-src tests `ext/uri/tests/rfc3986/general/GHSA-mg3p-mxj9-g2mm-{1,2,3}.phpt` build URIs of about 2 GiB and skip here, as under C PHP, unless resource-heavy tests are enabled. |
| CVE-2026-15353 | GHSA-q23r-hr55-xmpg | MEDIUM | `ext-soap` | `fixed` | Malformed SOAP `arraySize` dimensions rejected in [`crates/php-soap/src/encoding.rs`](crates/php-soap/src/encoding.rs). Test: `ext/soap/tests/GHSA-q23r-hr55-xmpg.phpt` and `GHSA-q23r-hr55-xmpg-wsdl.phpt` pass. |
| CVE-2026-129292 | GHSA-3mg3-cr28-46gc | MEDIUM | `sapi-fpm` | `fixed` | FPM status output escapes `user`, `script`, `method`, `uri`, `query` in [`crates/php-cli/src/fpm/status.rs`](crates/php-cli/src/fpm/status.rs). Test: `sapi/fpm/tests/ghsa-3mg3-cr28-46gc-status-xss.phpt` passes. |
| CVE-2026-129496 | GHSA-gr4f-wgx5-jpfv | CRITICAL | `ext-date` | `not-vulnerable (rust)` | C kept a pointer to a timezone cache allocated in startup memory, which was freed before the first request used it. Timezone data here is an `Arc<TzInfo>` ([`crates/php-date/src/state.rs`](crates/php-date/src/state.rs)): whatever holds it keeps it alive, and there is no separate startup arena. Test: `ext/date/tests/GHSA-gr4f-wgx5-jpfv.phpt` passes. |
| CVE-2026-129481 | GHSA-g3vh-838c-65v7 | CRITICAL | `ext-session` | `not-vulnerable (rust)` | C used freed session data after an interrupted session shutdown. Rust ownership prevents the use-after-free, and the request shutdown order follows master ([`crates/php-ext-streams/src/lib.rs`](crates/php-ext-streams/src/lib.rs), [`crates/php-vm/src/errors.rs`](crates/php-vm/src/errors.rs)). Test: `sapi/fpm/tests/ghsa-g3vh-838c-65v7.phpt` passes. |
| CVE-2026-129474 | GHSA-8mjj-2r7p-4hg2 | CRITICAL | `engine` | `not-vulnerable (rust)` | C used a freed trampoline function in a backtrace taken inside a magic method. Rust ownership prevents the use-after-free, and trampoline frames appear in backtraces as in master ([`crates/php-vm/src/call.rs`](crates/php-vm/src/call.rs)). Test: `Zend/tests/GHSA-8mjj-2r7p-4hg2.phpt` passes (the two phpdbg variants are out of scope). |
| CVE-2026-129182 | GHSA-2fjv-p558-g82m | CRITICAL | `engine` | `not-vulnerable (rust)` | C refilled `last_fatal_error_backtrace` after shutdown had freed it. No such pointer exists here, and the shutdown backtrace follows master ([`crates/php-vm/src/reset.rs`](crates/php-vm/src/reset.rs), [`crates/php-vm/src/vm.rs`](crates/php-vm/src/vm.rs)). Test: `sapi/fpm/tests/ghsa-2fjv-p558-g82m-{memory-limit,zlib}.phpt` pass. |
| CVE-2026-129291 | GHSA-jm4m-qfqx-967m | HIGH | `sapi-fpm` | `not-vulnerable (rust)` | C registered epoll events that pointed into a worker record, and could dispatch one after the record was freed. The FPM master in [`crates/php-cli/src/fpm/master.rs`](crates/php-cli/src/fpm/master.rs) builds its `poll` list afresh on every pass, maps each descriptor to a (pool, pid) pair and looks the worker up by pid, so a closed worker cannot be reached; `child_close` drains and closes the pipes before it removes the worker. Audited; no php-src test exists for it. |
| CVE-2026-127960 | GHSA-mmf9-xm3v-hg2x | HIGH | `ext-standard` (http) | `not-vulnerable (rust)` | C copied the whole header value for every folded continuation line, which is quadratic. `parse_header` in [`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs) appends each continuation line to a `Vec<u8>`, which is amortised linear. Audited; no php-src test exists for it. |
| CVE-2026-129538 | GHSA-5j3f-64r7-f564 | MEDIUM | `sapi-cgi` | `not-vulnerable (rust)` | C read and wrote out of bounds while stripping a script-name suffix from `PATH_INFO`. [`crates/php-cli/src/cgi/env.rs`](crates/php-cli/src/cgi/env.rs) uses bounds-checked slices. Test: `sapi/cgi/tests/ghsa-5j3f-64r7-f564.phpt` passes, and the unit test `path_info_shorter_than_stripped_suffix` covers the short case. |
| CVE-2026-129506 | GHSA-4646-p932-gw34 | MEDIUM | `ext-soap` | `not-vulnerable (rust)` | C freed a parsed document's DTD while attribute values still pointed into it. XML parsing runs on FerricPHP's vendored Rust `libxml-rs` ([`crates/php-libxml/src/libxml2/`](crates/php-libxml/src/libxml2/), no system C `libxml2`), and `php-soap` copies the result into its own Rust arena tree ([`crates/php-soap/src/xml.rs`](crates/php-soap/src/xml.rs)) before freeing the parsed document whole; nothing frees the DTD on its own, and `Doc::has_dtd` still rejects a document with a DTD. Test: `ext/soap/tests/GHSA-4646-p932-gw34.phpt` passes. |
| CVE-2026-129501 | GHSA-x8r7-mg3g-74hg | MEDIUM | `ext-dom` | `not-vulnerable (rust)` | C's modern-DOM XML serializer copied a generated namespace prefix into a descendant's prefix map still marked as owned, then freed it twice. DOM trees run on vendored Rust `libxml-rs` ([`crates/php-libxml/src/libxml2/`](crates/php-libxml/src/libxml2/)), and the serializer's prefix maps are safe Rust data (`NsPrefixMap`, `Rc<Vec<Vec<u8>>>` copied on write, in [`crates/php-dom/src/xml_serializer.rs`](crates/php-dom/src/xml_serializer.rs)): each prefix is an owned `Vec<u8>`, so there is no owned or borrowed pointer to confuse. Test: `ext/dom/tests/modern/xml/GHSA-x8r7-mg3g-74hg.phpt` passes. |

---

## 2026-10-21 Release

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2026-109618 | GHSA-w8hw-w9fx-j79w | CRITICAL | `engine` | `not-vulnerable (rust)` | C left request memory half-initialised when an out-of-memory `longjmp` fired between allocation and initialisation. There is no `setjmp`/`longjmp` here: an allocation over `memory_limit` still succeeds and records the overrun, and the VM raises the fatal error at its next safe point ([`crates/php-memlimit/src/lib.rs`](crates/php-memlimit/src/lib.rs)); one over the hard ceiling aborts the process. Audited; no php-src test exists for it. |
| CVE-2026-109619 | GHSA-6wmf-4rv5-p3rp | CRITICAL | `engine` / FastCGI | `fixed` | Stale per-request global state across FastCGI requests (e.g. default stream context) reset between requests and covered in [`crates/php-cli/tests/fastcgi.rs`](crates/php-cli/tests/fastcgi.rs). Test: `request_state_does_not_reach_the_next_request` there runs two requests in one php-cgi process. |

---

## 2026-09-24 Release

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2026-91765 | GHSA-rgrp-mwpx-f6rm | HIGH | `ext-soap` | `fixed` | Unbounded recursion in SOAP XML cleanup / `XML_PARSE_HUGE` handling addressed in [`crates/php-soap/src/xml.rs`](crates/php-soap/src/xml.rs). Test: `ext/soap/tests/GHSA-rgrp-mwpx-f6rm{,-href-chain,-href-cycle}.phpt` pass. |
| CVE-2026-91766 | GHSA-fpwc-w8rq-cr92 | MEDIUM | `ext-standard` (http) | `fixed` | Strips `Authorization` credentials on cross-origin HTTP redirects (`STRIP_AUTH` when `!same_origin`) in [`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs). Test: `ext/standard/tests/http/ghsa-fpwc-w8rq-cr92{,-002}.phpt` pass. |
| CVE-2026-91769 | GHSA-vvx9-73fr-5jjx | MEDIUM | `ext-openssl` | `fixed` | Does not fall back to certificate CN when DNS SANs are present (`has_service_id`) in [`crates/php-openssl/src/tls.rs`](crates/php-openssl/src/tls.rs). Test: `ext/openssl/tests/san_no_cn_fallback.phpt`, `san_srv_no_cn_fallback.phpt` and `san_uri_no_cn_fallback.phpt` pass, and `san_absent_cn_fallback.phpt` (CN still used when there is no SAN) passes. |
| CVE-2026-6103 | GHSA-j3wh-g957-2m85 | MEDIUM | `ext-phar` | `fixed` | Checked octal parsing in `phar_tar_number` in [`crates/php-phar/src/tar_format.rs`](crates/php-phar/src/tar_format.rs). Test: `ext/phar/tests/tar/GHSA-j3wh-g957-2m85-{longlink,size,typeflag}.phpt` pass. |
| CVE-2026-91768 | GHSA-62xp-839h-2637 | MEDIUM | `sapi-fpm` | `not-vulnerable (rust)` | C compared IPv6 addresses in `listen.allowed_clients` with a 12-byte `memcmp`. [`crates/php-cli/src/cgi/fastcgi.rs`](crates/php-cli/src/cgi/fastcgi.rs) compares whole `IpAddr::V6` values. Test: `sapi/fpm/tests/ghsa-62xp-839h-2637-{ipv6,v4mapped}-allowed-clients.phpt` pass. |
| CVE-2026-91767 | GHSA-xr7j-rvgx-xq5p | MEDIUM | `ext-openssl` | `not-vulnerable (rust)` | C underflowed while matching a wildcard certificate name and overflowed a heap buffer. [`crates/php-openssl/src/tls.rs`](crates/php-openssl/src/tls.rs) checks `suffix.len() + prefix.len() <= subject.len()` first. Test: `ext/openssl/tests/GHSA-xr7j-rvgx-xq5p.phpt` passes. |
| CVE-2026-92842 | GHSA-88hq-2827-7pg6 | MEDIUM | `ext-standard` (filters) | `not-vulnerable (rust)` | C copied `line-break-chars` with `pestrdup`, which stops at a NUL byte, then read the original length. The `convert.*` filters in [`crates/php-streams/src/filter/convert.rs`](crates/php-streams/src/filter/convert.rs) keep the option as a `Vec<u8>` of its full length (`lbchars`). Test: `ext/standard/tests/filters/ghsa-88hq-2827-7pg6.phpt` passes. |
| CVE-2026-93682 | GHSA-7875-c8px-7q5f | MEDIUM | `ext-standard` (http) | `not-vulnerable (rust)` | C read one byte past an empty `Location` value to choose the redirect target. `redirect_url` in [`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs) tests `location.len() > 1` as master does, and an empty value resolves to the host root. No php-src test exists for it. Test: `redirect_url_of_short_and_relative_locations` in [`crates/php-streams/src/http/tests.rs`](crates/php-streams/src/http/tests.rs). |
| CVE-2025-14181 | GHSA-cj93-vc83-wgqv | MEDIUM | `ext-soap` | `not-vulnerable (rust)` | C's SOAP HTTP client overflowed an integer while growing its response buffer and wrote past it. [`crates/php-soap/src/http.rs`](crates/php-soap/src/http.rs) reads the response into a `Vec<u8>`, whose growth is checked. Audited. The php-src test `ext/soap/tests/bugs/GHSA-cj93-vc83-wgqv.phpt` skips here, as under C PHP, unless `SOAP_RUN_RESOURCE_HEAVY_TESTS` is set and 6 GB of RAM is free. |
| CVE-2025-1218 | GHSA-r6x9-5r99-36j7 | LOW | `ext-mysqlnd` | `not-vulnerable (rust)` | C over-read server packets in `mysqlnd_wireprotocol.c`. The readers in [`crates/php-mysqlnd/src/protocol.rs`](crates/php-mysqlnd/src/protocol.rs) take bounds-checked slices. Test: the 38 `ext/mysqli/tests/ghsa-r6x9-5r99-36j7-*.phpt` pass. |
| *(none)* | GHSA-ch8v-r6jh-4vvr | LOW | `ext-filter` | `not-vulnerable (rust)` | C left entry 255 of `FILTER_SANITIZE_ENCODED`'s 256-entry table uninitialised, so whether `0xFF` was encoded depended on the stack. `filter_encoded` in [`crates/php-filter/src/sanitize.rs`](crates/php-filter/src/sanitize.rs) looks each byte up in `URL_UNRESERVED`, a `const [bool; 256]` built at compile time; Rust cannot leave an entry of it uninitialised. Test: a unit test in that file checks that `0xFF` becomes `%FF`. |
| CVE-2026-17545 | GHSA-9f67-6fw4-hpfp | MEDIUM | `windows` | `not-applicable` | Windows reserved device name DoS (`CON`, `NUL`, etc.); FerricPHP currently targets Linux/Unix and WebAssembly. |

---

## 2026-07-30 Release

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2026-7260 | GHSA-vc5h-9ppw-p5f3 | MEDIUM | `ext-phar` | `fixed` | C followed tar symlinks recursively with no cycle check. `PharArchive::link_source` in [`crates/php-phar/src/archive.rs`](crates/php-phar/src/archive.rs) walks the chain in a loop with a tortoise-and-hare cycle check and returns `None` for a cycle, so a circular link fails like a dangling one. Test: `ext/phar/tests/tar/ghsa-vc5h-9ppw-p5f3-symlink-circular.phpt` passes. |
| CVE-2026-17543 | GHSA-7qpv-r5mr-78m4 | HIGH | `ext-pgsql` | `not-applicable` | FerricPHP does not ship ext/pgsql (out of scope in `phpt-scope.txt`). |

---

## 2026-07-02 Release

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2026-14355 | GHSA-7jrw-539f-x6vr | MEDIUM | `ext-openssl` | `fixed` | C sized the AES-WRAP-PAD output from the plaintext length, short of RFC 5649's `roundup(len, 8) + 8`. Production symmetric ciphers run on FerricPHP's pure-Rust EVP layer (`evp::Cipher` and `CRYPTO_128_wrap_pad` in [`crates/php-openssl/src/evp/modes.rs`](crates/php-openssl/src/evp/modes.rs), called from [`crates/php-openssl/src/symmetric.rs`](crates/php-openssl/src/symmetric.rs)), which writes into a bounds-checked `Vec<u8>` sized for RFC 5649 padding without calling C `EVP_CipherUpdate`. Test: `ext/openssl/tests/gh22186.phpt` passes; audited: `openssl_encrypt` of 1 to 16 bytes with `aes-128-wrap-pad` gives C's output. |
| CVE-2026-12184 | GHSA-mhmq-mmqj-2v39 | HIGH | `ext-standard` (http) | `not-vulnerable (rust)` | C reset the peer name on a stream it had already closed and set to `NULL` after a failed TLS setup. In [`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs) a failed `enable_crypto` returns `None` and the stream is gone; nothing touches it afterwards. Test: `ext/openssl/tests/gh21031.phpt` (expired certificate) passes. |

---

## 2026-05-07 Release

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2026-7263 | GHSA-4jhr-8w89-j733 | HIGH | `ext-dom` | `fixed` | C unlinked the `xmlns` attribute with `attr->prev = attr->next`, leaving a circular attribute list. `NsLinks::relink_element` in [`crates/php-dom/src/ns.rs`](crates/php-dom/src/ns.rs) unlinks with `attr->prev->next = attr->next` (as in master), and `unlink` puts the attribute back, over FerricPHP's vendored Rust `libxml-rs` ABI ([`crates/php-libxml/src/libxml2/`](crates/php-libxml/src/libxml2/)). Audited: the advisory's proof of concept (`Dom\HTMLDocument` `<svg foo xmlns="" bar>`, `C14N()`, then iterating the attributes) gives C's output, `foo xmlns bar`, with no loop. |
| CVE-2026-7568 | GHSA-96wq-48vp-hh57 | LOW | `ext-standard` | `not-vulnerable (rust)` | C kept the position in a `signed int`, which overflows past 2 GiB (master made it `size_t`). `metaphone_impl` in [`crates/php-stdstr/src/analysis.rs`](crates/php-stdstr/src/analysis.rs) keeps it in a `usize` and reads every byte through `word.get(i)`, which returns the C code's NUL terminator past the end. Audited. The php-src test `ext/standard/tests/GHSA-96wq-48vp-hh57.phpt` skips here, as it does under C PHP, unless `RUN_RESOURCE_HEAVY_TESTS` is set; it needs a 2 GiB string and `memory_limit=3G`, more than this box should spend on it. |
| CVE-2025-14179 | GHSA-w476-322c-wpvm | HIGH | `ext-pdo_firebird` | `not-applicable` | FerricPHP does not ship `pdo_firebird`. |
| CVE-2026-7258 | GHSA-m8rr-4c36-8gq4 | MEDIUM | `ext-standard` (url) | `not-vulnerable (rust)` | C passed a byte after `%` to `isxdigit()` as a signed `char`, reading outside its table for bytes `>= 0x80`. `url_decode_to_slice` in [`crates/php-stdstr/src/url.rs`](crates/php-stdstr/src/url.rs) tests `u8::is_ascii_hexdigit`, which looks nothing up. Test: unit test `url_decode_edges_match_php` checks `%\x80`, `%\xff1`, `%1\xff` and others against C's output. |
| CVE-2026-6722 | GHSA-85c2-q967-79q5 | HIGH | `ext-soap` | `not-vulnerable (rust)` | C's `id`/`href` map (`SOAP_GLOBAL(ref_map)`) held decoded objects without a reference, so a later `href` could reach a freed object. The decoder's map in [`crates/php-soap/src/encoding.rs`](crates/php-soap/src/encoding.rs) (`dec: HashMap<(u64, NodeId), Value>`) holds counted `Value`s, which stay alive while referenced. Test: `ext/soap/tests/GHSA-85c2-q967-79q5.phpt` passes. |
| CVE-2026-6735 | GHSA-7qg2-v9fj-4mwv | MEDIUM | `sapi-fpm` | `fixed` | The HTML and XML status pages escape the request URI and every other client-supplied field (`escape` in [`crates/php-cli/src/fpm/status.rs`](crates/php-cli/src/fpm/status.rs)). Test: `sapi/fpm/tests/ghsa-7qg2-v9fj-4mwv-status-xss.phpt` passes. |
| CVE-2026-7259 | GHSA-wm6j-2649-pv75 | LOW | `ext-mbstring` | `fixed` | C accepted a regex encoding that Oniguruma knows and libmbfl does not, then dereferenced the missing libmbfl encoding. `mb_regex_encoding()` in [`crates/php-ext-mbstring/src/regex.rs`](crates/php-ext-mbstring/src/regex.rs) (backed by vendored pure-Rust `ferroni`, no system `libonig`) throws the `ValueError` master throws for such a name (`iso-8859-11`). Test: `Zend/tests/GHSA-wm6j-2649-pv75.phpt` passes. |
| CVE-2026-7262 | GHSA-hmxp-6pc4-f3vv | MEDIUM | `ext-soap` | `fixed` | C checked the `<key>` pointer a second time where it meant the `<value>` one. `to_zval_map` in [`crates/php-soap/src/encoding.rs`](crates/php-soap/src/encoding.rs) fails with "Encoding: Can't decode apache map, missing value". Test: `ext/soap/tests/GHSA-hmxp-6pc4-f3vv.phpt` passes. |

---

## 2025-12-18 Release

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2025-14177 | GHSA-3237-qqm7-mfv7 | MEDIUM | `ext-standard` (image) | `not-vulnerable (rust)` | C's `php_read_stream_all_chunks()` wrote every chunk of a multi-chunk `APPn` read to the start of the buffer, so `getimagesize($f, $info)` returned heap bytes in `$info['APPn']`. `read_app` in [`crates/php-exif/src/imagesize.rs`](crates/php-exif/src/imagesize.rs) reads through `PhpStream::read_vec` ([`crates/php-exif/src/stream.rs`](crates/php-exif/src/stream.rs)) into a zero-filled `Vec` cut to the bytes actually read, and drops the marker when it comes up short. Test: `app_marker_read_in_chunks_is_whole` in that file reads a 16,507-byte `APP1` through a reader that returns 7 bytes at a time. Audited as well: the advisory's proof of concept (a 16,507-byte `APP1` read through `php://filter/read=string.rot13\|string.rot13`) returns the payload intact, with the same MD5 as C PHP. |
| CVE-2025-14178 | GHSA-h96m-rvf9-jgm2 | MEDIUM | `ext-standard` (array) | `fixed` | C precomputed the packed result size of `array_merge()` in 32 bits, which wrapped. `merge_wrapper` in [`crates/php-stdarr/src/merge.rs`](crates/php-stdarr/src/merge.rs) sums the counts in a `u64` and fails with "The total number of elements must be lower than …" at `HT_MAX_SIZE`, as master does. Test: `ext/standard/tests/array/GHSA-h96m-rvf9-jgm2.phpt` passes. |
| CVE-2025-14180 | GHSA-8xr5-qppj-gvwj | MEDIUM | `ext-pdo` | `not-vulnerable (rust)` | C read the length of a `NULL` result when a driver's quoter failed during an emulated prepare. In ours the quoter returns an `Option`, and `parse_params` in [`crates/php-sqlite/src/pdo/parser.rs`](crates/php-sqlite/src/pdo/parser.rs) turns `None` into `ParseError::QuoteFailed`, as master's fix does. The only quoter that fails on its input is pdo_pgsql's, which FerricPHP does not ship, so the php-src test (in `ext/pdo_pgsql`) does not run here. Test: `quoter_failure_fails_the_prepare` in [`crates/php-sqlite/tests/pdo_parser.rs`](crates/php-sqlite/tests/pdo_parser.rs) gives the parser a failing quoter for a string and for a converted float. |
| *(none)* | GHSA-www2-q4fc-65wf | LOW | `ext-standard` (dns) | `fixed` | `dns_get_record()` and the other DNS functions reject a host name holding a NUL byte instead of cutting it there ("must not contain any null bytes", [`crates/php-stdmisc/src/dns.rs`](crates/php-stdmisc/src/dns.rs)). Test: `ext/standard/tests/network/ghsa-www2-q4fc-65wf.phpt` passes. |

---

## 2025-07-03 Release

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2025-1220 | GHSA-3cr5-j632-f35r | LOW | `ext-standard` (network, streams) | `fixed` | `fsockopen()`, `stream_socket_client()` and the socket transports reject a host name holding a NUL byte ("The hostname must not contain null bytes", [`crates/php-streams/src/transports.rs`](crates/php-streams/src/transports.rs)) instead of connecting to the part before it. Test: `ext/standard/tests/network/ghsa-3cr5-j632-f35r.phpt` and `ext/standard/tests/streams/ghsa-3cr5-j632-f35r.phpt` pass. |
| CVE-2025-6491 | GHSA-453j-q27h-5p8x | MEDIUM | `ext-soap` | `not-vulnerable (rust)` | C passed a namespace prefix over 2 GiB to libxml2's `xmlBuildQName`, got `NULL` back and dereferenced it. php-soap builds the packets it sends as its own Rust tree (`set_name` in [`crates/php-soap/src/xml.rs`](crates/php-soap/src/xml.rs) stores the name as a `Vec<u8>`), not as libxml2 nodes, so there is no such `NULL`. Audited. The php-src test `ext/soap/tests/soap_qname_crash.phpt` needs a 2 GiB string and is not run here. |
| CVE-2025-1735 | GHSA-hrwm-9436-5mv3 | MEDIUM | `ext-pgsql`, `ext-pdo_pgsql` | `not-applicable` | FerricPHP does not ship ext/pgsql or pdo_pgsql. |

---

## 2025-03-13 Release

| CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|
| CVE-2025-1217 | GHSA-v8xr-gpvj-cx9g | MEDIUM | `ext-standard` (http) | `fixed` | The response header parser folds a line starting with a blank into the header before it (`php_stream_http_response_headers_parse`, [`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs)), so the MIME type passed to a notifier is the real one. Test: `ext/standard/tests/http/ghsa-v8xr-gpvj-cx9g-00{1..5}.phpt` pass. |
| CVE-2025-1734 | GHSA-pcmh-g36c-qc44 | MEDIUM | `ext-standard` (http) | `fixed` | A response header line with no colon fails with "HTTP invalid response format (no colon in header line)!" ([`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs)). Test: `ext/standard/tests/http/ghsa-pcmh-g36c-qc44-00{1,2}.phpt` pass. |
| CVE-2025-1861 | GHSA-52jp-hrpf-2jff | MEDIUM | `ext-standard` (http) | `fixed` | C cut the redirect `Location` at 1,024 bytes. As in master, a `Location` of up to 8,182 bytes is kept whole and a longer one fails with "HTTP Location header size is over the limit of 8182 bytes" (`MAX_LOCATION_SIZE` in [`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs)). Test: `ext/standard/tests/http/ghsa-52jp-hrpf-2jff-00{1,2}.phpt` pass. |
| CVE-2025-1736 | GHSA-hgf5-96fm-v528 | MEDIUM | `ext-standard` (http) | `fixed` | `check_has_header` in [`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs) counts a header name only at the start of the user headers or after `\r\n`, as master does, so a value with a bare `\n` cannot hide an `Authorization` header. Test: `ext/standard/tests/http/ghsa-hgf5-96fm-v528-00{1,2,3}.phpt` pass. |
| CVE-2025-1219 | GHSA-p3x9-6h7p-cgfc | MEDIUM | `ext-libxml` (dom, simplexml) | `fixed` | The http wrapper keeps only the final response's headers after a redirect, and the libxml loader takes the charset from that response's `Content-Type` ([`crates/php-libxml/src/io.rs`](crates/php-libxml/src/io.rs)). Test: `ext/dom/tests/ghsa-p3x9-6h7p-cgfc_00{1,2,3}.phpt` pass. |
| *(none)* | GHSA-wg4p-4hqh-c3g9 | LOW | `ext-xml` | `fixed` | A recurrence of bug #72714: `XML_OPTION_SKIP_TAGSTART` larger than a tag name read past it in C. `stripped` (`xml_stripped_tag()`) in [`crates/php-libxml/src/xml.rs`](crates/php-libxml/src/xml.rs) gives an empty name when the offset is at or past the end of the tag, as master does. Test: `ext/xml/tests/bug72714.phpt` passes. |
| CVE-2024-11235 | GHSA-rwp7-7vc6-8477 | MEDIUM | `engine` | `not-vulnerable (rust)` | C freed live temporaries in `cleanup_live_vars` when an exception handler ended the script, then changed their reference counts again in `php_request_shutdown`. Test: `Zend/tests/ghsa-rwp7-7vc6-8477_00{1,2,3}.phpt` pass. |

---

## 2024 Advisories

| Published | CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|---|
| 2024-11-21 | CVE-2024-8929 | GHSA-h35g-vwh6-m678 | HIGH | `ext-mysqlnd` | `not-vulnerable (rust)` | C read past the end of a server packet into the heap. The packet readers in [`crates/php-mysqlnd/src/protocol.rs`](crates/php-mysqlnd/src/protocol.rs) take bounds-checked slices. Test: the 13 `ext/mysqli/tests/ghsa-h35g-vwh6-m678-*.phpt` pass. |
| 2024-11-21 | CVE-2024-11234 | GHSA-c5f2-jwm7-mmq2 | MEDIUM | `ext-standard` (http) | `fixed` | With a proxy and `request_fulluri`, a URI holding CR or LF could inject request lines. [`crates/php-streams/src/http.rs`](crates/php-streams/src/http.rs) refuses such a path with master's "HTTP wrapper full URI path does not allow CR or LF characters". Test: `ext/standard/tests/http/ghsa-c5f2-jwm7-mmq2.phpt` passes. |
| 2024-11-21 | CVE-2024-11233 | GHSA-r977-prxv-hc43 | MEDIUM | `ext-standard` (filters) | `not-vulnerable (rust)` | C read one byte past the buffer in `convert.quoted-printable-decode`. The decoder in [`crates/php-streams/src/filter/convert.rs`](crates/php-streams/src/filter/convert.rs) indexes Rust slices. Test: `ext/standard/tests/filters/ghsa-r977-prxv-hc43.phpt` passes. |
| 2024-11-21 | *(none)* | GHSA-4w77-75f9-2c8w | LOW | `sapi-cli` | `not-vulnerable (rust)` | C used freed memory in `sapi_read_post_data` when the CLI SAPI was given a request body. Test: `sapi/cli/tests/ghsa-4w77-75f9-2c8w.phpt` passes. |
| 2024-11-21 | CVE-2024-11236 | GHSA-5hqh-c84r-qjcv | MEDIUM | `ext-pdo_dblib`, `ext-pdo_firebird` | `not-applicable` | FerricPHP does not ship pdo_dblib or pdo_firebird. |
| 2024-11-21 | CVE-2024-8932 | GHSA-g665-fm4p-vhff | MEDIUM | `ext-ldap` | `not-applicable` | FerricPHP does not ship ext/ldap. |
| 2024-09-27 | CVE-2024-9026 | GHSA-865w-9rf3-2wh5 | LOW | `sapi-fpm` | `fixed` | With `catch_workers_output`, a flush command (`\0fscf\0`) split across two reads of a worker's output made C resume at the wrong offset, adding up to 4 bytes of the command to the log or dropping up to 4 bytes of the message. The reader in [`crates/php-cli/src/fpm/master.rs`](crates/php-cli/src/fpm/master.rs) resumes after the rest of the command (`start = CMD_FLUSH.len() - cmd_pos`), as master's `fpm_stdio_child_said` does. Test: `sapi/fpm/tests/log-bwp-msg-flush-split-{real,fallback,sep-pos-start,sep-pos-end}.phpt` pass. |
| 2024-09-27 | CVE-2024-8925 | GHSA-9pqp-7h25-4f32 | LOW | `main` (multipart) | `fixed` | C misparsed a multipart boundary that was not followed by a line break. Every SAPI uses the parser in [`crates/php-cli-server/src/multipart.rs`](crates/php-cli-server/src/multipart.rs) (CGI and FPM through `php-cli-server`) or its mod_php copy in [`crates/php-sapi-apache2/src/multipart.rs`](crates/php-sapi-apache2/src/multipart.rs). Test: `tests/basic/GHSA-9pqp-7h25-4f32.phpt` and `tests/basic/gh16998.phpt` pass. |
| 2024-09-27 | CVE-2024-8927 | GHSA-94p6-54jq-9mwp | MEDIUM | `sapi-cgi` | `fixed` | C took `cgi.force_redirect`'s proof of a redirect from `HTTP_REDIRECT_STATUS`, which a client sets with a `Redirect-Status:` header. [`crates/php-cli/src/cgi/main.rs`](crates/php-cli/src/cgi/main.rs) checks only `REDIRECT_STATUS` or the variable named by `cgi.redirect_status_env`, as master's `cgi_main.c` does. Audited: no php-src test covers it. |
| 2024-09-27 | CVE-2024-8926 | GHSA-p99j-rfp4-xqvq | MEDIUM | `sapi-cgi` (Windows) | `not-applicable` | A bypass of CVE-2024-4577 through Windows code-page "best fit" conversion. FerricPHP does not run on Windows; on Unix the CVE-2012-1823 check in [`crates/php-cli/src/cgi/env.rs`](crates/php-cli/src/cgi/env.rs) applies to the bytes as sent. |
| 2024-09-28 | CVE-2024-4577 | GHSA-3qgc-jrrr-25jv | HIGH | `sapi-cgi` (Windows) | `not-applicable` | Argument injection through Windows "best fit" conversion of a soft hyphen to `-`. Windows only; the php-src test `sapi/cgi/tests/ghsa-3qgc-jrrr-25jv.phpt` skips off Windows. |
| 2024-06-09 | CVE-2024-5458 | GHSA-w8qr-v226-r27w | MEDIUM | `ext-filter` | `fixed` | `FILTER_VALIDATE_URL` accepted a user or password part holding characters RFC 3986 forbids there (`http://t[est@127.0.0.1`). `validate_url` in [`crates/php-filter/src/validate.rs`](crates/php-filter/src/validate.rs) checks both with `is_userinfo_valid`, as master does. Test: `ext/filter/tests/ghsa-w8qr-v226-r27w.phpt` passes. |
| 2024-06-09 | CVE-2024-5585 | GHSA-9fcc-425m-g385 | HIGH | `ext-standard` (Windows) | `not-applicable` | A bypass of CVE-2024-1874 (below): Windows only. The php-src tests `ghsa-9fcc-425m-g385_00{1,2,3}.phpt` skip off Windows. |
| 2024-06-06 | CVE-2024-2408 | GHSA-hh26-4ppw-5864 | MEDIUM | `ext-openssl` | `fixed` | The Marvin timing attack on RSA PKCS#1 v1.5 decryption. `openssl_private_decrypt()` runs in pure Rust ([`crates/php-openssl/src/asym.rs`](crates/php-openssl/src/asym.rs) -> [`crates/php-openssl/src/pk/rsa.rs`](crates/php-openssl/src/pk/rsa.rs)) with built-in OpenSSL 3.2-style implicit rejection (`derive_kdk` + branchless constant-time `padding_check_pkcs1_type_2_implicit` hardened with `core::hint::black_box` barriers), completely independent of the host OpenSSL version: a malformed ciphertext yields a deterministic synthetic message instead of a padding-error oracle. Audited: a malformed 256-byte ciphertext decrypts to the same synthetic result (`true`, 0 bytes) without side-channel early returns. |
| 2024-04-11 | CVE-2024-2756 | GHSA-wpj3-hf5j-x4v4 | MEDIUM | `main` (cookies) | `fixed` | A cookie name that becomes `__Host-` or `__Secure-` only after `.`/space/`[` mangling must not set a variable of that name. The check in [`crates/php-stdmisc/src/query.rs`](crates/php-stdmisc/src/query.rs) tests the prefixes as master does. Test: `ext/standard/tests/ghsa-wpj3-hf5j-x4v4.phpt` passes. |
| 2024-04-11 | CVE-2024-1874 | GHSA-pc52-254m-w9w7 | CRITICAL | `ext-standard` (Windows) | `not-applicable` | `proc_open()` with an array command still ran it through `cmd.exe` on Windows. On Unix an array command is passed to `execvp` with no shell. Windows only; the php-src tests `ghsa-pc52-254m-w9w7_{1,2,3}.phpt` skip off Windows. |
| 2024-04-11 | CVE-2024-3096 | GHSA-h746-cjrr-wfmr | LOW | `ext-standard` (password) | `fixed` | A bcrypt password starting with a NUL byte matched the empty string. `password_hash()` refuses a bcrypt password holding a NUL byte ("Bcrypt password must not contain null character", [`crates/php-stdmisc/src/crypt/password.rs`](crates/php-stdmisc/src/crypt/password.rs)). Test: `ext/standard/tests/password/password_bcrypt_errors.phpt` passes, and the crate test in [`crates/php-stdmisc/tests/crypt.rs`](crates/php-stdmisc/tests/crypt.rs) checks the error. |
| 2024-04-11 | CVE-2024-2757 | GHSA-fjp9-9hwx-59fq | HIGH | `ext-mbstring` | `fixed` | `mb_encode_mimeheader()` looped forever on some inputs. `mime_header_encode` in [`crates/php-mbstring/src/mime.rs`](crates/php-mbstring/src/mime.rs) ends on them. Test: `ext/mbstring/tests/mb_encode_mimeheader_basic4.phpt` (the advisory's string) passes; audited: the advisory's string in B and Q mode gives C's output. |

---

## 2023 Advisories

| Published | CVE | GHSA | Severity | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|---|---|
| 2023-08-05 | CVE-2023-3824 | GHSA-jqcx-ccgc-xwhv | CRITICAL | `ext-phar` | `not-vulnerable (rust)` | C overflowed and over-read a buffer in `phar_dir_read()`. Test: `ext/phar/tests/GHSA-jqcx-ccgc-xwhv.phpt` passes. |
| 2023-08-05 | CVE-2023-3823 | GHSA-3qrf-m4j2-pcrr | HIGH | `ext-libxml` | `fixed` | A parse could load external entities when another extension had changed libxml2's global defaults. XML parsing runs on FerricPHP's vendored Rust `libxml-rs` ([`crates/php-libxml/src/libxml2/`](crates/php-libxml/src/libxml2/)); every parser passes its options per parse and routes external-entity resolution through FerricPHP's Rust entity loader ([`crates/php-libxml/src/io.rs`](crates/php-libxml/src/io.rs)), so `zend_test_override_libxml_global_state()` changes nothing. Test: `libxml_global_state_entity_loader_bypass.phpt` in ext/dom, ext/simplexml and ext/xmlreader pass. |
| 2023-06-12 | CVE-2023-3247 | GHSA-76gg-c692-v2mw | LOW | `ext-soap` | `fixed` | C made the HTTP Digest client nonce from 31 random bits and sent stack bytes in their place if getting them failed. The client in [`crates/php-soap/src/http.rs`](crates/php-soap/src/http.rs) takes 16 bytes from `random_bytes()` (the CSPRNG, through [`crates/php-ext-soap/src/host.rs`](crates/php-ext-soap/src/host.rs)) and stops the request with the thrown exception if that fails, as master does. Audited; the Digest tests (`ext/soap/tests/gh23686/{import,schema}-authorization-digest.phpt`) pass but do not look at the nonce. |
| 2023-02-15 | CVE-2023-0662 | GHSA-54hq-v5wp-fqgv | HIGH | `main` (multipart) | `fixed` | A request body with very many parts used unbounded CPU and memory. `max_multipart_body_parts` and `max_file_uploads` are enforced in [`crates/php-cli-server/src/multipart.rs`](crates/php-cli-server/src/multipart.rs) and [`crates/php-sapi-apache2/src/multipart.rs`](crates/php-sapi-apache2/src/multipart.rs) ("Multipart body parts limit exceeded"). Test: `sapi/fpm/tests/ghsa-54hq-v5wp-fqgv-{max-body-parts-default,max-body-parts-custom,max-file-uploads}.phpt` pass. |
| 2023-02-15 | CVE-2023-0567 | GHSA-7fj2-8x79-rjf4 | LOW | `ext-standard` (crypt) | `fixed` | C's "PHP hack" in `crypt_blowfish.c` accepted a salt cut short by `$`, so `password_verify("foo", '$2y$04$00000000$')` was true. `bf_decode` in [`crates/php-stdmisc/src/crypt/blowfish.rs`](crates/php-stdmisc/src/crypt/blowfish.rs) has no such hack: `$` is an invalid salt character and the result is `*0`. Test: `ext/standard/tests/crypt/bcrypt_salt_dollar.phpt` passes. |

---

## Earlier Notable CVEs / GHSAs Explicitly Covered in FerricPHP

| CVE | GHSA | Component | Status | FerricPHP Notes & References |
|---|---|---|---|---|
| CVE-2016-5385 | *(httpoxy)* | `sapi` | `fixed` | Guards against `HTTP_PROXY` injection (`check_http_proxy`) in [`crates/php-cli-server/src/vars.rs`](crates/php-cli-server/src/vars.rs). |
| CVE-2012-1823 | *(CGI args)* | `sapi-cgi` | `fixed` | Rejects query-string CLI flag injection in [`crates/php-cli/src/cgi/env.rs`](crates/php-cli/src/cgi/env.rs). |
| CVE-2026-17544 | GHSA-x692-q9x7-8c3f | `ext-bcmath` | `not-vulnerable (rust)` | `bccomp()` OOB write; regression test in [`crates/php-bcmath/tests/phpt/GHSA-x692-q9x7-8c3f.phpt`](crates/php-bcmath/tests/phpt/GHSA-x692-q9x7-8c3f.phpt). |
| CVE-2026-6104 | GHSA-74r9-qxhc-fx53 | `ext-mbstring` | `fixed` | Rejects NUL bytes inside encoding names; regression test in [`crates/php-mbstring/tests/phpt_replay.rs`](crates/php-mbstring/tests/phpt_replay.rs). |
| CVE-2026-7261 | GHSA-m33r-qmcv-p97q | `ext-soap` | `fixed` | Regression test enabled in [`crates/php-soap/tests/phpt.rs`](crates/php-soap/tests/phpt.rs). Test: `ext/soap/tests/GHSA-m33r-qmcv-p97q.phpt` passes. |

---

## Post-De-C-ification Rust Engine Security Audit (`2026-12-27`)

Between `2026-12-25` and `2026-12-27`, FerricPHP replaced nine C libraries with Rust implementations (`php-sqlite`/Turso, `php-zlib`, `php-bz2`, `php-sodium`, `php-fileinfo`/libmagic, `php-gd` core, `php-libxml`/`libxml-rs`, `php-pcre`/`pcre2-oxide`, `php-mbstring`/`ferroni`, `php-intl`/ICU4X, and `php-openssl`/RustCrypto + `rustls`). A targeted hardening audit was completed on `2026-12-27`:

- **`php-sodium`**: Secret key/buffer zeroization upgraded from plain `.fill(0)` (which LLVM can dead-store eliminate) to `zeroize::Zeroize::zeroize` with `Drop` zeroization on streaming hash states ([`crates/php-sodium/src/util.rs`](crates/php-sodium/src/util.rs), [`crates/php-sodium/src/hash.rs`](crates/php-sodium/src/hash.rs), [`crates/php-sodium/src/boxes.rs`](crates/php-sodium/src/boxes.rs)); constant-time comparisons (`memcmp`, `compare`, `is_zero`, `verify`) reinforced with `core::hint::black_box` barriers ([`crates/php-sodium/src/sodium/utils.rs`](crates/php-sodium/src/sodium/utils.rs)).
- **`php-openssl` / `php-ext-openssl`**: RSA PKCS#1 v1.5 implicit rejection (CVE-2024-2408 / Marvin) hardened to branchless constant-time selection with `core::hint::black_box` ([`crates/php-openssl/src/pk/rsa.rs`](crates/php-openssl/src/pk/rsa.rs)); TLS `SNI_server_certs` enforces `open_basedir` via `resolve_path`, and mutual-TLS client-cert auth + server `ClientCertVerifier` are wired into the `rustls` transport ([`crates/php-openssl/src/rtls/verify.rs`](crates/php-openssl/src/rtls/verify.rs), [`crates/php-ext-openssl/src/xp/ctx.rs`](crates/php-ext-openssl/src/xp/ctx.rs)).
- **`php-libxml` (vendored `libxml-rs`)**: Removed `dlopen`/`dlsym` FFI (`xmlModuleOpen` disabled in [`crates/php-libxml/src/libxml2/abi/exports_misc.rs`](crates/php-libxml/src/libxml2/abi/exports_misc.rs)), gated four unused C-ABI export modules (`exports_legacy`, `exports_nano`, `exports_shell`, `exports_xlink`) behind `#[cfg(test)]`, made XSLT security-preferences mutex access poison-tolerant, eliminated production `.unwrap()` panics on untrusted XML/XSD/XPath/RelaxNG input, fixed multibyte UTF-8 slicing panics in XSD date/time validators, and added a saturating `10,000` quantifier cap in XSD regex parsing to prevent memory-exhaustion DoS.
- **`php-mbstring` (vendored `ferroni`)**: Replaced global syntax/callout mutex `.unwrap()`s with poison-tolerant recovery and replaced parser callout `.unwrap()`s with proper `ONIGERR_PARSER_BUG` returns.
- **Dependency watch item (`php-sqlite`)**: `turso_core` / `turso_sqlite` / `turso_parser` are currently pinned to pre-release `=0.9.0-pre.10` ([`crates/php-sqlite/Cargo.toml`](crates/php-sqlite/Cargo.toml)). Track upstream Turso advisories and upgrade to a stable `0.9.x` release once published.

---

## Keeping This Register Up to Date

When a new PHP security release ships, fetch the latest upstream advisories and cross-check each entry against FerricPHP's crates:

```bash
gh api --paginate "repos/php/php-src/security-advisories?per_page=100&state=published" \
  --jq '.[] | [.published_at[:10], (.cve_id // "N/A"), .ghsa_id, (.severity | ascii_upcase), .summary] | @tsv'
```

An advisory is missing from this file when its GHSA id does not appear in it. The php-src tests for an advisory are usually named after its GHSA id (`grep -rli GHSA-xxxx modules/php-src --include=*.phpt`); their latest results are in the newest `*.full-test-run.log` at the repository root.

For every advisory:
1. Classify as `open`, `needs-review`, `fixed`, `not-vulnerable (rust)`, or `not-applicable`.
2. Add a brief justification and link to the relevant crate file / regression test. Write **Test** only for a test that runs the advisory's input and passes; otherwise write **Audited** and say what was checked.
3. When patching an `open` entry, flip its status to `fixed`, reference the fix commit/test, and update the summary counts at the top.
