"""The apps part of timing.py: what a user waits for when a page of a real
application is requested.

WordPress and MediaWiki, as app-tests/run-all-app-tests.sh fetches them
(app-tests/apps/), are installed once per run with the reference binary into
a fresh database. Both then serve the same install, pinned to the same
cores as the other inputs: C with its built-in web server (`php -S`), ours
with the `php-server` of the same build as the CLI inputs (`php -S` when
there is none). `php-server` registers as the FPM SAPI (`fpm-fcgi`, as for
a script behind nginx and php-fpm), `php -S` as `cli-server`, and an
application may act on the SAPI: MediaWiki turns path-info URLs off under
a CGI SAPI, so its links are `/index.php?title=X` on ours and
`/index.php/X` on C, and load.php's module versions (from its config)
differ with them. The pages below are requested one after
another, as one user would. A page's time is the wall-clock time from
sending the request to the last byte of the answer, the fastest of the
rounds; the binaries take turns round by round.

Every request, warm-up included, is written to the app's log in the exact
form `php -S` writes its access line, and the two logs are compared
request by request at the end of the app: every request one side answered,
the other must answer with the same status. A page served differently is
reported and the run's criterion is not met, whatever the times say.

Both run with the same settings, given on the command line: production
values (php.ini-production) for what changes the work a page does, and
opcache on, as a web server has it (`php -S` is the CLI SAPI, so
`opcache.enable_cli`). Both keep their default JIT settings, which leave
the opcache JIT off: `opcache.jit=disable` with no JIT buffer, in both.
The caches a warm visit leaves behind - opcache bytecode, the
application's object and parser caches, and what `php-server`'s response
and static-file caches hold - are what separate a page's two timed
requests: the first request is made before any of them exists for that
page (first-hit, uncached), the second right after it (second-hit,
cached). `php -S` has no response cache: a page whose answer PHP marks
cacheable (`Cache-Control` public, s-maxage or max-age, as MediaWiki's
load.php answers are) runs PHP again on C's second request, and on ours
is answered from the response cache without running PHP (apps/mediawiki/
load-startup).

Needs app-tests/apps/{wordpress,mediawiki} and wp-cli (fetch them with
`app-tests/run-all-app-tests.sh --fetch-only wordpress mediawiki`) and a
MySQL or MariaDB server: MYSQL_TEST_HOST, MYSQL_TEST_USER and
MYSQL_TEST_PASSWD (default 127.0.0.1, phptest, phptest). It creates and drops
the databases apptests_timing_wp and apptests_timing_mw only.
"""
import fcntl
import http.client
import os
import re
import shutil
import socket
import subprocess
import time
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, '..', '..'))
APPS = os.path.join(ROOT, 'app-tests', 'apps')
WORK = os.path.join(ROOT, 'target', 'timing-apps')
WP_CLI = os.path.join(APPS, '_downloads', 'wp-cli-2.12.0.phar')

# php-server's PHP threads: they share the harness's pinned core, and only
# one request is in flight at a time, so the count just says how many warm
# VMs and per-VM opcaches the app runs on. Keep it at 1: with more than one
# thread, the "second hit" can land on a VM that never served the first, so
# the uncached and cached columns stop meaning what their names say.
PHP_THREADS = int(os.environ.get('APPS_PHP_THREADS', '1'))


def server_binary(cand):
    """The candidate's server: php-server beside the php binary, or php itself."""
    server = os.path.join(os.path.dirname(cand), 'php-server')
    return server if os.path.exists(server) else cand

# What changes a page's work, as php.ini-production sets it, for both binaries.
SETTINGS = ['-d', 'memory_limit=1G', '-d', 'opcache.enable_cli=1', '-d', 'zend.assertions=-1',
            '-d', 'display_errors=0', '-d', 'log_errors=0', '-d', 'error_reporting=E_ALL',
            '-d', 'output_buffering=4096', '-d', 'date.timezone=UTC']
PASS = 'apptests-pass-123'


def db_env():
    return (os.environ.get('MYSQL_TEST_HOST', '127.0.0.1'),
            os.environ.get('MYSQL_TEST_USER', 'phptest'),
            os.environ.get('MYSQL_TEST_PASSWD', 'phptest'))


def mysql(sql):
    host, user, pw = db_env()
    return subprocess.run(['mysql', '-h', host, '-u', user, '-e', sql],
                          env={**os.environ, 'MYSQL_PWD': pw},
                          stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)


def unavailable():
    """Why the apps cannot be timed here, or None."""
    for need in (os.path.join(APPS, 'wordpress', 'wp-includes'),
                 os.path.join(APPS, 'mediawiki', 'index.php'), WP_CLI):
        if not os.path.exists(need):
            return (f'{os.path.relpath(need, ROOT)} is missing (app-tests/run-all-app-tests.sh '
                    '--fetch-only wordpress mediawiki)')
    if shutil.which('mysql') is None:
        return 'no mysql client'
    r = mysql('SELECT 1')
    if r.returncode != 0:
        return f'the database is not reachable: {r.stderr.strip()}'
    return None


