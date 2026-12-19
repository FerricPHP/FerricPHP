// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Locates the system ICU through pkg-config and tells the crate which
//! versioned symbol suffix (`_74` for ICU 74.x) the C API is exported under.
//!
//! libicuuc is linked normally (libxml2 needs it anyway). libicui18n is
//! bound lazily: `build/lazy_dl.rs` (shared from php-libxml) generates stubs
//! for its functions the crate declares, which `dlopen` it on first use, so
//! its ~700 relocations cost nothing at start-up. It falls back to an
//! ordinary link where the stubs are unsupported or `PHPRUST_EAGER_LINK` is
//! set.

#[path = "../php-libxml/build/lazy_dl.rs"]
mod lazy_dl;

use std::collections::{BTreeSet, HashSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn compile_cpp_helper(found: &[pkg_config::Library], out_dir: &Path) -> PathBuf {
    println!("cargo:rerun-if-changed=csrc/icu_cpp.cpp");
    let obj = out_dir.join("icu_cpp.o");
    let archive = out_dir.join("libphp_intl_cpp.a");
    let cxx = std::env::var("CXX").unwrap_or_else(|_| "c++".to_owned());
    let mut cmd = Command::new(&cxx);
    cmd.args([
        "-std=c++17",
        "-fno-exceptions",
        "-fno-rtti",
        "-fPIC",
        "-O2",
        "-c",
        "csrc/icu_cpp.cpp",
        "-o",
    ])
    .arg(&obj);
    let mut seen_inc = HashSet::new();
    for lib in found {
        for inc in &lib.include_paths {
            if seen_inc.insert(inc.clone()) {
                cmd.arg("-I").arg(inc);
            }
        }
    }
    let st = cmd
        .status()
        .unwrap_or_else(|e| panic!("failed to invoke C++ compiler {cxx:?}: {e}"));
    assert!(st.success(), "compiling csrc/icu_cpp.cpp failed");

    // `ar rcs` adds to an archive that already exists, and the output
    // directory outlives a build: start from none, so the archive holds
    // this build's object alone (a member an earlier version of this script
    // left there would define the same symbols a second time).
    let _ = fs::remove_file(&archive);
    let ar = std::env::var("AR").unwrap_or_else(|_| "ar".to_owned());
    let st = Command::new(&ar)
        .arg("rcs")
        .arg(&archive)
        .arg(&obj)
        .status()
        .unwrap_or_else(|e| panic!("failed to invoke {ar:?}: {e}"));
    assert!(st.success(), "archiving libphp_intl_cpp.a failed");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=php_intl_cpp");
    obj
}

fn find_icui18n_so(found: &[pkg_config::Library]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = found
        .iter()
        .flat_map(|l| l.link_paths.iter().cloned())
        .collect();
    if let Ok(out) = Command::new("pkg-config")
        .args(["--variable=libdir", "icu-i18n"])
        .output()
    {
        if out.status.success() {
            let d = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            if !d.is_empty() {
                dirs.insert(0, PathBuf::from(d));
            }
        }
    }
    dirs.extend(
        [
            "/usr/lib/x86_64-linux-gnu",
            "/lib/x86_64-linux-gnu",
            "/usr/lib64",
            "/usr/lib",
            "/usr/local/lib",
        ]
        .map(PathBuf::from),
    );
    dirs.into_iter()
        .map(|d| d.join("libicui18n.so"))
        .find(|p| p.is_file())
}

fn generate_cpp_lazy_stubs(obj: &Path, found: &[pkg_config::Library], out_dir: &Path, lazy: bool) {
    let out_file = out_dir.join("lazy_icui18n_cpp.rs");
    if !lazy {
        fs::write(&out_file, "// eager: libicui18n is linked directly\n")
            .expect("cannot write lazy_icui18n_cpp.rs");
        return;
    }
    let nm = std::env::var("NM").unwrap_or_else(|_| "nm".to_owned());
    let undef_out = Command::new(&nm)
        .args(["-u", "-P"])
        .arg(obj)
        .output()
        .expect("failed to run nm on icu_cpp.o");
    assert!(undef_out.status.success(), "nm -u failed on icu_cpp.o");
    let undef: BTreeSet<String> = String::from_utf8_lossy(&undef_out.stdout)
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|s| s.starts_with("_Z"))
        .map(str::to_owned)
        .collect();

    let so = find_icui18n_so(found).expect("cannot locate libicui18n.so for C++ lazy stubs");
    let def_out = Command::new(&nm)
        .args(["-D", "--defined-only", "-P"])
        .arg(&so)
        .output()
        .expect("failed to run nm -D on libicui18n.so");
    assert!(def_out.status.success(), "nm -D failed on libicui18n.so");
    let i18n_defs: HashSet<String> = String::from_utf8_lossy(&def_out.stdout)
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_owned)
        .collect();

    let names: Vec<String> = undef
        .into_iter()
        .filter(|s| i18n_defs.contains(s))
        .collect();
    if names.is_empty() {
        fs::write(&out_file, "// no libicui18n C++ symbols needed\n")
            .expect("cannot write lazy_icui18n_cpp.rs");
        return;
    }

    let mut asm = String::new();
    let slots = ".Lphprs_lazy_icui18n_cpp_slots";
    let tramp = ".Lphprs_lazy_icui18n_cpp_tramp";
    asm.push_str(".pushsection .text.phprs_lazy_icui18n_cpp,\"ax\",@progbits\n");
    for (i, name) in names.iter().enumerate() {
        let _ = write!(
            asm,
            ".p2align 4\n.globl {name}\n.hidden {name}\n.type {name},@function\n{name}:\n\
             \tmovq {slots}+{off}(%rip), %r11\n\ttestq %r11, %r11\n\tjz .Lphprs_lazy_icui18n_cpp_s{i}\n\
             \tjmpq *%r11\n.Lphprs_lazy_icui18n_cpp_s{i}:\n\tmovl ${i}, %r11d\n\tjmp {tramp}\n\
             .size {name}, .-{name}\n",
            off = i * 8
        );
    }
    let _ = write!(
        asm,
        ".p2align 4\n{tramp}:\n\tsubq $200, %rsp\n\
         \tmovq %rdi, 0(%rsp)\n\tmovq %rsi, 8(%rsp)\n\tmovq %rdx, 16(%rsp)\n\tmovq %rcx, 24(%rsp)\n\
         \tmovq %r8, 32(%rsp)\n\tmovq %r9, 40(%rsp)\n\tmovq %rax, 48(%rsp)\n\tmovq %r11, 56(%rsp)\n\
         \tmovdqu %xmm0, 64(%rsp)\n\tmovdqu %xmm1, 80(%rsp)\n\tmovdqu %xmm2, 96(%rsp)\n\tmovdqu %xmm3, 112(%rsp)\n\
         \tmovdqu %xmm4, 128(%rsp)\n\tmovdqu %xmm5, 144(%rsp)\n\tmovdqu %xmm6, 160(%rsp)\n\tmovdqu %xmm7, 176(%rsp)\n\
         \tmovl %r11d, %edi\n\tcall {{resolve}}\n\
         \tmovq 56(%rsp), %r11\n\tleaq {slots}(%rip), %rcx\n\tmovq %rax, (%rcx,%r11,8)\n\tmovq %rax, %r11\n\
         \tmovq 0(%rsp), %rdi\n\tmovq 8(%rsp), %rsi\n\tmovq 16(%rsp), %rdx\n\tmovq 24(%rsp), %rcx\n\
         \tmovq 32(%rsp), %r8\n\tmovq 40(%rsp), %r9\n\tmovq 48(%rsp), %rax\n\
         \tmovdqu 64(%rsp), %xmm0\n\tmovdqu 80(%rsp), %xmm1\n\tmovdqu 96(%rsp), %xmm2\n\tmovdqu 112(%rsp), %xmm3\n\
         \tmovdqu 128(%rsp), %xmm4\n\tmovdqu 144(%rsp), %xmm5\n\tmovdqu 160(%rsp), %xmm6\n\tmovdqu 176(%rsp), %xmm7\n\
         \taddq $200, %rsp\n\tjmpq *%r11\n.popsection\n\
         .pushsection .bss.phprs_lazy_icui18n_cpp,\"aw\",@nobits\n.p2align 3\n{slots}:\n\t.zero {size}\n.popsection\n",
        size = names.len() * 8
    );

    let mut list = String::new();
    for name in &names {
        let _ = writeln!(list, "    c\"{name}\",");
    }
    let code = format!(
        r######"// lazy C++ stubs for icu_cpp.cpp symbols in libicui18n
static LAZY_ICUI18N_CPP_NAMES: [&::core::ffi::CStr; {n}] = [
{list}];

extern "C" fn lazy_icui18n_cpp_resolve(idx: u32) -> usize {{
    let name = LAZY_ICUI18N_CPP_NAMES[idx as usize];
    let p = lazy_icui18n_sym(name);
    if p.is_null() {{
        lazy_icui18n_fatal("undefined C++ symbol in libicui18n:", name);
    }}
    p as usize
}}

::core::arch::global_asm!(
    r#####"{asm}"#####,
    resolve = sym lazy_icui18n_cpp_resolve,
    options(att_syntax)
);
"######,
        n = names.len()
    );
    fs::write(&out_file, code).expect("cannot write lazy_icui18n_cpp.rs");
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../php-libxml/build/lazy_dl.rs");
    println!("cargo:rerun-if-env-changed=PHP_INTL_ICU_SUFFIX");
    println!("cargo:rerun-if-env-changed=CXX");

    let mut version = String::new();
    let mut found = Vec::new();
    for lib in ["icu-uc", "icu-i18n", "icu-io"] {
        match pkg_config::Config::new().cargo_metadata(false).probe(lib) {
            Ok(probe) => {
                if version.is_empty() {
                    version.clone_from(&probe.version);
                }
                found.push(probe);
            }
            Err(e) => assert!(
                lib == "icu-io",
                "php-intl needs the system ICU ({lib}): {e}"
            ),
        }
    }
    let major = version.split('.').next().unwrap_or_default().to_owned();
    assert!(
        !major.is_empty() && major.bytes().all(|b| b.is_ascii_digit()),
        "cannot determine the ICU major version from pkg-config version {version:?}"
    );
    let suffix = std::env::var("PHP_INTL_ICU_SUFFIX").unwrap_or_else(|_| format!("_{major}"));
    println!("cargo:rustc-env=PHP_INTL_ICU_SUFFIX={suffix}");
    println!("cargo:rustc-env=PHP_INTL_ICU_VERSION={version}");
    println!("cargo:rustc-env=PHP_INTL_ICU_MAJOR={major}");

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    let obj = compile_cpp_helper(&found, &out_dir);

    let lazy = lazy_dl::generate(&lazy_dl::LazyLib {
        tag: "icui18n",
        name: "icui18n",
        pkg: Some("icu-i18n"),
        suffix: Some(&suffix),
    });
    generate_cpp_lazy_stubs(&obj, &found, &out_dir, lazy);

    let mut dirs = HashSet::new();
    let mut seen = HashSet::new();
    for lib in &found {
        for dir in &lib.link_paths {
            if dirs.insert(dir) {
                println!("cargo:rustc-link-search=native={}", dir.display());
            }
        }
        for name in &lib.libs {
            if !(lazy && name == "icui18n") && seen.insert(name) {
                println!("cargo:rustc-link-lib={name}");
            }
        }
    }
}
