// Derived from php-src ext/openssl/xp_ssl.c. Similarity metric to original: 9%
//   Copyright © The PHP Group and Contributors.
//   Authors: Wez Furlong <wez@thebrainroom.com>
//            Daniel Lowrey <rdlowrey@php.net>
//            Chris Wright <daverandom@php.net>
//            Jakub Zelenka <bukka@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause
//! The libssl half of [`super`] (the `libssl-tls` feature): `SSL_CTX`
//! construction from the `ssl` context options
//! (`php_openssl_create_server_ctx` and friends).

use openssl::dh::Dh;
use openssl::pkey::PKey;
use openssl::ssl::{
    AlpnError, NameType, SniError, SslContext, SslContextBuilder, SslFiletype, SslMethod,
    SslOptions, SslRef, SslVerifyMode, SslVersion,
};
use openssl::x509::X509Name;
use php_openssl::tls::matches_wildcard_name;
use php_runtime::{KeyRef, Owned, Value};
use php_streams::diag::StreamErrorCode as Code;
use php_vm::ext::VmResult;
use php_vm::Vm;

use super::{
    alpn_entries, alpn_parse, c_str, max_proto_flag, min_proto_flag, proto_version_flags,
    read_stream_cafile, resolve_path, warn_no_cafile_certs, DEFAULT_VERIFY_DEPTH,
    DEPTH_ZERO_SELF_SIGNED, TLS1_0, TLS1_3,
};
use crate::xp::opts::SslOpts;
use crate::xp::sock::warn;

fn map_proto(flag: i64) -> SslVersion {
    match flag {
        f if f == TLS1_3 => SslVersion::TLS1_3,
        f if f == TLS1_0 << 1 => SslVersion::TLS1_1,
        f if f == TLS1_0 => SslVersion::TLS1,
        _ => SslVersion::TLS1_2,
    }
}

/// `SSL_select_next_proto` succeeding with `OPENSSL_NPN_NEGOTIATED`: the
/// first server protocol the client also offers (as a client slice).
fn select_alpn<'c>(server: &[u8], client: &'c [u8]) -> Option<&'c [u8]> {
    let offered = alpn_entries(client);
    alpn_entries(server)
        .into_iter()
        .find_map(|s| offered.iter().copied().find(|c| *c == s))
}

/// `php_openssl_load_stream_cafile`: [`read_stream_cafile`], then its
/// PEM certificates added to the context's store.
fn load_stream_cafile(vm: &mut Vm, b: &mut SslContextBuilder, cafile: &str) -> VmResult<bool> {
    let Some(data) = read_stream_cafile(vm, cafile)? else {
        return Ok(false);
    };
    let added = php_openssl::tls::add_cafile_certs(b.cert_store_mut(), &data);
    if added == 0 {
        warn_no_cafile_certs(cafile);
    }
    Ok(added > 0)
}

/// `php_openssl_enable_peer_verification`.
fn enable_peer_verification(
    vm: &mut Vm,
    b: &mut SslContextBuilder,
    opts: &SslOpts,
    is_client: bool,
) -> VmResult<bool> {
    let mut cafile = opts.string(vm, "cafile")?;
    let mut capath = opts.string(vm, "capath")?;
    if cafile.is_none() {
        cafile = vm
            .ini_string("openssl.cafile")
            .filter(|v| !v.is_empty())
            .map(|v| php_runtime::message::text(&v).into_owned());
    } else if !is_client {
        let path = cafile.clone().unwrap_or_default();
        if let Ok(names) = X509Name::load_client_ca_file(&path) {
            b.set_client_ca_list(names);
        } else {
            warn(
                Code::InvalidFormat,
                "SSL: failed loading CA names from cafile",
            );
            return Ok(false);
        }
    }
    if capath.is_none() {
        capath = vm
            .ini_string("openssl.capath")
            .filter(|v| !v.is_empty())
            .map(|v| php_runtime::message::text(&v).into_owned());
    }
    if cafile.is_some() || capath.is_some() {
        let ok = b
            .load_verify_locations(
                cafile.as_deref().map(std::path::Path::new),
                capath.as_deref().map(std::path::Path::new),
            )
            .is_ok();
        if !ok {
            if let Some(f) = &cafile {
                if !load_stream_cafile(vm, b, f)? {
                    return Ok(false);
                }
            }
        }
    } else if is_client && b.set_default_verify_paths().is_err() {
        warn(
            Code::ProtocolError,
            "Unable to set default verify locations and no CA settings specified",
        );
        return Ok(false);
    }
    let allow_self = opts.bool(vm, "allow_self_signed")?.unwrap_or(false);
    let depth = opts
        .long(vm, "verify_depth")?
        .unwrap_or(DEFAULT_VERIFY_DEPTH);
    b.set_verify_callback(SslVerifyMode::PEER, move |preverify_ok, ctx| {
        let mut ret = preverify_ok;
        if ctx.error().as_raw() == DEPTH_ZERO_SELF_SIGNED && allow_self {
            ret = true;
        }
        let d = i64::from(ctx.error_depth());
        // C compares as unsigned: a negative allowed depth is huge.
        if depth >= 0 && d > depth {
            ret = false;
            ctx.set_error(php_openssl::ffi::verify_result_chain_too_long());
        }
        ret
    });
    Ok(true)
}