def run(cmd, cwd, log):
    with open(log, 'a') as f:
        f.write(f'$ {" ".join(cmd)}\n')
        f.flush()
        return subprocess.run(cmd, cwd=cwd, stdout=f, stderr=subprocess.STDOUT,
                              stdin=subprocess.DEVNULL).returncode


def fresh_copy(app, db):
    work = os.path.join(WORK, app)
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(WORK, exist_ok=True)
    shutil.copytree(os.path.join(APPS, app), work, symlinks=True)
    r = mysql(f'DROP DATABASE IF EXISTS `{db}`; CREATE DATABASE `{db}`')
    if r.returncode != 0:
        raise RuntimeError(f'creating database {db}: {r.stderr.strip()}')
    return work


def install_wordpress(ref, port, log):
    host, user, pw = db_env()
    db = 'apptests_timing_wp'
    work = fresh_copy('wordpress', db)
    wp = [ref, '-d', 'memory_limit=1G', WP_CLI, f'--path={work}', '--no-color']
    steps = [
        ['config', 'create', f'--dbname={db}', f'--dbuser={user}', f'--dbpass={pw}',
         f'--dbhost={host}', '--skip-check'],
        # No request leaves the machine, nothing runs on a timer.
        ['config', 'set', 'WP_HTTP_BLOCK_EXTERNAL', 'true', '--raw'],
        ['config', 'set', 'DISABLE_WP_CRON', 'true', '--raw'],
        ['config', 'set', 'AUTOMATIC_UPDATER_DISABLED', 'true', '--raw'],
        ['core', 'install', f'--url=http://127.0.0.1:{port}', '--title=App Tests',
         '--admin_user=admin', f'--admin_password={PASS}', '--admin_email=admin@example.com',
         '--skip-email'],
        # A home page with a page of posts on it, as a blog has.
        ['post', 'generate', '--count=20'],
    ]
    for s in steps:
        if run(wp + s, work, log) != 0:
            raise RuntimeError(f'wp {" ".join(s[:2])} failed (see {log})')
    return work


def install_mediawiki(ref, port, log):
    host, user, pw = db_env()
    db = 'apptests_timing_mw'
    work = fresh_copy('mediawiki', db)
    cmd = [ref, '-d', 'memory_limit=1G', 'maintenance/run.php', 'install', '--dbtype=mysql',
           f'--dbserver={host}', f'--dbname={db}', f'--dbuser={user}', f'--dbpass={pw}',
           f'--installdbuser={user}', f'--installdbpass={pw}', f'--server=http://127.0.0.1:{port}',
           '--scriptpath=', f'--pass={PASS}', '--lang=en', 'App Tests', 'Admin']
    if run(cmd, work, log) != 0:
        raise RuntimeError(f'the MediaWiki install failed (see {log})')
    # An article with what articles have: sections, links, a table, a list.
    text = '\n'.join(
        [f'== Section {i} ==\nParagraph {i} links [[Main Page]] and [[Topic {i}]], with '
         f"'''bold''' and ''italic'' text.\n* item a\n* item b\n"
         '{| class="wikitable"\n! A !! B\n|-\n| 1 || 2\n|}\n' for i in range(30)])
    edit = [ref, '-d', 'memory_limit=1G', 'maintenance/run.php', 'edit', '--summary=timing',
            'Article']
    with open(log, 'a') as f:
        if subprocess.run(edit, cwd=work, input=text, text=True, stdout=f,
                          stderr=subprocess.STDOUT).returncode != 0:
            raise RuntimeError(f'creating the article failed (see {log})')
    return work


