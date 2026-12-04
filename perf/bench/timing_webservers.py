"""The web-server part of timing.py: how much load each way of serving PHP
copes with. Our php-server against the stacks people run PHP on (nginx or
Caddy in front of php-fpm) and against `php -S`, ours and C's.

Each stack serves the same WordPress install as the apps table
(timing_apps.py installs it into target/timing-apps/wordpress, siteurl
127.0.0.1:8795, so every stack listens there) and is loaded with ApacheBench
(`ab -k`), one level after another: 1, 2, 4, ... simulated users (clients
with a request always in flight) up to WEB_MAX_USERS, SECONDS seconds per
level, after a warm-up that reaches every PHP worker. A stack copes with a
level while at most WEB_MAX_ERR_PCT % of its answers fail or are not 2xx
and its 95th-percentile latency stays within WEB_MAX_P95_MS; the first
level it does not cope with ends its sweep. Reported per level: requests
per second, mean, median and 95th-percentile latency, errors; per stack:
its peak requests per second and the most users it coped with.

Stacks (a stack whose binaries are missing is skipped with a note):
  php-server            ours, as it ships: listen address and document root
                        only, no tuning flag (its PHP threads default to the
                        CPUs it may run on)
  nginx + C php-fpm     the usual production stack (php8.5-fpm, its own
                        php.ini, which is php.ini-production)
  caddy + C php-fpm     Caddy's `php_fastcgi`, the same php-fpm
  nginx + our php-fpm   our engine behind nginx: separates the engine's cost
  caddy + our php-fpm   from the HTTP server's
  php -S (ours)         the CLI's development server, one process as it
  php -S (C)            ships (PHP_CLI_SERVER_WORKERS unset)
and a static file (WordPress's readme.html) on php-server, nginx and Caddy.

The server stack is pinned to WEB_CORES (default 10-14) and ab to
WEB_LOAD_CORE (default 15); php-fpm gets one static worker per server core,
nginx one worker process per core, and php-server and Caddy see the cores
through their affinity. MariaDB is not pinned. The PHP settings that change
a page's work are timing_apps.SETTINGS for every PHP side. ab is
single-threaded: a level in which ab itself used the whole of its core is
marked `ab-bound` (its figure is ab's limit, not the server's).

Environment: WEB_CORES, WEB_LOAD_CORE, WEB_SECONDS (default 10 per level),
WEB_MAX_USERS (default 512), WEB_MAX_ERR_PCT (default 1), WEB_MAX_P95_MS
(default 5000), C_FPM (default /usr/sbin/php-fpm8.5), NGINX (default
/usr/sbin/nginx), CADDY (default /usr/bin/caddy), AB (default /usr/bin/ab).
"""
import os
import re
import resource
import shutil
import socket
import subprocess
import tempfile
import time

import timing_apps

PORT = 8795
CORES = os.environ.get('WEB_CORES', '10-14')
LOAD_CORE = os.environ.get('WEB_LOAD_CORE', '15')
SECONDS = int(os.environ.get('WEB_SECONDS', '10'))
MAX_USERS = int(os.environ.get('WEB_MAX_USERS', '512'))
MAX_ERR_PCT = float(os.environ.get('WEB_MAX_ERR_PCT', '1'))
MAX_P95_MS = float(os.environ.get('WEB_MAX_P95_MS', '5000'))
C_FPM = os.environ.get('C_FPM', '/usr/sbin/php-fpm8.5')
NGINX = os.environ.get('NGINX', '/usr/sbin/nginx')
CADDY = os.environ.get('CADDY', '/usr/bin/caddy')
AB = os.environ.get('AB', '/usr/bin/ab')

# (label, path): the PHP page and the static file the sweeps load.
PAGES = [('wp/home', '/')]
STATIC = [('static/readme.html', '/readme.html')]


def levels():
    """1, 2, 4, ... up to MAX_USERS (and MAX_USERS itself)."""
    n = 1
    while n < MAX_USERS:
        yield n
        n *= 2
    yield MAX_USERS


def ncores(spec):
    """How many CPUs a taskset list such as 10-14 or 1,3,5-7 names."""
    n = 0
    for part in spec.split(','):
        a, _, b = part.partition('-')
        n += int(b or a) - int(a) + 1
    return n


def port_free():
    try:
        socket.create_connection(('127.0.0.1', PORT), timeout=0.2).close()
    except OSError:
        return True
    return False


def wait_port(procs, what, log):
    for _ in range(200):
        for p in procs:
            if p.poll() is not None:
                raise RuntimeError(f'{what} ended at once (see {log})')
        try:
            socket.create_connection(('127.0.0.1', PORT), timeout=0.2).close()
            return
        except OSError:
            time.sleep(0.05)
    raise RuntimeError(f'{what} did not open port {PORT} (see {log})')


def wait_socket(path, proc, what, log):
    for _ in range(200):
        if proc.poll() is not None:
            raise RuntimeError(f'{what} ended at once (see {log})')
        if os.path.exists(path):
            return
        time.sleep(0.05)
    raise RuntimeError(f'{what} did not create {path} (see {log})')


