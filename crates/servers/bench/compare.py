#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Our application server against nginx, on one small website.

The site has a static page (`index.html`), a minimal script (`hello.php`),
a page that does some work (`page.php`: builds, sorts and renders a
200-row table) and two large files: `big.bin` (4 MiB, which our server
keeps in memory) and `huge.bin` (32 MiB, over its 16 MiB per-file limit,
so streamed from disk; nginx uses `sendfile` for both). Each server under
test serves the same files:

- `ours`: `php-server` (crates/servers/single-process), one network thread
  and one PHP thread;
- `nginx`: nginx with one worker, serving static files itself and passing
  `.php` to C's `php-cgi8.5` over FastCGI on a unix socket, one process
  (as one php-fpm worker would; php-fpm is not installed here).

Both servers are pinned to the same two CPUs and `ab` to a third, so the
run stays within the box's three-CPU budget and neither server gets more
cores than the other. Before measuring, every page's body must be the same
from both servers. Then each (page, server) pair runs `ab -k` for a fixed
time, several rounds with the servers interleaved (the box is loaded, so
drift hits both alike), and the median round is reported. Wall-clock
rates on a loaded box swing from round to round, so each run also reports
the CPU time the server's processes used per request (from `/proc`: user
plus system time, nginx's worker and php-cgi included), which load does not
change: the column to trust for "which costs less". `ab` reads 8 KiB
at a time on one CPU, which would make it the bottleneck for the large
files, so those use a keep-alive HTTP/1.1 client here that reads into a
large buffer, and report bytes per second as well.

    crates/servers/bench/compare.py [--server target/release/php-server]
        [--seconds 5] [--rounds 3] [--static-c 8] [--php-c 4]
"""

import argparse
import os
import random
import threading
import re
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import urllib.request

PAGES = {
    "index.html": "<!doctype html>\n<html><head><title>Static</title></head><body>\n"
    + "".join(f"<p>Paragraph {i}: the quick brown fox jumps over the lazy dog.</p>\n" for i in range(150))
    + "</body></html>\n",
    "hello.php": '<?php echo "Hello, world!\\n";\n',
    "page.php": """<?php
