#!/usr/bin/env python3
"""Parses *-DEC-2026.full-test-run.log archives into site/data/benchmarks.json
so the static marketing site always reflects verified, reproducible log evidence.
"""
import glob
import json
import os
import re
import sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
OUT_PATH = sys.argv[1] if len(sys.argv) > 1 else os.path.join(ROOT, "site", "data", "benchmarks.json")

MONTHS = {
    "JAN": 1, "FEB": 2, "MAR": 3, "APR": 4, "MAY": 5, "JUN": 6,
    "JUL": 7, "AUG": 8, "SEP": 9, "OCT": 10, "NOV": 11, "DEC": 12,
}


def parse_log(path):
    name = os.path.basename(path)
    rel_path = os.path.relpath(path, ROOT).replace(os.sep, "/")
    m_date = re.match(r"(\d{2})-([A-Z]{3})-(\d{4})\.full-test-run\.log$", name)
    if not m_date:
        return None
    day, mon, year = int(m_date.group(1)), m_date.group(2), int(m_date.group(3))
    sort_key = (year, MONTHS.get(mon, 0), day)
    label = f"{day} {mon.title()}"

    txt = open(path, errors="replace").read()

    commit_m = re.search(r"^git commit:\s+([0-9a-f]{7,40})", txt, re.M)
    commit = commit_m.group(1)[:9] if commit_m else "unknown"

    ref_m = re.search(r"^C reference:\s+\S+\s+(\S+)", txt, re.M)
    c_ref = ref_m.group(1) if ref_m else "8.5"

    # PHPT summary
    phpt_total_m = re.search(
        r"^\s*TOTAL\s+(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s+(\d+)\s+([0-9.]+)%",
        txt,
        re.M,
    )
    phpt_pass = int(phpt_total_m.group(2)) if phpt_total_m else None
    phpt_fail = int(phpt_total_m.group(3)) if phpt_total_m else None
    phpt_skip = int(phpt_total_m.group(4)) if phpt_total_m else None
    phpt_xfail = int(phpt_total_m.group(5)) if phpt_total_m else None

    warn_m = re.search(r"Tests warned\s*:\s*(\d+)", txt)
    phpt_warn = int(warn_m.group(1)) if warn_m else 0

    # Scripts total & per-script rows
    scripts = []
    scripts_wall_ratio = None
    scripts_cpu_ratio = None
    scripts_c_wall = None
    scripts_o_wall = None
    scripts_le110 = 0
    m_scripts = re.search(
        r"input\s+C wall s\s+ours wall s\s+ratio\s+C cpu s\s+ours cpu s\s+ratio\n(.*?)\n\s*TOTAL\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)",
        txt,
        re.S,
    )
    if m_scripts:
        for line in m_scripts.group(1).splitlines():
            parts = line.split()
            if len(parts) >= 7:
                try:
                    c_w, o_w, r_w = float(parts[1]), float(parts[2]), float(parts[3])
                    scripts.append({"name": parts[0], "c_s": c_w, "ours_s": o_w, "ratio": r_w})
                    if r_w <= 1.10:
                        scripts_le110 += 1
                except ValueError:
                    pass
        scripts_c_wall = float(m_scripts.group(2))
        scripts_o_wall = float(m_scripts.group(3))
        if scripts_c_wall > 0:
            scripts_wall_ratio = round(scripts_o_wall / scripts_c_wall, 3)
        c_cpu = float(m_scripts.group(5))
        o_cpu = float(m_scripts.group(6))
        if c_cpu > 0:
            scripts_cpu_ratio = round(o_cpu / c_cpu, 3)

    # Apps table (25 WordPress + MediaWiki pages)
    apps = []
    wp_c_u = wp_o_u = wp_c_c = wp_o_c = 0.0
    mw_c_u = mw_o_u = mw_c_c = mw_o_c = 0.0
    for line in txt.splitlines():
        if line.startswith("apps/wordpress/") or line.startswith("apps/mediawiki/"):
            p = line.split()
            if len(p) >= 9:
                try:
                    rec = {
                        "page": p[0],
                        "app": "wordpress" if p[0].startswith("apps/wordpress/") else "mediawiki",
                        "c_uncached_ms": float(p[1]),
                        "ours_uncached_ms": float(p[2]),
                        "c_cached_ms": float(p[5]),
                        "ours_cached_ms": float(p[6]),
                        "uncached_ratio": float(p[7]),
                        "cached_ratio": float(p[8]),
                    }
                    apps.append(rec)
                    if rec["app"] == "wordpress":
                        wp_c_u += rec["c_uncached_ms"]
                        wp_o_u += rec["ours_uncached_ms"]
                        wp_c_c += rec["c_cached_ms"]
                        wp_o_c += rec["ours_cached_ms"]
                    else:
                        mw_c_u += rec["c_uncached_ms"]
                        mw_o_u += rec["ours_uncached_ms"]
                        mw_c_c += rec["c_cached_ms"]
                        mw_o_c += rec["ours_cached_ms"]
                except ValueError:
                    pass

    apps_uncached_ratio = None
    apps_cached_ratio = None
    apps_uncached_ms = None
    apps_cached_ms = None
    apps_c_uncached_ms = None
    apps_c_cached_ms = None
    m_apps_tot = re.search(
        r"APPS TOTAL\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)",
        txt,
    )
    if m_apps_tot:
        apps_c_uncached_ms = float(m_apps_tot.group(1))
        apps_uncached_ms = float(m_apps_tot.group(2))
        apps_c_cached_ms = float(m_apps_tot.group(5))
        apps_cached_ms = float(m_apps_tot.group(6))
        if apps_c_uncached_ms > 0:
            apps_uncached_ratio = round(apps_uncached_ms / apps_c_uncached_ms, 3)
        if apps_c_cached_ms > 0:
            apps_cached_ratio = round(apps_cached_ms / apps_c_cached_ms, 3)

    m_nojit = re.search(r"# uncached with no JIT on either side:\s+([0-9.]+)\s*x", txt)
    apps_nojit_ratio = float(m_nojit.group(1)) if m_nojit else None

    return {
        "sort_key": list(sort_key),
        "file": rel_path,
        "label": label,
        "commit": commit,
        "c_ref": c_ref,
        "had_trace_jit": (year == 2026 and mon == "DEC" and day <= 4),
        "phpt": {
            "pass": phpt_pass,
            "fail": phpt_fail,
            "warn": phpt_warn,
            "skip": phpt_skip,
            "xfail": phpt_xfail,
        },
        "scripts": {
            "count": len(scripts),
            "le110": scripts_le110,
            "c_wall_s": scripts_c_wall,
            "ours_wall_s": scripts_o_wall,
            "wall_ratio": scripts_wall_ratio,
            "cpu_ratio": scripts_cpu_ratio,
            "fastest": sorted(scripts, key=lambda s: s["ratio"])[:16],
        },
        "apps": {
            "count": len(apps),
            "c_uncached_ms": apps_c_uncached_ms,
            "ours_uncached_ms": apps_uncached_ms,
            "uncached_ratio": apps_uncached_ratio,
            "nojit_ratio": apps_nojit_ratio,
            "c_cached_ms": apps_c_cached_ms,
            "ours_cached_ms": apps_cached_ms,
            "cached_ratio": apps_cached_ratio,
            "wp_uncached_ratio": round(wp_o_u / wp_c_u, 2) if wp_c_u else None,
            "wp_cached_ratio": round(wp_o_c / wp_c_c, 2) if wp_c_c else None,
            "mw_uncached_ratio": round(mw_o_u / mw_c_u, 2) if mw_c_u else None,
            "mw_cached_ratio": round(mw_o_c / mw_c_c, 2) if mw_c_c else None,
            "pages": apps,
        },
    }


