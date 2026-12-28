// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! The ids of `Transliterator`: a set in one (`CakePHP`'s `Text::slug()`),
//! the `id` property, the inverse, and the error of an id ICU refuses.
//! Expected: `/usr/bin/php8.5`.

use std::process::Command;

const CODE: &str = r#"$t = Transliterator::create('Any-Latin; Latin-ASCII; [\u0080-\u7fff] remove');
echo $t->id, "\n", $t->transliterate("First Article: \u{dc}ber die Stra\u{df}e"), "\n";
$t = Transliterator::create(' [a-z] Upper ; NFD ( NFC ) ');
var_dump($t, $t->createInverse()->id, $t->createInverse()->createInverse()->id);
foreach (['[z-a] Remove', 'Upper; Foo', '[a-z]', ''] as $id) {
    var_dump(Transliterator::create($id), intl_get_error_code(), intl_get_error_message());
}
$t = Transliterator::createFromRules('::[\u0061-c]; a > b');
var_dump($t->id, $t->transliterate('abcxyz'), $t->createInverse(), intl_get_error_message());
var_dump(Transliterator::createFromRules('# nothing')->id);
"#;

const WANT: &str = r#"Any-Latin;Latin-ASCII;[\u0080-\u7fff] remove
First Article: Uber die Strasse
object(Transliterator)#2 (1) {
  ["id"]=>
  string(20) "[a-z] Upper;NFD(NFC)"
}
string(20) "NFC(NFD);[a-z] Lower"
string(20) "[a-z] Upper;NFD(NFC)"
NULL
int(65569)
string(96) "Transliterator::create(): unable to open ICU transliterator with id "[z-a] Remove": U_INVALID_ID"
NULL
int(65569)
string(94) "Transliterator::create(): unable to open ICU transliterator with id "Upper; Foo": U_INVALID_ID"
NULL
int(65569)
string(89) "Transliterator::create(): unable to open ICU transliterator with id "[a-z]": U_INVALID_ID"
NULL
int(65569)
string(84) "Transliterator::create(): unable to open ICU transliterator with id "": U_INVALID_ID"
string(13) "RulesTransPHP"
string(6) "bbcxyz"
NULL
string(90) "Transliterator::createInverse(): could not create inverse ICU transliterator: U_INVALID_ID"
string(8) "Any-Null"
"#;

#[test]
fn ids_are_read_as_icu_does() {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", CODE])
        .output()
        .expect("run the CLI");
    assert_eq!(String::from_utf8_lossy(&out.stdout), WANT);
}

/// What a transliterator takes, and what the process keeps of it, isn't the
/// script's memory: ICU has its own from the system.
#[test]
fn a_transliterator_takes_no_memory_of_the_script() {
    const CODE: &str = r"$use = memory_get_usage(); $use = memory_get_usage();
transliterator_transliterate('Any-Latin; NFKC; [:Nonspacing Mark:] Remove', '漢字 Ψυχή é');
var_dump(memory_get_usage() - $use);";
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-r", CODE])
        .output()
        .expect("runs");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "int(0)\n");
}
