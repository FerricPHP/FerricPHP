// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! ZTS build verification and multi-thread stress tests (Z1–Z7, Z9):
//! verifies `PHP_ZTS`, `ZEND_THREAD_SAFE`, `php -i` Thread Safety rows,
//! and runs concurrent PHP threads executing mixed scripts (`chdir`,
//! relative `file_get_contents`/`include`/`shell_exec`, timezones,
//! `Locale::setDefault`, `setlocale`/`localeconv`, `putenv`/`getenv`,
//! `umask`, per-thread `set_time_limit` timeouts, and shared opcache SHM).

use std::process::Command;

#[test]
fn cli_reports_thread_safety_matching_feature() {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args([
            "-n",
            "-r",
            "var_dump(PHP_ZTS, ZEND_THREAD_SAFE); phpinfo(INFO_GENERAL);",
        ])
        .output()
        .expect("spawn php");
    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).unwrap();
    if php_vm::ZTS {
        assert!(stdout.starts_with("bool(true)\nbool(true)\n"), "{stdout}");
        assert!(stdout.contains("Thread Safety => enabled\n"), "{stdout}");
        assert!(stdout.contains("Thread API => POSIX Threads\n"), "{stdout}");
        assert!(stdout.contains(",TS\n"), "{stdout}");
    } else {
        assert!(stdout.starts_with("bool(false)\nbool(false)\n"), "{stdout}");
        assert!(stdout.contains("Thread Safety => disabled\n"), "{stdout}");
        assert!(stdout.contains(",NTS\n"), "{stdout}");
    }
}

