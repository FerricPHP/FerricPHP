#!/usr/bin/env python3
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
"""Script-level fuzzing of the engine under AddressSanitizer (fuzz/README.md).

Mutates the --FILE-- sections of php-src's .phpt tests and runs them in a
sandbox (bubblewrap: read-only root, no network, no home folder). Keeps the
first script of every distinct memory error, panic and fatal signal.

  engine.py run --php BIN --out DIR [--seconds N] [--jobs N] [--seed N] [--dir D ...]
  engine.py min --php BIN FILE...      shrink scripts, keeping their failure
  engine.py check --php BIN FILE...    print the failure of each script
"""
import argparse, concurrent.futures, hashlib, os, pathlib, random, re, shutil, subprocess, sys, tempfile, time

ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = ROOT / "modules/php-src"
DIRS = ["Zend/tests", "tests/classes", "tests/lang", "ext/standard/tests/array", "ext/standard/tests/strings",
        "ext/standard/tests/general_functions", "ext/standard/tests/serialize", "ext/spl/tests", "ext/reflection/tests",
        "ext/json/tests", "ext/date/tests", "ext/pcre/tests", "ext/mbstring/tests", "ext/opcache/tests/jit"]
# What a mutated test has no business doing even in the sandbox: waiting,
# making processes, or crashing the process on purpose.
SKIP = re.compile(rb"\b(sleep|usleep|fork|proc_open|popen|exec|shell_exec|system|passthru|kill|posix_kill|raise|zend_test_\w*crash\w*|"
                  rb"zend_call_method|dl|FFI|readline|fgets\s*\(\s*STDIN|set_time_limit|str_repeat\([^;]*\d{7})\b")
TOKEN = re.compile(rb"""'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*"|\$[A-Za-z_]\w*|[A-Za-z_\\][\w\\]*|\d[\w.]*|/\*.*?\*/|(?:\#(?!\[)|//)[^\n]*|\s+|[-+*/.<>=!&|?:%^]+|.""", re.S)
KEYWORDS = set(b"if else while for foreach switch case return function class new echo use as static public private protected "
               b"extends implements interface trait try catch finally throw fn match enum namespace const var global instanceof "
               b"abstract final readonly yield from do break continue default print unset isset empty array list declare "
               b"clone goto self parent true false null and or xor include require eval exit die".split())
VALUES = [b"null", b"true", b"-1", b"0", b"1", b"PHP_INT_MAX", b"PHP_INT_MIN", b"NAN", b"INF", b"-0.0", b"1e100", b"''", b"'a'", b"'0'",
          b"\"\\0\\xff\"", b"[]", b"[1, 2, 3]", b"['a' => [1], 5 => 'x']", b"str_repeat('ab', 300)", b"range(0, 40)", b"new stdClass",
          b"new FzO", b"[new FzO, new FzO]", b"fn&(&...$a) => $a", b"FzO::gen()", b"new ArrayObject([3, 1, 2])", b"$GLOBALS",
          b"new FzO('x')", b"fopen('php://memory', 'r+')", b"WeakReference::create(new FzO)", b"FzO::cycle()"]
# Code that runs in the middle of an operation and takes its operands away.
HOSTILE = rb"""
function fz_clobber() {
    static $n = 0, $r = 1;
    if (++$n > 40) return;
    foreach (array_keys($GLOBALS) as $k) {
        if (strncmp($k, 'fz_', 3) === 0 || $k === 'argv' || ($r = $r * 16807 % 2147483647) % 3) continue;
        switch ($r % 5) {
            case 0: $GLOBALS[$k] = null; break;
            case 1: unset($GLOBALS[$k]); break;
            case 2: $GLOBALS[$k] = [$n, 'z' => str_repeat('q', $n)]; break;
            case 3: if (is_array($GLOBALS[$k])) { $GLOBALS[$k][] = $n; array_shift($GLOBALS[$k]); } break;
            case 4: $GLOBALS[$k] = str_repeat('w', 24); break;
        }
    }
    gc_collect_cycles();
}
class FzO implements ArrayAccess, IteratorAggregate, Countable, JsonSerializable {
    public $a = [1, 2]; public $self;
    function __construct(public $v = 1) {}
    function __toString(): string { fz_clobber(); return (string) $this->v; }
    function __destruct() { fz_clobber(); }
    function __get($n) { fz_clobber(); return [$n]; }
    function __set($n, $v) { fz_clobber(); $this->a = $v; }
    function __call($n, $a) { fz_clobber(); return $this; }
    function __invoke(...$a) { fz_clobber(); return count($a); }
    function offsetGet($o): mixed { fz_clobber(); return $this->a; }
    function offsetSet($o, $v): void { fz_clobber(); $this->a[] = $v; }
    function offsetExists($o): bool { fz_clobber(); return true; }
    function offsetUnset($o): void { fz_clobber(); $this->a = []; }
    function getIterator(): Iterator { return self::gen(); }
    function count(): int { fz_clobber(); return 3; }
    function jsonSerialize(): mixed { fz_clobber(); return $this->a; }
    static function gen() { try { $x = yield 1 => 'a'; yield [2] => $x; yield from [3, 4]; } finally { fz_clobber(); } }
    static function cycle() { $o = new self; $o->self = $o; $o->a = [&$o->a, $o]; return $o; }
}
"""
HANDLER = b"set_error_handler(function ($n, $m) { fz_clobber(); return true; });\n"


