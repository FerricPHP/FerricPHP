// Derived from libexslt (libxslt 1.1.45) crypto.c.
//   libexslt: Copyright (C) 2001-2002 Thomas Broyer, Charlie Bozeman and Daniel Veillard.  All Rights Reserved.
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: MIT
//! The `crypto:` functions: md4, md5, sha1, `rc4_encrypt` and
//! `rc4_decrypt`. libexslt has the digests and the cipher from libgcrypt;
//! here the digests are php-hash's.

use super::stack::{
    arity, c_string, transform_context, transform_error, INVALID_ARITY, STACK_USAGE,
};
use super::{register, ExsltFunction};
use crate::libxml2::xml::xpath::context::XPathContext;
use crate::libxml2::xml::xpath::types::XPathValue;
use crate::libxml2::xslt::transform::XSLT_STATE_STOPPED;

/// `RC4_KEY_LENGTH`: shorter keys are filled up with NULs.
const RC4_KEY_LENGTH: usize = 128;

/// `exsltCryptoBin2Hex`.
fn bin2hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        hex.push(char::from_digit(u32::from(b >> 4), 16).unwrap_or('0'));
        hex.push(char::from_digit(u32::from(b & 15), 16).unwrap_or('0'));
    }
    hex
}

/// `exsltCryptoHex2Bin`: anything but a lower-case digit counts as 0, and
/// an odd last digit has the terminating NUL behind it.
fn hex2bin(hex: &[u8]) -> Vec<u8> {
    let digit = |b: Option<&u8>| match b {
        Some(b @ b'0'..=b'9') => b - b'0',
        Some(b @ b'a'..=b'f') => 10 + (b - b'a'),
        _ => 0,
    };
    hex.chunks(2)
        .map(|pair| (digit(pair.first()) << 4) + digit(pair.get(1)))
        .collect()
}

/// The digest functions. A second argument is let through and left on the
/// stack (`exsltCryptoPopString` checks for one or two).
fn digest(algorithm: &[u8], args: &[XPathValue]) -> Result<XPathValue, String> {
    if args.is_empty() || args.len() > 2 {
        return Err(INVALID_ARITY.to_string());
    }
    if args.len() == 2 {
        return Err(STACK_USAGE.to_string());
    }
    let text = args[0].as_string();
    if text.is_empty() {
        return Ok(XPathValue::String(String::new()));
    }
    let mut out = [0u8; php_hash::MAX_DIGEST_SIZE];
    let len = php_hash::hash_plain(algorithm, text.as_bytes(), &mut out).unwrap_or(0);
    Ok(XPathValue::String(bin2hex(&out[..len])))
}

fn md4_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    digest(b"md4", args)
}

fn md5_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    digest(b"md5", args)
}

fn sha1_fn(_ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    digest(b"sha1", args)
}

/// RC4 with `key`, filled up to 128 bytes.
fn rc4(key: &[u8; RC4_KEY_LENGTH], data: &[u8]) -> Vec<u8> {
    let mut s = [0u8; 256];
    for (i, v) in (0u8..=255).zip(s.iter_mut()) {
        *v = i;
    }
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % RC4_KEY_LENGTH]);
        s.swap(i, usize::from(j));
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|b| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[usize::from(i)]);
            s.swap(usize::from(i), usize::from(j));
            b ^ s[usize::from(s[usize::from(i)].wrapping_add(s[usize::from(j)]))]
        })
        .collect()
}

/// The two arguments of the RC4 functions: the key, filled up, and the
/// text. `Err` holds the result when there is nothing to do.
fn rc4_arguments(
    ctx: &XPathContext,
    args: &[XPathValue],
) -> Result<([u8; RC4_KEY_LENGTH], String), Result<XPathValue, String>> {
    arity(args, 2, 2).map_err(Err)?;
    let empty = || Ok(XPathValue::String(String::new()));
    let text = args[1].as_string();
    let key = args[0].as_string();
    if text.is_empty() || key.is_empty() {
        return Err(empty());
    }
    if key.len() > RC4_KEY_LENGTH {
        let tctxt = transform_context(ctx);
        if !tctxt.is_null() {
            // SAFETY: a live transformation.
            unsafe {
                transform_error(
                    tctxt,
                    (*tctxt).inst,
                    "exsltCryptoRc4EncryptFunction: key size too long or key broken\n",
                );
                (*tctxt).state = XSLT_STATE_STOPPED;
            }
        }
        return Err(empty());
    }
    let mut filled = [0u8; RC4_KEY_LENGTH];
    filled[..key.len()].copy_from_slice(key.as_bytes());
    Ok((filled, text))
}

fn rc4_encrypt_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    match rc4_arguments(ctx, args) {
        Ok((key, text)) => Ok(XPathValue::String(bin2hex(&rc4(&key, text.as_bytes())))),
        Err(result) => result,
    }
}

fn rc4_decrypt_fn(ctx: &mut XPathContext, args: &[XPathValue]) -> Result<XPathValue, String> {
    let (key, text) = match rc4_arguments(ctx, args) {
        Ok(found) => found,
        Err(result) => return result,
    };
    let mut plain = c_string(&rc4(&key, &hex2bin(text.as_bytes())));
    plain.pop();
    Ok(XPathValue::String(String::from_utf8(plain).unwrap_or_else(
        |_| {
            let tctxt = transform_context(ctx);
            if !tctxt.is_null() {
                // SAFETY: a live transformation.
                let inst = unsafe { (*tctxt).inst };
                transform_error(
                    tctxt,
                    inst,
                    "exsltCryptoRc4DecryptFunction: Invalid UTF-8\n",
                );
            }
            String::new()
        },
    )))
}

/// `exsltCryptoRegister`.
pub fn register_all() {
    register("crypto:md4", md4_fn as ExsltFunction);
    register("crypto:md5", md5_fn as ExsltFunction);
    register("crypto:sha1", sha1_fn as ExsltFunction);
    register("crypto:rc4_encrypt", rc4_encrypt_fn as ExsltFunction);
    register("crypto:rc4_decrypt", rc4_decrypt_fn as ExsltFunction);
}
