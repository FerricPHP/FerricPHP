#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""php-server against C's PHP, on application pages, with a keep-alive load.

Servers (each started by this script, one at a time, on one port, and stopped
by its own pid):

- `ours-N`:  `php-server --php-threads N` (crates/servers/single-process);
- `cgi-N`:   nginx in front of `php-cgi8.5` with N processes (C's PHP behind
             FastCGI: what php-fpm with N static workers would be; with
             `--fpm PATH`, or when php-fpm is installed, `fpm-N` runs the real
             thing);
- `cli`:     `php8.5 -S` (C's built-in server, one process, one thread).

Pages (`--set`, comma separated; default `site,app`):

- `site`:      index.html, hello.php, page.php (what `compare.py` measures);
               `--large` adds big.bin and huge.bin;
- `app`:       docroot.py's application-like pages (JSON, templates, text);
- `suite`:     perf/bench/suite/*.php served as pages (seconds of CPU each);
- `wordpress`, `mediawiki`: the application pages of `perf/bench/timing.py`
               (perf/bench/timing_apps.py installs them with the C binary into a
               fresh database, see there for what it needs), including the
               logged-in admin screens.

Every server runs the same settings (production-like, opcache on) and the
same pages. Each (server, round) starts the server, warms every page, then
`loadgen.py` drives each page for `--seconds` with a closed loop of
max(4, 2N) requests in flight (keep-alive HTTP/1.1, and HTTP/2 with
`--proto h2` or `h1,h2`), while the server's CPU time per request is read
from /proc. Rounds rotate the order of the servers; the median round is
reported. Output: a table per page set and protocol (req/s, p50/p99 latency,
server CPU per request), then the ratio tables, ours over reference, where
> 1 favours ours for every column (req/s ours/ref; latency and CPU ref/ours):
`ours-N` against `cgi-N`, `ours-N` against `cli`, and `ours-N` against
`ours-1` (scaling).

    crates/servers/bench/compare_apps.py [--server target/release/php-server]
        [--threads 1,4,8] [--set site,app] [--proto h1] [--seconds 3]
        [--rounds 3] [--server-cpus 0,1] [--load-cpus 2] [--json out.json]
"""

import argparse
import http.client
import json
import math
import os
import re
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(ROOT, "perf", "bench"))
import docroot  # noqa: E402
import loadgen  # noqa: E402

# What changes the work a page does, as php.ini-production sets it: the same
# for every server (timing_apps.SETTINGS, without the CLI-only opcache switch).
INI = ["memory_limit=1G", "zend.assertions=-1", "display_errors=0", "log_errors=0",
       "error_reporting=E_ALL", "output_buffering=4096", "date.timezone=UTC", "opcache.enable=1"]

NGINX_CONF = """\
worker_processes 1;
pid {dir}/nginx.pid;
error_log {dir}/nginx-error.log;
events {{ worker_connections 4096; }}
http {{
    access_log off;
    include /etc/nginx/mime.types;
    default_type application/octet-stream;
    sendfile on;
    tcp_nopush on;
    keepalive_requests 10000000;
    open_file_cache max=1000;
    client_body_temp_path {dir}/tmp/body;
    proxy_temp_path {dir}/tmp/proxy;
    fastcgi_temp_path {dir}/tmp/fastcgi;
    uwsgi_temp_path {dir}/tmp/uwsgi;
    scgi_temp_path {dir}/tmp/scgi;
    server {{
        listen 127.0.0.1:{port};
        listen 127.0.0.1:{h2port} http2;
        root {site};
        index index.php index.html;
        location / {{ try_files $uri $uri/ /index.php?$query_string; }}
        location ~ \\.php(/|$) {{
            fastcgi_split_path_info ^(.+?\\.php)(/.*)$;
            include /etc/nginx/fastcgi_params;
            fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;
            fastcgi_param PATH_INFO $fastcgi_path_info;
            fastcgi_buffer_size 64k;
            fastcgi_buffers 32 64k;
            fastcgi_read_timeout 300;
            fastcgi_pass unix:{sock};
        }}
    }}
}}
"""

FPM_CONF = """\
[global]
pid = {dir}/fpm.pid
error_log = {dir}/fpm.log
daemonize = no
[www]
listen = {sock}
pm = static
pm.max_children = {n}
clear_env = no
"""


def log(*a):
    print(*a, file=sys.stderr, flush=True)


# ---------------------------------------------------------------- servers


class Cfg:
    def __init__(self, kind, n, label):
        self.kind, self.n, self.label = kind, n, label

    def inflight(self):
        return max(4, 2 * self.n)


def port_open(port):
    try:
        socket.create_connection(("127.0.0.1", port), timeout=0.2).close()
        return True
    except OSError:
        return False


class Server:
    """One configuration, running. Everything it starts is stopped by pid."""

    def __init__(self, cfg, a, site, port, tmp):
        self.cfg, self.a, self.site, self.port, self.tmp = cfg, a, site, port, tmp
        self.procs = []
        self.h2port = port + 1 if cfg.kind == "cgi" else port

    def _spawn(self, cmd, env=None):
        pin = ["taskset", "-c", self.a.server_cpus]
        p = subprocess.Popen(pin + cmd, env=env, stdout=subprocess.DEVNULL,
                             stderr=open(os.path.join(self.tmp, "stderr.log"), "ab"),
                             stdin=subprocess.DEVNULL)
        self.procs.append(p)
        return p

    def _wait(self, port, p, what):
        deadline = time.time() + 20
        while time.time() < deadline:
            if p.poll() is not None:
                raise RuntimeError(f"{what} exited at startup (status {p.returncode})")
            if port_open(port):
                return
            time.sleep(0.05)
        raise RuntimeError(f"{what} did not listen on {port}")

    def start(self):
        c, a = self.cfg, self.a
        if port_open(self.port):
            raise RuntimeError(f"port {self.port} is in use; pick another with --port")
        ini = [x for v in INI for x in ("-d", v)]
        if c.kind == "ours":
            nt = a.network_threads or (1 if c.n <= 2 else max(1, c.n // 4))
            p = self._spawn([a.server, "-l", f"127.0.0.1:{self.port}", "-t", self.site,
                             "--walk-paths", "--php-threads", str(c.n), "--network-threads",
                             str(nt)] + ini)
            self._wait(self.port, p, "php-server")
        elif c.kind == "cli":
            p = self._spawn([a.php_cli, "-n"] + ini + ["-d", "opcache.enable_cli=1", "-S",
                                                        f"127.0.0.1:{self.port}", "-t", self.site])
            self._wait(self.port, p, "php -S")
        else:
            sock = os.path.join(self.tmp, "php.sock")
            for sub in ("body", "proxy", "fastcgi", "uwsgi", "scgi"):
                os.makedirs(os.path.join(self.tmp, "tmp", sub), exist_ok=True)
            if c.label.startswith("fpm"):
                conf = os.path.join(self.tmp, "fpm.conf")
                with open(conf, "w", encoding="utf-8") as f:
                    f.write(FPM_CONF.format(dir=self.tmp, sock=sock, n=c.n))
                backend = self._spawn([a.fpm, "-n", "-y", conf, "-F"] + (["-R"] if os.geteuid() == 0 else [])
                                      + ini)
            else:
                env = dict(os.environ, PHP_FCGI_CHILDREN=str(c.n if c.n > 1 else 0),
                           PHP_FCGI_MAX_REQUESTS="0")
                backend = self._spawn([a.php_cgi, "-n"] + ini + ["-b", sock], env=env)
            for _ in range(200):
                if os.path.exists(sock) or backend.poll() is not None:
                    break
                time.sleep(0.05)
            if backend.poll() is not None:
                raise RuntimeError("the PHP FastCGI backend exited at startup")
            conf = os.path.join(self.tmp, "nginx.conf")
            with open(conf, "w", encoding="utf-8") as f:
                f.write(NGINX_CONF.format(dir=self.tmp, site=self.site, port=self.port,
                                          h2port=self.h2port, sock=sock))
            ng = self._spawn(["nginx", "-p", self.tmp, "-c", conf, "-e",
                              os.path.join(self.tmp, "nginx-error.log"), "-g", "daemon off;"])
            self._wait(self.port, ng, "nginx")
            self._wait(self.h2port, ng, "nginx (h2)")

    def pids(self):
        return [p.pid for p in self.procs if p.poll() is None]

    def stop(self):
        """SIGTERM to each pid this object started, then SIGKILL to whatever
        of them and their children is left; never by name or process group."""
        tracked = {pid for p in self.procs for pid in loadgen.descendants(p.pid)}
        for p in self.procs:
            if p.poll() is None:
                p.terminate()
        for p in self.procs:
            try:
                p.wait(timeout=10)
            except subprocess.TimeoutExpired:
                p.kill()
                p.wait()
        for pid in tracked:
            try:
                os.kill(pid, 0)
            except OSError:
                continue
            if pid not in (os.getpid(),) and self._ours(pid):
                try:
                    os.kill(pid, 9)
                except OSError:
                    pass
        self.procs = []

    def _ours(self, pid):
        """Whether the tracked pid still runs a server binary (guards against pid reuse)."""
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as f:
                cmd = f.read().decode("latin-1")
        except OSError:
            return False
        return any(w in cmd for w in ("php", "nginx"))


# ------------------------------------------------------------------ pages


class Page:
    def __init__(self, label, path, login=False, body=False, warm=3, seconds=None):
        self.label, self.path, self.login, self.body, self.warm = label, path, login, body, warm
        self.seconds = seconds


def get(port, path, headers=None):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=300)
    conn.request("GET", path, headers={"Host": f"127.0.0.1:{port}", **(headers or {})})
    r = conn.getresponse()
    body = r.read()
    conn.close()
    return r.status, body


def build_sets(a, work):
    """{set name: (docroot, [Page], login function or None)}"""
    names = [s for s in a.set.split(",") if s]
    out = {}
    local = [n for n in names if n in ("site", "app", "suite")]
    if local:
        site = os.path.join(work, "site")
        docroot.make_docroot(site, large=a.large, suite="suite" in local)
        if "site" in local:
            pages = [Page("index.html", "/index.html", body=True),
                     Page("hello.php", "/hello.php", body=True),
                     Page("page.php", "/page.php", body=True)]
            if a.large:
                pages += [Page(n, f"/{n}", body=True, warm=1) for n in docroot.LARGE]
            out["site"] = (site, pages, None)
        if "app" in local:
            out["app"] = (site, [Page(p[4:], f"/{p}", body=True) for p in docroot.APP_PAGES], None)
        if "suite" in local:
            files = sorted(f for f in os.listdir(os.path.join(site, "suite")))
            out["suite"] = (site, [Page(f, f"/suite/{f}", body=True, warm=1, seconds=a.suite_seconds)
                                   for f in files], None)
    apps = [n for n in names if n in ("wordpress", "mediawiki")]
    if apps:
        import timing_apps as ta
        why = ta.unavailable()
        if why:
            sys.exit(f"compare_apps.py: {', '.join(apps)} cannot run here: {why}")
        for app in apps:
            install = ta.install_wordpress if app == "wordpress" else ta.install_mediawiki
            spec = ta.WORDPRESS if app == "wordpress" else ta.MEDIAWIKI
            wd = os.path.join(ta.WORK, app)
            if not (a.reuse_install and os.path.isdir(wd)):
                os.makedirs(ta.WORK, exist_ok=True)
                logf = os.path.join(ta.WORK, f"{app}-bench.log")
                open(logf, "w").close()
                log(f"# installing {app} with {a.ref} (minutes; --reuse-install skips it next time)")
                wd = install(a.ref, a.port, logf)
            pages = [Page(lbl, path, login=logged_in, warm=2) for lbl, path, _data, logged_in in spec]
            out[app] = (wd, pages, ta.wordpress_login if app == "wordpress" else None)
    return out


# ------------------------------------------------------------------ run


def median(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None


def measure_set(name, site, pages, login, cfgs, a, protos, work):
    """{proto: {page label: {cfg label: [run, ...]}}} plus {(page, cfg): note}."""
    res = {p: {pg.label: {c.label: [] for c in cfgs} for pg in pages} for p in protos}
    notes = {}
    reference = {}
    for rnd in range(a.rounds):
        order = cfgs[rnd % len(cfgs):] + cfgs[: rnd % len(cfgs)]
        for cfg in order:
            tmp = tempfile.mkdtemp(prefix="bench-apps-", dir=work)
            srv = Server(cfg, a, site, a.port, tmp)
            try:
                srv.start()
                cookie = {}
                if login is not None:
                    import timing_apps as ta
                    cl = ta.Client(a.port)
                    login(cl)
                    cookie = {"Cookie": "; ".join(f"{k}={v}" for k, v in cl.cookies.items())}
                for pg in pages:
                    hdr = cookie if pg.login else {}
                    for _ in range(pg.warm):
                        get(a.port, pg.path, hdr)
                    status, body = get(a.port, pg.path, hdr)
                    key = (pg.label, cfg.label)
                    if status >= 400:
                        notes[key] = f"status {status}"
                    if pg.body:
                        ref = reference.setdefault(pg.label, body)
                        if body != ref:
                            notes[key] = f"BODY DIFFERS from {cfgs[0].label if cfgs else '?'}"
                    for proto in protos:
                        if proto == "h2" and cfg.kind == "cli":
                            continue
                        flight = cfg.inflight()
                        if proto == "h2":
                            streams = min(a.streams, flight)
                            conns = max(1, math.ceil(flight / streams))
                            port = srv.h2port
                        else:
                            streams, conns, port = 1, flight, a.port
                        r = loadgen.run_load(
                            f"http://127.0.0.1:{port}{pg.path}", proto, conns, streams,
                            pg.seconds or a.seconds, a.warmup, a.procs, list(hdr.items()),
                            srv.pids())
                        res[proto][pg.label][cfg.label].append(r)
                        log(f"  [{name}] r{rnd + 1} {cfg.label:<8} {proto} {pg.label:<22} "
                            f"{r['rps']:>9.0f} req/s  p99 {r['p99_ms']:.2f} ms  "
                            f"cpu {r['cpu_us_per_req'] or 0:.0f} us/req  lg {r['lg_cpu']:.2f}")
            except (RuntimeError, OSError, http.client.HTTPException) as e:
                log(f"  [{name}] {cfg.label}: {e}")
                notes[("*", cfg.label)] = str(e)
            finally:
                srv.stop()
                shutil.rmtree(tmp, ignore_errors=True)
    return res, notes


def summarise(runs):
    """One cell from the rounds' runs (medians); None without a run."""
    if not runs:
        return None
    bad = sum(loadgen.non_ok(r["status"]) + r["errors"] for r in runs)
    return {
        "rps": median(r["rps"] for r in runs),
        "p50": median(r["p50_ms"] for r in runs),
        "p99": median(r["p99_ms"] for r in runs),
        "cpu": median(r["cpu_us_per_req"] for r in runs),
        "mbps": median(r["mbps"] for r in runs),
        "lg": max(r["lg_cpu"] / r["procs"] for r in runs),
        "bad": bad,
        "reconnects": sum(r["reconnects"] for r in runs),
    }


def fmt(x, spec):
    return "-" if x is None else format(x, spec)


def ratio(num, den):
    return None if not num or not den else num / den


def print_table(headers, rows):
    w = [max(len(str(x)) for x in col) for col in zip(headers, *rows)]
    print("  ".join(h.ljust(w[i]) if i == 0 else h.rjust(w[i]) for i, h in enumerate(headers)))
    for row in rows:
        print("  ".join(str(c).ljust(w[i]) if i == 0 else str(c).rjust(w[i]) for i, c in enumerate(row)))
    print()


def report(name, proto, pages, cfgs, cells, notes, a):
    print(f"## {name} / {proto}  (median of {a.rounds} rounds x {a.seconds:g}s; "
          f"in flight max(4, 2N); server CPUs {a.server_cpus})\n")
    rows = []
    for pg in pages:
        for c in cfgs:
            s = cells[(pg.label, c.label)]
            if s is None:
                continue
            flags = []
            if s["bad"]:
                flags.append(f"{s['bad']} bad")
            if s["reconnects"]:
                flags.append(f"{s['reconnects']} reconn")
            if s["lg"] > 0.9:
                flags.append("LOADGEN-BOUND")
            n = notes.get((pg.label, c.label))
            if n:
                flags.append(n)
            rows.append([pg.label, c.label, fmt(s["rps"], ".0f"), fmt(s["p50"], ".2f"),
                         fmt(s["p99"], ".2f"), fmt(s["cpu"], ".0f"), fmt(s["mbps"], ".0f"),
                         " ".join(flags)])
    print_table(["page", "server", "req/s", "p50 ms", "p99 ms", "cpu us/req", "MB/s", "notes"], rows)

    def ratios(title, pairs):
        if not pairs:
            return
        print(f"{title}  (> 1 favours ours: req/s ours/ref; p99 and cpu ref/ours)\n")
        head = ["page"]
        for ours, ref in pairs:
            head += [f"{ours.label} vs {ref.label} rps", "p99", "cpu"]
        out = []
        for pg in pages:
            row = [pg.label]
            for ours, ref in pairs:
                o, r = cells[(pg.label, ours.label)], cells[(pg.label, ref.label)]
                if o and r:
                    row += [fmt(ratio(o["rps"], r["rps"]), ".2f") + "x",
                            fmt(ratio(r["p99"], o["p99"]), ".2f") + "x",
                            fmt(ratio(r["cpu"], o["cpu"]), ".2f") + "x"]
                else:
                    row += ["-", "-", "-"]
            out.append(row)
        print_table(head, out)

    ours = [c for c in cfgs if c.kind == "ours"]
    cgi = {c.n: c for c in cfgs if c.kind == "cgi"}
    cli = [c for c in cfgs if c.kind == "cli"]
    ratios("ours-N / cgi-N (same worker count)", [(o, cgi[o.n]) for o in ours if o.n in cgi])
    ratios("ours-N / php -S (one thread)", [(o, cli[0]) for o in ours] if cli else [])
    ratios("ours-N / ours-1 (scaling; cpu column > 1 means less CPU per request)",
           [(o, ours[0]) for o in ours[1:]] if ours and ours[0].n == 1 else [])


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--server", default=os.path.join(ROOT, "target", "release", "php-server"))
    ap.add_argument("--php-cgi", default="/usr/bin/php-cgi8.5")
    ap.add_argument("--php-cli", default="/usr/bin/php8.5", help="for `php -S`")
    ap.add_argument("--ref", default="/usr/bin/php8.5", help="installs WordPress/MediaWiki")
    ap.add_argument("--fpm", default=shutil.which("php-fpm8.5") or shutil.which("php-fpm")
                    or shutil.which("php-fpm8.5", path="/usr/sbin"),
                    help="php-fpm binary (default: found on PATH; else php-cgi is used)")
    ap.add_argument("--threads", default="1,4,8", help="PHP threads / workers per configuration")
    ap.add_argument("--set", default="site,app")
    ap.add_argument("--large", action="store_true", help="add big.bin and huge.bin to `site`")
    ap.add_argument("--proto", default="h1", help="h1, h2 or h1,h2 (php -S speaks h1 only)")
    ap.add_argument("--streams", type=int, default=4, help="h2 streams per connection")
    ap.add_argument("--seconds", type=float, default=3)
    ap.add_argument("--suite-seconds", type=float, default=10)
    ap.add_argument("--warmup", type=float, default=0.5)
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--procs", type=int, default=0, help="load generator processes (default: one per load CPU)")
    ap.add_argument("--server-cpus", default="0,1", help="taskset list for every server")
    ap.add_argument("--load-cpus", default="2", help="taskset list for the load generator")
    ap.add_argument("--network-threads", type=int, default=0, help="php-server's (default: 1, N/4 from 8)")
    ap.add_argument("--port", type=int, default=18090, help="HTTP port (h2 on nginx: port + 1)")
    ap.add_argument("--filter", help="regex on 'set/page'")
    ap.add_argument("--no-ours", action="store_true")
    ap.add_argument("--no-cgi", action="store_true")
    ap.add_argument("--no-cli", action="store_true")
    ap.add_argument("--reuse-install", action="store_true",
                    help="keep a WordPress/MediaWiki install from an earlier run (same --port)")
    ap.add_argument("--json", help="write every run to this file")
    a = ap.parse_args()

    def cpus(spec):
        out = set()
        for part in spec.split(","):
            lo, _, hi = part.partition("-")
            out.update(range(int(lo), int(hi or lo) + 1))
        return out

    load = cpus(a.load_cpus)
    os.sched_setaffinity(0, load)
    a.procs = a.procs or len(load)
    protos = [p for p in a.proto.split(",") if p in ("h1", "h2")]
    threads = [int(t) for t in a.threads.split(",") if t]
    for tool in ("taskset", "nginx"):
        if not a.no_cgi and not shutil.which(tool):
            sys.exit(f"missing: {tool}")
    cfgs = []
    if not a.no_cli:
        cfgs.append(Cfg("cli", 1, "cli"))
    if not a.no_cgi:
        impl = "fpm" if a.fpm else "cgi"
        cfgs += [Cfg("cgi", n, f"{impl}-{n}") for n in threads]
    if not a.no_ours:
        if not os.access(a.server, os.X_OK):
            sys.exit(f"missing {a.server}: cargo build --release -p php-cli --features fast")
        cfgs += [Cfg("ours", n, f"ours-{n}") for n in threads]
    if not cfgs or not protos:
        sys.exit("nothing to run")

    work = tempfile.mkdtemp(prefix="bench-apps-work-")
    everything = {}
    try:
        sets = build_sets(a, work)
        for name, (site, pages, login) in sets.items():
            if a.filter:
                pages = [p for p in pages if re.search(a.filter, f"{name}/{p.label}")]
            if not pages:
                continue
            log(f"# {name}: {len(pages)} pages x {len(cfgs)} servers x {a.rounds} rounds")
            res, notes = measure_set(name, site, pages, login, cfgs, a, protos, work)
            everything[name] = {p: {pg: {c: r for c, r in cs.items()} for pg, cs in pgs.items()}
                                for p, pgs in res.items()}
            for proto in protos:
                cells = {(pg.label, c.label): summarise(res[proto][pg.label][c.label])
                         for pg in pages for c in cfgs}
                report(name, proto, pages, cfgs, cells, notes, a)
            for (page, cfg), n in sorted(notes.items()):
                if page == "*":
                    print(f"NOTE {name}: {cfg}: {n}")
        if a.json:
            with open(a.json, "w", encoding="utf-8") as f:
                json.dump(everything, f, indent=1)
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
