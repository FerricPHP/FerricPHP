# Application servers

Each subfolder is one design for serving PHP over HTTP with this engine,
kept self-contained so that several can live side by side, be measured
against each other, and be merged independently (issue #4).

| Folder | Design | Plan |
|---|---|---|
| `single-process/` | One process: tokio and hyper on the network threads, PHP on its own threads with one VM each, no FastCGI hop. | [`single-process/SERVER_PLAN.md`](single-process/SERVER_PLAN.md) |

Ground rules:

- A server owns its folder. What two servers need (a VM per thread, the
  per-thread memory heap, the request code of `php-cli-server`) belongs in
  the engine crates, not copied between folders.
- Every server is measured on the same rulers: the application pages of
  `perf/bench/timing.py`, and nginx with C's php-fpm (and FrankenPHP) as the
  reference points.
- Correctness first: every page answers byte for byte as C's php-fpm behind
  nginx does.

`bench/compare.py` is the quick ruler: a small site (a static page, a
minimal script, a page that does some work) served by `php-server` and by
nginx with C's `php-cgi8.5`, pinned to the same CPUs, checked for identical
bodies, then measured with `ab`. `--server` points it at another design's
binary.