def corpus(dirs):
    out = []
    for d in dirs:
        for p in sorted((SRC / d).rglob("*.phpt")):
            m = re.search(rb"--FILE--\r?\n(.*?)\r?\n--[_A-Z]+--", p.read_bytes(), re.S)
            if m and len(m[1]) <= 8192 and m[1].startswith(b"<?php") and not SKIP.search(m[1]):
                out.append(m[1])
    return out


def mutate(rng, files, names):
    src = rng.choice(files)
    for _ in range(rng.choice([0, 1, 1, 2, 3, 5])):
        kind = rng.randrange(8)
        if kind <= 3:  # one token: a value, a name, a variable
            toks = TOKEN.findall(src)
            idx = [i for i, t in enumerate(toks) if i and t[:1] not in b" \n\t/#"]
            if not idx:
                break
            i = rng.choice(idx)
            t = toks[i]
            variables = [x for x in toks if x[:1] == b"$" and len(x) > 1 and x != b"$this"]
            if t[:1] == b"$" and variables:
                toks[i] = rng.choice(variables) if rng.random() < .7 else b"(" + rng.choice(VALUES) + b")"
            elif t[:1] in b"'\"" or t[:1].isdigit():
                toks[i] = rng.choice(VALUES + variables[:6])
            elif t[:1].isalpha() and t.lower() not in KEYWORDS:
                toks[i] = rng.choice(names)
            elif rng.random() < .5:
                toks[i] = b""
            else:
                toks[i] = rng.choice([b"+", b".", b"??", b"=", b"=&", b".=", b"[]", b"&", b"...", b"->", b"?->", b"<=>", b"**="])
            src = b"".join(toks)
            continue
        lines = src.split(b"\n")
        i = rng.randrange(1, len(lines) + 1)
        n = rng.randrange(1, 5)
        if kind == 4:
            del lines[i:i + n]
        elif kind == 5:
            j = rng.randrange(1, len(lines) + 1)
            lines[j:j] = lines[i:i + n]
        elif kind == 6:
            other = rng.choice(files).split(b"\n")
            j = rng.randrange(1, len(other) + 1)
            lines[i:i] = other[j:j + rng.randrange(1, 12)]
        else:
            v = re.findall(rb"\$[A-Za-z_]\w*", src) or [b"$a"]
            a, b = rng.choice(v), rng.choice(v)
            lines[i:i] = [rng.choice([
                b"gc_collect_cycles();", b"unset(" + a + b");", a + b" = &" + b + b";", b"fz_clobber();",
                a + b"[] = " + rng.choice(VALUES) + b";", a + b" = " + rng.choice(VALUES) + b";",
                b"foreach (" + a + b" as $k => &$fv) { " + b + b" = $fv; unset(" + a + b"[$k]); }",
                b"for ($fi = 0; $fi < 60; $fi++) { " + a + b" = " + b + b"; }",
                b"var_dump(serialize(" + a + b"), " + b + b");", b"usort(" + a + b", fn($x, $y) => fz_clobber() ?? 1);"])]
        src = b"\n".join(lines)
    # In front of anything but `declare` and `namespace`, which must be first.
    first = next((t for t in TOKEN.findall(src[5:5000]) if not t.isspace() and t[:2] not in (b"/*", b"//") and t[:1] != b"#"), b"")
    if first.lower() not in (b"declare", b"namespace"):
        src = b"<?php " + (HANDLER if rng.random() < .5 else b"") + HOSTILE.strip().replace(b"\n", b" ") + src[5:]
    return src


