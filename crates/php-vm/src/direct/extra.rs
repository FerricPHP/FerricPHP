// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Direct leaf builtins: more string functions (HTML escaping, trimming,
//! padding, splitting, distances, version comparison).
//!
//! This is the last group: its class ids end at 254 (255 is not a leaf
//! class), so it holds at most `GROUP_SIZE - 1` entries.

use super::strings::{fits, trim_args, with_default_charset, zstr_size, ELEM_EMPTY};
use super::Entry;
use crate::vm::Vm;
use php_runtime::string::ZStrBuilder;
use php_runtime::{Value, ZArray, ZStr};
use php_stdstr::error::Notices;
use php_stdstr::sink::ByteSink;
use php_stdstr::transform::{self, TrimMode};
use php_stdstr::{analysis, html, search, versioning};
use std::sync::Once;

/// A result built in a `ZStr` directly (ref: the `Out` of `php-ext-stdstr`).
struct Out(ZStrBuilder);

impl ByteSink for Out {
    #[inline]
    fn init(&mut self, capacity: usize) {
        self.0 = ZStrBuilder::with_capacity(capacity);
    }

    #[inline]
    fn push_byte(&mut self, b: u8) {
        self.0.push(b);
    }

    #[inline]
    fn push_slice(&mut self, s: &[u8]) {
        self.0.push_bytes(s);
    }
}

/// Builds the entity lookup tables once per process, outside the request's
/// memory accounting (they are process memory in php-src).
fn warm_tables() {
    static WARM: Once = Once::new();
    WARM.call_once(|| php_memlimit::persistent(html::init_tables));
}

/// `htmlspecialchars(string $string, int $flags = ..., ?string $encoding =
/// null, bool $double_encode = true)` (ref: `ext/standard/html.c`).
fn htmlspecialchars(vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, flags, double) = match args {
        [Value::Str(s)] => (s, html::DEFAULT_FLAGS, true),
        [Value::Str(s), Value::Int(f)] | [Value::Str(s), Value::Int(f), Value::Null] => {
            (s, *f, true)
        }
        [Value::Str(s), Value::Int(f), Value::Null, Value::Bool(d)] => (s, *f, *d),
        _ => return None,
    };
    if s.is_empty() {
        return Some(Value::Str(ZStr::empty()));
    }
    warm_tables();
    let mut notices = Notices::new();
    let mut out = Out(ZStrBuilder::new());
    let r = with_default_charset(vm, |cs| {
        html::htmlspecialchars_into(s.as_bytes(), flags, cs, double, &mut notices, &mut out)
    });
    if !notices.is_empty() {
        return None;
    }
    Some(Value::Str(match r {
        html::Escaped::Unchanged => s.clone(),
        html::Escaped::Written => out.0.finish(),
        html::Escaped::Empty => ZStr::empty(),
    }))
}

/// `htmlspecialchars_decode(string $string, int $flags = ...)` (ref:
/// `ext/standard/html.c`).
fn htmlspecialchars_decode(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, flags) = match args {
        [Value::Str(s)] => (s, html::DEFAULT_FLAGS),
        [Value::Str(s), Value::Int(f)] => (s, *f),
        _ => return None,
    };
    warm_tables();
    let mut out = Out(ZStrBuilder::new());
    Some(Value::Str(
        if html::htmlspecialchars_decode_into(s.as_bytes(), flags, &mut out) {
            out.0.finish()
        } else {
            s.clone()
        },
    ))
}

/// `ucfirst()`, `lcfirst()` (ref: `ext/standard/string.c`).
fn first_byte_mapped(args: &[&Value], map: fn(&u8) -> u8) -> Option<Value> {
    let [Value::Str(s)] = args else {
        return None;
    };
    let Some(c) = s.as_bytes().first() else {
        return Some(Value::Str(ZStr::empty()));
    };
    let r = map(c);
    Some(Value::Str(if r == *c {
        s.clone()
    } else {
        ZStr::from_slice_mapped(s.as_bytes(), |b| b[0] = r)
    }))
}

fn ucfirst(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    first_byte_mapped(args, u8::to_ascii_uppercase)
}

fn lcfirst(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    first_byte_mapped(args, u8::to_ascii_lowercase)
}

fn trim(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    trim_args(args, TrimMode::Both)
}

fn ltrim(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    trim_args(args, TrimMode::Left)
}

fn rtrim(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    trim_args(args, TrimMode::Right)
}

/// `str_pad(string $string, int $length, string $pad_string = " ", int
/// $pad_type = STR_PAD_RIGHT)` (ref: `ext/standard/string.c`).
fn str_pad(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, len, pad, ty) = match args {
        [Value::Str(s), Value::Int(l)] => (s, *l, &b" "[..], transform::STR_PAD_RIGHT),
        [Value::Str(s), Value::Int(l), Value::Str(p)] => {
            (s, *l, p.as_bytes(), transform::STR_PAD_RIGHT)
        }
        [Value::Str(s), Value::Int(l), Value::Str(p), Value::Int(t)] => (s, *l, p.as_bytes(), *t),
        _ => return None,
    };
    let target = usize::try_from(len).unwrap_or(0);
    if target > s.len() && !pad.is_empty() && (0..=2).contains(&ty) && !fits(zstr_size(target)) {
        return None;
    }
    let mut out = Out(ZStrBuilder::new());
    match transform::str_pad_into(s.as_bytes(), len, pad, ty, &mut out) {
        Ok(true) => Some(Value::Str(out.0.finish())),
        Ok(false) => Some(Value::Str(s.clone())),
        Err(_) => None,
    }
}