/// Loads a private key file, decrypting it with the `passphrase` option.
fn use_private_key(b: &mut SslContextBuilder, path: &str, passphrase: Option<&str>) -> bool {
    match passphrase {
        Some(p) => {
            let Ok(pem) = std::fs::read(path) else {
                return false;
            };
            PKey::private_key_from_pem_passphrase(&pem, p.as_bytes())
                .is_ok_and(|k| b.set_private_key(&k).is_ok())
        }
        None => b.set_private_key_file(path, SslFiletype::PEM).is_ok(),
    }
}

/// `php_openssl_set_local_cert`.
fn set_local_cert(vm: &mut Vm, b: &mut SslContextBuilder, opts: &SslOpts) -> VmResult<bool> {
    let Some(certfile) = opts.string_raw(vm, "local_cert")? else {
        return Ok(true);
    };
    let shown = c_str(&certfile);
    let Some(mut resolved) = resolve_path(vm, &certfile, "local_cert in ssl stream context") else {
        warn(
            Code::NotFound,
            format!("Unable to get real path of certificate file `{shown}'"),
        );
        return Ok(false);
    };
    if b.set_certificate_chain_file(&resolved).is_err() {
        warn(
            Code::WriteFailed,
            format!(
                "Unable to set local cert chain file `{shown}'; Check that your cafile/capath settings include details of your certificate and its issuer"
            ),
        );
        return Ok(false);
    }
    if let Some(pk) = opts.string_raw(vm, "local_pk")? {
        let Some(r) = resolve_path(vm, &pk, "local_pk in ssl stream context") else {
            warn(
                Code::NotFound,
                format!(
                    "Unable to get real path of private key file `{}'",
                    c_str(&pk)
                ),
            );
            return Ok(false);
        };
        resolved = r;
    }
    let passphrase = opts.string(vm, "passphrase")?;
    if !use_private_key(b, &resolved, passphrase.as_deref()) {
        warn(
            Code::WriteFailed,
            format!("Unable to set private key file `{resolved}'"),
        );
        return Ok(false);
    }
    if b.check_private_key().is_err() {
        warn(
            Code::PermissionDenied,
            "Private key does not match certificate!",
        );
    }
    Ok(true)
}

/// `php_openssl_set_server_dh_param`.
fn set_server_dh_param(vm: &mut Vm, b: &mut SslContextBuilder, opts: &SslOpts) -> VmResult<bool> {
    let Some(path) = opts.string(vm, "dh_param")? else {
        return Ok(true);
    };
    let Ok(pem) = std::fs::read(&path) else {
        warn(Code::NotFound, "Invalid dh_param");
        return Ok(false);
    };
    let Ok(dh) = Dh::params_from_pem(&pem) else {
        warn(Code::ReadFailed, "Failed reading DH params");
        return Ok(false);
    };
    if b.set_tmp_dh(&dh).is_err() {
        warn(Code::WriteFailed, "Failed assigning DH params");
        return Ok(false);
    }
    Ok(true)
}

/// `php_openssl_set_server_specific_opts`.
fn set_server_specific_opts(
    vm: &mut Vm,
    b: &mut SslContextBuilder,
    opts: &SslOpts,
) -> VmResult<bool> {
    if opts.get("rsa_key_size").is_some() {
        warn(
            Code::Generic,
            "rsa_key_size context option has been removed",
        );
    }
    if !set_server_dh_param(vm, b, opts)? {
        return Ok(false);
    }
    let mut o = SslOptions::empty();
    if opts.bool(vm, "single_dh_use")?.unwrap_or(true) {
        o |= SslOptions::SINGLE_DH_USE;
    }
    if opts.bool(vm, "honor_cipher_order")?.unwrap_or(true) {
        o |= SslOptions::CIPHER_SERVER_PREFERENCE;
    }
    b.set_options(o);
    Ok(true)
}