def sandbox(php, work, args, env, timeout):
    asan = ("detect_leaks=0:detect_odr_violation=0:allocator_may_return_null=1:max_allocation_size_mb=1024:hard_rss_limit_mb=2500:"
            "detect_stack_use_after_return=0:handle_abort=1:abort_on_error=0:exitcode=99:log_path=/tmp/work/asan")
    cmd = ["bwrap", "--ro-bind", "/", "/", "--tmpfs", "/home", "--tmpfs", "/tmp", "--tmpfs", "/run", "--dev", "/dev", "--proc", "/proc",
           "--ro-bind", str(php), "/tmp/php", "--ro-bind", str(ROOT / "fuzz/fork.php"), "/tmp/fork.php",
           "--bind", str(work), "/tmp/work", "--dir", "/tmp/cwd", "--chdir", "/tmp", "--unshare-all", "--die-with-parent", "--new-session",
           "--clearenv", "--setenv", "PATH", "/usr/bin:/bin", "--setenv", "ASAN_OPTIONS", asan, "--setenv", "RUST_BACKTRACE", "1",
           "--setenv", "FERRICPHP_MAX_AS_MB", "99999999999999", "--setenv", "ASAN_SYMBOLIZER_PATH", SYMBOLIZER]
    for k, v in env.items():
        cmd += ["--setenv", k, v]
    cmd += ["/tmp/php", "-n", "-d", "memory_limit=256M", "-d", "max_execution_time=5", *args]
    try:
        r = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout)
        return r.returncode, r.stderr
    except subprocess.TimeoutExpired:
        return None, b""


SYMBOLIZER = shutil.which("llvm-symbolizer") or next(iter(sorted(map(str, pathlib.Path("/usr/lib").glob("llvm-*/bin/llvm-symbolizer")))), "")
FRAME = re.compile(rb"^\s*#?\d+:? .*?((?:<?(?:php|servers)_\w+)[^\n]*)", re.M)


def clean(name):
    name = re.sub(rb"::h[0-9a-f]{16}|\s+/\S+|\[[0-9a-f]+\]|\(BuildId.*", b"", name)
    return name.strip()[:110].decode("latin-1")


def verdict(report, err):
    """The failure a run shows as (signature, text), or None."""
    if report:
        m = re.search(rb"ERROR: AddressSanitizer:? ([\w-]+(?: on unknown address)?)", report)
        if not m:
            return None
        kind = m[1].decode()
        # The memory manager's refusals are not memory errors.
        if re.match(r"(hard|soft)|out-of-memory|allocation-size|requested", kind):
            return None
        frames = [clean(f) for f in FRAME.findall(report.split(b"\n\n")[0])]
        frames = [f for f in frames if not f.startswith("php_memlimit")]
        if kind == "stack-overflow":  # where it ran out is chance
            frames = sorted({f for f in frames if frames.count(f) > 3})[:2] or frames[:1]
        return f"{kind} | " + " < ".join(frames[:3]), report
    m = re.search(rb"panicked at ([^\n]+):\d+:\n([^\n]*)", err)
    if m:
        return f"panic | {m[1].decode()} | {re.sub(rb'[0-9]+', b'N', m[2])[:80].decode('latin-1')}", err
    m = re.search(rb"(unsafe precondition\(s\) violated[^\n]*|fatal runtime error[^\n]*)", err)
    return (m[1].decode(), err) if m else None


def run_batch(php, scripts, env):
    """Runs scripts through the fork server; yields (index, verdict)."""
    with tempfile.TemporaryDirectory(prefix="fz") as d:
        work = pathlib.Path(d)
        for i, s in enumerate(scripts):
            (work / f"{i}.php").write_bytes(s)
        sandbox(php, work, ["/tmp/fork.php", "/tmp/work", str(len(scripts))], env, 9 * len(scripts))
        # Children's pids are not known here: a report names its script's
        # position by the order of the pids.
        found, ran, late = [], 0, 0
        for i in range(len(scripts)):
            st = work / f"{i}.st"
            if not st.exists():
                break
            ran += 1
            code = int(st.read_bytes() or 0)
            late += code & 127 == 14
            err = work / f"{i}.err"
            err = err.read_bytes() if err.exists() else b""
            if code & 127 not in (0, 14) or code >> 8 in (99, 101, 134) or b"panicked at" in err:
                found.append((i, code, err))
        return found, ran, late


def run_one(php, script, env):
    with tempfile.TemporaryDirectory(prefix="fz") as d:
        work = pathlib.Path(d)
        (work / "s.php").write_bytes(script)
        code, err = sandbox(php, work, ["/tmp/work/s.php"], env, 30)
        report = b"".join(p.read_bytes() for p in work.glob("asan*"))
        v = verdict(report, err)
        if v is None and code is not None and 128 + 3 < code < 128 + 32 and code not in (137, 142):
            v = f"signal {code - 128}", err
        return v


