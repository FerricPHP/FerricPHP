// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! CLI startup preloading, separate from request execution and auto-prepend.

use crate::config::Config;
use crate::startup::Reporter;
use php_vm::{PersistentDeclarations, Throw, Vm};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    static DECLARATIONS: RefCell<Option<Rc<PersistentDeclarations>>> = const { RefCell::new(None) };
    /// `EG(exit_status)` as the end of the preload script's request left it:
    /// that of a main script which ends without one of its own.
    static STATUS: Cell<i32> = const { Cell::new(0) };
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
    let mut startup_config = cfg.clone();
    startup_config
        .entries
        .push(("open_basedir".to_string(), String::new()));
    let run = |mut vm: Vm| -> Result<PersistentDeclarations, i32> {
        let source = read_source(path, cfg, &reporter)?;
        crate::request_startup(&mut vm);
        let path = php_runtime::ZStr::from(crate::real_path(path.as_bytes()));
        let result = vm.run_preload(&source, &path);
        // A preload script that fails, or exits, fails the module startup,
        // whatever its own status (`exit_status = 1`, sapi/cli/php_cli.c).
        let declarations = vm.finish_preload(result).map_err(|_| 1);
        STATUS.set(vm.exit_status);
        declarations
    };
    let preloaded = php_ext_opcache::preload::finish_startup(crate::new_vm(&startup_config), &run)?;
    DECLARATIONS.with(|d| *d.borrow_mut() = preloaded.map(Rc::new));
    Ok(())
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
        // (Once: a later request of the process begins without.)
        vm.exit_status = STATUS.take();
    }
    Ok(())
}