# (label, path, POST data or None, logged in)
WORDPRESS = [
    ('home', '/', None, False),
    ('post', '/?p=1', None, False),
    ('page', '/?page_id=2', None, False),
    ('search', '/?s=hello', None, False),
    ('feed', '/?feed=rss2', None, False),
    ('rest-posts', '/wp-json/wp/v2/posts', None, False),
    ('login-form', '/wp-login.php', None, False),
    ('admin-dashboard', '/wp-admin/', None, True),
    ('admin-posts', '/wp-admin/edit.php', None, True),
    ('admin-new-post', '/wp-admin/post-new.php', None, True),
    ('admin-options', '/wp-admin/options-general.php', None, True),
    ('admin-plugins', '/wp-admin/plugins.php', None, True),
    ('admin-users', '/wp-admin/users.php', None, True),
]
MEDIAWIKI = [
    ('main-page', '/index.php?title=Main_Page', None, False),
    ('article', '/index.php?title=Article', None, False),
    ('article-history', '/index.php?title=Article&action=history', None, False),
    ('article-edit-form', '/index.php?title=Article&action=edit', None, False),
    ('version', '/index.php?title=Special:Version', None, False),
    ('recent-changes', '/index.php?title=Special:RecentChanges', None, False),
    ('all-pages', '/index.php?title=Special:AllPages', None, False),
    ('not-found', '/index.php?title=No_Such_Page_Xyz', None, False),
    ('api-siteinfo', '/api.php?action=query&meta=siteinfo&format=json&formatversion=2', None, False),
    ('api-parse', '/api.php?action=parse&page=Article&format=json', None, False),
    ('load-startup', '/load.php?modules=startup&only=scripts&lang=en&skin=vector-2022', None, False),
    ('rest-search', '/rest.php/v1/search/page?q=main&limit=5', None, False),
]


class Client:
    """Sequential requests to one server, with the cookies it sets."""

    def __init__(self, port):
        self.port = port
        self.cookies = {}

    def request(self, path, data=None, timeout=300):
        """(seconds, status) of one request, the answer read to the end."""
        headers = {'Host': f'127.0.0.1:{self.port}', 'User-Agent': 'timing'}
        if self.cookies:
            headers['Cookie'] = '; '.join(f'{k}={v}' for k, v in self.cookies.items())
        body = None
        if data is not None:
            body = urllib.parse.urlencode(data)
            headers['Content-Type'] = 'application/x-www-form-urlencoded'
        t0 = time.perf_counter()
        conn = http.client.HTTPConnection('127.0.0.1', self.port, timeout=timeout)
        conn.request('POST' if body is not None else 'GET', path, body, headers)
        resp = conn.getresponse()
        resp.read()
        dt = time.perf_counter() - t0
        for k, v in resp.getheaders():
            if k.lower() == 'set-cookie':
                m = re.match(r'\s*([^=;]+)=([^;]*)', v)
                if m:
                    if 'expires=thu, 01-jan-1970' in v.lower() or m.group(2) == 'deleted':
                        self.cookies.pop(m.group(1), None)
                    else:
                        self.cookies[m.group(1)] = m.group(2)
        conn.close()
        return dt, resp.status


def wordpress_login(client):
    client.cookies['wordpress_test_cookie'] = 'WP%20Cookie%20check'
    client.request('/wp-login.php', {'log': 'admin', 'pwd': PASS, 'wp-submit': 'Log In',
                                     'redirect_to': '/wp-admin/', 'testcookie': '1'})


# The four servers each page is timed on: (binary key, JIT on). C's JIT is
# off by default (`opcache.jit=disable`); "with JIT" gives it the tracing
# JIT and a buffer. Ours has no JIT: both of its columns run the same
# binary with the same settings.
C_JIT = ['-d', 'opcache.jit=tracing', '-d', 'opcache.jit_buffer_size=64M']
CONFIGS = {'cj': ('c', True), 'oj': ('o', True), 'cn': ('c', False), 'on': ('o', False)}


def serve(binary, work, port, cores, log, jit=None, wrap=(), wait_s=10, ours_args=(),
          both_args=()):
    """Start `binary` serving `work` on `port`: php-server's flags, or php -S.
    `jit`: True or False sets the JIT on or off as CONFIGS says; None leaves
    the binary's default. `wrap`: a command the server runs under (as
    `valgrind --tool=callgrind ...`); `wait_s`: how long it may take to open
    its port; `ours_args`: more arguments for our server only; `both_args`:
    more arguments for either server."""
    is_ours = os.path.basename(binary) == 'php-server'
    extra = (C_JIT if (jit and not is_ours) else []) + list(both_args)
    # APPS_OURS_SETTINGS: extra arguments for our server only (for example
    # `-d opcache.enable=0`, to run the pages on C's ops).
    if is_ours:
        extra = extra + os.environ.get('APPS_OURS_SETTINGS', '').split() + list(ours_args)
    if is_ours:
        flags = ['-l', f'127.0.0.1:{port}', '-t', work,
                 '--php-threads', str(PHP_THREADS)]
    else:
        flags = ['-S', f'127.0.0.1:{port}']
    # A server already on the port (a stale one, another run's) would
    # answer for this one, whose own start then fails to bind: every
    # request would time that server instead. Refuse to measure.
    try:
        socket.create_connection(('127.0.0.1', port), timeout=0.2).close()
    except OSError:
        pass
    else:
        raise RuntimeError(f'port {port} is already in use by another process; '
                           f'stop it before timing (ss -ltnp | grep :{port})')
    cmd = ((['taskset', '-c', cores] if cores else []) + list(wrap) + [binary] + SETTINGS + extra
           + flags)
    f = open(log, 'a')
    p = subprocess.Popen(cmd, cwd=work, stdout=f, stderr=subprocess.STDOUT,
                         stdin=subprocess.DEVNULL)
    for _ in range(int(wait_s / 0.05)):
        if p.poll() is not None:
            raise RuntimeError(f'the server ended at once (see {log})')
        try:
            socket.create_connection(('127.0.0.1', port), timeout=0.2).close()
        except OSError:
            time.sleep(0.05)
            continue
        if p.poll() is not None:
            raise RuntimeError(f'the server ended at once (see {log})')
        return p
    p.kill()
    raise RuntimeError(f'the server did not open port {port}')