def cmd_run(a):
    rng = random.Random(a.seed)
    files = corpus(a.dir or DIRS)
    names = sorted({t for f in files for t in re.findall(rb"\b([a-z_]\w*)\s*\(", f)} - KEYWORDS)
    names = [n for n in names if not SKIP.search(n)]
    out = pathlib.Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    print(f"corpus {len(files)}, names {len(names)}", flush=True)
    seen, total, late, lost, end = {}, 0, 0, 0, time.time() + a.seconds
    envs = [{}, {"BUZZS_JIT_HOT": "2"}, {"BUZZS_JIT": "0"}]
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        def job(seed):
            r = random.Random(seed)
            env = r.choice(envs)
            scripts = [mutate(r, files, names) for _ in range(a.batch)]
            found, ran, slow = run_batch(a.php, scripts, env)
            # Alone, without the fork server: what does not repeat is dropped (and counted).
            return ran, slow, [(scripts[i], env, code, run_one(a.php, scripts[i], env)) for i, code, _ in found]
        todo = {pool.submit(job, rng.getrandbits(64)) for _ in range(a.jobs)}
        while todo:
            done, todo = concurrent.futures.wait(todo, return_when=concurrent.futures.FIRST_COMPLETED)
            for f in done:
                ran, slow, hits = f.result()
                total += ran
                late += slow
                for script, env, code, v in hits:
                    if v is None:
                        lost += 1
                        (out / f"unrepeated-{lost}.php").write_bytes(script)
                        continue
                    sig, text = v
                    if sig not in seen:
                        name = hashlib.sha1(sig.encode()).hexdigest()[:10]
                        (out / f"{name}.php").write_bytes(script)
                        (out / f"{name}.txt").write_bytes(sig.encode() + b"\n" + repr(env).encode() + b"\n\n" + text)
                        print(f"[{total}] {name} {sig}", flush=True)
                    seen[sig] = seen.get(sig, 0) + 1
                if time.time() < end:
                    todo.add(pool.submit(job, rng.getrandbits(64)))
    print(f"{total} scripts, {late} timed out, {lost} failures did not repeat, {len(seen)} distinct:")
    for sig, n in sorted(seen.items(), key=lambda x: -x[1]):
        print(f"{n:6} {hashlib.sha1(sig.encode()).hexdigest()[:10]} {sig}")


def env_of(path):
    t = pathlib.Path(path).with_suffix(".txt")
    line = t.read_text("latin-1").split("\n")[1] if t.exists() else "{}"
    return dict(re.findall(r"'(\w+)': '(\w+)'", line))


def minimise(php, path):
    env, src = env_of(path), pathlib.Path(path).read_bytes()
    want = run_one(php, src, env)
    if want is None:
        return print(f"{path}: does not fail")
    key = want[0]
    fails = lambda s: (run_one(php, s, env) or [None])[0] == key
    if env and fails(src) and (run_one(php, src, {}) or [None])[0] == key:
        env = {}
    plain = b"<?php\n" + src.split(b"\n", 1)[-1]
    if fails(plain):
        src = plain
    for sep in (b"\n", b";"):
        parts, n = src.split(sep), 2
        while len(parts) > 1:
            size = max(1, len(parts) // n)
            for i in range(0, len(parts), size):
                cand = parts[:i] + parts[i + size:]
                s = sep.join(cand)
                if s.startswith(b"<?php") and fails(s):
                    parts, n = cand, max(2, n - 1)
                    break
            else:
                if size == 1:
                    break
                n = min(len(parts), n * 2)
        src = sep.join(parts)
    out = pathlib.Path(path).with_suffix(".min.php")
    out.write_bytes(src)
    print(f"{out} ({len(src)} bytes) {env} {key}", flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("mode", choices=["run", "min", "check"])
    p.add_argument("files", nargs="*")
    p.add_argument("--php", required=True, type=lambda s: pathlib.Path(s).resolve())
    p.add_argument("--out", default="fuzz/out")
    p.add_argument("--seconds", type=int, default=300)
    p.add_argument("--jobs", type=int, default=3)
    p.add_argument("--batch", type=int, default=50)
    p.add_argument("--seed", type=int, default=int(time.time()))
    p.add_argument("--dir", action="append")
    a = p.parse_args()
    if a.mode == "run":
        cmd_run(a)
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        if a.mode == "min":
            list(pool.map(lambda f: minimise(a.php, f), a.files))
        elif a.mode == "check":
            for f, v in zip(a.files, pool.map(lambda f: run_one(a.php, pathlib.Path(f).read_bytes(), env_of(f)), a.files)):
                print(f, "->", v[0] if v else "no failure")


if __name__ == "__main__":
    sys.exit(main())
