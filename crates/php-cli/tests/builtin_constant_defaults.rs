// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Defaults of builtin functions that the php-src stubs give as constants
//! or octal literals: reflection shows the stub's text (with
//! `isDefaultValueConstant()` and the constant's name), `getDefaultValue()`
//! its value, and calls that omit or skip the argument get that value.

use std::io::Write;
use std::process::{Command, Stdio};

/// Runs `source` (from standard input) with no php.ini.
fn run(source: &str) -> String {
    run_with(&[], source)
}

/// [`run`] with more command-line options.
fn run_with(options: &[&str], source: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-d", "display_errors=1"])
        .args(options)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start the CLI");
    child
        .stdin
        .take()
        .expect("CLI stdin")
        .write_all(source.as_bytes())
        .expect("write the script");
    let out = child.wait_with_output().expect("run the script");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// `mkdir()`, the System V functions, `extract()`, `debug_backtrace()` and `Pdo\\Sqlite::openBlob()`. Expected output: PHP 8.5 (ICU 78).
#[test]
fn stdlib_and_sysv() {
    assert_eq!(
        run(r#"<?php
foreach (['mkdir', 'msg_get_queue', 'sem_get', 'shm_attach', 'extract', 'debug_backtrace'] as $f) {
    foreach ((new ReflectionFunction($f))->getParameters() as $p) {
        echo "$f ", $p;
        if ($p->isDefaultValueAvailable()) { echo ' => ', var_export($p->getDefaultValue(), true), ' const=', var_export($p->isDefaultValueConstant(), true); if ($p->isDefaultValueConstant()) echo ' ', $p->getDefaultValueConstantName(); }
        echo "\n";
    }
}
$p = (new ReflectionMethod('Pdo\Sqlite', 'openBlob'))->getParameters()[4];
echo $p, ' ', var_export($p->getDefaultValue(), true), ' ', $p->getDefaultValueConstantName(), "\n";
$a = ['x' => 1]; $x = 0; echo extract($a), $x, "\n";
$b = ['y' => 2]; $y = 5; echo extract($b, prefix: 'p'), $y, "\n";
function g() { return debug_backtrace(limit: 1); } echo count(g()), "\n";
class O { function m() { return debug_backtrace(); } } echo isset((new O)->m()[0]['object']) ? 'obj' : 'none', "\n";
$d = sys_get_temp_dir() . '/sdmk' . getmypid(); umask(0); mkdir($d); printf("%o\n", fileperms($d) & 0777); rmdir($d);
$q = msg_get_queue(0x5d0000 + getmypid() % 1000); $st = msg_stat_queue($q); printf("%o\n", $st['msg_perm.mode']); msg_remove_queue($q);
"#),
        r#"mkdir Parameter #0 [ <required> string $directory ]
mkdir Parameter #1 [ <optional> int $permissions = 0777 ] => 511 const=false
mkdir Parameter #2 [ <optional> bool $recursive = false ] => false const=false
mkdir Parameter #3 [ <optional> $context = null ] => NULL const=false
msg_get_queue Parameter #0 [ <required> int $key ]
msg_get_queue Parameter #1 [ <optional> int $permissions = 0666 ] => 438 const=false
sem_get Parameter #0 [ <required> int $key ]
sem_get Parameter #1 [ <optional> int $max_acquire = 1 ] => 1 const=false
sem_get Parameter #2 [ <optional> int $permissions = 0666 ] => 438 const=false
sem_get Parameter #3 [ <optional> bool $auto_release = true ] => true const=false
shm_attach Parameter #0 [ <required> int $key ]
shm_attach Parameter #1 [ <optional> ?int $size = null ] => NULL const=false
shm_attach Parameter #2 [ <optional> int $permissions = 0666 ] => 438 const=false
extract Parameter #0 [ <required> array &$array ]
extract Parameter #1 [ <optional> int $flags = EXTR_OVERWRITE ] => 0 const=true EXTR_OVERWRITE
extract Parameter #2 [ <optional> string $prefix = "" ] => '' const=false
debug_backtrace Parameter #0 [ <optional> int $options = DEBUG_BACKTRACE_PROVIDE_OBJECT ] => 1 const=true DEBUG_BACKTRACE_PROVIDE_OBJECT
debug_backtrace Parameter #1 [ <optional> int $limit = 0 ] => 0 const=false
Parameter #4 [ <optional> int $flags = Pdo\Sqlite::OPEN_READONLY ] 1 Pdo\Sqlite::OPEN_READONLY
11
12
1
obj
777
666
"#
    );
}

/// intl functions and methods (`Normalizer::FORM_C`, `IntlDateFormatter::FULL`, `ULOC_ACTUAL_LOCALE`, ...). Expected output: PHP 8.5 (ICU 78; with ICU 74.2 `IDNA_DEFAULT` is 0, as `idna_default` shows).
#[test]
fn intl() {
    // `IDNA_DEFAULT` is 0x30 from ICU 76, 0 before (ICU 74.2 here).
    let icu_major: u32 = run("<?php echo (int) INTL_ICU_VERSION;")
        .parse()
        .expect("ICU version");
    let idna_default = if icu_major < 76 { "0" } else { "48" };
    let expected = r#"normalizer_normalize Parameter #0 [ <required> string $string ]
normalizer_normalize Parameter #1 [ <optional> int $form = Normalizer::FORM_C ] => 16 const=true Normalizer::FORM_C
normalizer_is_normalized Parameter #0 [ <required> string $string ]
normalizer_is_normalized Parameter #1 [ <optional> int $form = Normalizer::FORM_C ] => 16 const=true Normalizer::FORM_C
normalizer_get_raw_decomposition Parameter #0 [ <required> string $string ]
normalizer_get_raw_decomposition Parameter #1 [ <optional> int $form = Normalizer::FORM_C ] => 16 const=true Normalizer::FORM_C
collator_sort Parameter #0 [ <required> Collator $object ]
collator_sort Parameter #1 [ <required> array &$array ]
collator_sort Parameter #2 [ <optional> int $flags = Collator::SORT_REGULAR ] => 0 const=true Collator::SORT_REGULAR
collator_asort Parameter #0 [ <required> Collator $object ]
collator_asort Parameter #1 [ <required> array &$array ]
collator_asort Parameter #2 [ <optional> int $flags = Collator::SORT_REGULAR ] => 0 const=true Collator::SORT_REGULAR
datefmt_create Parameter #0 [ <required> ?string $locale ]
datefmt_create Parameter #1 [ <optional> int $dateType = IntlDateFormatter::FULL ] => 0 const=true IntlDateFormatter::FULL
datefmt_create Parameter #2 [ <optional> int $timeType = IntlDateFormatter::FULL ] => 0 const=true IntlDateFormatter::FULL
datefmt_create Parameter #4 [ <optional> IntlCalendar|int|null $calendar = null ] => NULL const=false
datefmt_create Parameter #5 [ <optional> ?string $pattern = null ] => NULL const=false
datefmt_get_locale Parameter #0 [ <required> IntlDateFormatter $formatter ]
datefmt_get_locale Parameter #1 [ <optional> int $type = ULOC_ACTUAL_LOCALE ] => 0 const=true ULOC_ACTUAL_LOCALE
numfmt_format Parameter #0 [ <required> NumberFormatter $formatter ]
numfmt_format Parameter #1 [ <required> int|float $num ]
numfmt_format Parameter #2 [ <optional> int $type = NumberFormatter::TYPE_DEFAULT ] => 0 const=true NumberFormatter::TYPE_DEFAULT
numfmt_parse Parameter #0 [ <required> NumberFormatter $formatter ]
numfmt_parse Parameter #1 [ <required> string $string ]
numfmt_parse Parameter #2 [ <optional> int $type = NumberFormatter::TYPE_DOUBLE ] => 3 const=true NumberFormatter::TYPE_DOUBLE
numfmt_parse Parameter #3 [ <optional> &$offset = null ] => NULL const=false
numfmt_get_locale Parameter #0 [ <required> NumberFormatter $formatter ]
numfmt_get_locale Parameter #1 [ <optional> int $type = ULOC_ACTUAL_LOCALE ] => 0 const=true ULOC_ACTUAL_LOCALE
grapheme_extract Parameter #0 [ <required> string $haystack ]
grapheme_extract Parameter #1 [ <required> int $size ]
grapheme_extract Parameter #2 [ <optional> int $type = GRAPHEME_EXTR_COUNT ] => 0 const=true GRAPHEME_EXTR_COUNT
grapheme_extract Parameter #3 [ <optional> int $offset = 0 ] => 0 const=false
grapheme_extract Parameter #4 [ <optional> &$next = null ] => NULL const=false
idn_to_ascii Parameter #0 [ <required> string $domain ]
idn_to_ascii Parameter #1 [ <optional> int $flags = IDNA_DEFAULT ] => 48 const=true IDNA_DEFAULT
idn_to_ascii Parameter #2 [ <optional> int $variant = INTL_IDNA_VARIANT_UTS46 ] => 1 const=true INTL_IDNA_VARIANT_UTS46
idn_to_ascii Parameter #3 [ <optional> &$idna_info = null ] => NULL const=false
idn_to_utf8 Parameter #0 [ <required> string $domain ]
idn_to_utf8 Parameter #1 [ <optional> int $flags = IDNA_DEFAULT ] => 48 const=true IDNA_DEFAULT
idn_to_utf8 Parameter #2 [ <optional> int $variant = INTL_IDNA_VARIANT_UTS46 ] => 1 const=true INTL_IDNA_VARIANT_UTS46
idn_to_utf8 Parameter #3 [ <optional> &$idna_info = null ] => NULL const=false
intltz_get_display_name Parameter #1 [ <optional> bool $dst = false ] => false const=false
intltz_get_display_name Parameter #2 [ <optional> int $style = IntlTimeZone::DISPLAY_LONG ] => 2 const=true IntlTimeZone::DISPLAY_LONG
intltz_get_display_name Parameter #3 [ <optional> ?string $locale = null ] => NULL const=false
transliterator_create Parameter #0 [ <required> string $id ]
transliterator_create Parameter #1 [ <optional> int $direction = Transliterator::FORWARD ] => 0 const=true Transliterator::FORWARD
transliterator_create_from_rules Parameter #0 [ <required> string $rules ]
transliterator_create_from_rules Parameter #1 [ <optional> int $direction = Transliterator::FORWARD ] => 0 const=true Transliterator::FORWARD
Normalizer::normalize Parameter #0 [ <required> string $string ]
Normalizer::normalize Parameter #1 [ <optional> int $form = Normalizer::FORM_C ] => 16 const=true Normalizer::FORM_C
Collator::sort Parameter #0 [ <required> array &$array ]
Collator::sort Parameter #1 [ <optional> int $flags = Collator::SORT_REGULAR ] => 0 const=true Collator::SORT_REGULAR
IntlChar::charName Parameter #0 [ <required> string|int $codepoint ]
IntlChar::charName Parameter #1 [ <optional> int $type = IntlChar::UNICODE_CHAR_NAME ] => 0 const=true IntlChar::UNICODE_CHAR_NAME
IntlChar::foldCase Parameter #0 [ <required> string|int $codepoint ]
IntlChar::foldCase Parameter #1 [ <optional> int $options = IntlChar::FOLD_CASE_DEFAULT ] => 0 const=true IntlChar::FOLD_CASE_DEFAULT
IntlChar::getPropertyValueName Parameter #0 [ <required> int $property ]
IntlChar::getPropertyValueName Parameter #1 [ <required> int $value ]
IntlChar::getPropertyValueName Parameter #2 [ <optional> int $type = IntlChar::LONG_PROPERTY_NAME ] => 1 const=true IntlChar::LONG_PROPERTY_NAME
IntlDateFormatter::__construct Parameter #0 [ <required> ?string $locale ]
IntlDateFormatter::__construct Parameter #1 [ <optional> int $dateType = IntlDateFormatter::FULL ] => 0 const=true IntlDateFormatter::FULL
IntlDateFormatter::__construct Parameter #2 [ <optional> int $timeType = IntlDateFormatter::FULL ] => 0 const=true IntlDateFormatter::FULL
IntlDateFormatter::__construct Parameter #4 [ <optional> $calendar = null ] => NULL const=false
IntlDateFormatter::__construct Parameter #5 [ <optional> ?string $pattern = null ] => NULL const=false
IntlListFormatter::__construct Parameter #0 [ <required> string $locale ]
IntlListFormatter::__construct Parameter #1 [ <optional> int $type = IntlListFormatter::TYPE_AND ] => 0 const=true IntlListFormatter::TYPE_AND
IntlListFormatter::__construct Parameter #2 [ <optional> int $width = IntlListFormatter::WIDTH_WIDE ] => 0 const=true IntlListFormatter::WIDTH_WIDE
NumberFormatter::parse Parameter #0 [ <required> string $string ]
NumberFormatter::parse Parameter #1 [ <optional> int $type = NumberFormatter::TYPE_DOUBLE ] => 3 const=true NumberFormatter::TYPE_DOUBLE
NumberFormatter::parse Parameter #2 [ <optional> &$offset = null ] => NULL const=false
Transliterator::create Parameter #0 [ <required> string $id ]
Transliterator::create Parameter #1 [ <optional> int $direction = Transliterator::FORWARD ] => 0 const=true Transliterator::FORWARD
IntlTimeZone::getDisplayName Parameter #0 [ <optional> bool $dst = false ] => false const=false
IntlTimeZone::getDisplayName Parameter #1 [ <optional> int $style = IntlTimeZone::DISPLAY_LONG ] => 2 const=true IntlTimeZone::DISPLAY_LONG
IntlTimeZone::getDisplayName Parameter #2 [ <optional> ?string $locale = null ] => NULL const=false
string(2) "é"
bool(true)
string(22) "LATIN CAPITAL LETTER A"
string(1) "a"
string(16) "xn--bcher-kva.de"
string(10) "bücher.de"
float(1234.5)
string(4) "12.5"
string(5) "en_US"
a,b,C
string(3) "AOu"
string(3) "abc"
string(4) "1970"
"#
        .replace("=> 48 const=true IDNA_DEFAULT", &format!("=> {idna_default} const=true IDNA_DEFAULT"));
    assert_eq!(
        run(r#"<?php
$fs = ['normalizer_normalize', 'normalizer_is_normalized', 'normalizer_get_raw_decomposition', 'collator_sort', 'collator_asort', 'datefmt_create', 'datefmt_get_locale', 'numfmt_format', 'numfmt_parse', 'numfmt_get_locale', 'grapheme_extract', 'idn_to_ascii', 'idn_to_utf8', 'intltz_get_display_name', 'transliterator_create', 'transliterator_create_from_rules'];
$ms = [['Normalizer', 'normalize'], ['Collator', 'sort'], ['IntlChar', 'charName'], ['IntlChar', 'foldCase'], ['IntlChar', 'getPropertyValueName'], ['IntlDateFormatter', '__construct'], ['IntlListFormatter', '__construct'], ['NumberFormatter', 'parse'], ['Transliterator', 'create'], ['IntlTimeZone', 'getDisplayName']];
$show = function (ReflectionParameter $p, string $w) {
    if ($p->getName() === "timezone") return;
    echo "$w ", $p;
    if ($p->isDefaultValueAvailable()) { echo ' => ', var_export($p->getDefaultValue(), true), ' const=', var_export($p->isDefaultValueConstant(), true); if ($p->isDefaultValueConstant()) echo ' ', $p->getDefaultValueConstantName(); }
    echo "\n";
};
foreach ($fs as $f) foreach ((new ReflectionFunction($f))->getParameters() as $p) $show($p, $f);
foreach ($ms as [$c, $m]) foreach ((new ReflectionMethod($c, $m))->getParameters() as $p) $show($p, "$c::$m");
var_dump(Normalizer::normalize("e\u{301}"), normalizer_normalize("e\u{301}", form: Normalizer::FORM_C) === Normalizer::normalize("e\u{301}"));
var_dump(IntlChar::charName('A'), IntlChar::foldCase('A'), idn_to_ascii('bücher.de'), idn_to_utf8('xn--bcher-kva.de', variant: INTL_IDNA_VARIANT_UTS46));
$f = new NumberFormatter('en_US', NumberFormatter::DECIMAL); var_dump($f->parse('1,234.5'), $f->format(12.5), $f->getLocale());
$c = new Collator('en_US'); $a = ['b', 'a', 'C']; $c->sort($a); echo implode(',', $a), "\n";
$t = Transliterator::create('Latin-ASCII'); var_dump($t->transliterate('ÄÖü'));
var_dump(grapheme_extract('abcdef', 3), (new IntlDateFormatter('en_US', timezone: 'UTC', pattern: 'yyyy'))->format(0));
"#),
        expected
    );
}

/// The script of [`idna_default`].
const IDNA_DEFAULT_SRC: &str = r#"<?php
var_dump(IDNA_DEFAULT, idn_to_ascii("faß.de"), idn_to_ascii("faß.de", IDNA_DEFAULT), idn_to_ascii("faß.de", 0), idn_to_ascii("faß.de", variant: INTL_IDNA_VARIANT_UTS46), idn_to_utf8("xn--fa-hia.de"), idn_to_ascii("βόλος.com"), idn_to_ascii("a\u{200C}b.de"), idn_to_ascii("a\u{200C}b.de", 0));
var_dump(idn_to_ascii("faß.de", IDNA_DEFAULT, INTL_IDNA_VARIANT_UTS46, $info), $info);
"#;

/// `IDNA_DEFAULT` (ICU's `UIDNA_DEFAULT`, 0x30 since ICU 76) and the omitted `$flags` of `idn_to_ascii()`/`idn_to_utf8()`. Expected output: PHP 8.5 with ICU 78, and with ICU 74.2 (whose `UIDNA_DEFAULT` is 0: transitional processing).
#[test]
fn idna_default() {
    let icu_major: u32 = run("<?php echo (int) INTL_ICU_VERSION;")
        .parse()
        .expect("ICU version");
    if icu_major < 76 {
        assert_eq!(
            run(IDNA_DEFAULT_SRC),
            r#"int(0)
string(7) "fass.de"
string(7) "fass.de"
string(7) "fass.de"
string(7) "fass.de"
string(7) "faß.de"
string(16) "xn--nxasmq6b.com"
string(5) "ab.de"
string(5) "ab.de"
string(7) "fass.de"
array(3) {
  ["result"]=>
  string(7) "fass.de"
  ["isTransitionalDifferent"]=>
  bool(true)
  ["errors"]=>
  int(0)
}
"#
        );
        return;
    }
    assert_eq!(
        run(IDNA_DEFAULT_SRC),
        r#"int(48)
string(13) "xn--fa-hia.de"
string(13) "xn--fa-hia.de"
string(7) "fass.de"
string(13) "xn--fa-hia.de"
string(7) "faß.de"
string(16) "xn--nxasmm1c.com"
string(13) "xn--ab-j1t.de"
string(5) "ab.de"
string(13) "xn--fa-hia.de"
array(3) {
  ["result"]=>
  string(13) "xn--fa-hia.de"
  ["isTransitionalDifferent"]=>
  bool(true)
  ["errors"]=>
  int(0)
}
"#
    );
}

/// Parameter types that php-src declares and the builtins check
/// themselves (`@unchecked` in the signature): reflection shows them, and
/// a wrong argument still gets the builtin's own message.
/// `opcache_jit_blacklist()`'s `Closure` is enforced. Expected output:
/// PHP 8.5 with `opcache.enable_cli=1`.
#[test]
fn declared_types_of_builtins() {
    assert_eq!(
        run_with(
            &["-d", "opcache.enable_cli=1"],
            r#"<?php
$fs = ['array_map', 'array_merge', 'array_walk', 'array_walk_recursive', 'usort', 'uasort', 'uksort', 'get_parent_class', 'hash_equals', 'ini_set', 'ini_alter', 'mysqli_fetch_object', 'opcache_jit_blacklist', 'sodium_memzero', 'strtr', 'round'];
foreach ($fs as $f) foreach ((new ReflectionFunction($f))->getParameters() as $p) echo "$f ", $p, "\n";
foreach ([['BcMath\Number', 'add'], ['BcMath\Number', 'powmod'], ['Closure', 'fromCallable'], ['mysqli_result', 'fetch_object']] as [$c, $m])
    foreach ((new ReflectionMethod($c, $m))->getParameters() as $p) echo "$c::$m ", $p, "\n";
$t = function (callable $f) { try { var_dump($f()); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } };
$t(fn() => array_map(null, 5));
$t(fn() => array_map('strtoupper', ['a'], 3));
$t(fn() => array_merge([1], 'x'));
$t(function () { $a = [2, 1]; return usort($a, 'nope'); });
$t(function () { $a = [1]; return array_walk($a, 5); });
$t(fn() => strtr('abc', 5));
$t(fn() => strtr('abc', ['a' => 'x']));
$t(fn() => hash_equals(1, 'a'));
$t(fn() => hash_equals('a', 'a'));
$t(fn() => ini_set('precision', []));
$t(fn() => ini_set('precision', 10));
$t(fn() => Closure::fromCallable('nope'));
$t(fn() => (string) (new BcMath\Number('1'))->add('2'));
$t(fn() => (string) (new BcMath\Number('2'))->powmod(3, new BcMath\Number('5')));
$t(fn() => round(2.5, mode: RoundingMode::HalfEven));
$t(fn() => round(2.5, 0));
$t(fn() => round(2.5, mode: 'x'));
$t(fn() => get_parent_class(5));
$t(function () { $s = 5; sodium_memzero($s); return $s; });
$t(fn() => IntlCalendar::createInstance()->setTimeZone(5));
$t(fn() => IntlCalendar::createInstance()->setTimeZone([]));
$t(fn() => opcache_jit_blacklist(new stdClass));
"#
        ),
        r#"array_map Parameter #0 [ <required> ?callable $callback ]
array_map Parameter #1 [ <required> array $array ]
array_map Parameter #2 [ <optional> array ...$arrays ]
array_merge Parameter #0 [ <optional> array ...$arrays ]
array_walk Parameter #0 [ <required> object|array &$array ]
array_walk Parameter #1 [ <required> callable $callback ]
array_walk Parameter #2 [ <optional> mixed $arg = <default> ]
array_walk_recursive Parameter #0 [ <required> object|array &$array ]
array_walk_recursive Parameter #1 [ <required> callable $callback ]
array_walk_recursive Parameter #2 [ <optional> mixed $arg = <default> ]
usort Parameter #0 [ <required> array &$array ]
usort Parameter #1 [ <required> callable $callback ]
uasort Parameter #0 [ <required> array &$array ]
uasort Parameter #1 [ <required> callable $callback ]
uksort Parameter #0 [ <required> array &$array ]
uksort Parameter #1 [ <required> callable $callback ]
get_parent_class Parameter #0 [ <optional> object|string $object_or_class = <default> ]
hash_equals Parameter #0 [ <required> string $known_string ]
hash_equals Parameter #1 [ <required> string $user_string ]
ini_set Parameter #0 [ <required> string $option ]
ini_set Parameter #1 [ <required> string|int|float|bool|null $value ]
ini_alter Parameter #0 [ <required> string $option ]
ini_alter Parameter #1 [ <required> string|int|float|bool|null $value ]
mysqli_fetch_object Parameter #0 [ <required> mysqli_result $result ]
mysqli_fetch_object Parameter #1 [ <optional> string $class = "stdClass" ]
mysqli_fetch_object Parameter #2 [ <optional> array $constructor_args = [] ]
opcache_jit_blacklist Parameter #0 [ <required> Closure $closure ]
sodium_memzero Parameter #0 [ <required> string &$string ]
strtr Parameter #0 [ <required> string $string ]
strtr Parameter #1 [ <required> array|string $from ]
strtr Parameter #2 [ <optional> ?string $to = null ]
round Parameter #0 [ <required> int|float $num ]
round Parameter #1 [ <optional> int $precision = 0 ]
round Parameter #2 [ <optional> RoundingMode|int $mode = RoundingMode::HalfAwayFromZero ]
BcMath\Number::add Parameter #0 [ <required> BcMath\Number|string|int $num ]
BcMath\Number::add Parameter #1 [ <optional> ?int $scale = null ]
BcMath\Number::powmod Parameter #0 [ <required> BcMath\Number|string|int $exponent ]
BcMath\Number::powmod Parameter #1 [ <required> BcMath\Number|string|int $modulus ]
BcMath\Number::powmod Parameter #2 [ <optional> ?int $scale = null ]
Closure::fromCallable Parameter #0 [ <required> callable $callback ]
mysqli_result::fetch_object Parameter #0 [ <optional> string $class = "stdClass" ]
mysqli_result::fetch_object Parameter #1 [ <optional> array $constructor_args = [] ]
TypeError: array_map(): Argument #2 ($array) must be of type array, int given
TypeError: array_map(): Argument #3 must be of type array, int given
TypeError: array_merge(): Argument #2 must be of type array, string given
TypeError: usort(): Argument #2 ($callback) must be a valid callback, function "nope" not found or invalid function name
TypeError: array_walk(): Argument #2 ($callback) must be a valid callback, no array or string given
TypeError: strtr(): Argument #2 ($from) must be of type array, int given
string(3) "xbc"
TypeError: hash_equals(): Argument #1 ($known_string) must be of type string, int given
bool(true)
TypeError: ini_set(): Argument #2 ($value) must be of type string|int|float|bool|null
string(2) "14"
TypeError: Failed to create closure from callable: function "nope" not found or invalid function name
string(1) "3"
string(1) "3"
float(2)
float(3)
TypeError: round(): Argument #3 ($mode) must be of type RoundingMode|int, string given
TypeError: get_parent_class(): Argument #1 ($object_or_class) must be an object or a valid class name, int given
SodiumException: a PHP string is required
IntlException: IntlCalendar::setTimeZone(): No such time zone: "5"
TypeError: IntlCalendar::setTimeZone(): Argument #1 ($timezone) must be of type object|string|null, array given
TypeError: opcache_jit_blacklist(): Argument #1 ($closure) must be of type Closure, stdClass given
"#
    );
}

/// An omitted `$mode` of `round()` (stub default
/// `RoundingMode::HalfAwayFromZero`, an enum case) is applied by the
/// function: no case object, and so no object number, is made for a call
/// that does not name one; reflection still reads the case. Expected
/// output: PHP 8.5.
#[test]
fn an_omitted_enum_default_makes_no_object() {
    assert_eq!(
        run(r#"<?php
round(2.5, 0);
echo spl_object_id(new stdClass), "\n";
var_dump(round(2.5, 0), round(-2.5, 0), round(1.955, 2), round(2.5, precision: 0), round(2.5, mode: RoundingMode::HalfEven), round(2.5, 0, PHP_ROUND_HALF_EVEN));
echo spl_object_id(new stdClass), "\n";
$p = (new ReflectionFunction('round'))->getParameters()[2];
var_dump($p->getDefaultValue(), $p->isDefaultValueConstant(), $p->getDefaultValueConstantName());
echo spl_object_id(new stdClass), "\n";
"#),
        r#"1
float(3)
float(-3)
float(1.96)
float(3)
float(2)
float(2)
2
enum(RoundingMode::HalfAwayFromZero)
bool(true)
string(30) "RoundingMode::HalfAwayFromZero"
3
"#
    );
}