/// `str_split(string $string, int $length = 1)` (ref:
/// `ext/standard/string.c`).
fn str_split(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (s, len) = match args {
        [Value::Str(s)] => (s, 1),
        [Value::Str(s), Value::Int(l)] => (s, *l),
        _ => return None,
    };
    let chunk = usize::try_from(len).ok().filter(|&c| c > 0)?;
    let bytes = s.as_bytes();
    let pieces = bytes.len().div_ceil(chunk);
    if !fits(
        pieces
            .saturating_mul(ELEM_EMPTY)
            .saturating_add(bytes.len()),
    ) {
        return None;
    }
    Some(Value::Array(ZArray::from_list_sized(
        pieces,
        bytes.chunks(chunk).map(|p| Value::Str(ZStr::init_fast(p))),
    )))
}

/// `levenshtein(string $string1, string $string2, int $insertion_cost = 1,
/// int $replacement_cost = 1, int $deletion_cost = 1)` (ref:
/// `ext/standard/levenshtein.c`).
fn levenshtein(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (a, b, ins, rep, del) = match args {
        [Value::Str(a), Value::Str(b)] => (a, b, 1, 1, 1),
        [Value::Str(a), Value::Str(b), Value::Int(i), Value::Int(r), Value::Int(d)] => {
            (a, b, *i, *r, *d)
        }
        _ => return None,
    };
    // The first of the two workspace rows the handler reserves.
    if !a.is_empty() && !b.is_empty() && !fits(b.len().saturating_add(1).saturating_mul(8)) {
        return None;
    }
    Some(Value::Int(analysis::levenshtein(
        a.as_bytes(),
        b.as_bytes(),
        ins,
        rep,
        del,
    )))
}

/// `similar_text(string $string1, string $string2)` without `$percent` (a
/// by-reference parameter) (ref: `ext/standard/string.c`).
fn similar_text(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [Value::Str(a), Value::Str(b)] = args else {
        return None;
    };
    Some(Value::Int(
        analysis::similar_text(a.as_bytes(), b.as_bytes()).0,
    ))
}

/// `version_compare(string $version1, string $version2, ?string $operator =
/// null)` of strings without a null byte (ref: `ext/standard/versioning.c`).
fn version_compare(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let (a, b, op) = match args {
        [Value::Str(a), Value::Str(b)] | [Value::Str(a), Value::Str(b), Value::Null] => {
            (a, b, None)
        }
        [Value::Str(a), Value::Str(b), Value::Str(op)] => (a, b, Some(op)),
        _ => return None,
    };
    if a.as_bytes().contains(&0) || b.as_bytes().contains(&0) {
        return None;
    }
    match op {
        None => Some(Value::Int(i64::from(versioning::version_compare(
            a.as_bytes(),
            b.as_bytes(),
        )))),
        Some(op) => versioning::version_compare_op(a.as_bytes(), b.as_bytes(), op.as_bytes())
            .ok()
            .map(Value::Bool),
    }
}

/// `str_replace()` of three strings, without a count (ref:
/// `ext/standard/string.c` `php_str_to_str_ex`): the subject itself when
/// the search string does not occur, else one exactly sized result.
fn str_replace(_vm: &Vm, args: &[&Value]) -> Option<Value> {
    let [Value::Str(needle), Value::Str(replace), Value::Str(subject)] = args else {
        return None;
    };
    let (sb, rb, hay) = (needle.as_bytes(), replace.as_bytes(), subject.as_bytes());
    if hay.is_empty() {
        return Some(Value::Str(subject.clone()));
    }
    if sb.is_empty() {
        return Some(Value::Str(subject.clone()));
    }
    let Some(first) = search::memnstr(hay, sb) else {
        return Some(Value::Str(subject.clone()));
    };
    // The first matches' offsets are kept, so the copy does not search again.
    const KEPT: usize = 8;
    let mut at = [0usize; KEPT];
    at[0] = first;
    let mut count = 1usize;
    let mut p = first + sb.len();
    while let Some(r) = search::memnstr(&hay[p..], sb) {
        if count < KEPT {
            at[count] = p + r;
        }
        count += 1;
        p += r + sb.len();
    }
    let size = if rb.len() > sb.len() {
        let grown = hay
            .len()
            .saturating_add(count.saturating_mul(rb.len() - sb.len()));
        // The handler reserves the grown size first (the memory-limit check).
        if !fits(zstr_size(grown)) {
            return None;
        }
        grown
    } else {
        hay.len() - count * (sb.len() - rb.len())
    };
    Some(Value::Str(ZStr::build(size, |dst| {
        let (mut src, mut w) = (0, 0);
        for i in 0..count {
            let m = if i < KEPT {
                at[i]
            } else {
                src + search::memnstr(&hay[src..], sb).unwrap_or(0)
            };
            let n = m - src;
            dst[w..w + n].copy_from_slice(&hay[src..m]);
            w += n;
            dst[w..w + rb.len()].copy_from_slice(rb);
            w += rb.len();
            src = m + sb.len();
        }
        dst[w..].copy_from_slice(&hay[src..]);
    })))
}

pub(super) const ENTRIES: &[Entry] = &[
    (b"htmlspecialchars", htmlspecialchars),
    (b"htmlspecialchars_decode", htmlspecialchars_decode),
    (b"ucfirst", ucfirst),
    (b"lcfirst", lcfirst),
    (b"trim", trim),
    (b"ltrim", ltrim),
    (b"rtrim", rtrim),
    (b"str_pad", str_pad),
    (b"str_split", str_split),
    (b"levenshtein", levenshtein),
    (b"similar_text", similar_text),
    (b"version_compare", version_compare),
    (b"str_replace", str_replace),
];
