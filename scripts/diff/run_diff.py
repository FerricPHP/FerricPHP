#!/usr/bin/env python3
"""Differential oracle runner: C PHP 8.5 vs. our Rust php, byte for byte.

Usage:
    scripts/diff/run_diff.py [--ours PATH] [--oracle PATH] [-j N] [--area NAME ...]
                             [--filter SUBSTR] [--show N] [--keep DIR]

Snippets live in scripts/diff/areas/*.txt. A snippet starts with a `=== name` line and runs to
the next one; its body is PHP code without the opening tag. Every snippet is prefixed with a
one-line prelude (it does not shift line numbers) defining:

    t(callable $f)   print var_dump($f()), or "Class: message" for a thrown Throwable
    e(callable $f)   like t() but with var_export
    d($v)            var_dump with floats at serialize_precision=-1 (the default) -- alias of var_dump

Both binaries run with `-n -d memory_limit=1G` on the same file, so warnings carry identical
paths. Output is compared byte for byte (stdout+stderr merged, exit code included); every
snippet that differs prints a unified diff. Exit status is 1 when anything differs.

PHP_VERSION-dependent output must not appear in snippets: ours reports the master version,
the oracle 8.5.x.
"""
import argparse
import concurrent.futures
import difflib
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
DEFAULT_ORACLE = "/usr/bin/php8.5"
DEFAULT_OURS = os.environ.get("PHP_BIN") or next(
    (p for p in (os.path.join(ROOT, "target", "release", "php"), os.path.join(ROOT, "target", "debug", "php"))
     if os.path.exists(p)),
    "/home/buzz/phprust/target/release/php")

PRELUDE = (
    "<?php "
    "function t(callable $f){try{var_dump($f());}catch(Throwable $e){echo get_class($e),': ',$e->getMessage(),\"\\n\";}} "
    "function e(callable $f){try{var_export($f());echo \"\\n\";}catch(Throwable $e){echo get_class($e),': ',$e->getMessage(),\"\\n\";}} "
    "function d($v){var_dump($v);}\n"
)


def load_snippets(areas, filt):
    out = []
    adir = os.path.join(HERE, "areas")
    for fn in sorted(os.listdir(adir)):
        if not fn.endswith(".txt"):
            continue
        area = fn[:-4]
        if areas and area not in areas:
            continue
        name, body = None, []
        def flush():
            if name is not None:
                full = f"{area}/{name}"
                if not filt or any(f in full for f in filt):
                    out.append((full, "".join(body)))
        with open(os.path.join(adir, fn), encoding="utf-8") as fh:
            for line in fh:
                if line.startswith("=== "):
                    flush()
                    name, body = line[4:].strip(), []
                else:
                    body.append(line)
        flush()
    return out


ORACLE_EXTS = ["mbstring", "bcmath", "ctype", "calendar", "iconv", "gmp", "bz2", "tokenizer", "xml", "posix", "dom",
               "simplexml", "intl", "sockets"]


def load_known():
    """known.txt: `area/name  # reason` -- snippets that differ on purpose (we follow php-src master, the
    oracle is 8.5.x) or because of the host. They are reported but do not fail the run."""
    out = {}
    try:
        with open(os.path.join(HERE, "known.txt"), encoding="utf-8") as fh:
            for line in fh:
                line = line.strip()
                if line and not line.startswith("#"):
                    k, _, why = line.partition("#")
                    out[k.strip()] = why.strip()
    except FileNotFoundError:
        pass
    return out


def run_one(binary, path, timeout, exts=()):
    try:
        p = subprocess.run(
            [binary, "-n", *[a for e in exts for a in ("-d", f"extension={e}")], "-d", "memory_limit=1G",
             "-d", "display_errors=1", "-d", "error_reporting=-1", "-d", "html_errors=0", "-d", "log_errors=0", path],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout, stdin=subprocess.DEVNULL,
            env={"PATH": os.environ.get("PATH", ""), "LC_ALL": "C", "TZ": "UTC"},
        )
        return p.stdout, p.returncode
    except subprocess.TimeoutExpired as ex:
        return (ex.stdout or b"") + b"\n[TIMEOUT]\n", -999


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--ours", default=DEFAULT_OURS)
    ap.add_argument("--oracle", default=DEFAULT_ORACLE)
    ap.add_argument("-j", type=int, default=3)
    ap.add_argument("--area", action="append")
    ap.add_argument("--filter", action="append")
    ap.add_argument("--show", type=int, default=40, help="diff lines to show per snippet")
    ap.add_argument("--timeout", type=int, default=20)
    ap.add_argument("--keep", help="directory to keep the generated .php files in")
    args = ap.parse_args()

    snippets = load_snippets(args.area, args.filter)
    tmp = args.keep or tempfile.mkdtemp(prefix="phpdiff-")
    os.makedirs(tmp, exist_ok=True)
    paths = []
    for i, (name, body) in enumerate(snippets):
        p = os.path.join(tmp, f"s{i:04d}.php")
        with open(p, "w", encoding="utf-8") as fh:
            fh.write(PRELUDE + body)
        paths.append(p)

    def job(i):
        a = run_one(args.oracle, paths[i], args.timeout, ORACLE_EXTS)
        b = run_one(args.ours, paths[i], args.timeout)
        return i, a, b

    known = load_known()
    bad = 0
    nknown = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.j) as ex:
        for i, a, b in ex.map(job, range(len(snippets))):
            if a == b:
                continue
            name = snippets[i][0]
            if name in known:
                nknown += 1
                print(f"--- KNOWN {name}: {known[name]}")
                continue
            bad += 1
            print(f"--- DIFF {name} ({paths[i]}) exit oracle={a[1]} ours={b[1]}")
            al = a[0].decode("utf-8", "replace").splitlines()
            bl = b[0].decode("utf-8", "replace").splitlines()
            d = list(difflib.unified_diff(al, bl, "oracle", "ours", lineterm="", n=0))
            for line in d[: args.show]:
                print("   ", line)
            if len(d) > args.show:
                print(f"    ... {len(d) - args.show} more diff lines")
    print(f"{len(snippets)} snippets, {bad} differ, {nknown} known master-vs-8.5 differences")
    if not args.keep:
        for p in paths:
            os.unlink(p)
        os.rmdir(tmp)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
