// Derived from OpenSSL 3.0.13 crypto/conf/conf_mod.c, crypto/conf/conf_sap.c,
// crypto/provider_conf.c and crypto/conf/conf_ssl.c.
//   Copyright 2002-2023 The OpenSSL Project Authors. All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: Apache-2.0
//! Whether libcrypto's start-up configuration leaves anything a program
//! can see. PHP's MINIT loads it (`OPENSSL_init_ssl(OPENSSL_INIT_LOAD_CONFIG,
//! NULL)`: `ossl_config_int`, then `CONF_modules_load_file_ex(NULL, NULL,
//! DEFAULT_CONF_MFLAGS)`). This crate loads libcrypto only for the
//! functions still on it, and starts it then (`ffi::init`); until then the
//! Rust object table and error queue stand in for libcrypto's. That is
//! exact only when the configuration would add no object, queue no error
//! and set up no provider but the built-in default one, which serves what
//! the Rust code serves: what [`config_is_inert`] works out from the same
//! file, read with [`Conf::load`], without loading libcrypto. When it
//! cannot tell, the answer is no, and the callers load libcrypto and start
//! it, as PHP's MINIT does.

use super::Conf;
use crate::pk::err;
use std::sync::atomic::{AtomicU8, Ordering};

const UNKNOWN: u8 = 0;
const WORKING: u8 = 1;
const INERT: u8 = 2;
const ACTIVE: u8 = 3;

static STATE: AtomicU8 = AtomicU8::new(UNKNOWN);

/// Whether libcrypto's start-up configuration is inert (see the module
/// documentation), worked out on the first call. While that is under way
/// (the reading raises errors of its own, which ask this through the error
/// queue), and on other threads meanwhile, the answer is yes.
pub fn config_is_inert() -> bool {
    match STATE.compare_exchange(UNKNOWN, WORKING, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => {
            let inert = work_out();
            STATE.store(if inert { INERT } else { ACTIVE }, Ordering::Release);
            inert
        }
        Err(state) => state != ACTIVE,
    }
}

/// `OPENSSLDIR`, the directory of the default configuration file
/// (`X509_get_default_cert_area`): as the libcrypto the stubs load was
/// built with (`build.rs` reads it from the library), so as not to load
/// it here.
#[cfg(lazy_crypto)]
fn openssl_dir() -> Option<Vec<u8>> {
    option_env!("PHPRS_OPENSSLDIR").map(|d| d.as_bytes().to_vec())
}

#[cfg(not(lazy_crypto))]
#[allow(clippy::unnecessary_wraps)] // The lazy build's may not know it.
fn openssl_dir() -> Option<Vec<u8>> {
    Some(
        crate::ffi::default_cert_locations()[5]
            .1
            .clone()
            .into_bytes(),
    )
}

/// `CONF_get1_default_config_file`: `$OPENSSL_CONF`, else
/// `OPENSSLDIR/openssl.cnf`; `None` when the directory is not known.
fn config_file() -> Option<Vec<u8>> {
    if let Some(f) = crate::ffi::safe_getenv(b"OPENSSL_CONF") {
        return Some(f);
    }
    let mut f = openssl_dir()?;
    f.extend_from_slice(b"/openssl.cnf");
    Some(f)
}

fn work_out() -> bool {
    config_file().is_some_and(|f| file_is_inert(&f))
}

/// `CONF_modules_load_file_ex(libctx, NULL, NULL, DEFAULT_CONF_MFLAGS)`
/// of `file`, judged.
fn file_is_inert(file: &[u8]) -> bool {
    // "Do not try to load an empty file name but do not error out".
    if file.is_empty() {
        return true;
    }
    let mark = err::set_mark();
    let conf = Conf::load(file);
    err::pop_to_mark(mark);
    // A file that is missing or does not parse loads nothing, and with no
    // configuration there is no `config_diagnostics`: the flags'
    // CONF_MFLAGS_IGNORE_RETURN_CODES makes it a success, and the errors
    // are popped.
    conf.is_none_or(|c| modules_are_inert(&c))
}

