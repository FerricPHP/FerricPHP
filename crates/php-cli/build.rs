// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Records the build time in C's `__DATE__ " " __TIME__` format
//! (`PHP_BUILD_DATE`, the `-v` banner) and puts libc at the head of the
//! binary's `DT_NEEDED` list (start-up time, see `main`).

use std::time::{SystemTime, UNIX_EPOCH};

/// Days since 1970-01-01 to (year, month, day) (proleptic Gregorian).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let secs = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
        });
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    let month = MONTHS[usize::try_from(m - 1).unwrap_or(0)];
    println!(
        "cargo:rustc-env=PHP_CLI_BUILD_DATE={month} {d:>2} {y} {:02}:{:02}:{:02}",
        t / 3600,
        t / 60 % 60,
        t % 60
    );
    // Dynamic-linker search order, for start-up time (perf/README.md,
    // "Startup"). The symbol lookups of start-up (everything is BIND_NOW)
    // walk the global scope: this binary, its DT_NEEDED libraries in order,
    // then theirs. Most resolve to libc; a crate's own `-l` flags precede its
    // dependencies' on the link line and DT_NEEDED follows the link line, so
    // this line puts libc first. libm and libgcc_s stay where they are: moved
    // up they cost every other lookup a probe. References into libc are
    // versioned, so no symbol binds differently. libstdc++ is not linked:
    // only ICU needs it, and php-intl loads ICU on first use.
    // A statically linked build (`-C target-feature=+crt-static`,
    // scripts/build-static.sh) has no dynamic linker to order: nothing here.
    if std::env::var("CARGO_CFG_TARGET_FEATURE")
        .is_ok_and(|f| f.split(',').any(|f| f == "crt-static"))
    {
        return;
    }
    println!("cargo:rustc-link-lib=dylib=c");
    pack_relative_relocs();
}

/// Links the `php` binary with `-z pack-relative-relocs` (`DT_RELR`): the
/// position-independent binary carries ~117 000 (release) to ~229 000
/// (debug) relative relocations (vtables, string tables, static
/// pointers), which the dynamic loader applies at every start-up. Packed,
/// they take a bitmap walk instead of one 24-byte `RELA` record each:
/// measured on a C program with 120 000 of them, 1.67 M -> 0.86 M user
/// instructions, and ~1-2 MB less of the file to read. Needs GNU ld 2.38
/// or lld 15 and glibc 2.36 at run time, so it is enabled only when a
/// probe program linked with the flag (through `cc`, rustc's default
/// linker driver) runs; `FERRICPHP_NO_RELR` (or `PHPRUST_NO_RELR`) disables it.
fn pack_relative_relocs() {
    println!("cargo:rerun-if-env-changed=FERRICPHP_NO_RELR");
    println!("cargo:rerun-if-env-changed=PHPRUST_NO_RELR");
    if std::env::var_os("FERRICPHP_NO_RELR").is_some()
        || std::env::var_os("PHPRUST_NO_RELR").is_some()
        || std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || std::env::var("TARGET").ok() != std::env::var("HOST").ok()
    {
        return;
    }
    let Some(out) = std::env::var_os("OUT_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    let src = out.join("relr_probe.c");
    let exe = out.join("relr_probe");
    if std::fs::write(&src, "int main(void) { return 0; }\n").is_err() {
        return;
    }
    let linked = std::process::Command::new("cc")
        .args(["-fPIE", "-pie", "-Wl,-z,pack-relative-relocs", "-o"])
        .arg(&exe)
        .arg(&src)
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if linked
        && std::process::Command::new(&exe)
            .status()
            .is_ok_and(|s| s.success())
    {
        println!("cargo:rustc-link-arg-bins=-Wl,-z,pack-relative-relocs");
    }
}
