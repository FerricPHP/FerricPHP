// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! CLI startup preloading, separate from request execution and auto-prepend.

use crate::config::Config;
use crate::startup::Reporter;
use php_ext_opcache::AccelLog;
use php_vm::{PersistentDeclarations, Throw, Vm};
use std::cell::RefCell;
use std::ffi::CString;
use std::rc::Rc;

thread_local! {
    static DECLARATIONS: RefCell<Option<Rc<PersistentDeclarations>>> = const { RefCell::new(None) };
}

fn enabled(cfg: &Config) -> bool {
    let boolean = |name: &str, default: bool| {
        cfg.get(name)
            .map_or(default, |v| php_support::ini::parse_bool(v.as_bytes()))
    };
    boolean("opcache.enable", true) && boolean("opcache.enable_cli", false)
}

/// Run exactly once during CLI module startup, before selecting a request mode.
pub(crate) fn startup(cfg: &Config) -> Result<(), i32> {
    DECLARATIONS.with(|d| d.borrow_mut().take());
    let Some(path) = cfg.get("opcache.preload").filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    if !enabled(cfg) {
        return Ok(());
    }
    let reporter = Reporter::new(cfg);
    // `zend_accel_error()`: opcache's own log, not a PHP error.
    let verbosity = cfg
        .get("opcache.log_verbosity_level")
        .map_or(1, |v| php_support::ini::parse_quantity(v.as_bytes()).0);
    let error_log = cfg.get("opcache.error_log").unwrap_or_default().to_string();
    let accel_log = |kind, message: &str| {
        php_ext_opcache::accel_log(verbosity, &error_log, kind, message);
    };
    // `ACCEL_LOG_FATAL` exits with -2.
    let accel_fatal = |message: &str| {
        accel_log(AccelLog::Fatal, message);
        Err(254)
    };
    if cfg
        .get("opcache.file_cache_only")
        .is_some_and(|v| php_support::ini::parse_bool(v.as_bytes()))
    {
        accel_log(
            AccelLog::Warning,
            "Preloading doesn't work in \"file_cache_only\" mode",
        );
        return Ok(());
    }
    // SAFETY: geteuid has no pointer arguments or side effects.
    let uid = unsafe { libc::geteuid() };
    let mut run_as = None;
    if let Some(user) = cfg.get("opcache.preload_user").filter(|u| !u.is_empty()) {
        if uid != 0 {
            accel_log(
                AccelLog::Warning,
                "\"opcache.preload_user\" is ignored because the current user is not \"root\"",
            );
        } else {
            let Ok(name) = CString::new(user) else {
                return accel_fatal(&format!("Preloading failed to getpwnam(\"{user}\")"));
            };
            // SAFETY: name is NUL-terminated; copy the numeric ids before
            // another libc lookup can overwrite the static passwd entry.
            let target = unsafe {
                let entry = libc::getpwnam(name.as_ptr());
                (!entry.is_null()).then(|| ((*entry).pw_uid, (*entry).pw_gid))
            };
            let Some((target, gid)) = target else {
                return accel_fatal(&format!("Preloading failed to getpwnam(\"{user}\")"));
            };
            if target != uid {
                run_as = Some(User {
                    name,
                    uid: target,
                    gid,
                });
            }
        }
    }
    let mut startup_config = cfg.clone();
    startup_config
        .entries
        .push(("open_basedir".to_string(), String::new()));
    // The declarations, and whether they were stored in the shared segment.
    let preload = || -> Result<(PersistentDeclarations, bool), i32> {
        let source = read_source(path, cfg, &reporter)?;
        let mut vm = crate::new_vm(&startup_config);
        // Taken in the state a VM of this process starts in, which is also
        // the state of the VM that loads the image (the settings, not what
        // the script does).
        let fingerprint = vm.compile_fingerprint();
        crate::request_startup(&mut vm);
        let path = php_runtime::ZStr::from(crate::real_path(path.as_bytes()));
        let result = vm.run_preload(&source, &path);
        // A preload script that fails, or exits, fails the module startup,
        // whatever its own status (`exit_status = 1`, sapi/cli/php_cli.c).
        let persistent = vm.finish_preload(result).map_err(|_| 1)?;
        let stored = php_vm::publish_shared_preload(fingerprint, &persistent);
        Ok((persistent, stored))
    };
    let persistent = if let Some(user) = run_as {
        // `accel_finish_startup_preload_subprocess()`: the preload runs in a
        // child that dropped root, and stores what it preloaded in the
        // shared segment, which the parent then loads from.
        // Buffered output is flushed first so that the child does not write
        // it a second time.
        let _ = std::io::Write::flush(&mut std::io::stdout());
        let _ = std::io::Write::flush(&mut std::io::stderr());
        // SAFETY: the CLI is single-threaded at module startup, so the child
        // may keep running Rust code after the fork.
        let pid = unsafe { libc::fork() };
        if pid < 0 {
            return accel_fatal("Preloading failed to fork()");
        }
        if pid == 0 {
            let status = preload_in_child(&user, &accel_log, &preload);
            // `exit(ret == SUCCESS ? 0 : 1)` of the child's copy of the process.
            std::process::exit(status);
        }
        let mut status = 0;
        // SAFETY: pid is our child; status is a valid out pointer.
        if unsafe { libc::waitpid(pid, &raw mut status, 0) } < 0 {
            return accel_fatal(&format!("Preloading failed to waitpid({pid})"));
        }
        if !libc::WIFEXITED(status) || libc::WEXITSTATUS(status) != 0 {
            return Err(1);
        }
        let mut vm = crate::new_vm(&startup_config);
        let Some(loaded) = vm.load_shared_preload() else {
            return accel_fatal("Preloading failed to load the preloaded code from shared memory");
        };
        loaded
    } else {
        // Also stored for the processes forked later that look in the
        // segment (best effort: this process has the declarations either way).
        preload()?.0
    };
    DECLARATIONS.with(|d| *d.borrow_mut() = Some(Rc::new(persistent)));
    Ok(())
}