/// `CONF_modules_load(cnf, NULL, DEFAULT_CONF_MFLAGS)`, judged: the
/// modules of the `openssl_conf` section. A module that fails stops the
/// rest; they are judged all the same, which can only answer no where
/// yes was right.
fn modules_are_inert(conf: &Conf) -> bool {
    // conf_diagnostics: with it on, the errors of what fails are kept.
    let diagnostics = conf.get_number_quiet(None, b"config_diagnostics") != 0;
    let Some(section) = conf.get_string_quiet(None, b"openssl_conf") else {
        return true;
    };
    // CONF_R_OPENSSL_CONF_REFERENCES_MISSING_SECTION.
    let Some(modules) = conf.section(&section) else {
        return !diagnostics;
    };
    modules.iter().all(|m| {
        // module_find: the name up to its last '.'.
        let name = m
            .name
            .iter()
            .rposition(|&b| b == b'.')
            .map_or(&m.name[..], |i| &m.name[..i]);
        match name {
            b"providers" => providers_are_inert(conf, &m.value, diagnostics),
            b"ssl_conf" => ssl_conf_is_inert(conf, &m.value, diagnostics),
            // oid_section, stbl_section, alg_section, engines, random, and
            // the modules loaded from a DSO.
            _ => false,
        }
    })
}

/// `skip_dot`: the name after its first '.'.
fn skip_dot(name: &[u8]) -> &[u8] {
    name.iter()
        .position(|&b| b == b'.')
        .map_or(name, |i| &name[i + 1..])
}

/// `provider_conf_init`: every provider of the section is the default one,
/// with no module path and no parameters. Activated or not, it serves
/// what the implicit default serves.
fn providers_are_inert(conf: &Conf, section: &[u8], diagnostics: bool) -> bool {
    // CRYPTO_R_PROVIDER_SECTION_ERROR.
    let Some(providers) = conf.section(section) else {
        return !diagnostics;
    };
    providers.iter().all(|p| {
        let Some(commands) = conf.section(&p.value) else {
            return !diagnostics;
        };
        let mut name = skip_dot(&p.name);
        for c in commands {
            match skip_dot(&c.name) {
                b"identity" => name = &c.value,
                b"activate" | b"soft_load" => {}
                // `module`, or a parameter of the provider.
                _ => return false,
            }
        }
        name == b"default"
    })
}

