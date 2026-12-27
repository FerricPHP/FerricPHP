// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Giving up root. Started as root (port 443, `sudo php-server --secure`),
//! the server binds its listeners and reads its TLS files, then becomes
//! another user before any PHP runs, as nginx's workers (`user`) and
//! php-fpm's pools (`user`, `group`) do.
//!
//! Whom it becomes: `--user USER[:GROUP]` (names or numbers; `--user=root:root`
//! or `--user=root` keeps running as root); else, under `sudo`, the user who
//! ran `sudo` (`SUDO_UID`, `SUDO_GID`); else, under plain root, `nobody` (with
//! a startup notice).

use std::ffi::{CStr, CString};

/// The user and group the PHP threads run as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunAs {
    /// The user id.
    pub uid: libc::uid_t,
    /// The primary group id.
    pub gid: libc::gid_t,
    /// The user's name, for its supplementary groups (`initgroups`); `None`
    /// for a uid without a passwd entry, which then gets no others.
    pub name: Option<CString>,
}

impl RunAs {
    /// How the banner names it: `name (uid N, gid M)`.
    pub fn describe(&self) -> String {
        let name = self
            .name
            .as_deref()
            .map_or_else(String::new, |n| format!("{} ", n.to_string_lossy()));
        format!("{name}(uid {}, gid {})", self.uid, self.gid)
    }
}

/// A passwd entry: name, uid, primary gid.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Account {
    name: CString,
    uid: libc::uid_t,
    gid: libc::gid_t,
}

/// The passwd entry of `name`, or of `uid` when `name` is `None`.
fn account(name: Option<&CStr>, uid: libc::uid_t) -> Option<Account> {
    let mut buf = vec![0u8; 1024];
    loop {
        // SAFETY: `passwd` is plain old data; the `_r` functions fill it in
        // with pointers into `buf`, which outlives every read of it below.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call, and `buf.len()` is
        // the size of `buf`.
        let rc = unsafe {
            match name {
                Some(n) => libc::getpwnam_r(
                    n.as_ptr(),
                    &raw mut pwd,
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    &raw mut found,
                ),
                None => libc::getpwuid_r(
                    uid,
                    &raw mut pwd,
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    &raw mut found,
                ),
            }
        };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 4, 0);
            continue;
        }
        if rc != 0 || found.is_null() || pwd.pw_name.is_null() {
            return None;
        }
        // SAFETY: on success `pw_name` points at a NUL-terminated string in
        // `buf`.
        let pw_name = unsafe { CStr::from_ptr(pwd.pw_name) }.to_owned();
        return Some(Account {
            name: pw_name,
            uid: pwd.pw_uid,
            gid: pwd.pw_gid,
        });
    }
}

/// The gid of group `name`.
fn group_id(name: &CStr) -> Option<libc::gid_t> {
    let mut buf = vec![0u8; 1024];
    loop {
        // SAFETY: as in `account`: `group` is plain old data filled in with
        // pointers into `buf`.
        let mut grp: libc::group = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::group = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call, and `buf.len()` is
        // the size of `buf`.
        let rc = unsafe {
            libc::getgrnam_r(
                name.as_ptr(),
                &raw mut grp,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &raw mut found,
            )
        };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 4, 0);
            continue;
        }
        return (rc == 0 && !found.is_null()).then_some(grp.gr_gid);
    }
}

