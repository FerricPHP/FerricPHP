# php-server

A web server with PHP inside, in place of nginx and php-fpm: one process,
Rust from the socket to the script.

- How to use it, WebSockets included:
  [high-performance-server.md](../../../high-performance-server.md) at the
  top of the repository, with a WebSocket demo in
  [site_demo_ws](../../../site_demo_ws).
- The design: [SERVER_PLAN.md](SERVER_PLAN.md).
- What is not done yet: [todo.md](todo.md).
- The checks: `cargo test -p php-server`, and
  `tests/smoke.sh target/debug/php-server` for the built binary.
