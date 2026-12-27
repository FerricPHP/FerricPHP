// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Locale-dependent oracle tests. The locale is process-global, so
//! everything runs sequentially inside one test.

use super::common;
#[allow(unused_imports)]
use php_runtime::{KeyOwned, KeyRef, Kind, KindMut, Owned};

use common::{export, fields, fixture_lines, show, unhex};
use php_runtime::{CollectingContext, Value, ZArray};
use php_stdmisc::{exec, locale};

fn parse_php_value(src: &str) -> Value {
    // Only the shapes produced by the generator: NULL, ints, 'strings'.
    match src {
        "NULL" => Value::Null,
        s if s.starts_with('\'') => Value::from(&s[1..s.len() - 1]),
        s => Value::Int(s.parse().unwrap()),
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn locale_dependent_functions() {
    let mut ctx = CollectingContext::new();

    // escapeshellarg / escapeshellcmd in C.UTF-8 and C.
    for line in fixture_lines("escapeshell.txt") {
        let f = fields(&line);
        assert!(php_stdmisc::sys::setlocale(libc::LC_CTYPE, Some(f[0].as_bytes())).is_some());
        let input = unhex(f[1]);
        assert_eq!(
            show(&exec::escapeshellarg(&input).unwrap()),
            show(&unhex(f[2])),
            "escapeshellarg {} {:?}",
            f[0],
            show(&input)
        );
        assert_eq!(
            show(&exec::escapeshellcmd(&input).unwrap()),
            show(&unhex(f[3])),
            "escapeshellcmd {} {:?}",
            f[0],
            show(&input)
        );
    }

    let mut state = locale::LocaleState::default();
    for line in fixture_lines("locale.txt") {
        let f = fields(&line);
        let expect = show(&unhex(f[f.len() - 1]));
        match f[0] {
            "set" => {
                let cat: i64 = f[1].parse().unwrap();
                let arg = parse_php_value(&show(&unhex(f[2])));
                state
                    .setlocale(libc::LC_ALL.into(), &[Value::from("C")], &mut ctx)
                    .unwrap();
                let got = state.setlocale(cat, &[arg], &mut ctx).unwrap();
                assert_eq!(export(&got), expect, "{line}");
            }
            "multi" => {
                state
                    .setlocale(libc::LC_ALL.into(), &[Value::from("C")], &mut ctx)
                    .unwrap();
                let args: Vec<Value> = ["zz", "yy", "C.UTF-8", "C"]
                    .iter()
                    .map(|s| Value::from(*s))
                    .collect();
                assert_eq!(
                    export(
                        &state
                            .setlocale(libc::LC_ALL.into(), &args, &mut ctx)
                            .unwrap()
                    ),
                    expect
                );
            }
            "arr" | "arrnone" | "emptyarr" => {
                let items: &[&str] = match f[0] {
                    "arr" => &["zz", "POSIX", "C"],
                    "arrnone" => &["zz", "yy"],
                    _ => &[],
                };
                let a = Value::Array(ZArray::from_values(items.iter().map(|s| Value::from(*s))));
                assert_eq!(
                    export(
                        &state
                            .setlocale(libc::LC_ALL.into(), &[a], &mut ctx)
                            .unwrap()
                    ),
                    expect
                );
            }
            "bad" => {
                assert_eq!(
                    export(&state.setlocale(99, &[Value::from("C")], &mut ctx).unwrap()),
                    expect
                );
            }
            "conv" => {
                state
                    .setlocale(libc::LC_ALL.into(), &[Value::from(f[1])], &mut ctx)
                    .unwrap();
                assert_eq!(export(&Value::Array(locale::localeconv())), expect);
            }
            "langinfo" => {
                state
                    .setlocale(libc::LC_ALL.into(), &[Value::from(f[1])], &mut ctx)
                    .unwrap();
                let name = f[2];
                let v: i64 = f[3].parse().unwrap();
                let c = locale::CONSTANTS
                    .iter()
                    .find(|(n, _)| *n == name)
                    .expect(name);
                assert_eq!(c.1, v, "constant {name}");
                assert_eq!(
                    export(&locale::nl_langinfo(v, &mut ctx).unwrap()),
                    expect,
                    "{name}"
                );
            }
            t => panic!("unknown tag {t}"),
        }
    }
    assert!(ctx.messages().is_empty(), "{:?}", ctx.messages());

    // Errors (php-src master semantics).
    let e = state
        .setlocale(6, &[Value::from("a\0b")], &mut ctx)
        .unwrap_err();
    assert_eq!(
        e.message(),
        Some("setlocale(): Argument #2 ($locales) must not contain any null bytes")
    );
    let e = state
        .setlocale(6, &[Value::from("x"), Value::from("a\0b")], &mut ctx)
        .unwrap_err();
    assert_eq!(
        e.message(),
        Some("setlocale(): Argument #3 ($rest) must not contain any null bytes")
    );
    let e = state
        .setlocale(
            6,
            &[Value::from("x"), Value::Array(ZArray::new())],
            &mut ctx,
        )
        .unwrap_err();
    assert_eq!(
        e.message(),
        Some("setlocale(): Argument #3 ($rest) must be of type ?string, array given")
    );
    let e = state
        .setlocale(
            6,
            &[Value::Array(ZArray::new()), Value::from("x")],
            &mut ctx,
        )
        .unwrap_err();
    assert_eq!(
        e.message(),
        Some("setlocale() expects exactly 2 arguments when argument #2 ($locales) is an array, 3 given")
    );
    let long = "a".repeat(255);
    assert_eq!(
        export(
            &state
                .setlocale(6, &[Value::from(long.as_str())], &mut ctx)
                .unwrap()
        ),
        "false"
    );
    assert_eq!(
        ctx.messages(),
        ["Warning: setlocale(): Specified locale name is too long"]
    );
    assert_eq!(
        export(&locale::nl_langinfo(99999, &mut ctx).unwrap()),
        "false"
    );
    assert_eq!(
        ctx.messages()[1],
        "Warning: nl_langinfo(): Item '99999' is not valid"
    );

    // localeconv_decimal_point(): `.` in C, `,` in a decimal-comma locale
    // (en_DK.utf8 when installed).
    state
        .setlocale(libc::LC_ALL.into(), &[Value::from("C")], &mut ctx)
        .unwrap();
    assert_eq!(locale::decimal_point(), b'.');
    let dk = state
        .setlocale(
            libc::LC_NUMERIC.into(),
            &[Value::from("en_DK.utf8")],
            &mut ctx,
        )
        .unwrap();
    if !matches!(dk.into_owned(), Owned::Bool(false)) {
        assert_eq!(locale::decimal_point(), b',');
    }

    state.request_shutdown();
    assert!(!state.locale_changed);
    assert_eq!(locale::decimal_point(), b'.');

    a_threads_own_locale();
}

/// Everything `setlocale()` answers and the C library then says, over a
/// series of calls.
fn locale_series() -> Vec<String> {
    use php_stdmisc::sys;
    // Installed or not, each must behave alike.
    let names: [&[u8]; 12] = [
        b"C",
        b"de_DE.utf8",
        b"POSIX",
        b"en_US.UTF-8",
        b"C.UTF-8",
        b"de_CH.utf8",
        b"fr_FR.UTF-8",
        b"no_SUCH",
        b"LC_CTYPE=C.UTF-8;LC_NUMERIC=de_DE.utf8;LC_TIME=C;LC_COLLATE=C;LC_MONETARY=C;LC_MESSAGES=en_US.utf8;LC_PAPER=C;LC_NAME=C;LC_ADDRESS=C;LC_TELEPHONE=C;LC_MEASUREMENT=C;LC_IDENTIFICATION=C",
        b"LC_CTYPE=C;nonsense",
        b"../../etc",
        b"",
    ];
    let mut seen = Vec::new();
    for category in [
        libc::LC_ALL,
        libc::LC_CTYPE,
        libc::LC_NUMERIC,
        libc::LC_TIME,
        libc::LC_COLLATE,
        libc::LC_MONETARY,
        libc::LC_MESSAGES,
        libc::LC_PAPER,
        -1,
        13,
        99,
    ] {
        for name in names {
            let set = sys::setlocale(category, Some(name));
            seen.push(format!(
                "{category} {:?}: {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                String::from_utf8_lossy(name),
                set.map(String::from_utf8),
                sys::setlocale(category, None).map(String::from_utf8),
                sys::setlocale(libc::LC_ALL, None).map(String::from_utf8),
                sys::localeconv(),
                sys::nl_langinfo(libc::DAY_2),
                sys::nl_langinfo(libc::CODESET),
                locale::ctype_name(),
            ));
        }
        let _ = sys::setlocale(libc::LC_ALL, Some(b"C"));
    }
    seen
}

/// `sys::own_locale()`: the same results as with the process's locale, and
/// no effect on other threads. (Part of the one test here: it uses the
/// process's locale.)
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn a_threads_own_locale() {
    use php_stdmisc::sys;
    let own = || {
        std::thread::spawn(|| {
            assert!(sys::own_locale() && sys::own_locale());
            let seen = locale_series();
            let _ = sys::setlocale(libc::LC_ALL, Some(b"de_DE.utf8"));
            (seen, sys::setlocale(libc::LC_ALL, None))
        })
    };
    let process = locale_series();
    let before = sys::setlocale(libc::LC_ALL, None);
    assert_eq!(before.as_deref(), Some(b"C".as_slice()));
    let threads = [own(), own(), own()];
    while !threads.iter().all(std::thread::JoinHandle::is_finished) {
        assert_eq!(sys::setlocale(libc::LC_ALL, None), before);
        assert_eq!(locale::decimal_point(), b'.');
    }
    for thread in threads {
        let (seen, last) = thread.join().unwrap();
        for (own, process) in seen.iter().zip(&process) {
            assert_eq!(own, process);
        }
        assert_eq!(seen.len(), process.len());
        assert!(last.is_some());
    }
    assert_eq!(sys::setlocale(libc::LC_ALL, None), before);

    // A new thread's locale starts as the process's.
    let _ = sys::setlocale(libc::LC_CTYPE, Some(b"C.UTF-8"));
    let names = || {
        (
            sys::setlocale(libc::LC_ALL, None),
            sys::setlocale(libc::LC_CTYPE, None),
        )
    };
    let started = std::thread::spawn(move || {
        assert!(sys::own_locale());
        names()
    });
    assert_eq!(started.join().unwrap(), names());
    let _ = sys::setlocale(libc::LC_ALL, Some(b"C"));
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn a_threads_own_locale() {
    let _ = locale_series();
}