/// A number, if `s` is all digits.
fn number(s: &str) -> Option<u32> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// Resolves `USER[:GROUP]`: names or numbers; without a group, the user's
/// primary group.
///
/// # Errors
/// An unknown user or group, or a numeric user with neither a passwd entry
/// nor a group.
pub fn resolve(spec: &str) -> Result<RunAs, String> {
    let (user, group) = match spec.split_once(':') {
        Some((u, g)) => (u, Some(g)),
        None => (spec, None),
    };
    if user.is_empty() || group.is_some_and(str::is_empty) {
        return Err(format!("--user {spec}: expected USER or USER:GROUP"));
    }
    let numeric = number(user);
    let found = if let Some(uid) = numeric {
        account(None, uid)
    } else {
        let c = CString::new(user).map_err(|_| format!("--user {spec}: invalid name"))?;
        Some(account(Some(&c), 0).ok_or_else(|| format!("--user: no such user: {user}"))?)
    };
    let uid = found.as_ref().map_or(numeric.unwrap_or(0), |a| a.uid);
    let gid = match group {
        Some(g) => number(g).map_or_else(
            || {
                let c = CString::new(g).map_err(|_| format!("--user {spec}: invalid group"))?;
                group_id(&c).ok_or_else(|| format!("--user: no such group: {g}"))
            },
            Ok,
        )?,
        None => found.as_ref().map(|a| a.gid).ok_or_else(|| {
            format!("--user {spec}: uid {user} has no passwd entry; give USER:GROUP")
        })?,
    };
    Ok(RunAs {
        uid,
        gid,
        name: found.map(|a| a.name),
    })
}

/// The privilege-drop plan for startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The user/group to switch to (`None` when not root or when `--user=root[:root]`).
    pub run_as: Option<RunAs>,
    /// True when started as plain root without `--user` or `SUDO_UID` and
    /// implicitly defaulted to `nobody`.
    pub defaulted_to_nobody: bool,
}

/// Resolves the implied `nobody` fallback account (`nobody:nobody`, then
/// `nobody` with its primary group such as `nogroup` on Debian/Ubuntu, else
/// `65534:65534`).
fn default_nobody() -> RunAs {
    resolve("nobody:nobody")
        .or_else(|_| resolve("nobody"))
        .unwrap_or(RunAs {
            uid: 65534,
            gid: 65534,
            name: None,
        })
}

/// Whom to become, for a process with effective uid `euid`: `run_as: None` to
/// stay as it is (not root, or root with `--user=root[:root]`).
///
/// # Errors
/// A `--user` that does not resolve.
pub fn plan(
    user: Option<&str>,
    euid: libc::uid_t,
    sudo: (Option<&str>, Option<&str>),
) -> Result<Plan, String> {
    if euid != 0 {
        return Ok(Plan {
            run_as: None,
            defaulted_to_nobody: false,
        });
    }
    if let Some(spec) = user {
        let run_as = resolve(spec)?;
        return Ok(Plan {
            run_as: (run_as.uid != 0).then_some(run_as),
            defaulted_to_nobody: false,
        });
    }
    // Under sudo: the user who ran it.
    if let Some(uid) = sudo.0.and_then(number).filter(|&u| u != 0) {
        let found = account(None, uid);
        let gid = sudo
            .1
            .and_then(number)
            .or_else(|| found.as_ref().map(|a| a.gid));
        if let Some(gid) = gid {
            return Ok(Plan {
                run_as: Some(RunAs {
                    uid,
                    gid,
                    name: found.map(|a| a.name),
                }),
                defaulted_to_nobody: false,
            });
        }
    }
    Ok(Plan {
        run_as: Some(default_nobody()),
        defaulted_to_nobody: true,
    })
}