/// `php_openssl_create_sni_server_ctx`.
fn sni_ctx(cert: &str, key: &str) -> Option<SslContextBuilder> {
    let Ok(mut b) = SslContextBuilder::new(SslMethod::tls_server()) else {
        warn(Code::CreateFailed, "Failed to create the SSL context");
        return None;
    };
    if b.set_certificate_chain_file(cert).is_err() {
        warn(
            Code::ReadFailed,
            format!(
                "Failed setting local cert chain file `{cert}'; check that your cafile/capath settings include details of your certificate and its issuer"
            ),
        );
        return None;
    }
    if b.set_private_key_file(key, SslFiletype::PEM).is_err() {
        warn(
            Code::ReadFailed,
            format!("Failed setting private key from file `{key}'"),
        );
        return None;
    }
    Some(b)
}

/// `php_openssl_enable_server_sni`.
#[allow(clippy::too_many_lines)]
fn enable_server_sni(
    vm: &mut Vm,
    b: &mut SslContextBuilder,
    opts: &SslOpts,
    verify_peer: bool,
) -> VmResult<bool> {
    if opts.bool(vm, "SNI_enabled")? == Some(false) {
        return Ok(true);
    }
    let Some(val) = opts.get("SNI_server_certs") else {
        return Ok(true);
    };
    let Owned::Array(certs) = val.into_owned() else {
        warn(
            Code::Generic,
            "SNI_server_certs requires an array mapping host names to cert paths",
        );
        return Ok(false);
    };
    if certs.is_empty() {
        warn(
            Code::Generic,
            "SNI_server_certs host cert array must not be empty",
        );
        return Ok(false);
    }
    let mut list: Vec<(String, SslContext)> = Vec::new();
    for (k, v) in &certs {
        let KeyRef::Str(key) = k.kind() else {
            warn(
                Code::Generic,
                "SNI_server_certs array requires string host name keys",
            );
            return Ok(false);
        };
        let ctx = match v.deref().into_owned() {
            Owned::Array(entry) => {
                let Some(local_cert) = entry.get_str(b"local_cert").map(Value::deref) else {
                    warn(Code::Generic, "local_cert not present in the array");
                    return Ok(false);
                };
                let cert = vm.value_to_string(&local_cert)?.to_string_lossy();
                let Some(cert_path) = resolve_path(
                    vm,
                    &cert,
                    "SNI_server_certs local_cert in ssl stream context",
                ) else {
                    warn(
                        Code::OpenFailed,
                        format!(
                            "Failed setting local cert chain file `{}'; could not open file",
                            c_str(&cert)
                        ),
                    );
                    return Ok(false);
                };
                let Some(local_pk) = entry.get_str(b"local_pk").map(Value::deref) else {
                    warn(Code::Generic, "local_pk not present in the array");
                    return Ok(false);
                };
                let pk = vm.value_to_string(&local_pk)?.to_string_lossy();
                let Some(pk_path) =
                    resolve_path(vm, &pk, "SNI_server_certs local_pk in ssl stream context")
                else {
                    warn(
                        Code::OpenFailed,
                        format!(
                            "Failed setting local private key file `{}';  could not open file",
                            c_str(&pk)
                        ),
                    );
                    return Ok(false);
                };
                sni_ctx(&cert_path, &pk_path)
            }
            Owned::Str(s) => {
                let p = s.to_string_lossy();
                if let Some(r) = resolve_path(vm, &p, "SNI_server_certs in ssl stream context") {
                    sni_ctx(&r, &r)
                } else {
                    warn(
                        Code::NotFound,
                        format!("Failed setting local cert chain file `{p}'; file not found"),
                    );
                    None
                }
            }
            _ => {
                warn(
                    Code::Generic,
                    "SNI_server_certs options values must be of type array|string",
                );
                None
            }
        };
        let Some(mut ctx) = ctx else {
            return Ok(false);
        };
        if !verify_peer {
            ctx.set_verify(SslVerifyMode::NONE);
        } else if !enable_peer_verification(vm, &mut ctx, opts, false)? {
            return Ok(false);
        }
        list.push((key.to_string_lossy(), ctx.build()));
    }
    b.set_servername_callback(move |ssl, _alert| {
        let Some(name) = ssl.servername(NameType::HOST_NAME).map(str::to_string) else {
            return Err(SniError::NOACK);
        };
        for (n, ctx) in &list {
            if matches_wildcard_name(&name, n) {
                return ssl.set_ssl_context(ctx).map_err(|_| SniError::NOACK);
            }
        }
        Err(SniError::NOACK)
    });
    Ok(true)
}

