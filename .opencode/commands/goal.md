---
description: Adopt a working goal for this session and drive it to completion, anchored on the repo's goal docs
---

# Goal: $1

Adopt the goal above as this session's working goal and work it end-to-end.

## Sources of truth (read before deciding anything)

- [TODO.md](TODO.md) — the whole-project backlog: §A "Next", §B "Performance
  beyond the benchmark inputs", §C "Conformance and features", §D "Housekeeping".
- [ALIGNING_DATA.md](ALIGNING_DATA.md) — the data-alignment standard (exact C
  layout/semantics or not at all), the WordPress/MediaWiki performance work,
  binary-size work, and the measuring/profiling recipes.
- [FEATURE_GAP.md](FEATURE_GAP.md) — coverage and remaining feature gaps.
- [README.md](README.md) — project scope, current pass rates and speed
  headline; where the tracked test/timing results live.

If the goal argument is empty: read those four docs (TODO.md first), pick the
single highest-value unfinished item that is ready to work on (unblocked,
verifiable, and consistent with the repo's standing rules below), state the
choice and why in one short paragraph, then do it.

If the goal argument is given: verify it against the docs (is it already done?
does it conflict with the standard in ALIGNING_DATA.md? which TODO section
does it belong to?), state any correction in one sentence, and proceed.

## Working rules while this goal is active

- Standard: exact C layout/semantics, or not at all. Verify against
  modules/php-src (C 8.3.6 = /usr/bin/php; archive reference /usr/bin/php8.5,
  probe with `-n` on both sides). Byte-identical probe output before/after any
  VM behavior change.
- Subagents: up to 5 in parallel, READ-ONLY investigation only; scratch files
  under /tmp/opencode/. The main session does ALL code changes, builds,
  benchmarks, and commits. Subagents never edit repo files or run builds or
  benches.
- Never `write` to zend_execute.rs — use `edit` with fresh-read anchors. Keep
  tool-call payloads small.
- Before any build/bench: `pgrep -af "timing.py|cargo|php-server|php -S|ops_bench|rerun"`
  — never build or bench during a user timing run.
- Full test/benchmark suites at most once per hour; prefer quick targeted
  checks (small probe scripts, `timing.py --filter` rows) after code changes.
- Never foreground-wait on long jobs: run builds/suites in the background and
  continue with other work; check state via pgrep/output files, never block.
- The machine may be loaded by comma_dot_ai simdrive (~1.4× absolute inflation):
  trust ratios, note the caveat.
- Describe fixes by their actual content — no R1/R2/R3/R4-style labels.
- Commit locally when the goal step is verified. NEVER push to any remote.
- If the goal touches measured numbers, update the relevant rows in
  ALIGNING_DATA.md / TODO.md / FEATURE_GAP.md / README.md in the same commit
  (they are the tracked record; stale numbers are a defect).

## End of session

Summarize: what was done, what was verified (probes/ratios/tests), which docs
were updated, and any assumptions the user may want to correct later.