$rows = [];
for ($i = 1; $i <= 200; $i++) {
    $rows[] = ['id' => $i, 'name' => "Item <$i> & co", 'price' => $i * 1.25,
               'tags' => ['a' . $i % 7, 'b' . $i % 11]];
}
usort($rows, fn($a, $b) => $b['price'] <=> $a['price']);
?><!doctype html>
<html><head><title>Catalogue</title></head><body>
<h1>Catalogue</h1>
<table>
<?php foreach ($rows as $r): ?>
<tr><td><?= $r['id'] ?></td><td><?= htmlspecialchars($r['name']) ?></td><td><?= number_format($r['price'], 2) ?></td><td><?= implode(', ', $r['tags']) ?></td></tr>
<?php endforeach; ?>
</table>
<p><?= count($rows) ?> items, total <?= number_format(array_sum(array_column($rows, 'price')), 2) ?></p>
</body></html>
""",
}

LARGE = {"big.bin": 4 << 20, "huge.bin": 32 << 20}

NGINX_CONF = """\
worker_processes 1;
pid {dir}/nginx.pid;
error_log {dir}/nginx-error.log;
events {{ worker_connections 1024; }}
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
        root {site};
        index index.php index.html;
        location / {{ try_files $uri $uri/ /index.php?$query_string; }}
        location ~ \\.php$ {{
            include /etc/nginx/fastcgi_params;
            fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;
            fastcgi_pass unix:{dir}/php-cgi.sock;
        }}
    }}
}}
"""

SERVER_CPUS = "0,1"
AB_CPU = "2"


def wait_for_port(port, proc, what):
    deadline = time.time() + 10
    while time.time() < deadline:
        if proc.poll() is not None:
            sys.exit(f"{what} exited at startup (status {proc.returncode})")
        try:
            socket.create_connection(("127.0.0.1", port), timeout=0.2).close()
            return
        except OSError:
            time.sleep(0.05)
    sys.exit(f"{what} did not listen on {port}")


def fetch(port, page):
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/{page}", timeout=10) as r:
        return r.status, r.read()


CLK_TCK = os.sysconf("SC_CLK_TCK")


def cpu_seconds(pids):
    """User plus system time used so far by `pids` (all their threads)."""
    total = 0
    for pid in pids:
        try:
            with open(f"/proc/{pid}/stat", encoding="ascii") as f:
                fields = f.read().rsplit(")", 1)[1].split()
            total += int(fields[11]) + int(fields[12])
        except OSError:
            pass
    return total / CLK_TCK


def children(pid):
    try:
        with open(f"/proc/{pid}/task/{pid}/children", encoding="ascii") as f:
            return [int(c) for c in f.read().split()]
    except OSError:
        return []


def ab(port, page, seconds, conc):
    """Runs ab once; returns (requests/s, mean ms per request, failures,
    keep-alive requests, requests)."""
    out = subprocess.run(
        ["taskset", "-c", AB_CPU, "ab", "-q", "-k", "-c", str(conc), "-t", str(seconds),
         "-n", "100000000", f"http://127.0.0.1:{port}/{page}"],
        capture_output=True, text=True, check=False,
    ).stdout

    def num(label):
        m = re.search(rf"^{label}:\s+([\d.]+)", out, re.M)
        return float(m.group(1)) if m else 0.0

    bad = num("Failed requests") + num("Non-2xx responses")
    if num("Complete requests") == 0:
        bad = float("inf")
    return (num("Requests per second"), num("Time per request"), bad, num("Keep-Alive requests"),
            num("Complete requests"))


def fetch_loop(port, page, seconds, conc):
    """Keep-alive GETs of a large file on `conc` connections for `seconds`;
    returns (requests/s, mean ms per request, failures, bytes/s, requests)."""
    stop = time.time() + seconds
    done, failed, nbytes = [0], [0], [0]
    lock = threading.Lock()
    request = f"GET /{page} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".encode()

    def worker():
        own_buf = bytearray(4 << 20)
        own = memoryview(own_buf)
        n = got = bad = 0
        try:
            s = socket.create_connection(("127.0.0.1", port))
            while time.time() < stop:
                s.sendall(request)
                head = b""
                while b"\r\n\r\n" not in head:
                    chunk = s.recv(65536)
                    if not chunk:
                        raise OSError("closed")
                    head += chunk
                head, rest = head.split(b"\r\n\r\n", 1)
                m = re.search(rb"(?im)^content-length:\s*(\d+)", head)
                if not head.startswith(b"HTTP/1.1 200") or not m:
                    bad += 1
                    break
                left = int(m.group(1)) - len(rest)
                while left > 0:
                    k = s.recv_into(own, min(left, len(own_buf)))
                    if k == 0:
                        raise OSError("closed")
                    left -= k
                n += 1
                got += int(m.group(1))
            s.close()
        except OSError:
            bad += 1
        with lock:
            done[0] += n
            failed[0] += bad
            nbytes[0] += got

    t0 = time.time()
    threads = [threading.Thread(target=worker) for _ in range(conc)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    took = time.time() - t0
    rps = done[0] / took
    return rps, (conc * 1000 / rps) if rps else 0.0, failed[0], nbytes[0] / took, done[0]


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--server", default="target/release/php-server")
    ap.add_argument("--php-cgi", default="/usr/bin/php-cgi8.5")
    ap.add_argument("--seconds", type=float, default=5)
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--static-c", type=int, default=8, help="ab concurrency for the static page")
    ap.add_argument("--php-c", type=int, default=4, help="ab concurrency for the PHP pages")
    ap.add_argument("--large-c", type=int, default=4, help="connections for the large files")
    ap.add_argument("--ours-port", type=int, default=18080)
    ap.add_argument("--nginx-port", type=int, default=18081)
    args = ap.parse_args()
    # The large-file client runs in this process: on ab's CPU.
    os.sched_setaffinity(0, {int(AB_CPU)})

    for tool in ("nginx", "ab", "taskset", args.php_cgi, args.server):
        if not shutil.which(tool) and not os.access(tool, os.X_OK):
            sys.exit(f"missing: {tool}")

    work = tempfile.mkdtemp(prefix="server-bench-")
    site = os.path.join(work, "site")
    os.makedirs(site)
    for sub in ("body", "proxy", "fastcgi", "uwsgi", "scgi"):
        os.makedirs(os.path.join(work, "tmp", sub))
    for name, body in PAGES.items():
        with open(os.path.join(site, name), "w", encoding="utf-8") as f:
            f.write(body)
    rng = random.Random(1)
    for name, size in LARGE.items():
        with open(os.path.join(site, name), "wb") as f:
            f.write(rng.randbytes(size))
    conf = os.path.join(work, "nginx.conf")
    with open(conf, "w", encoding="utf-8") as f:
        f.write(NGINX_CONF.format(dir=work, site=site, port=args.nginx_port))

    procs = []
    try:
        # C's PHP: one php-cgi process (PHP_FCGI_CHILDREN=0), no request limit,
        # no php.ini (as ours has none); opcache is on, as it is by default.
        env = dict(os.environ, PHP_FCGI_CHILDREN="0", PHP_FCGI_MAX_REQUESTS="0")
        procs.append(subprocess.Popen(
            ["taskset", "-c", SERVER_CPUS, args.php_cgi, "-n", "-d", "memory_limit=1G",
             "-b", os.path.join(work, "php-cgi.sock")],
            env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL))
        nginx = subprocess.Popen(
            ["taskset", "-c", SERVER_CPUS, "nginx", "-p", work, "-c", conf, "-e",
             os.path.join(work, "nginx-error.log"), "-g", "daemon off;"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        procs.append(nginx)
        ours = subprocess.Popen(
            ["taskset", "-c", SERVER_CPUS, args.server, "-l", f"127.0.0.1:{args.ours_port}",
             "-t", site, "--php-threads", "1", "--network-threads", "1",
             "-d", "memory_limit=1G"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        procs.append(ours)
        wait_for_port(args.nginx_port, nginx, "nginx")
        wait_for_port(args.ours_port, ours, "php-server")
        servers = {"ours": args.ours_port, "nginx": args.nginx_port}

        pages = list(PAGES) + list(LARGE)
        ok = True
        for page in pages:
            got = {name: fetch(port, page) for name, port in servers.items()}
            if got["ours"] != got["nginx"]:
                ok = False
                print(f"MISMATCH on {page}: ours {got['ours'][0]} {len(got['ours'][1])} bytes, "
                      f"nginx {got['nginx'][0]} {len(got['nginx'][1])} bytes")
        if not ok:
            sys.exit("the servers disagree; not measuring")
        # (nginx's worker has served by now, so it exists.)
        groups = {"ours": [ours.pid], "nginx": [nginx.pid, procs[0].pid, *children(nginx.pid)]}
        print(f"bodies identical on all {len(pages)} pages; measuring "
              f"{args.rounds} rounds x {args.seconds:g}s per page and server\n")

        def plan(page):
            if page in LARGE:
                return fetch_loop, args.large_c
            return ab, args.static_c if page.endswith(".html") else args.php_c

        results = {}
        for page in pages:
            run, conc = plan(page)
            for port in servers.values():
                run(port, page, 1, conc)  # warm up
            for _ in range(args.rounds):
                for name, port in servers.items():
                    before = cpu_seconds(groups[name])
                    r = run(port, page, args.seconds, conc)
                    cpu = cpu_seconds(groups[name]) - before
                    us = cpu * 1e6 / r[4] if r[4] else 0.0
                    results.setdefault((page, name), []).append((*r, us))

        print(f"{'page':<12} {'server':<6} {'conc':>4} {'req/s':>10} {'ms/req':>8} "
              f"{'spread':>8} {'keepalive':>9} {'bad':>4} {'cpu us/req':>11}   "
              f"ours vs nginx: req/s, cpu")
        for page in pages:
            run, conc = plan(page)
            med, cpu = {}, {}
            for name in servers:
                runs = results[(page, name)]
                rps = [r[0] for r in runs]
                mid = sorted(runs, key=lambda r: r[0])[len(runs) // 2]
                med[name] = statistics.median(rps)
                cpu[name] = statistics.median(r[5] for r in runs)
                spread = (max(rps) - min(rps)) / med[name] * 100 if med[name] else 0
                ka = "yes" if mid[3] > 0 or page in LARGE else "NO"
                bad = int(sum(r[2] for r in runs)) if all(r[2] != float("inf") for r in runs) else "all"
                ratio = ""
                if name == "nginx" and med["nginx"]:
                    ratio = f"{med['ours'] / med['nginx']:.2f}x"
                    if cpu["ours"]:
                        ratio += f" {cpu['nginx'] / cpu['ours']:.2f}x"
                rate = f"  {mid[3] / 1e9:.2f} GB/s" if page in LARGE else ""
                print(f"{page:<12} {name:<6} {conc:>4} {med[name]:>10.0f} {mid[1]:>8.3f} "
                      f"{spread:>7.1f}% {ka:>9} {bad!s:>4} {cpu[name]:>11.1f}   {ratio:<12}{rate}")
        print("\nreq/s: median round; spread: (max - min) / median over the rounds; cpu: the "
              "server's CPU time per request, median round.\nRatios > 1 favour ours: req/s "
              "ours / nginx, then cpu nginx / ours.")
    finally:
        for p in procs:
            p.terminate()
        for p in procs:
            try:
                p.wait(timeout=5)
            except subprocess.TimeoutExpired:
                p.kill()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
