# Installing what FerricPHP needs

To try FerricPHP without building it, use the [Docker image](#docker). The rest of this page is
about building it.

## Docker

In the directory of a PHP application:

```sh
docker run --rm -p 8080:8080 -v "$PWD:/app" ghcr.io/ferricphp/ferricphp
```

serves it at http://localhost:8080 with `php-server`; PHP's errors appear in the terminal, and
Ctrl-C stops it. The image is there for x86-64 and AArch64, `latest` is master of last night, and
`docker pull ghcr.io/ferricphp/ferricphp` fetches a newer one.

| What | Arguments after the image's name |
|---|---|
| A document root below the directory (Laravel, Symfony) | `-t public` |
| Any other [option of php-server](high-performance-server.md) | `-t public -d memory_limit=512M` |
| A script | `php script.php` |
| A command of the application | `php artisan migrate` |

PHP runs as the owner of the mounted directory, so it can write there and the files belong to you
(`docker run --user` chooses someone else). A database on your own machine is at
`host.docker.internal`; on Linux that takes `--add-host=host.docker.internal:host-gateway`.

`docker build -f docker/Dockerfile -t ferricphp .` builds the image from a checkout.

The package names below are Debian and Ubuntu ones. CI builds on Ubuntu 24.04, on x86-64 and
AArch64. On another system, install the same libraries under that system's package names.

## 1. Rust

Install rustup, Rust's installer (the official page is https://rust-lang.org/tools/install/):

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

That is the only part of Rust you install by hand. The project builds with a pinned nightly
Rust, `nightly-2026-11-25` in `rust-toolchain.toml`, because php-vm uses two features that only
nightly has: `explicit_tail_calls` and `rust_preserve_none_cc`, for the tail calls of its
executor. The first `cargo` command in the repository makes rustup install that toolchain, with
clippy, rustfmt and rust-src. Stable Rust cannot build the project.

rustup installs `rustc`, `cargo` and `rustup` into `~/.cargo/bin` and tries to add that
directory to your `PATH`. The change may not take effect until the console is restarted or you
log out and in again, and on some systems it does not succeed at all. If `rustc --version`
fails after installing, this is the most likely reason.

## 2. System packages: mandatory

The extension crates link system C libraries, so building `php` needs a C compiler, clang and
mold to link with, pkg-config, and these libraries with their development packages:

```sh
sudo apt install build-essential clang mold pkg-config \
    libzip-dev \
    libpng-dev libjpeg-dev libwebp-dev libxpm-dev libfreetype-dev \
    libcurl4-openssl-dev libssl-dev
```

| Package | Used by |
|---|---|
| `build-essential` | the C compiler and C library headers: the build scripts of php-dom, php-xsl and php-sapi-apache2 compile small C parts |
| `clang` | the linker driver: `.cargo/config.toml` links every program through clang (`linker = "clang"`) |
| `mold` | the linker clang runs (`-fuse-ld=mold` in `.cargo/config.toml`), which links faster than GNU ld and LLD |
| `pkg-config` | the build scripts, to find the libraries below |
| `libpng-dev`, `libjpeg-dev`, `libwebp-dev`, `libxpm-dev`, `libfreetype-dev` | php-gd: the image formats and the FreeType text that its Rust libgd hands to these libraries, which load on the first gd call that needs them |
| `libzip-dev` | php-zip |
| `libcurl4-openssl-dev` | php-curl |
| `libssl-dev` | php-openssl |

## 3. Optional but recommended: a faster `php`

```sh
sudo apt install bolt-18        # or any later version
```

With LLVM BOLT installed, the standard release build (`scripts/nopie-build.sh`) also packs the
code that PHP programs run together in the executable. Without it the build still works: it says
so, leaves that step out, and the `php` it makes is slower. Measured on 1 January 2027 with a
script that calls `eval()` a lot: 19% fewer CPU cycles and 46% fewer instruction-cache misses
with BOLT than without.

- Ubuntu 24.04 has `bolt-18` in its own repositories. Later versions are at
  https://apt.llvm.org; they are not faster: 18, 21, 22 and 23 gave the same speed within 1%.
- The build finds whichever version is installed (`scripts/find-bolt.sh`); `BOLT=<path to
  llvm-bolt>` names another one.
- The step adds about 12 minutes to the build and needs about 7 GB of memory. `NOPIE_BOLT=0`
  leaves it out. A plain `cargo build --release` never does it.

## 4. Optional: for extended testing

None of these is needed to build. Each is needed only by the tests or benchmarks named beside
it.

| What | How to install it | Needed for |
|---|---|---|
| PHP 8.5, as `/usr/bin/php8.5` | on Ubuntu, from the ondrej/php PPA: `sudo add-apt-repository ppa:ondrej/php`, then `sudo apt install php8.5-cli php8.5-cgi php8.5-fpm php8.5-bcmath php8.5-bz2 php8.5-curl php8.5-gd php8.5-gmp php8.5-intl php8.5-mbstring php8.5-soap php8.5-sqlite3 php8.5-xml php8.5-zip` | the tests and benchmarks that compare our output with C PHP's |
| The php-src tests | `scripts/fetch-phpt-tests.sh`, into `modules/php-src/` (see "Reference source" in the README) | the `.phpt` suite |
| `strace`, `valgrind`, `language-pack-de` | `sudo apt install strace valgrind language-pack-de` | the request heap check (strace), benchmarking (valgrind), and tests that set a German locale |
| MySQL or MariaDB | `sudo apt install mariadb-server` (or `mysql-server`) | `perf/bench/timing.py --apps`: the databases of the WordPress and MediaWiki pages it times (`perf/bench/timing_apps.py` says how to set them up) |
| nginx | `sudo apt install nginx` | `perf/bench/timing.py --webservers`, which puts nginx and Caddy in front of php-fpm, and `crates/servers/bench/compare.py` |
| Caddy | `sudo apt install caddy` (CI uses a release binary from https://github.com/caddyserver/caddy/releases) | `perf/bench/timing.py --webservers`, and the curl extension's tests, which start it with `modules/php-src/ext/curl/tests/Caddyfile` |
| `ab` | `sudo apt install apache2-utils` | `perf/bench/timing.py --webservers`, which loads each server stack with it |
| PostgreSQL | `sudo apt install postgresql` | nothing yet. pgsql is out of scope (`phpt-scope.txt`) and untested: the project tests against MySQL. A pull request that makes it work, with tests, is welcome |
| `zlib1g-dev` | `sudo apt install zlib1g-dev` | php-zlib's oracle tests, which check its Rust zlib against the system's C zlib call by call (`crates/php-zlib/src/zlib/oracle_tests.rs`). Without it they build the zlib that `libz-sys` bundles, a different version |
| `libonig-dev` | `sudo apt install libonig-dev` | php-mbstring's oracle tests (`cargo test -p php-mbstring --features onig-oracle`), which check its Oniguruma error texts, syntax tables and encodings against the system's C Oniguruma. `mb_ereg*` itself runs on ferroni, a Rust port of Oniguruma vendored in `crates/php-mbstring/ferroni/` |
| `libbz2-dev` | `sudo apt install libbz2-dev` | php-bz2's oracle tests, which check its Rust bzip2 against the system's C libbz2 call by call (`crates/php-bz2/src/bzip2/oracle_tests.rs`). Without it they build the libbz2 that `bzip2-sys` bundles, the same 1.0.8 release |
| `apache2-dev` | `sudo apt install apache2-dev` | php-sapi-apache2, the Apache module. Without it, that crate is skipped with a warning |

## 5. Optional: for special builds

| What | How to install it | Needed for |
|---|---|---|
| `llvm-tools` | `rustup component add llvm-tools` | profile-guided builds (`scripts/pgo-build.sh`) |

## Keeping this list current

CI installs its packages in `.github/actions/apt-x64/action.yml`. Section 2 is that list
without the test tools (`strace`, `valgrind`, `language-pack-de`, `zlib1g-dev`, `libbz2-dev` and `apache2-dev`), plus
`build-essential`, which the CI runners already have. When a crate starts linking another system library, add its package to both.