def pinned(cmd):
    return ['taskset', '-c', CORES] + cmd


def start(cmd, log, env=None, cwd=None):
    f = open(log, 'a')
    f.write(f'$ {" ".join(cmd)}\n')
    f.flush()
    return subprocess.Popen(cmd, stdout=f, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                            env=env, cwd=cwd)


def stop(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(timeout=10)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()


def fpm(binary, ours, d, workers, log):
    """php-fpm with `workers` static workers on a unix socket in `d`."""
    sock = os.path.join(d, 'fpm.sock')
    conf = os.path.join(d, 'fpm.conf')
    with open(conf, 'w') as f:
        f.write(f'[global]\npid = {d}/fpm.pid\nerror_log = {d}/fpm-error.log\ndaemonize = no\n'
                f'[www]\nlisten = {sock}\npm = static\npm.max_children = {workers}\n'
                'catch_workers_output = yes\n')
    # C keeps its own php.ini (php.ini-production, with the extensions it
    # loads); ours has its extensions built in.
    cmd = [binary] + (['-n'] if ours else []) + timing_apps.SETTINGS + ['-y', conf, '-F']
    p = start(pinned(cmd), log)
    wait_socket(sock, p, 'php-fpm', log)
    return p, sock


def nginx(work, d, sock, log):
    conf = os.path.join(d, 'nginx.conf')
    php = (f'''
        location / {{ try_files $uri $uri/ /index.php?$args; }}
        location ~ \\.php$ {{
            try_files $uri =404;
            include /etc/nginx/fastcgi_params;
            fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;
            fastcgi_pass unix:{sock};
        }}''' if sock else '')
    temps = ' '.join(f'{k}_temp_path {d}/{k};' for k in ('client_body', 'fastcgi', 'proxy',
                                                         'uwsgi', 'scgi'))
    with open(conf, 'w') as f:
        f.write(f'''worker_processes {ncores(CORES)};
pid {d}/nginx.pid;
error_log {d}/nginx-error.log;
daemon off;
events {{ worker_connections 4096; }}
http {{
    access_log off;
    {temps}
    include /etc/nginx/mime.types;
    sendfile on;
    tcp_nopush on;
    keepalive_requests 100000;
    server {{
        listen 127.0.0.1:{PORT};
        root {work};
        index index.php index.html;{php}
    }}
}}
''')
    return start(pinned([NGINX, '-p', d, '-e', f'{d}/nginx-error.log', '-c', conf]), log)


def caddy(work, d, sock, log):
    conf = os.path.join(d, 'Caddyfile')
    php = f'    php_fastcgi unix/{sock}\n' if sock else ''
    with open(conf, 'w') as f:
        f.write(f'{{\n    admin off\n    auto_https off\n}}\n'
                f'http://127.0.0.1:{PORT} {{\n    root * {work}\n{php}    file_server\n}}\n')
    env = dict(os.environ, XDG_DATA_HOME=d, XDG_CONFIG_HOME=d, HOME=d)
    return start(pinned([CADDY, 'run', '--config', conf, '--adapter', 'caddyfile']), log,
                 env=env)


def php_server(binary, work, log):
    cmd = [binary] + timing_apps.SETTINGS + ['-l', f'127.0.0.1:{PORT}', '-t', work]
    return start(pinned(cmd), log, cwd=work)


def php_cli_server(binary, work, log):
    """`php -S`, one process as it ships."""
    env = {k: v for k, v in os.environ.items() if k != 'PHP_CLI_SERVER_WORKERS'}
    cmd = [binary] + timing_apps.SETTINGS + ['-S', f'127.0.0.1:{PORT}', '-t', work]
    return start(pinned(cmd), log, env=env, cwd=work)


def ab(path, conc, n=None, seconds=None):
    """ab's report as a dict, and whether ab used the whole of its core."""
    cmd = ['taskset', '-c', LOAD_CORE, AB, '-k', '-s', '30', '-c', str(conc)]
    cmd += ['-t', str(seconds), '-n', '10000000'] if seconds else ['-n', str(n)]
    cmd.append(f'http://127.0.0.1:{PORT}{path}')
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    t0 = time.perf_counter()
    r = subprocess.run(cmd, capture_output=True, text=True)
    wall = time.perf_counter() - t0
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    cpu = (after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime)
    out = r.stdout

    def num(rx, default=0.0):
        m = re.search(rx, out, re.M)
        return float(m.group(1)) if m else default
    return {
        'rps': num(r'^Requests per second:\s+([\d.]+)'),
        'mean': num(r'^Time per request:\s+([\d.]+) \[ms\] \(mean\)$'),
        'p50': num(r'^\s+50%\s+(\d+)'),
        'p95': num(r'^\s+95%\s+(\d+)'),
        'done': int(num(r'^Complete requests:\s+(\d+)')),
        'failed': int(num(r'^Failed requests:\s+(\d+)')),
        'non2xx': int(num(r'^Non-2xx responses:\s+(\d+)')),
        'bound': wall > 0 and cpu / wall >= 0.9,
        'ok': r.returncode == 0,
        'err': r.stderr.strip().splitlines()[-1] if r.returncode and r.stderr.strip() else '',
    }


def copes(rep):
    """Whether a level's report is within the limits (see the module doc)."""
    if not rep['ok'] or not rep['done']:
        return False
    errors = rep['failed'] + rep['non2xx']
    return 100.0 * errors / rep['done'] <= MAX_ERR_PCT and rep['p95'] <= MAX_P95_MS


def stacks(cand, ref):
    """(name, start function or None, why skipped) for every stack. A start
    function takes (work, dir, log) and returns the processes it started."""
    bindir = os.path.dirname(cand)
    ours_server = os.path.join(bindir, 'php-server')
    ours_fpm = os.path.join(bindir, 'php-fpm')
    workers = ncores(CORES)

    def need(*paths):
        for p in paths:
            if not os.access(p, os.X_OK):
                return f'{p} not installed'
        return None

    def with_fpm(front, fpm_bin, ours):
        def go(work, d, log):
            f, sock = fpm(fpm_bin, ours, d, workers, log)
            try:
                return [front(work, d, sock, log), f]
            except Exception:
                stop(f)
                raise
        return go

    yield 'php-server', (lambda w, d, log: [php_server(ours_server, w, log)]), need(ours_server)
    yield 'nginx + C php-fpm', with_fpm(nginx, C_FPM, False), need(NGINX, C_FPM)
    yield 'caddy + C php-fpm', with_fpm(caddy, C_FPM, False), need(CADDY, C_FPM)
    yield 'nginx + our php-fpm', with_fpm(nginx, ours_fpm, True), need(NGINX, ours_fpm)
    yield 'caddy + our php-fpm', with_fpm(caddy, ours_fpm, True), need(CADDY, ours_fpm)
    yield 'php -S (ours)', (lambda w, d, log: [php_cli_server(cand, w, log)]), need(cand)
    yield 'php -S (C)', (lambda w, d, log: [php_cli_server(ref, w, log)]), need(ref)


def static_stacks(cand):
    ours_server = os.path.join(os.path.dirname(cand), 'php-server')
    yield 'php-server', (lambda w, d, log: [php_server(ours_server, w, log)]), \
        None if os.access(ours_server, os.X_OK) else f'{ours_server} not built'
    yield 'nginx', (lambda w, d, log: [nginx(w, d, None, log)]), \
        None if os.access(NGINX, os.X_OK) else f'{NGINX} not installed'
    yield 'caddy', (lambda w, d, log: [caddy(w, d, None, log)]), \
        None if os.access(CADDY, os.X_OK) else f'{CADDY} not installed'


def sweep(name, go, work, path, log, warm):
    """Yields (users, ab report) per level for one stack until it stops
    coping, or raises RuntimeError. One server start for the whole sweep."""
    if not port_free():
        raise RuntimeError(f'port {PORT} is already in use (ss -ltnp | grep :{PORT})')
    d = tempfile.mkdtemp(prefix='webserver-', dir=timing_apps.WORK)
    procs = go(work, d, log)
    try:
        wait_port(procs, name, log)
        if warm:
            # Every PHP worker compiles and caches the page first.
            ab(path, ncores(CORES), n=max(64, 8 * ncores(CORES)))
        for users in levels():
            rep = ab(path, users, seconds=SECONDS)
            yield users, rep
            if not copes(rep):
                return
    finally:
        for p in procs:
            stop(p)
        shutil.rmtree(d, ignore_errors=True)


def measure(cand, ref, filt):
    """Yields (section, stack, label, users, report or None, note): one
    row per level, or a note for a stack that was skipped or failed."""
    why = timing_apps.unavailable()
    if why:
        yield 'php', '*', '*', 0, None, why
        return
    if not os.access(AB, os.X_OK):
        yield 'php', '*', '*', 0, None, f'{AB} not installed (apache2-utils)'
        return
    if not timing_apps.holds_run_lock():
        import fcntl
        os.makedirs(timing_apps.WORK, exist_ok=True)
        lock = open(os.path.join(timing_apps.WORK, '.apps-run.lock'), 'w')
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            yield 'php', '*', '*', 0, None, 'another apps timing run holds the apps lock'
            return
        measure.lock = lock  # held until the process ends
    log = os.path.join(timing_apps.WORK, 'webservers.log')
    open(log, 'w').close()
    try:
        work = timing_apps.install_wordpress(ref, PORT, log)
    except (RuntimeError, OSError) as e:
        yield 'php', '*', '*', 0, None, str(e)
        return
    for section, gen, pages, warm in (('php', list(stacks(cand, ref)), PAGES, True),
                                      ('static', list(static_stacks(cand)), STATIC, False)):
        pages = [p for p in pages if not filt or filt.search(f'web/{p[0]}')]
        for label, path in pages:
            for name, go, skip in gen:
                if skip:
                    yield section, name, label, 0, None, f'skipped: {skip}'
                    continue
                try:
                    for users, rep in sweep(name, go, work, path, log, warm):
                        yield section, name, label, users, rep, ''
                except (RuntimeError, OSError) as e:
                    yield section, name, label, 0, None, str(e)