#[cfg(feature = "zts")]
mod zts_stress {
    use php_vm::ext::Extension;
    use php_vm::{Vm, VmOptions};
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier, Mutex};

    #[derive(Clone, Default)]
    struct SharedBuf(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedBuf {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn make_vm(extra_ini: &[(&str, &str)]) -> (Vm, SharedBuf) {
        let exts: [&dyn Extension; 9] = [
            &php_ext_stdstr::StdStr,
            &php_ext_streams::Streams,
            &php_ext_date::Date,
            &php_ext_stdarr::StdArray,
            &php_ext_stdmisc::StdMisc,
            &php_ext_intl::Intl,
            &php_ext_pcntl::PcntlExt,
            &php_ext_json::Json,
            &php_ext_opcache::Opcache,
        ];
        let mut opts = VmOptions::default();
        for (k, v) in extra_ini {
            opts.ini.push(((*k).to_owned(), (*v).to_owned()));
        }
        let buf = SharedBuf::default();
        let vm = Vm::with_extensions(&opts, Box::new(buf.clone()), &exts);
        (vm, buf)
    }

    fn run_php(vm: &mut Vm, buf: &SharedBuf, code: &str, path: &str) -> String {
        buf.0.lock().unwrap().clear();
        let _ = vm.run_script(code.as_bytes(), path);
        let bytes = std::mem::take(&mut *buf.0.lock().unwrap());
        String::from_utf8(bytes).unwrap()
    }

    /// Four threads run concurrently after a barrier: each changes to its own
    /// working directory, reads relative files, includes relative scripts
    /// through opcache, spawns a shell command (`pwd`), sets its own timezone
    /// and `Locale::setDefault`, and exercises `setlocale`/`localeconv`,
    /// `putenv`/`getenv`, and `umask` concurrently.
    #[test]
    fn four_threads_mixed_state_isolation_and_shared_opcache() {
        let base = std::env::temp_dir().join(format!("php-zts-stress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mut dirs: Vec<PathBuf> = Vec::new();
        for i in 0..4 {
            let d = base.join(format!("t{i}"));
            std::fs::create_dir_all(&d).unwrap();
            let d = std::fs::canonicalize(&d).unwrap();
            std::fs::write(d.join("id.txt"), format!("DATA_{i}")).unwrap();
            std::fs::write(d.join("inc.php"), format!("<?php return 'INC_{i}';")).unwrap();
            dirs.push(d);
        }

        let tzs = ["UTC", "America/New_York", "Asia/Tokyo", "Europe/London"];
        let locales = ["en_US", "fr_FR", "de_DE", "ja_JP"];

        // Initialize opcache SHM once before spawning threads (as MINIT does).
        {
            let (mut boot, buf) = make_vm(&[
                ("opcache.enable", "1"),
                ("opcache.enable_cli", "1"),
                ("opcache.file_update_protection", "0"),
            ]);
            let _ = run_php(&mut boot, &buf, "<?php", "/tmp/zts_boot.php");
        }

        let barrier = Arc::new(Barrier::new(4));
        let mut handles = Vec::new();
        for i in 0..4usize {
            let dir = dirs[i].clone();
            let tz = tzs[i];
            let loc = locales[i];
            let b = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                let (mut vm, buf) = make_vm(&[
                    ("opcache.enable", "1"),
                    ("opcache.enable_cli", "1"),
                    ("opcache.file_update_protection", "0"),
                ]);
                let script = format!(
                    r#"<?php
chdir({dir:?});
date_default_timezone_set({tz:?});
Locale::setDefault({loc:?});
putenv("ZTS_KEY_{i}=VAL_{i}");
setlocale(LC_ALL, "C");
$lc = localeconv();
$u = umask(0022);
umask($u);
for ($r = 0; $r < 5; $r++) {{
    $cwd = getcwd();
    $data = file_get_contents("id.txt");
    $inc = include "inc.php";
    $pwd = trim((string)shell_exec("pwd"));
    $cur_tz = date_default_timezone_get();
    $cur_loc = Locale::getDefault();
    if ($cwd !== {dir:?} || $data !== "DATA_{i}" || $inc !== "INC_{i}"
        || $pwd !== {dir:?} || $cur_tz !== {tz:?} || $cur_loc !== {loc:?}
        || $lc["decimal_point"] !== ".") {{
        echo "MISMATCH:$cwd|$data|$inc|$pwd|$cur_tz|$cur_loc";
        exit(1);
    }}
}}
echo "OK_{i}:", getenv("ZTS_KEY_{i}"), ":", PHP_ZTS ? "ZTS" : "NTS";
"#,
                    dir = dir.to_str().unwrap(),
                );
                b.wait();
                run_php(&mut vm, &buf, &script, &format!("/tmp/zts_worker_{i}.php"))
            }));
        }

        for (i, h) in handles.into_iter().enumerate() {
            let out = h.join().expect("thread panicked");
            assert_eq!(out, format!("OK_{i}:VAL_{i}:ZTS"), "thread {i}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// One thread hits `set_time_limit(1)` while two sibling threads run with
    /// `set_time_limit(30)` and finish without timing out.
    #[test]
    fn timeout_hits_only_the_expired_thread() {
        let barrier = Arc::new(Barrier::new(3));
        let b0 = Arc::clone(&barrier);
        let t_timeout = std::thread::spawn(move || {
            let (mut vm, buf) = make_vm(&[("display_errors", "1")]);
            b0.wait();
            run_php(
                &mut vm,
                &buf,
                "<?php set_time_limit(1); $x = 0; while (true) { $x++; }",
                "/tmp/zts_timeout.php",
            )
        });
        let mut sibling_handles = Vec::new();
        for i in 1..=2 {
            let b = Arc::clone(&barrier);
            sibling_handles.push(std::thread::spawn(move || {
                let (mut vm, buf) = make_vm(&[("display_errors", "1")]);
                b.wait();
                run_php(
                    &mut vm,
                    &buf,
                    &format!("<?php set_time_limit(30); usleep(1400000); echo 'SIBLING_{i}_OK';"),
                    &format!("/tmp/zts_sibling_{i}.php"),
                )
            }));
        }

        let timed = t_timeout.join().unwrap();
        assert!(
            timed.contains("Maximum execution time of 1 second exceeded"),
            "expected timeout fatal, got: {timed}"
        );
        for (idx, h) in sibling_handles.into_iter().enumerate() {
            let out = h.join().unwrap();
            assert_eq!(out, format!("SIBLING_{}_OK", idx + 1));
        }
    }

    /// `set_time_limit` counts the request thread's own CPU time, as C's
    /// `ITIMER_PROF` counts the process's: a thread asleep under a 1 s limit
    /// is not charged for the CPU a sibling burns meanwhile.
    #[test]
    fn a_sleeping_thread_is_not_charged_for_a_busy_sibling() {
        let barrier = Arc::new(Barrier::new(2));
        let b = Arc::clone(&barrier);
        let sleeper = std::thread::spawn(move || {
            let (mut vm, buf) = make_vm(&[("display_errors", "1")]);
            b.wait();
            run_php(
                &mut vm,
                &buf,
                "<?php set_time_limit(1); usleep(1500000); echo 'SLEPT_OK';",
                "/tmp/zts_time_limit_sleeper.php",
            )
        });
        let (mut vm, buf) = make_vm(&[("display_errors", "1")]);
        barrier.wait();
        let busy = run_php(
            &mut vm,
            &buf,
            "<?php set_time_limit(30); $t = hrtime(true); \
             while (hrtime(true) - $t < 1500000000) {} echo 'BUSY_OK';",
            "/tmp/zts_time_limit_busy.php",
        );
        assert_eq!(busy, "BUSY_OK");
        assert_eq!(sleeper.join().expect("sleeper thread"), "SLEPT_OK");
    }
}
