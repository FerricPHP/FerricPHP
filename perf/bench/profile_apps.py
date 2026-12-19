#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""The --profile part of timing.py: where each WordPress and MediaWiki page
spends its work, C against ours, function by function.

Instructions (callgrind). Each app is installed as the apps table installs it
(timing_apps.py) and each binary serves it under callgrind, as the apps table
serves it: one fresh server, the same login, the pages in the same order, two
requests per page - the first (uncached) and the one right after it (cached).
Every request is dumped on its own (callgrind_control), so each page has the
exact instructions each engine executed for it, all threads, and the
functions they went to. C runs with its JIT off, as in the apps table's nojit
columns (as installed, opcache.jit=disable), and ours has none: C's JIT
changes these pages little, and generated code would only blur the
attribution.

The CPU's view (perf stat, native). The same pages on servers not under
callgrind: after each page's first request, its next CPU_REPEATS requests are
counted (instructions, cycles, L1 instruction-cache and iTLB misses) and
averaged, which shows what the instructions cost in time: cycles per
instruction, and the code footprint behind them.

Printed: per page, both requests' instructions and their ratios; per page,
the CPU counters; per app, the cached requests' instructions by area
(interpreter, calls, arrays, strings, allocation, ...) and each area's share
of the gap; per app, the functions with the most instructions, with their
calls and instructions per call. The callgrind files stay in
target/timing-apps/profile/<engine>-<app>-<page>-<uncached|cached>.callgrind
for callgrind_annotate.

