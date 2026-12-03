#!/usr/bin/env python3
"""Side-by-side runtime check: the deliverable.

Runs the C implementation and the candidate on identical inputs, each with its
default configuration (C's CLI default has opcache loaded but disabled,
`opcache.enable_cli=0`, and no JIT), and compares the total runtime:

    total candidate runtime <= 1.10 * total C runtime

Inputs (each one process, run as it is, both binaries the same arguments):
  Zend/bench.php, Zend/micro_bench.php     php-src's own benchmarks, whole
  perf/bench/suite/*.php                   whole scripts
  perf/bench/<op>.php                      the micro-op loops at their default size

Every input runs ROUNDS times (default 3) alternating C, candidate, C, ...,
pinned to the same cores (taskset, CORES, default 13-15). Per input and
binary the fastest round counts (other load on the box only adds time); the
totals are the sums. Both wall-clock and CPU time (user + system, from
wait4) are reported; the verdict is on wall-clock.

Apps (timing_apps.py): what a user waits for. WordPress and MediaWiki pages
(home, a post, search, feed, REST, the admin screens; an article, its
history and edit form, special pages, the API, load.php) served by `php -S`
under each binary, opcache on and production settings for both. Each page is
requested twice on a freshly started server, and both times are reported:
the first request (uncached, nothing compiled yet) and the one right after it
(cached, everything warm), fastest of the rounds per column. Their table has
its own totals and its own verdict (both ratios <= the same 1.10 x C); the
exit status is 0 only when both are met.
They run when app-tests/apps/ has the two applications and the database is
reachable (see timing_apps.py), and are skipped with a note otherwise.

usage: python3 perf/bench/timing.py [<candidate-php>] [--ref PHP (default /usr/bin/php8.5)] [--filter RX] [--rounds N]
                                    [--no-build] [--apps | --apps-only | --no-apps] [--no-funcs | --funcs-only]
                                    [--func-threshold F (default 1.10)]
  Without <candidate-php>, it first builds the release `php` from this checkout
  (`cargo build --release -p php-cli`, so target/release/php, or CARGO_TARGET_DIR
  when set; a few seconds when nothing changed, up to ~15 minutes after source
  changes) and measures that. --no-build measures the binary already there.
  Apps (WordPress / MediaWiki) are disabled by default; pass --apps to include
  them, or --apps-only to time only them (--no-apps is accepted as a no-op).
  After the apps table, perf/bench/callstats.sh runs on the same pages (GET
  pages without a login) and prints what BUZZS_CALL_STATS counts.
  --no-funcs skips dynamic internal-function discovery; --funcs-only times only
  the dynamically discovered internal functions slower than C by >= --func-threshold (1.10x).
  --filter applies to all names (ops/<fn>.php, apps/wordpress/home, ...).
Exit status: 0 = every total within 1.10 x C, 1 = over, 2 = usage / environment error.
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import timing_apps  # noqa: E402 (beside this script, also under python3 -I)
import timing_funcs  # noqa: E402
ROOT = os.path.abspath(os.path.join(HERE, '..', '..'))
ZEND = os.path.join(ROOT, 'modules', 'php-src', 'Zend')
FLOOR = 1.10
# Non-function VM micro-ops on disk; PHP internal function micro-ops are
# discovered dynamically on the fly by timing_funcs (only those >= 1.10x C).
VM_OPS = ['empty_loop', 'int_add', 'float_mul', 'is_smaller_jmp', 'concat_assign', 'dim_read',
          'dim_write', 'hash_read', 'prop_read', 'prop_write', 'userfunc', 'userfunc_typed',
          'method', 'static_method', 'closure', 'new_obj']
# memory_limit only so that an unbounded script cannot take the box down
# (CLAUDE.md); opcache.enable_cli is C's CLI default, stated for clarity.
COMMON = ['-d', 'memory_limit=1G', '-d', 'opcache.enable_cli=0']


def inputs(slow_funcs=(), vdir=None, funcs_only=False):
    if not funcs_only:
        yield 'zend/bench.php', os.path.join(ZEND, 'bench.php')
        yield 'zend/micro_bench.php', os.path.join(ZEND, 'micro_bench.php')
        suite = os.path.join(HERE, 'suite')
        for f in sorted(os.listdir(suite)):
            if f.endswith('.php'):
                yield f'suite/{f}', os.path.join(suite, f)
        for op in VM_OPS:
            yield f'ops/{op}.php', os.path.join(HERE, f'{op}.php')
    for spec in slow_funcs:
        name = spec['name']
        path = os.path.join(vdir, f'{name}.php')
        with open(path, 'w') as fh:
            fh.write(timing_funcs.make_virtual_script(spec))
        yield f'ops/{name}.php', path


def run_once(binary, script, cores):
    """(wall seconds, cpu seconds, exit status) of one run."""
    cmd = (['taskset', '-c', cores] if cores else []) + [binary] + COMMON + [script]
    t0 = time.perf_counter()
    p = subprocess.Popen(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         cwd=os.path.dirname(script))
    _, status, ru = os.wait4(p.pid, 0)
    wall = time.perf_counter() - t0
    return wall, ru.ru_utime + ru.ru_stime, os.waitstatus_to_exitcode(status)


def release_php():
    """Where `cargo build --release -p php-cli` puts the `php` binary."""
    target = os.environ.get('CARGO_TARGET_DIR') or os.path.join(ROOT, 'target')
    return os.path.join(os.path.abspath(target), 'release', 'php')


def build_release():
    """Builds the release `php` of this checkout; its path, or None."""
    print(f'# building {release_php()} (cargo build --release -p php-cli)', flush=True)
    r = subprocess.run(['cargo', 'build', '--release', '-p', 'php-cli'], cwd=ROOT)
    if r.returncode != 0:
        print('timing.py: the release build failed', file=sys.stderr)
        return None
    return release_php()


def main():
    args = sys.argv[1:]
    cand = None
    ref = '/usr/bin/php8.5'
    filt = None
    build = True
    apps = 'no'
    funcs = 'yes'
    func_threshold = FLOOR
    rounds = int(os.environ.get('ROUNDS', '3'))
    while args:
        a = args.pop(0)
        if a in ('-h', '--help'):
            print(__doc__)
            return 0
        if a == '--ref':
            ref = args.pop(0)
        elif a == '--filter':
            filt = re.compile(args.pop(0))
        elif a == '--rounds':
            rounds = int(args.pop(0))
        elif a == '--no-build':
            build = False
        elif a == '--apps':
            apps = 'yes'
        elif a == '--no-apps':
            apps = 'no'
        elif a == '--apps-only':
            apps = 'only'
        elif a == '--no-funcs':
            funcs = 'no'
        elif a == '--funcs-only':
            funcs = 'only'
            apps = 'no'
        elif a == '--func-threshold':
            func_threshold = float(args.pop(0))
        elif not a.startswith('-') and cand is None:
            cand = os.path.abspath(a)
        else:
            print(f'timing.py: unknown argument {a}', file=sys.stderr)
            return 2
    if cand is None:
        if build:
            cand = build_release()
            if cand is None:
                return 2
        else:
            cand = release_php()
    # Both binaries on the same cores: the box's last three (the owner's
    # CPU limit), or none pinned on a small machine.
    ncpu = os.cpu_count() or 1
    default_cores = 8
    cores = str(os.environ.get('CORES', default_cores))
    for b in (cand, ref):
        if not os.access(b, os.X_OK):
            print(f'timing.py: {b} is not executable', file=sys.stderr)
            return 2
    print(f'# candidate {cand}\n# reference {ref}\n# {rounds} rounds, cores {cores or "any"}, '
          'fastest round per input\n', flush=True)
    slow_funcs = []
    vdir = None
    if apps != 'only' and funcs != 'no':
        slow_funcs, tested = timing_funcs.discover_slow_funcs(
            cand, ref, cores, threshold=func_threshold)
        print(f'# dynamic virtual ops: {len(slow_funcs)} of {tested} testable PHP functions '
              f'slower than C by >= {func_threshold:.2f}x', flush=True)
        #print(f'# testable_slow_funcs = {[s["name"] for s in slow_funcs]!r}\n', flush=True)
        vdir = tempfile.mkdtemp(prefix='php_timing_vops_')
    try:
        if apps != 'only':
            print(f"{'input':<28} {'C wall s':>9} {'ours wall s':>11} {'ratio':>6}   "
                  f"{'C cpu s':>8} {'ours cpu s':>10} {'ratio':>6}")
        tot = {'cw': 0.0, 'ow': 0.0, 'cc': 0.0, 'oc': 0.0}
        failed = []
        work = inputs(slow_funcs, vdir, funcs_only=(funcs == 'only')) if apps != 'only' else ()
        for name, script in work:
            if filt and not filt.search(name):
                continue
            best = {'c': [float('inf'), float('inf')], 'o': [float('inf'), float('inf')]}
            for _ in range(rounds):
                for key, binary in (('c', ref), ('o', cand)):
                    wall, cpu, rc = run_once(binary, script, cores)
                    if rc != 0:
                        failed.append(f'{name} ({"C" if key == "c" else "ours"} exit {rc})')
                    best[key][0] = min(best[key][0], wall)
                    best[key][1] = min(best[key][1], cpu)
                # Zero repeats for very slow functions (ratio > 5.0).
                if best['c'][0] > 0 and (best['o'][0] / best['c'][0]) > 5.0:
                    break
            (cw, cc), (ow, oc) = best['c'], best['o']
            tot['cw'] += cw
            tot['ow'] += ow
            tot['cc'] += cc
            tot['oc'] += oc
            cpu_r = oc / cc if cc else 0.0
            print(f'{name:<28} {cw:9.3f} {ow:11.3f} {ow / cw:6.2f}   {cc:8.3f} {oc:10.3f} '
                  f'{cpu_r:6.2f}', flush=True)
    finally:
        if vdir:
            shutil.rmtree(vdir, ignore_errors=True)
    ok = True
    if apps != 'only':
        wall_ratio = tot['ow'] / tot['cw'] if tot['cw'] else float('inf')
        cpu_ratio = tot['oc'] / tot['cc'] if tot['cc'] else float('inf')
        print(f"\n{'TOTAL':<28} {tot['cw']:9.3f} {tot['ow']:11.3f} {wall_ratio:6.2f}   "
              f"{tot['cc']:8.3f} {tot['oc']:10.3f} {cpu_ratio:6.2f}")
        for f in sorted(set(failed)):
            print(f'# nonzero exit: {f}')
        ok = wall_ratio <= FLOOR
        print(f'\n# criterion: total runtime <= {FLOOR:.2f} x C: '
              f'{"MET" if ok else "NOT MET"} ({wall_ratio:.3f} wall, {cpu_ratio:.3f} cpu)')
    if apps != 'no':
        ok = time_apps(cand, ref, cores, rounds, filt) and ok
        # Last: what BUZZS_CALL_STATS counts on the same pages (does not
        # change the verdict).
        app_callstats(cand, filt)
    return 0 if ok else 1


def app_callstats(cand, filt):
    """perf/bench/callstats.sh on our server for each app the apps table
    timed: the pages --filter selects, two requests each (uncached, then
    cached), under the apps run lock this process holds. Pages sent with
    POST data or a logged-in session are left out (the statistics run
    makes plain GET requests on a server of its own)."""
    if timing_apps.unavailable() or not timing_apps.holds_run_lock():
        return
    script = os.path.join(HERE, 'callstats.sh')
    env = dict(os.environ, SERVER=timing_apps.server_binary(cand), APPS_LOCK_HELD='1',
               REQUESTS='2')
    for app, pages in (('wordpress', timing_apps.WORDPRESS),
                       ('mediawiki', timing_apps.MEDIAWIKI)):
        paths = [path for label, path, post, login in pages
                 if post is None and not login
                 and (not filt or filt.search(f'apps/{app}/{label}'))]
        if not paths:
            continue
        print(f'\n# callstats: {app}, {len(paths)} page(s) x 2 requests '
              f'(BUZZS_CALL_STATS=1, perf/bench/callstats.sh)', flush=True)
        r = subprocess.run([script, app, *paths], env=env)
        if r.returncode != 0:
            print(f'# callstats: {app} failed (exit {r.returncode})', flush=True)


def time_apps(cand, ref, cores, rounds, filt):
    """The apps table and its verdict; whether it is met (or skipped)."""
    why = timing_apps.unavailable()
    if why:
        print(f'\n# apps skipped: {why}')
        return True
    ours_server = timing_apps.server_binary(cand)
    print(f"\n# apps: two requests per page on a fresh server each round: the first (uncached)\n"
          f"# and the one right after it (cached); fastest of {rounds} rounds per column\n"
          f"# servers: C {ref} -S, ours {ours_server}; withjit: C with "
          f"{' '.join(timing_apps.C_JIT)}, ours as built (trace JIT on);\n"
          f"# nojit: C as installed (opcache.jit=disable), ours with BUZZS_JIT=0\n")
    cols = ['uncached-C-withjit', 'uncached-ours-withjit', 'uncached-C-nojit',
            'uncached-ours-nojit', 'cached-C-withjit', 'cached-ours-withjit',
            'ratio-uncached-withjit', 'ratio-cached-withjit']
    widths = [len(c) for c in cols]
    print(f"{'page':<36} " + ' '.join(f'{c:>{w}}' for c, w in zip(cols, widths)))

    def row(name, vals, tail=''):
        print(f'{name:<36} ' + ' '.join(f'{v:>{w}}' for v, w in zip(vals, widths)) + tail,
              flush=True)

    keys = [('cj', 0), ('oj', 0), ('cn', 0), ('on', 0), ('cj', 1), ('oj', 1)]
    tot = {k: 0.0 for k in keys}
    wrong = []
    for name, times, note in timing_apps.measure(cand, ref, cores, rounds, filt):
        if times is None or any(times[k][i] == float('inf') for k, i in keys):
            wrong.append(name)
            row(name, [''] * len(cols), f'  # {note}')
            continue
        ms = [f'{times[k][i] * 1000:.1f}' for k, i in keys]
        if note:
            # A page answered differently (an error, a redirect) in any of
            # the four servers is no result: not counted, and the run fails.
            wrong.append(name)
            row(name, ms + ['--', '--'], f'  # {note}, not counted')
            continue
        for k, i in keys:
            tot[(k, i)] += times[k][i]
        row(name, ms + [f"{times['oj'][0] / times['cj'][0]:.2f}",
                        f"{times['oj'][1] / times['cj'][1]:.2f}"])
    if not tot[('cj', 0)]:
        print('\n# apps: nothing timed')
        return False
    r1 = tot[('oj', 0)] / tot[('cj', 0)]
    r2 = tot[('oj', 1)] / tot[('cj', 1)]
    rn = tot[('on', 0)] / tot[('cn', 0)]
    print()
    row('APPS TOTAL', [f'{tot[k] * 1000:.1f}' for k in keys] + [f'{r1:.2f}', f'{r2:.2f}'])
    ok = r1 <= FLOOR and r2 <= FLOOR and not wrong
    print(f'\n# uncached with no JIT on either side: {rn:.2f} x C')
    print(f'# criterion: apps uncached and cached totals with JIT on both sides <= {FLOOR:.2f} x C '
          f'and every page answered as C does: {"MET" if ok else "NOT MET"} '
          f'({r1:.3f} uncached, {r2:.3f} cached wall'
          + (f'; {len(wrong)} page(s) answered differently' if wrong else '') + ')')
    return ok


if __name__ == '__main__':
    sys.exit(main())