def main():
    paths = sorted(
        set(
            glob.glob(os.path.join(ROOT, "*.full-test-run.log"))
            + glob.glob(os.path.join(ROOT, "logs", "*.full-test-run.log"))
        )
    )
    runs = []
    for p in paths:
        r = parse_log(p)
        if r and r["phpt"]["pass"] is not None:
            runs.append(r)
    runs.sort(key=lambda r: r["sort_key"])

    # Keep the timeline compact (include runs that have apps data, plus latest).
    history = [r for r in runs if r["apps"]["uncached_ratio"] is not None]
    latest = history[-1] if history else (runs[-1] if runs else None)

    os.makedirs(os.path.dirname(OUT_PATH), exist_ok=True)
    payload = {
        "repo": "FerricPHP/FerricPHP",
        "latest": latest,
        "history": [
            {
                "label": r["label"],
                "file": r["file"],
                "commit": r["commit"],
                "had_trace_jit": r["had_trace_jit"],
                "phpt_pass": r["phpt"]["pass"],
                "phpt_fail": r["phpt"]["fail"],
                "phpt_warn": r["phpt"]["warn"],
                "scripts_wall_ratio": r["scripts"]["wall_ratio"],
                "scripts_le110": r["scripts"]["le110"],
                "scripts_count": r["scripts"]["count"],
                "apps_uncached_ratio": r["apps"]["uncached_ratio"],
                "apps_uncached_ms": r["apps"]["ours_uncached_ms"],
                "apps_nojit_ratio": r["apps"]["nojit_ratio"],
                "apps_cached_ratio": r["apps"]["cached_ratio"],
                "apps_cached_ms": r["apps"]["ours_cached_ms"],
            }
            for r in history
        ],
    }
    with open(OUT_PATH, "w") as f:
        json.dump(payload, f, indent=2)
    print(f"Wrote {OUT_PATH} ({len(history)} archive runs; latest={latest['label']} commit={latest['commit']})")


if __name__ == "__main__":
    main()