/// `ssl_module_init`: libssl's settings, which only libssl reads. With
/// `config_diagnostics` on, a missing or empty section is an error.
fn ssl_conf_is_inert(conf: &Conf, section: &[u8], diagnostics: bool) -> bool {
    !diagnostics
        || conf.section(section).is_some_and(|names| {
            !names.is_empty()
                && names
                    .iter()
                    .all(|n| conf.section(&n.value).is_some_and(|c| !c.is_empty()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conf(text: &str) -> Conf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let f = std::env::temp_dir().join(format!("phprs-startup-{}-{n}.cnf", std::process::id()));
        std::fs::write(&f, text).unwrap();
        let c = Conf::load(f.to_str().unwrap().as_bytes()).unwrap();
        std::fs::remove_file(&f).unwrap();
        c
    }

    /// What libcrypto 3.0.13 does with each configuration, loaded from
    /// `$OPENSSL_CONF` by `OPENSSL_init_crypto(OPENSSL_INIT_LOAD_CONFIG |
    /// OPENSSL_INIT_ADD_ALL_CIPHERS | OPENSSL_INIT_ADD_ALL_DIGESTS, NULL)`:
    /// the inert ones add no object and queue no error; `oid_section` adds
    /// one, and with `config_diagnostics` on a missing section queues
    /// "openssl conf references missing section", "provider section error"
    /// or "ssl section not found" (each then with "module initialization
    /// error").
    #[test]
    fn startup_configurations_are_judged_as_libcrypto_loads_them() {
        // Ubuntu 24.04's openssl.cnf, cut down: the default provider,
        // not activated; its oid_section is the `openssl req` one.
        let ubuntu = "openssl_conf = openssl_init\nconfig_diagnostics = 1\n\
            oid_section = new_oids\n[ new_oids ]\ntsa_policy1 = 1.2.3.4.1\n\
            [openssl_init]\nproviders = provider_sect\n\
            [provider_sect]\ndefault = default_sect\n[default_sect]\n";
        assert!(modules_are_inert(&conf(ubuntu)));
        // No openssl_conf: nothing is loaded.
        assert!(modules_are_inert(&conf("[ x ]\na = b\n")));
        // The default provider activated, renamed with a dot, or named
        // through `identity`.
        assert!(modules_are_inert(&conf(
            "openssl_conf = i\n[i]\nproviders = p\n[p]\nx.default = d\n[d]\nactivate = 1\n"
        )));
        assert!(modules_are_inert(&conf(
            "openssl_conf = i\n[i]\nproviders = p\n[p]\nmine = d\n[d]\nidentity = default\n"
        )));
        // Another provider, a module path or a parameter.
        assert!(!modules_are_inert(&conf(
            "openssl_conf = i\n[i]\nproviders = p\n[p]\ndefault = d\nlegacy = l\n\
             [d]\nactivate = 1\n[l]\nactivate = 1\n"
        )));
        assert!(!modules_are_inert(&conf(
            "openssl_conf = i\n[i]\nproviders = p\n[p]\ndefault = d\n[d]\nmodule = /x.so\n"
        )));
        // Objects, string tables, default properties.
        for m in [
            "oid_section",
            "oid_section.2",
            "stbl_section",
            "alg_section",
            "engines",
        ] {
            let text = format!("openssl_conf = i\n[i]\n{m} = s\n[s]\nn = 1.2.3.4\n");
            assert!(!modules_are_inert(&conf(&text)), "{m}");
        }
        // A missing section is an error only with config_diagnostics on.
        assert!(modules_are_inert(&conf("openssl_conf = nowhere\n")));
        assert!(!modules_are_inert(&conf(
            "config_diagnostics = 1\nopenssl_conf = nowhere\n"
        )));
        assert!(modules_are_inert(&conf(
            "openssl_conf = i\n[i]\nproviders = p\n"
        )));
        assert!(!modules_are_inert(&conf(
            "config_diagnostics = 1\nopenssl_conf = i\n[i]\nproviders = p\n"
        )));
        // libssl's settings, well formed or (without diagnostics) not.
        let ssl = "openssl_conf = i\n[i]\nssl_conf = s\n[s]\nsystem_default = d\n\
            [d]\nMinProtocol = TLSv1.2\n";
        assert!(modules_are_inert(&conf(ssl)));
        assert!(modules_are_inert(&conf(&format!(
            "config_diagnostics = 1\n{ssl}"
        ))));
        assert!(modules_are_inert(&conf(
            "openssl_conf = i\n[i]\nssl_conf = s\n"
        )));
        assert!(!modules_are_inert(&conf(
            "config_diagnostics = 1\nopenssl_conf = i\n[i]\nssl_conf = s\n"
        )));
        // A file that is missing or does not parse loads nothing, even
        // with config_diagnostics on.
        assert!(file_is_inert(b"/nonexistent/openssl.cnf"));
        let f = std::env::temp_dir().join(format!("phprs-startup-{}-x.cnf", std::process::id()));
        std::fs::write(&f, "config_diagnostics = 1\nopenssl_conf = i\n[i\n").unwrap();
        assert!(file_is_inert(f.to_str().unwrap().as_bytes()));
        std::fs::write(
            &f,
            "openssl_conf = i\n[i]\noid_section = s\n[s]\nn = 1.2.3.4\n",
        )
        .unwrap();
        assert!(!file_is_inert(f.to_str().unwrap().as_bytes()));
        std::fs::remove_file(&f).unwrap();
        assert!(file_is_inert(b""));
    }
}
