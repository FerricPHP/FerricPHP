// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `Transliterator` checked against fixtures from `/usr/bin/php8.5`.
#![allow(clippy::too_many_lines, clippy::many_single_char_names)]

use super::common;

use common::{err_name, load, Checker, V};
use php_intl::transliterator::{self, Transliterator};

fn show(r: php_intl::Result<String>) -> String {
    r.map_or_else(|e| err_name(&e), |s| V::Str(s).show())
}

#[test]
fn transliterator_matches_php() {
    let mut c = Checker::default();
    for row in load("transliterator") {
        let ctx = || row.iter().map(V::show).collect::<Vec<_>>().join(" | ");
        match row[0].s() {
            "create" => match Transliterator::create(row[1].s().as_bytes(), row[2].i()) {
                Ok(t) => {
                    c.check(ctx, &format!("s:{}", t.id()), &row[3].show());
                    let inv = Transliterator::create(row[1].s().as_bytes(), row[2].i())
                        .and_then(|t| t.create_inverse())
                        .map(|t| t.id().to_owned());
                    c.check(ctx, &show(inv), &row[4].show());
                }
                Err(e) => c.check(ctx, &err_name(&e), &row[3].show()),
            },
            "trans" => {
                let t = Transliterator::create(row[1].s().as_bytes(), row[2].i()).expect("t");
                c.check(
                    ctx,
                    &show(t.transliterate(row[3].b(), 0, -1, false)),
                    &row[4].show(),
                );
                c.check(
                    ctx,
                    &show(t.transliterate(row[3].b(), 1, 3, false)),
                    &row[5].show(),
                );
            }
            "rules" => match Transliterator::create_from_rules(row[1].s().as_bytes(), row[2].i()) {
                Ok(t) => {
                    let got = format!(
                        "a:[{},{}]",
                        common::json_str(t.id()),
                        common::json_str(
                            &t.transliterate(b"abc aeiou xyz", 0, -1, false).expect("tr")
                        )
                    );
                    c.check(ctx, &got, &row[3].show());
                }
                Err(e) => {
                    c.check(ctx, &err_name(&e), &row[3].show());
                    // The binding adds the function prefix.
                    let want = row[4]
                        .s()
                        .trim_start_matches("Transliterator::createFromRules(): ");
                    let want = want.rsplit_once(": ").map_or(want, |x| x.0);
                    c.check(ctx, e.intl_message().unwrap_or(""), want);
                }
            },
            "ids" => {
                let ids = transliterator::list_ids().expect("ids");
                c.check(ctx, &format!("i:{}", ids.len()), &row[1].show());
                c.check(
                    ctx,
                    &format!("a:{}", common::json_strs(&ids[..50])),
                    &row[2].show(),
                );
            }
            other => panic!("unknown op {other}"),
        }
    }
    c.finish("transliterator");
}

fn shown(t: &php_intl::Result<Transliterator>) -> String {
    match t {
        Ok(t) => V::Str(t.id().to_owned()).show(),
        Err(e) => err_name(e),
    }
}

/// ICU's syntax of ids, and the ids and sets in rules.
#[test]
fn transliterator_ids_match_php() {
    let mut c = Checker::default();
    let mut text = Vec::new();
    for row in load("transliterator_ids") {
        let ctx = || row.iter().map(V::show).collect::<Vec<_>>().join(" | ");
        if row[0].s() == "text" {
            text = row[1].b().to_vec();
            continue;
        }
        let (source, dir) = (row[1].s().as_bytes(), row[2].i());
        if row[0].s() == "rules" {
            match Transliterator::create_from_rules(source, dir) {
                Ok(t) => {
                    let got = V::Str(t.id().to_owned()).show();
                    c.check(ctx, &got, &row[3].show());
                    if let Some(want) = row.get(4) {
                        c.check(
                            ctx,
                            &show(t.transliterate(&text, 0, -1, false)),
                            &want.show(),
                        );
                    }
                }
                Err(_) => c.check(ctx, "s:refused", &row[3].show()),
            }
            continue;
        }
        let t = Transliterator::create(source, dir);
        c.check(ctx, &shown(&t), &row[3].show());
        let (Ok(t), [_, _, _, _, inverse, again, want]) = (t, &row[..]) else {
            continue;
        };
        let i = t.create_inverse();
        c.check(ctx, &shown(&i), &inverse.show());
        if let Ok(i) = i {
            c.check(ctx, &shown(&i.create_inverse()), &again.show());
        }
        c.check(
            ctx,
            &show(t.transliterate(&text, 0, -1, false)),
            &want.show(),
        );
    }
    c.finish("transliterator_ids");
}

/// Rules, and what is wrong with them.
#[test]
fn transliterator_rules_match_php() {
    let mut c = Checker::default();
    for row in load("transliterator_rules") {
        let ctx = || row.iter().map(V::show).collect::<Vec<_>>().join(" | ");
        match Transliterator::create_from_rules(row[0].s().as_bytes(), row[1].i()) {
            Ok(t) => {
                let text = "abcxyz a b c AB äöü".as_bytes();
                c.check(
                    ctx,
                    &show(t.transliterate(text, 0, -1, false)),
                    &row[2].show(),
                );
            }
            Err(e) => {
                c.check(ctx, &err_name(&e), &row[2].show());
                let place = row.get(3).map_or("", V::s);
                c.check(ctx, e.intl_message().unwrap_or(""), place);
            }
        }
    }
    c.finish("transliterator_rules");
}