/// The account `opcache.preload_user` names.
struct User {
    name: CString,
    uid: libc::uid_t,
    gid: libc::gid_t,
}

/// The forked child: drops root (`setgid`, `initgroups`, `setuid`), runs the
/// preload and keeps its declarations in the shared segment. Its exit status.
fn preload_in_child(
    user: &User,
    accel_log: &dyn Fn(AccelLog, &str),
    preload: &dyn Fn() -> Result<(PersistentDeclarations, bool), i32>,
) -> i32 {
    // SAFETY: plain libc credential calls; the name is NUL-terminated.
    unsafe {
        if libc::setgid(user.gid) < 0 {
            accel_log(
                AccelLog::Warning,
                &format!("Preloading failed to setgid({})", user.gid),
            );
            return 1;
        }
        if libc::initgroups(user.name.as_ptr(), user.gid) < 0 {
            accel_log(
                AccelLog::Warning,
                &format!(
                    "Preloading failed to initgroups(\"{}\", {})",
                    user.name.to_string_lossy(),
                    user.uid
                ),
            );
            return 1;
        }
        if libc::setuid(user.uid) < 0 {
            accel_log(
                AccelLog::Warning,
                &format!("Preloading failed to setuid({})", user.uid),
            );
            return 1;
        }
    }
    let stored = match preload() {
        Ok((_, stored)) => stored,
        Err(status) => return status,
    };
    if !stored {
        accel_log(
            AccelLog::Fatal,
            "Preloading failed to store the preloaded code in shared memory",
        );
        return 254;
    }
    0
}

/// The preload script's source, or the failure startup reports for it.
fn read_source(path: &str, cfg: &Config, reporter: &Reporter) -> Result<Vec<u8>, i32> {
    match std::fs::read(path) {
        Ok(source) => Ok(source),
        Err(error) => {
            let reason = match error.kind() {
                std::io::ErrorKind::NotFound => "No such file or directory".to_string(),
                std::io::ErrorKind::PermissionDenied => "Permission denied".to_string(),
                _ => error.to_string(),
            };
            reporter.report(2, &format!("PHP Startup: Failed to open stream: {reason}"));
            reporter.report(
                1,
                &format!(
                    "Failed opening required '{path}' (include_path='{}')",
                    cfg.get("include_path").unwrap_or(".:/usr/share/php")
                ),
            );
            Err(1)
        }
    }
}

/// Install a fresh declaration graph in the request's otherwise fresh VM.
pub(crate) fn install(vm: &mut Vm) -> Result<(), Throw> {
    let persistent = DECLARATIONS.with(|d| d.borrow().clone());
    if let Some(persistent) = persistent {
        vm.install_persistent_declarations(&persistent)?;
    }
    Ok(())
}