/// Becomes `run_as`: supplementary groups, group, then user, and checks
/// that root cannot be had back.
///
/// # Errors
/// The call that failed, with its error.
pub fn switch(run_as: &RunAs) -> Result<(), String> {
    let fail = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
    // SAFETY: `initgroups` reads a NUL-terminated name we own; `setgroups`
    // reads one gid from a valid pointer.
    let groups = unsafe {
        match &run_as.name {
            Some(name) => libc::initgroups(name.as_ptr(), run_as.gid),
            None => libc::setgroups(1, &raw const run_as.gid),
        }
    };
    if groups != 0 {
        return Err(fail("initgroups"));
    }
    // SAFETY: plain system calls on integers. glibc applies them to every
    // thread of the process.
    if unsafe { libc::setgid(run_as.gid) } != 0 {
        return Err(fail("setgid"));
    }
    // SAFETY: as above.
    if unsafe { libc::setuid(run_as.uid) } != 0 {
        return Err(fail("setuid"));
    }
    // SAFETY: these only read the process's ids; `setuid(0)` must fail now.
    let held = unsafe {
        libc::getuid() != run_as.uid
            || libc::geteuid() != run_as.uid
            || libc::getgid() != run_as.gid
            || libc::getegid() != run_as.gid
            || libc::setuid(0) == 0
    };
    if held {
        return Err("root privileges are still held after setuid".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> (libc::uid_t, libc::gid_t) {
        // SAFETY: these only read the process's ids.
        unsafe { (libc::getuid(), libc::getgid()) }
    }

    #[test]
    fn users_resolve_by_name_and_number() {
        let root = resolve("root").unwrap();
        assert_eq!((root.uid, root.gid), (0, 0));
        assert_eq!(root.name.as_deref(), Some(c"root"));
        assert_eq!(resolve("0").unwrap(), root);
        assert_eq!(resolve("root:0").unwrap().gid, 0);
        let (uid, _) = me();
        let mine = resolve(&uid.to_string()).unwrap();
        assert_eq!(mine.uid, uid);
        assert_eq!(resolve(&format!("{uid}:12345")).unwrap().gid, 12345);
        assert!(resolve("no-such-user-php-server").is_err());
        assert!(resolve("root:no-such-group-php-server").is_err());
        assert!(resolve("").is_err() && resolve("root:").is_err() && resolve(":0").is_err());
        // A uid without an entry needs its group named.
        assert!(resolve("4000000000").is_err());
        assert_eq!(resolve("4000000000:7").unwrap().name, None);
    }

    #[test]
    fn root_defaults_to_nobody_and_permits_explicit_root() {
        // Not root: nothing to give up, whatever was asked.
        assert_eq!(
            plan(Some("root"), 1000, (None, None)),
            Ok(Plan {
                run_as: None,
                defaulted_to_nobody: false,
            })
        );
        // Plain root without a user or sudo: defaults to nobody.
        let plain = plan(None, 0, (None, None)).unwrap();
        assert!(plain.defaulted_to_nobody);
        assert_eq!(plain.run_as, Some(default_nobody()));
        assert_ne!(plain.run_as.as_ref().unwrap().uid, 0);
        // `--user=root` / `--user=root:root` stays root explicitly.
        assert_eq!(
            plan(Some("root"), 0, (None, None)),
            Ok(Plan {
                run_as: None,
                defaulted_to_nobody: false,
            })
        );
        assert_eq!(
            plan(Some("root:root"), 0, (None, None)),
            Ok(Plan {
                run_as: None,
                defaulted_to_nobody: false,
            })
        );
        // Under sudo: the user who ran it.
        let (uid, gid) = me();
        let (u, g) = (uid.to_string(), gid.to_string());
        if uid != 0 {
            let p = plan(None, 0, (Some(&u), Some(&g))).unwrap();
            assert!(!p.defaulted_to_nobody);
            let run_as = p.run_as.unwrap();
            assert_eq!((run_as.uid, run_as.gid), (uid, gid));
            // `--user` wins over sudo's.
            let explicit = plan(Some("4000000000:7"), 0, (Some(&u), Some(&g))).unwrap();
            assert!(!explicit.defaulted_to_nobody);
            assert_eq!(explicit.run_as.map(|r| r.uid), Some(4_000_000_000));
        }
        // SUDO_UID=0 is plain root -> defaults to nobody.
        let sudo_root = plan(None, 0, (Some("0"), Some("0"))).unwrap();
        assert!(sudo_root.defaulted_to_nobody);
        assert_eq!(sudo_root.run_as, Some(default_nobody()));
    }

    #[test]
    fn the_banner_names_the_user() {
        let r = RunAs {
            uid: 33,
            gid: 33,
            name: Some(c"www-data".to_owned()),
        };
        assert_eq!(r.describe(), "www-data (uid 33, gid 33)");
        assert_eq!(RunAs { name: None, ..r }.describe(), "(uid 33, gid 33)");
    }
}