def stop(p):
    p.terminate()
    try:
        p.wait(timeout=10)
    except subprocess.TimeoutExpired:
        p.kill()
        p.wait()


def time_app(pages, work, port, binaries, cores, rounds, log, login=None):
    """{label: {key: ((first, second) best seconds, status)}} over `rounds` rounds.

    There is no warm-up pass: the first request to a page against a freshly
    started server is the uncached one, and the request made right after it
    is the cached one - the engine has that page's compiled scripts and its
    own caches by then. Each time is the best over the rounds.
    """
    best = {label: {k: ((float('inf'), float('inf')), (None, None)) for k in CONFIGS}
            for label, *_ in pages}
    for _ in range(rounds):
        for key, (which, jit) in CONFIGS.items():
            p = serve(binaries[which], work, port, cores, log, jit)
            try:
                client = Client(port)
                if login and any(logged_in for *_, logged_in in pages):
                    login(client)
                for label, path, data, _ in pages:
                    d1, st1 = client.request(path, data)
                    d2, st2 = client.request(path, data)
                    (b1, b2), _ = best[label][key]
                    # With several PHP threads a request may land on a VM that
                    # has seen the page before, so neither time is a strict
                    # first or second; the minimum over the rounds is the
                    # cold-side and warm-side time respectively.
                    best[label][key] = ((min(b1, d1), min(b2, d2)), (st1, st2))
            finally:
                stop(p)
    return best


# The apps: (name, port, installer, pages, login for the logged-in pages).
APP_LIST = (('wordpress', 8795, install_wordpress, WORDPRESS, wordpress_login),
            ('mediawiki', 8796, install_mediawiki, MEDIAWIKI, None))

_RUN_LOCK = None
# Whether this process holds `_RUN_LOCK` (`take_run_lock` took it).
_LOCK_HELD = False


def holds_run_lock():
    """Whether this process holds the apps run lock (a `measure` took it):
    a tool it starts on the app servers' ports may then run without taking
    the lock itself (`callstats.sh`'s APPS_LOCK_HELD)."""
    return _LOCK_HELD


def take_run_lock():
    """Takes the apps run lock for this process (kept until it ends); None,
    or why it cannot be had. One apps run at a time: each reinstalls the
    apps' directories and databases, so two at once delete files from under
    each other and time broken pages."""
    global _RUN_LOCK, _LOCK_HELD
    if _LOCK_HELD:
        return None
    os.makedirs(WORK, exist_ok=True)
    _RUN_LOCK = open(os.path.join(WORK, '.apps-run.lock'), 'w')
    try:
        fcntl.flock(_RUN_LOCK, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        return (f'another apps timing run is in progress (it holds {_RUN_LOCK.name}); '
                'run one at a time')
    _LOCK_HELD = True
    return None


def measure(cand, ref, cores, rounds, filt):
    """Yields (input name, times, note) per page: `times` maps 'cj', 'oj',
    'cn', 'on' (C or ours, JIT on or off; see CONFIGS) to (uncached s,
    cached s), or is None when the app could not be timed."""
    why = take_run_lock()
    if why:
        yield 'apps/*', None, why
        return
    binaries = {'c': ref, 'o': server_binary(cand)}
    for app, port, install, pages, login in APP_LIST:
        pages = [p for p in pages if not filt or filt.search(f'apps/{app}/{p[0]}')]
        if not pages:
            continue
        log = os.path.join(WORK, f'{app}.log')
        open(log, 'w').close()
        try:
            work = install(ref, port, log)
            best = time_app(pages, work, port, binaries, cores, rounds, log, login)
        except (RuntimeError, OSError) as e:
            yield f'apps/{app}/*', None, str(e)
            continue
        for label, *_ in pages:
            times = {k: best[label][k][0] for k in CONFIGS}
            statuses = {k: best[label][k][1] for k in CONFIGS}
            note = ''
            if len(set(statuses.values())) > 1:
                note = 'status ' + ', '.join(f'{k} {a}/{b}' for k, (a, b) in statuses.items())
            yield f'apps/{app}/{label}', times, note
