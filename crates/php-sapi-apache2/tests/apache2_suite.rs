// Consolidated integration test suite for `php-sapi-apache2`.
#![allow(
    dead_code,
    unused_imports,
    unused_macros,
    clippy::all,
    clippy::pedantic
)]

mod apache_e2e;
mod httpd;
mod interrupts;
mod lifecycle;