/// `php_openssl_create_server_ctx` (used for clients too).
#[allow(clippy::too_many_lines)]
pub(crate) fn create_ctx(
    vm: &mut Vm,
    opts: &SslOpts,
    is_client: bool,
    method_flags: i64,
    persistent: bool,
) -> VmResult<Option<SslContext>> {
    let method = if is_client {
        SslMethod::tls_client()
    } else {
        SslMethod::tls_server()
    };
    let Ok(mut b) = SslContextBuilder::new(method) else {
        warn(Code::CreateFailed, "SSL context creation failure");
        return Ok(None);
    };
    let min = opts.long(vm, "min_proto_version")?.unwrap_or(0);
    let max = opts.long(vm, "max_proto_version")?.unwrap_or(0);
    let flags = proto_version_flags(method_flags, min, max);
    let mut o = SslOptions::ALL;
    if opts.bool(vm, "no_ticket")? == Some(true) {
        o |= SslOptions::NO_TICKET;
    }
    if let Some(n) = opts.long(vm, "num_tickets")? {
        if let Ok(n) = usize::try_from(n) {
            let _ = b.set_num_tickets(n);
        }
    }
    o &= !SslOptions::DONT_INSERT_EMPTY_FRAGMENTS;
    o |= SslOptions::IGNORE_UNEXPECTED_EOF;
    if opts.bool(vm, "disable_compression")?.unwrap_or(true) {
        o |= SslOptions::NO_COMPRESSION;
    }
    let verify_peer = if opts.bool(vm, "verify_peer")? == Some(false) {
        b.set_verify(SslVerifyMode::NONE);
        false
    } else {
        if !enable_peer_verification(vm, &mut b, opts, is_client)? {
            return Ok(None);
        }
        true
    };
    let ciphers = opts
        .string(vm, "ciphers")?
        .unwrap_or_else(|| php_openssl::constants::OPENSSL_DEFAULT_STREAM_CIPHERS.to_string());
    if b.set_cipher_list(&ciphers).is_err() {
        return Ok(None);
    }
    if let Some(level) = opts.long(vm, "security_level")? {
        if !(0..=5).contains(&level) {
            warn(Code::Generic, "Security level must be between 0 and 5");
        }
        b.set_security_level(u32::try_from(level.max(0)).unwrap_or(u32::MAX));
    }
    if let Some(alpn) = opts.string(vm, "alpn_protocols")? {
        let Some(wire) = alpn_parse(&alpn) else {
            warn(
                Code::DecodingFailed,
                "Failed parsing comma-separated TLS ALPN protocol string",
            );
            return Ok(None);
        };
        if is_client {
            if b.set_alpn_protos(&wire).is_err() {
                warn(
                    Code::DecodingFailed,
                    "Failed setting TLS ALPN protocols, protocol names must not be empty",
                );
                return Ok(None);
            }
        } else {
            b.set_alpn_select_callback(move |_ssl, client| {
                select_alpn(&wire, client).ok_or(AlpnError::NOACK)
            });
        }
    }
    if !set_local_cert(vm, &mut b, opts)? {
        return Ok(None);
    }
    b.set_options(o);
    let _ = b.set_min_proto_version(Some(map_proto(min_proto_flag(flags))));
    let _ = b.set_max_proto_version(Some(map_proto(max_proto_flag(flags))));
    if is_client {
        if !crate::xp::sess::setup_client(vm, &mut b, opts, persistent)?
            || !crate::xp::psk::setup_client(vm, &mut b, opts, persistent)?
        {
            return Ok(None);
        }
    } else if opts.has_context()
        && (!crate::xp::sess::setup_server(vm, &mut b, opts, persistent, verify_peer)?
            || !crate::xp::psk::setup_server(vm, &mut b, opts, persistent)?
            || !crate::xp::early::setup_server(vm, &mut b, opts, persistent)?)
    {
        return Ok(None);
    }
    if !is_client && opts.has_context() && !set_server_specific_opts(vm, &mut b, opts)? {
        return Ok(None);
    }
    if !is_client && !enable_server_sni(vm, &mut b, opts, verify_peer)? {
        return Ok(None);
    }
    Ok(Some(b.build()))
}

/// The peer's chain (`SSL_get_peer_cert_chain`) of a libssl connection, as
/// DER.
pub(crate) fn peer_chain(ssl: &SslRef) -> Vec<Vec<u8>> {
    ssl.peer_cert_chain()
        .map(|c| c.iter().filter_map(|x| x.to_der().ok()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proto_versions() {
        assert_eq!(map_proto(min_proto_flag(0)), SslVersion::TLS1_3);
        assert_eq!(map_proto(TLS1_0), SslVersion::TLS1);
        assert_eq!(map_proto(TLS1_0 << 1), SslVersion::TLS1_1);
        assert_eq!(map_proto(TLS1_0 << 2), SslVersion::TLS1_2);
    }
}
