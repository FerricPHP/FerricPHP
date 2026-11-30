#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Our application server against nginx, on one small website.

The site has a static page (`index.html`), a minimal script (`hello.php`)
and a page that does some work (`page.php`: builds, sorts and renders a
200-row table). Each server under test serves the same files:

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
drift hits both alike), and the median round is reported.

    crates/servers/bench/compare.py [--server target/release/php-server]
        [--seconds 5] [--rounds 3] [--static-c 8] [--php-c 4]
"""

import argparse
import os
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


def ab(port, page, seconds, conc):
    """Runs ab once; returns (requests/s, mean ms per request, failures)."""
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
    return num("Requests per second"), num("Time per request"), bad, num("Keep-Alive requests")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--server", default="target/release/php-server")
    ap.add_argument("--php-cgi", default="/usr/bin/php-cgi8.5")
    ap.add_argument("--seconds", type=float, default=5)
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--static-c", type=int, default=8, help="ab concurrency for the static page")
    ap.add_argument("--php-c", type=int, default=4, help="ab concurrency for the PHP pages")
    ap.add_argument("--ours-port", type=int, default=18080)
    ap.add_argument("--nginx-port", type=int, default=18081)
    args = ap.parse_args()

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

        ok = True
        for page in PAGES:
            got = {name: fetch(port, page) for name, port in servers.items()}
            if got["ours"] != got["nginx"]:
                ok = False
                print(f"MISMATCH on {page}: ours {got['ours'][0]} {len(got['ours'][1])} bytes, "
                      f"nginx {got['nginx'][0]} {len(got['nginx'][1])} bytes")
        if not ok:
            sys.exit("the servers disagree; not measuring")
        print(f"bodies identical on all {len(PAGES)} pages; measuring "
              f"{args.rounds} rounds x {args.seconds:g}s per page and server\n")

        results = {}
        for page in PAGES:
            conc = args.static_c if page.endswith(".html") else args.php_c
            for port in servers.values():
                ab(port, page, 1, conc)  # warm up
            for _ in range(args.rounds):
                for name, port in servers.items():
                    results.setdefault((page, name), []).append(ab(port, page, args.seconds, conc))

        print(f"{'page':<12} {'server':<6} {'conc':>4} {'req/s':>10} {'ms/req':>8} "
              f"{'spread':>8} {'keepalive':>9} {'bad':>4}   ours vs nginx")
        for page in PAGES:
            conc = args.static_c if page.endswith(".html") else args.php_c
            med = {}
            for name in servers:
                runs = results[(page, name)]
                rps = [r[0] for r in runs]
                mid = sorted(runs, key=lambda r: r[0])[len(runs) // 2]
                med[name] = statistics.median(rps)
                spread = (max(rps) - min(rps)) / med[name] * 100 if med[name] else 0
                ka = "yes" if mid[3] > 0 else "NO"
                bad = int(sum(r[2] for r in runs)) if all(r[2] != float("inf") for r in runs) else "all"
                ratio = ""
                if name == "nginx" and med["nginx"]:
                    ratio = f"{med['ours'] / med['nginx']:.2f}x"
                print(f"{page:<12} {name:<6} {conc:>4} {med[name]:>10.0f} {mid[1]:>8.3f} "
                      f"{spread:>7.1f}% {ka:>9} {bad!s:>4}   {ratio}")
        print("\nreq/s: median round; spread: (max - min) / median over the rounds; "
              "ratio > 1 means ours serves more requests per second.")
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