Under callgrind a request runs about 50 times slower: all 25 pages of both
apps take about 17 minutes on one core. php-server's response cache is off
(every counted request runs PHP, as on C's `php -S`). --filter limits the pages
(apps/<app>/<page>).

usage: python3 perf/bench/profile_apps.py [<candidate-php>] [--ref PHP] [--filter RX]
                                          [--no-cpu] [--reuse-install] [--report]
  <candidate-php>   default target/release/php; its php-server serves the pages
  --report          print the tables of the last profile again (its files and
                    target/timing-apps/profile/index.json), measuring nothing
  --no-cpu          skip the perf stat pass
  --reuse-install   serve the installs an earlier run left in target/timing-apps
                    instead of installing afresh (quicker; the databases keep what
                    earlier runs wrote)
Environment: CORES (default 8), as timing.py.
"""
import collections
import glob
import http.client
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import timing_apps as ta  # noqa: E402 (beside this script, also under python3 -I)

ROOT = os.path.abspath(os.path.join(HERE, '..', '..'))
OUT = os.path.join(ta.WORK, 'profile')
ENGINES = (('c', 'C'), ('o', 'ours'))
CPU_REPEATS = 5
CPU_EVENTS = ('instructions:u', 'cycles:u', 'L1-icache-load-misses', 'iTLB-load-misses')
TOP = 25
# php-server's response cache off: every counted request runs PHP, as on
# C's `php -S`, which has none (load.php's answers are cacheable, and the
# cache would answer its repeats without PHP).
OURS_ARGS = ('--response-cache', '0')
# Both servers under callgrind: no execution time limit.
UNLIMITED = ('-d', 'max_execution_time=0')

# Areas, first match wins: (area, part of ours, pattern on ours' function
# names, pattern on C's or None). A function callgrind could not name is
# matched as `?<object file>`: the distribution's php8.5 binary names only
# its exported functions, so its VM handlers and static helpers are
# `?/usr/bin/php8.5` and counted with C's VM (which overstates C's VM and
# understates its other areas a little). Code in no object file is the PCRE
# JIT's: both JITs of the engines are off.
VM = 'VM: interpreter, handlers, calls'
AREAS = [
    ('regular expressions (incl. PCRE JIT code)', None,
     r'php_pcre|php_ext_pcre|pcre2|^\?(\?\?\?)?$',
     r'pcre|^\?(\?\?\?)?$|^\?.*libpcre'),
    ('database (mysqli, mysqlnd)', None,
     r'php_mysqlnd|mysqli',
     r'mysqlnd|mysqli|^\?.*(mysqlnd|mysqli)\.so'),
    ('code loading (include, opcache, compile)', None,
     r'php_opcache|php_parser|php_lexer|php_vm::compiler|php_vm::zend_compile|php_vm::zend_opcode|'
     r'php_vm::include|php_vm::bytecode_cache|php_vm::classlink|declare_hoisted',
     r'^\?.*opcache\.so|zend_accel|accel_|persistent_|zend_persist|compile_file|compile_string|'
     r'zend_compile|zend_do_|zend_include|zend_stream|open_file_for_scanning|lex_scan|zendparse|'
     r'zend_ast|pass_two|zend_optimize|zend_build_|php_stream_open_for_zend|zend_resolve_path|'
     r'zend_file_handle|destroy_op_array|zend_bind_class|do_bind_'),
    ('allocation', None,
     r'__rust_alloc|__rust_dealloc|__rust_realloc|__rdl_|php_memlimit|^malloc$|^free$|^realloc$|'
     r'^calloc$|_int_malloc|_int_free|alloc::raw_vec|alloc::alloc|mimalloc|^_?mi_',
     r'_emalloc|_efree|_erealloc|_ecalloc|_estrdup|_estrndup|_fe(malloc|free)|zend_mm_|^malloc$|'
     r'^free$|^realloc$|^calloc$|_int_malloc|_int_free|__libc_malloc|__libc_free'),
    # Ours' VM, in parts; C's handlers inline the same work into execute_ex
    # and code without a symbol, so C has the VM as one area.
    (VM, 'calls and returns', None, None),
    (VM, 'element (array) ops', None, None),
    (VM, 'property ops', None, None),
    (VM, 'dispatch and other handlers', None, None),
    ('arrays (hash tables)', None,
     r'php_runtime::array|HashTable|ZArray|Bucket|php_stdarr|php_runtime::sort|'
     r'php_vm::direct::arrays|in_array',
     r'zend_hash|zend_array|_zend_new_array|zend_new_array|zend_symtable|zend_proptable|php_array|'
     r'zif_array|zif_in_array|zif_count|zif_k?r?sort|zif_compact|zif_extract|zend_sort|'
     r'zend_insert_sort|php_splice'),
    ('objects and properties', None,
     r'php_vm::object|php_vm::props|php_vm::class|ObjectData|php_vm::closure|php_vm::reflection|'
     r'php_vm::enums|php_vm::typed_refs|php_vm::lazy|php_vm::weakref',
     r'zend_std_|zend_object|zend_objects|zend_lookup_class|zend_fetch_class|object_init|'
     r'zend_get_property|zend_update_property|zend_read_property|zend_class|closure|'
     r'zend_do_inheritance|zend_get_class|instanceof|zend_check_property|zend_verify_prop'),
    ('strings and memory copies', None,
     r'php_runtime::string|ZStr|php_stdstr|php_vm::direct::strings|eq_ignore_ascii_case|'
     r'to_ascii_lowercase|memcpy|memmove|memset|memcmp|'
     r'memchr|strlen|bcmp|__memc|__memm|__mems|__memp|__strlen|__strchr',
     r'zend_string|smart_str|zend_str|php_str|zif_str|zif_substr|zif_trim|zif_sprintf|zif_implode|'
     r'zif_explode|php_formatted|zend_concat|concat_function|memcpy|memmove|memset|memcmp|memchr|'
     r'strlen|__memc|__memm|__mems|__memp|__strlen|__strchr|zend_interned|php_addslashes|php_trim|'
     r'php_implode|php_explode|php_url|zif_html|php_escape|zend_binary_str'),
    ('values: copies, releases, GC', None,
     r'php_runtime::value|Value as|drop_in_place<php_runtime|php_vm::gc|::gc::|'
     r'php_runtime::reference|php_runtime::ref_roots|php_runtime::plain|[Rr]elease',
     r'zval_ptr_dtor|rc_dtor_func|zval_|gc_possible_root|zend_gc|gc_|zend_reference|zend_ref_|'
     r'zend_list_'),
    ('operators and conversions', None,
     r'php_runtime::ops|php_runtime::convert|php_runtime::numeric|php_runtime::float|compare|'
     r'to_long|to_double|to_bool|to_zstr|is_identical|is_equal|dtoa|fmt::float',
     r'compare_function|zend_compare|zendi_|is_identical|is_equal|zend_is_true|_zend_handle_numeric|'
     r'_is_numeric_string|strto[ld]|zend_strtod|zend_dtoa|smart_str_append_double|convert_to|'
     r'zval_get_|add_function|sub_function|mul_function|zend_long_to_str|_zend_get_special_const|'
     r'zend_parse_arg'),
    ('builtins (other)', None,
     r'php_vm::builtins|php_vm::direct|php_std|php_ext_|php_json|php_date|php_hash|php_random|'
     r'php_ctype|php_mbstring|php_iconv|php_filter|php_session|php_spl|php_intl|php_libxml|php_dom|'
     r'php_streams|php_support|php_uri',
     r'^zif_|^php_|^zim_|^_php_|^spl_|^date_|^timelib|^json_|^mb|^PHP_|'
     r'^\?.*/(php/2|libxml|libicu|libz|libonig|libsodium|libargon)'),
    ('output and server', None,
     r'php_cli_server|php_server|php_sapi|output|hyper|tokio|mio::|socket|epoll',
     r'php_output|sapi_|php_cli_server|php_write|php_printf|zend_write|php_header'),
    ('kernel and C library', None,
     r'^\?.*(libc\.so|ld-linux)|^_dl_|^__GI_|^__libc|^syscall|^epoll|^__poll|^read$|^write$',
     r'^\?.*(libc\.so|ld-linux)|^_dl_|^__GI_|^__libc|^syscall|^epoll|^__poll|^read$|^write$'),
]
# Ours' VM parts, tried after the library areas above them in AREAS and
# before the runtime areas below them; C's VM, tried at the same point.
VM_PARTS = [
    ('calls and returns',
     r'::calls::|call_plain|return_plain|return_simple|run_call|user_call|ucall|icall|op_do_call|'
     r'run_pooled_builtin|leaf_id|php_vm::call::|php_vm::func::|php_vm::vm_stack|Frame|frame|recv|'
     r'frameless|native_call|call_native|php_vm::zend_execute'),
    ('element (array) ops',
     r'::dims::|dims_|fe_fetch|fe_reset|php_vm::iter'),
    ('property ops',
     r'::props::|fetch_obj|class_const'),
    ('dispatch and other handlers',
     r'php_vm::exec|<php_vm::vm::Vm>::run|php_vm::place|place_|php_vm::special|php_vm::rtcache|'
     r'php_vm::interrupt|php_vm::statics|bind_global|php_vm::vm::|php_vm::opcode'),
]
C_VM = (r'execute_ex|_HANDLER|^\?/usr/bin/php|zend_vm_|zend_call_|zend_init_|zend_leave|'
        r'^zend_execute|zend_fcall|zend_get_called_scope|zend_get_executed_scope|'
        r'zend_fetch_function|symbol_table|zend_is_callable|zend_get_callable|zend_release_fcall')
_LIB = [(a, re.compile(o), re.compile(c)) for a, _, o, c in AREAS if o is not None][:4]
_RUNTIME = [(a, re.compile(o), re.compile(c)) for a, _, o, c in AREAS if o is not None][4:]
_VM_PARTS = [(p, re.compile(rx)) for p, rx in VM_PARTS]
_C_VM = re.compile(C_VM)


def area_of(key, fn, ob):
    """(area, part) of one function of engine `key` ('c' or 'o'); the part
    is set only for ours' VM."""
    label = fn if fn and not fn.startswith('0x') else f'?{ob or ""}'
    for name, o, c in _LIB:
        if (o if key == 'o' else c).search(label):
            return name, None
    if key == 'o':
        for part, rx in _VM_PARTS:
            if rx.search(label):
                return VM, part
    elif _C_VM.search(label):
        return VM, None
    for name, o, c in _RUNTIME:
        if (o if key == 'o' else c).search(label):
            return name, None
    return 'other', None


def parse_callgrind(path):
    """(total, own, calls) of one callgrind dump: the instructions it
    counted; each function's own instructions, by (function, object); each
    function's calls."""
    names = {'fn': {}, 'ob': {}}
    own = collections.Counter()
    calls = collections.Counter()
    total = None
    fn = ob = cfn = None
    call_cost_next = False

    def name(kind, text):
        # `(id) name` defines a compressed name, `(id)` refers back to it.
        m = re.match(r'\((\d+)\)(?: (.*))?$', text)
        if not m:
            return text
        if m.group(2) is not None:
            names[kind][m.group(1)] = m.group(2)
            return m.group(2)
        return names[kind].get(m.group(1), text)

    with open(path, errors='replace') as f:
        for line in f:
            c = line[:1]
            if c.isdigit() or c in '+-*':
                # A cost line: position, then the event (Ir). The one after a
                # `calls=` line is that call's inclusive cost, not own cost.
                if call_cost_next:
                    call_cost_next = False
                    continue
                parts = line.split()
                if len(parts) > 1:
                    own[(fn, ob)] += int(parts[1])
                continue
            if line.startswith(('totals:', 'summary:')):
                total = int(line.split()[1])
                continue
            key, sep, val = line.rstrip('\n').partition('=')
            if not sep:
                continue
            if key == 'fn':
                fn = name('fn', val)
            elif key == 'ob':
                ob = name('ob', val)
            elif key == 'cfn':
                cfn = name('fn', val)
            elif key == 'cob':
                name('ob', val)
            elif key == 'calls':
                calls[cfn] += int(val.split()[0])
                call_cost_next = True
    if total is None:
        total = sum(own.values())
    return total, own, calls


def callgrind_wrap(prefix):
    return ['valgrind', '--tool=callgrind', '--instr-atstart=no',
            '--trace-children=yes', f'--callgrind-out-file={prefix}.%p']


def callgrind_control(pid, *args):
    r = subprocess.run(['callgrind_control', *args, str(pid)], stdout=subprocess.PIPE,
                       stderr=subprocess.STDOUT, text=True, timeout=300)
    if r.returncode != 0:
        raise RuntimeError(f'callgrind_control {" ".join(args)} {pid}: {r.stdout.strip()}')


def dump_to(pid, prefix, dest):
    """Dumps what callgrind counted since the last dump into `dest` (the
    counters start again from zero); None drops it."""
    before = set(glob.glob(f'{prefix}.{pid}*'))
    callgrind_control(pid, '--dump')
    deadline = time.time() + 60
    while True:
        new = sorted(set(glob.glob(f'{prefix}.{pid}*')) - before)
        if new:
            break
        if time.time() > deadline:
            raise RuntimeError(f'callgrind wrote no dump for {dest or "a request"}')
        time.sleep(0.05)
    for f in new[1:]:
        os.remove(f)
    if dest is None:
        os.remove(new[0])
    else:
        os.replace(new[0], dest)


def profile_engine(key, binary, app, port, pages, login, work, cores, log):
    """{(label, 'uncached'|'cached'): (callgrind file, status)} of one engine
    serving one app under callgrind."""
    eng = dict(ENGINES)[key]
    prefix = os.path.join(OUT, f'.raw-{eng}-{app}')
    # (No time limit on either: under callgrind a request runs about 50
    # times slower, and the slower engine's would end at `max_execution_time`.)
    p = ta.serve(binary, work, port, cores, log, jit=False, wrap=callgrind_wrap(prefix),
                 wait_s=300, ours_args=OURS_ARGS, both_args=UNLIMITED)
    files = {}
    try:
        callgrind_control(p.pid, '--instr=on')
        client = ta.Client(port)
        if login and any(logged_in for *_, logged_in in pages):
            login(client)
        # Startup and the login: not a page.
        dump_to(p.pid, prefix, None)
        for label, path, data, _ in pages:
            for which in ('uncached', 'cached'):
                try:
                    _, status = client.request(path, data, timeout=1800)
                except (OSError, http.client.HTTPException) as e:
                    raise RuntimeError(f'{eng} did not answer apps/{app}/{label} ({which}): '
                                       f'{e!r}; see {log}') from e
                dest = os.path.join(OUT, f'{eng}-{app}-{label}-{which}.callgrind')
                dump_to(p.pid, prefix, dest)
                files[(label, which)] = (dest, status)
                print(f'#   {eng:4} apps/{app}/{label} {which}: HTTP {status}', flush=True)
    finally:
        ta.stop(p)
        for f in glob.glob(prefix + '.*'):
            os.remove(f)
    return files


def perf_stat(pid, work):
    """perf stat's counts for process `pid` while `work()` runs."""
    fd, tmp = tempfile.mkstemp(prefix='profile-perf-', suffix='.csv')
    os.close(fd)
    try:
        perf = subprocess.Popen(['perf', 'stat', '-x,', '-e', ','.join(CPU_EVENTS), '-p',
                                 str(pid), '-o', tmp],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        deadline = time.time() + 10
        while os.path.getsize(tmp) == 0 and time.time() < deadline and perf.poll() is None:
            time.sleep(0.01)
        time.sleep(0.05)
        work()
        perf.send_signal(signal.SIGINT)
        perf.wait(timeout=30)
        counts = {}
        with open(tmp) as f:
            for line in f:
                parts = line.strip().split(',')
                if len(parts) > 2 and parts[2] in CPU_EVENTS and parts[0].isdigit():
                    counts[parts[2]] = int(parts[0])
        return counts
    finally:
        os.remove(tmp)


def cpu_engine(key, binary, port, pages, login, work, cores, log):
    """{label: {event: count per request}} of one engine serving one app
    natively: each page's requests after its first."""
    p = ta.serve(binary, work, port, cores, log, jit=False, ours_args=OURS_ARGS)
    out = {}
    try:
        client = ta.Client(port)
        if login and any(logged_in for *_, logged_in in pages):
            login(client)
        for label, path, data, _ in pages:
            client.request(path, data)
            counts = perf_stat(p.pid, lambda: [client.request(path, data)
                                               for _ in range(CPU_REPEATS)])
            out[label] = {e: v / CPU_REPEATS for e, v in counts.items()}
    finally:
        ta.stop(p)
    return out


def measure(cand, ref, cores, filt, cpu=True, reuse=False):
    """Profiles the pages `filt` selects and writes their index
    (OUT/index.json); the index, or a string saying why nothing could be
    profiled."""
    why = ta.unavailable() or ta.take_run_lock()
    if why:
        return why
    if not shutil.which('valgrind') or not shutil.which('callgrind_control'):
        return 'valgrind (callgrind) is not installed'
    os.makedirs(OUT, exist_ok=True)
    for f in glob.glob(os.path.join(OUT, '*.callgrind')) + glob.glob(os.path.join(OUT, '.raw-*')):
        os.remove(f)
    binaries = {'c': ref, 'o': ta.server_binary(cand)}
    index = {'binaries': binaries, 'pages': []}
    for app, port, install, pages, login in ta.APP_LIST:
        pages = [p for p in pages if not filt or filt.search(f'apps/{app}/{p[0]}')]
        if not pages:
            continue
        log = os.path.join(ta.WORK, f'profile-{app}.log')
        open(log, 'w').close()
        work = os.path.join(ta.WORK, app)
        per = {label: {} for label, *_ in pages}
        try:
            if not (reuse and os.path.isdir(work)):
                work = install(ref, port, log)
            for key, binary in binaries.items():
                files = profile_engine(key, binary, app, port, pages, login, work, cores, log)
                for (label, which), (path, status) in files.items():
                    per[label].setdefault(key, {})[which] = {'path': os.path.basename(path),
                                                             'status': status}
                if cpu:
                    for label, counts in cpu_engine(key, binary, port, pages, login, work,
                                                    cores, log).items():
                        per[label].setdefault(key, {})['cpu'] = counts
        except (RuntimeError, OSError, http.client.HTTPException) as e:
            # A server that dies (or an install that fails) loses this app,
            # not the run.
            print(f'# profile: apps/{app} skipped: {e}', flush=True)
            index.setdefault('skipped', []).append(f'apps/{app}: {e}')
            continue
        for label, *_ in pages:
            index['pages'].append({'app': app, 'label': label, 'engines': per[label]})
        with open(os.path.join(OUT, 'index.json'), 'w') as f:
            json.dump(index, f, indent=1)
    return index


def load(index):
    """[(app, label, {engine: {'uncached'|'cached': {...}, 'cpu': {...}}})]
    of an index, its callgrind files parsed."""
    results = []
    for page in index['pages']:
        per = {}
        for key, d in page['engines'].items():
            per[key] = dict(d)
            for which in ('uncached', 'cached'):
                total, own, calls = parse_callgrind(os.path.join(OUT, d[which]['path']))
                per[key][which] = dict(d[which], total=total, own=own, calls=calls)
        results.append((page['app'], page['label'], per))
    return results


def m(v):
    return f'{v / 1e6:.1f}'


def report(results):
    """Prints the tables of a profile."""
    print(f"\n{'page':<32} {'uncached C':>11} {'uncached ours':>14} {'ratio':>6}   "
          f"{'cached C':>9} {'cached ours':>12} {'ratio':>6}   (M instructions)")
    tot = collections.Counter()
    wrong = []
    for app, label, per in results:
        row = []
        for which in ('uncached', 'cached'):
            c, o = per['c'][which], per['o'][which]
            tot[('c', which)] += c['total']
            tot[('o', which)] += o['total']
            row += [m(c['total']), m(o['total']), f"{o['total'] / c['total']:.2f}"]
            if c['status'] != o['status']:
                wrong.append(f"apps/{app}/{label} {which}: C HTTP {c['status']}, "
                             f"ours HTTP {o['status']}")
        print(f'{"apps/" + app + "/" + label:<32} {row[0]:>11} {row[1]:>14} {row[2]:>6}   '
              f'{row[3]:>9} {row[4]:>12} {row[5]:>6}', flush=True)
    r1 = tot[('o', 'uncached')] / tot[('c', 'uncached')]
    r2 = tot[('o', 'cached')] / tot[('c', 'cached')]
    print(f"\n{'PROFILE TOTAL':<32} {m(tot[('c', 'uncached')]):>11} "
          f"{m(tot[('o', 'uncached')]):>14} {r1:>6.2f}   {m(tot[('c', 'cached')]):>9} "
          f"{m(tot[('o', 'cached')]):>12} {r2:>6.2f}")
    for w in wrong:
        print(f'# answered differently: {w}')

    if all('cpu' in per['c'] and 'cpu' in per['o'] for _, _, per in results):
        report_cpu(results)
    for app in dict.fromkeys(a for a, _, _ in results):
        report_areas(app, [per for a, _, per in results if a == app])


def report_cpu(results):
    """The perf stat table."""
    print(f'\n# the CPU, cached requests (perf stat, mean of {CPU_REPEATS} after each page\'s '
          'first, native, JIT off on both)')
    print(f"{'page':<32} {'C Mcycles':>10} {'ours':>8} {'ratio':>6}   {'C IPC':>6} {'ours':>5}   "
          f"{'C L1i miss':>11} {'ours':>9} {'ratio':>6}   {'C iTLB miss':>12} {'ours':>8}")
    ctot = collections.Counter()

    def ipc(x):
        return x.get('instructions:u', 0) / x['cycles:u'] if x.get('cycles:u') else 0.0

    def row(name, c, o):
        print(f'{name:<32} {c["cycles:u"] / 1e6:>10.1f} {o["cycles:u"] / 1e6:>8.1f} '
              f'{o["cycles:u"] / c["cycles:u"]:>6.2f}   {ipc(c):>6.2f} {ipc(o):>5.2f}   '
              f'{c["L1-icache-load-misses"] / 1e3:>10.0f}k {o["L1-icache-load-misses"] / 1e3:>8.0f}k '
              f'{o["L1-icache-load-misses"] / c["L1-icache-load-misses"]:>6.2f}   '
              f'{c["iTLB-load-misses"] / 1e3:>11.1f}k {o["iTLB-load-misses"] / 1e3:>7.1f}k',
              flush=True)
    for app, label, per in results:
        for k in ('c', 'o'):
            for e, v in per[k]['cpu'].items():
                ctot[(k, e)] += v
        row(f'apps/{app}/{label}', per['c']['cpu'], per['o']['cpu'])
    row('TOTAL', {e: ctot[('c', e)] for e in CPU_EVENTS}, {e: ctot[('o', e)] for e in CPU_EVENTS})


def report_areas(app, rows):
    """An app's cached requests by area, and its costliest functions."""
    n = len(rows)
    area = {k: collections.Counter() for k, _ in ENGINES}
    part = collections.Counter()
    own = {k: collections.Counter() for k, _ in ENGINES}
    calls = {k: collections.Counter() for k, _ in ENGINES}
    for per in rows:
        for k, _ in ENGINES:
            d = per[k]['cached']
            for (fn, ob), v in d['own'].items():
                a, p = area_of(k, fn, ob)
                area[k][a] += v
                if p:
                    part[p] += v
                label = fn if fn and not fn.startswith('0x') else f'(no symbol) {ob}'
                own[k][label] += v
            for fn, v in d['calls'].items():
                calls[k][fn] += v
    gap = sum(area['o'].values()) - sum(area['c'].values())
    print(f'\n# {app}: cached requests by area, M instructions per request (mean of {n} page(s))')
    print(f"{'area':<46} {'C':>8} {'ours':>8} {'ours - C':>9} {'share of gap':>13}")
    names = sorted(set(area['c']) | set(area['o']), key=lambda a: -(area['o'][a] - area['c'][a]))
    for a in names:
        c, o = area['c'][a] / n, area['o'][a] / n
        share = (area['o'][a] - area['c'][a]) / gap if gap else 0.0
        print(f'{a:<46} {c / 1e6:>8.1f} {o / 1e6:>8.1f} {(o - c) / 1e6:>9.1f} {share:>12.1%}')
        if a == VM:
            for p, _ in VM_PARTS:
                print(f'{"  ours: " + p:<46} {"":>8} {part[p] / n / 1e6:>8.1f}')
    print(f"{'all':<46} {sum(area['c'].values()) / n / 1e6:>8.1f} "
          f"{sum(area['o'].values()) / n / 1e6:>8.1f} {gap / n / 1e6:>9.1f}")
    for k, eng in ENGINES:
        print(f'\n# {app}: {eng}, the {TOP} functions with the most own instructions, '
              'cached requests, per request')
        print(f"{'function':<72} {'M instr':>8} {'calls':>9} {'instr/call':>11}")
        for fn, v in own[k].most_common(TOP):
            c = calls[k].get(fn, 0) / n
            each = f'{v / n / c:.0f}' if c else '-'
            print(f'{fn[:72]:<72} {v / n / 1e6:>8.2f} {c:>9.0f} {each:>11}')


def main():
    args = sys.argv[1:]
    cand = os.path.join(ROOT, 'target', 'release', 'php')
    ref = '/usr/bin/php8.5'
    filt = None
    cpu = True
    reuse = False
    only_report = False
    while args:
        a = args.pop(0)
        if a in ('-h', '--help'):
            print(__doc__)
            return 0
        if a == '--ref':
            ref = args.pop(0)
        elif a == '--filter':
            filt = re.compile(args.pop(0))
        elif a == '--no-cpu':
            cpu = False
        elif a == '--reuse-install':
            reuse = True
        elif a == '--report':
            only_report = True
        elif not a.startswith('-'):
            cand = os.path.abspath(a)
        else:
            print(f'profile_apps.py: unknown argument {a}', file=sys.stderr)
            return 2
    if only_report:
        try:
            with open(os.path.join(OUT, 'index.json')) as f:
                index = json.load(f)
        except OSError as e:
            print(f'profile_apps.py: no profile to report ({e})', file=sys.stderr)
            return 2
        for why in index.get('skipped', []):
            print(f'# profile: {why} (skipped)')
        if index['pages']:
            report(load(index))
        return 0
    cores = str(os.environ.get('CORES', 8))
    return run(cand, ref, cores, filt, cpu, reuse)


def run(cand, ref, cores, filt, cpu=True, reuse=False):
    """Profiles and prints; 0, or 2 when nothing could be profiled."""
    server = ta.server_binary(cand)
    print(f'\n# profile: every page\'s two requests (uncached, cached) on a fresh server under '
          f'callgrind, each\n# counted on its own (instructions executed, all threads, exact); '
          f'JIT off on both;\n# servers: C {ref} -S, ours {server}; callgrind files in '
          f'{os.path.relpath(OUT, ROOT)}/', flush=True)
    t0 = time.time()
    index = measure(cand, ref, cores, filt, cpu, reuse)
    if isinstance(index, str):
        print(f'# profile skipped: {index}')
        return 2
    if not index['pages']:
        if not index.get('skipped'):
            print('# profile: no page matches the filter')
        return 2
    report(load(index))
    print(f'\n# profile took {time.time() - t0:.0f} s')
    return 0


if __name__ == '__main__':
    sys.exit(main())
