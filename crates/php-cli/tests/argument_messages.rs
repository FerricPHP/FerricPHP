// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What builtin functions say about their arguments: names that are not
//! valid UTF-8 come out byte for byte (`%s` in C), the first bad argument is
//! the one reported (`ZEND_PARSE_PARAMETERS_START` parses in order), and a
//! few results that follow from the C library or from a sort. Expected
//! output from php8.5.

use std::process::Command;

/// The script's output; bytes from 0x7f on print as octal escapes there.
fn run(code: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .output()
        .expect("run the CLI");
    String::from_utf8(out.stdout).expect("the script escapes its output")
}

/// Class, function, property, constant and variable names with a byte that
/// is not UTF-8 (`#` in the script): in errors, warnings, traces,
/// reflection strings and the uncaught exception.
#[test]
fn names_of_any_bytes_in_engine_messages() {
    let code = r#"
set_error_handler(function ($n, $m) { echo "E$n $m\n"; return true; });
$src = <<<'X'
namespace N#;
interface I# {}
/** d# */ class K# implements I# {
  const C# = 1; public int $v# = 2; private $w#;
  public string $h# { get => __PROPERTY__ . ' ' . __METHOD__; }
  function m#(?self $a# = new K#): ?K# { return null; }
  function t#() { throw new \LogicException('m#'); }
}
enum E#: string { case A# = 'a#'; }
function f#(int $p#, K#|array $r# = []) { debug_print_backtrace(); }
$o = new K#;
foreach ([
  fn() => $o->h#, fn() => f#(1), fn() => f#('x'), fn() => f#(), fn() => f#(zz#: 1),
  fn() => $o->v# = 'x#', fn() => $o->w#, fn() => $o->u#, fn() => K#::$q#, fn() => K#::Q#,
  fn() => Q#, fn() => q#(), fn() => new Q#, fn() => $o->nope#(), fn() => $o + 1, fn() => (string) $o,
  fn() => $o->t#(), fn() => E#::from('z#'), fn() => $und#, fn() => ['a' => 1]['k#'],
  fn() => (string) (new \ReflectionFunction('N#\f#'))->getParameters()[1],
  fn() => (string) new \ReflectionProperty($o, 'v#'),
  fn() => (string) (new \ReflectionMethod($o, 'm#'))->getParameters()[0],
  fn() => (string) (new \ReflectionMethod($o, 'm#'))->getReturnType(),
  fn() => explode("\0", get_class(new class extends K# {}))[0],
  fn() => is_callable([$o, 'x#'], true, $n) . $n,
  fn() => eval('return $x# ->;'), fn() => eval('interface J# extends K# {}'),
  fn() => usort($o, 1), fn() => array_map('nn#', [1]), fn() => class_implements('Q#'),
  fn() => constant('Q#::C#'), fn() => unserialize('E:3:"Q#:":0:{}'),
] as $i => $f) {
  echo $i, ' ';
  try { echo $f(), "\n"; }
  catch (\Throwable $e) { echo get_class($e), ' ', $e->getMessage(), '|', explode("\n", $e->getTraceAsString())[0], "\n"; }
}
restore_error_handler();
trigger_error('w#', E_USER_WARNING);
$o->t#();
X;
ob_start(fn($s) => addcslashes($s, "\0\x7f..\xff"));
eval(str_replace('#', "\xe9", $src));
"#;
    assert_eq!(
        run(code),
        r#"0 h\351 N\351\K\351::$h\351::get
1 #0 Command line code(39) : eval()'d code(13): N\351\f\351(1)
#1 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:13}()
#2 Command line code(39): eval()

2 TypeError N\351\f\351(): Argument #1 ($p\351) must be of type int, string given, called in Command line code(39) : eval()'d code on line 13|#0 Command line code(39) : eval()'d code(13): N\351\f\351('x')
3 ArgumentCountError Too few arguments to function N\351\f\351(), 0 passed in Command line code(39) : eval()'d code on line 13 and at least 1 expected|#0 Command line code(39) : eval()'d code(13): N\351\f\351()
4 Error Unknown named parameter $zz\351|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:13}()
5 TypeError Cannot assign string to property N\351\K\351::$v\351 of type int|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:14}()
6 Error Cannot access private property N\351\K\351::$w\351|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:14}()
7 E2 Undefined property: N\351\K\351::$u\351

8 Error Access to undeclared static property N\351\K\351::$q\351|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:14}()
9 Error Undefined constant N\351\K\351::Q\351|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:14}()
10 Error Undefined constant "N\351\Q\351"|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:15}()
11 Error Call to undefined function N\351\q\351()|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:15}()
12 Error Class "N\351\Q\351" not found|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:15}()
13 Error Call to undefined method N\351\K\351::nope\351()|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:15}()
14 TypeError Unsupported operand types: N\351\K\351 + int|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:15}()
15 Error Object of class N\351\K\351 could not be converted to string|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:15}()
16 LogicException m\351|#0 Command line code(39) : eval()'d code(16): N\351\K\351->t\351()
17 ValueError "z\351" is not a valid backing value for enum N\351\E\351|#0 Command line code(39) : eval()'d code(16): N\351\E\351::from('z\xE9')
18 E2 Undefined variable $und\351

19 E2 Undefined array key "k\351"

20 Parameter #1 [ <optional> N\351\K\351|array $r\351 = [] ]
21 Property [ public int $v\351 = 2 ]

22 Parameter #0 [ <optional> ?N\351\K\351 $a\351 = new \N\351\K\351() ]
23 ?N\351\K\351
24 N\351\K\351@anonymous
25 1N\351\K\351::x\351
26 ParseError syntax error, unexpected token ";", expecting identifier or variable or "{" or "$"|#0 Command line code(39) : eval()'d code(28): {closure:Command line code(39) : eval()'d code:23}()
27 Error Interface "K\351" not found|#0 Command line code(39) : eval()'d code(23): eval()
28 TypeError usort(): Argument #1 ($array) must be of type array, N\351\K\351 given|#0 Command line code(39) : eval()'d code(24): usort(Object(N\351\K\351), 1)
29 TypeError array_map(): Argument #1 ($callback) must be a valid callback or null, function "nn\351" not found or invalid function name|#0 Command line code(39) : eval()'d code(24): array_map('nn\xE9', Array)
30 E2 class_implements(): Class Q\351 does not exist and could not be loaded

31 Error Class "Q\351" not found|#0 Command line code(39) : eval()'d code(25): constant('Q\xE9::C\xE9')
32 E2 unserialize(): Error at offset 9 of 14 bytes


Warning: w\351 in Command line code(39) : eval()'d code on line 32

Fatal error: Uncaught LogicException: m\351 in Command line code(39) : eval()'d code:7
Stack trace:
#0 Command line code(39) : eval()'d code(33): N\351\K\351->t\351()
#1 Command line code(39): eval()
#2 {main}
  thrown in Command line code(39) : eval()'d code on line 7
"#
    );
}

/// The same in the messages of extensions.
#[test]
fn names_of_any_bytes_in_function_messages() {
    let code = r#"
set_error_handler(function ($n, $m) { echo "E$n $m\n"; return true; });
ob_start(fn($s) => addcslashes($s, "\0\x7f..\xff"));
$c = "\xe9";
foreach ([
  fn() => sprintf("%$c", 1), fn() => pack($c, 1), fn() => unpack($c . 'k', 'a'),
  fn() => htmlspecialchars('a', ENT_QUOTES, "L$c"), fn() => mb_convert_encoding('a', "L$c"),
  fn() => mb_internal_encoding("L$c"), fn() => iconv('UTF-8', "L$c", 'a'),
  fn() => new DateTimeZone("Z$c"), fn() => new DateTime("z$c"), fn() => new DateInterval("P$c"),
  fn() => new ReflectionClass("C$c"), fn() => new ReflectionExtension("x$c"),
  fn() => stream_wrapper_unregister("a$c"), fn() => stream_filter_append(fopen('php://memory', 'r'), "a$c"),
  fn() => (new SplFileInfo("/n$c/f$c.e$c"))->getExtension(),
  fn() => session_module_name("x$c"),
] as $i => $f) {
  echo $i, ' ';
  try { var_dump($f()); }
  catch (Throwable $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; }
}
"#;
    assert_eq!(
        run(code),
        r#"0 ValueError Unknown format specifier "\351"
1 ValueError Type \351: unknown format code
2 ValueError Invalid format type \351
3 E2 htmlspecialchars(): Charset "L\351" is not supported, assuming UTF-8
string(1) "a"
4 ValueError mb_convert_encoding(): Argument #2 ($to_encoding) must be a valid encoding, "L\351" given
5 ValueError mb_internal_encoding(): Argument #1 ($encoding) must be a valid encoding, "L\351" given
6 E2 iconv(): Wrong encoding, conversion from "UTF-8" to "L\351" is not allowed
bool(false)
7 DateInvalidTimeZoneException DateTimeZone::__construct(): Unknown or bad timezone (Z\351)
8 DateMalformedStringException Failed to parse time string (z\351) at position 1 (\351): Unexpected character
9 DateMalformedIntervalStringException Unknown or bad format (P\351)
10 ReflectionException Class "C\351" does not exist
11 ReflectionException Extension "x\351" does not exist
12 E2 stream_wrapper_unregister(): Unable to unregister protocol a\351://
bool(false)
13 E2 stream_filter_append(): Unable to locate filter "a\351"
bool(false)
14 string(2) "e\351"
15 E2 session_module_name(): Session handler module "x\351" cannot be found
bool(false)
"#
    );
}

/// The same in the messages of `SQLite`, which name what the SQL text holds.
#[test]
#[ignore = "the engine keeps SQL text as UTF-8, so a byte that is not UTF-8 reads U+FFFD in its messages; TODO.md §F row 5"]
fn names_of_any_bytes_in_sqlite_messages() {
    let code = r#"
set_error_handler(function ($n, $m) { echo "E$n $m\n"; return true; });
ob_start(fn($s) => addcslashes($s, "\0\x7f..\xff"));
$c = "\xe9";
foreach ([
  fn() => (new PDO('sqlite::memory:'))->query("select nope$c"),
  fn() => (new SQLite3(':memory:'))->query("select nope$c"),
] as $i => $f) {
  echo $i, ' ';
  try { var_dump($f()); }
  catch (Throwable $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; }
}
"#;
    assert_eq!(
        run(code),
        r#"0 PDOException SQLSTATE[HY000]: General error: 1 no such column: nope\351
1 E2 SQLite3::query(): Unable to prepare statement: no such column: nope\351
bool(false)
"#
    );
}

/// A symbolic link and a command with such a byte, and the name the shell
/// goes by (`popen()` runs `sh -c`).
#[test]
fn paths_and_commands_of_any_bytes() {
    let code = r#"
$d = sys_get_temp_dir() . '/bytes' . getmypid(); mkdir("$d\xe9");
symlink("t\xe9", "$d\xe9/l"); file_put_contents("$d\xe9/a", 'x');
echo bin2hex((new SplFileInfo("$d\xe9/l"))->getLinkTarget()), "\n";
$p = popen("cat '$d\xe9/a'; printf '\\351' | od -An -tx1", 'r'); echo stream_get_contents($p), "\n"; pclose($p);
echo shell_exec('echo $0'); echo exec('echo $0'), "\n";
unlink("$d\xe9/l"); unlink("$d\xe9/a"); rmdir("$d\xe9");
"#;
    assert_eq!(
        run(code),
        r#"74e9
x e9

sh
sh
"#
    );
}

/// An array taken by reference and a stream are checked before the arguments
/// after them, with no deprecation of a later one first; `strtr()` with three
/// arguments checks `$from` before `$to`.
#[test]
fn the_first_bad_argument_is_reported() {
    let code = r#"
set_error_handler(function ($n, $m) { echo "E$n $m\n"; return true; });
function t($f, ...$a) { echo $f, ': '; try { var_dump($f(...$a)); } catch (Throwable $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; } }
$fh = fopen('php://memory', 'r+'); $r = [3, 1];
t('sort', 'x', 'y'); t('sort', 'x', null); t('krsort', 'x', []); t('sort', $r, 'y'); t('sort', $r, null);
t('array_splice', 'x', null, 'z'); t('array_splice', $r, null, 'z');
foreach (['fgets', 'fwrite', 'fseek', 'gzread', 'ftruncate', 'vfprintf', 'stream_socket_shutdown'] as $f) { t($f, 'x', [], 1); t($f, 'x', null, []); t($f, null, 'y', 1); }
t('fwrite', $fh, []); t('vfprintf', $fh, null, 'x');
t('strtr', 'a', [], []); t('strtr', 'a', [], 'b'); t('strtr', 'a', 'b', []); t('strtr', 'a', null, []); t('strtr', 'a', 'b', null); t('strtr', [], [], []); t('strtr', 'abc', 'ab', 'xy');
"#;
    assert_eq!(
        run(code),
        r#"sort: TypeError sort(): Argument #1 ($array) must be of type array, string given
sort: TypeError sort(): Argument #1 ($array) must be of type array, string given
krsort: TypeError krsort(): Argument #1 ($array) must be of type array, string given
sort: TypeError sort(): Argument #2 ($flags) must be of type int, string given
sort: E8192 sort(): Passing null to parameter #2 ($flags) of type int is deprecated
bool(true)
array_splice: TypeError array_splice(): Argument #1 ($array) must be of type array, string given
array_splice: E8192 array_splice(): Passing null to parameter #2 ($offset) of type int is deprecated
TypeError array_splice(): Argument #3 ($length) must be of type ?int, string given
fgets: ArgumentCountError fgets() expects at most 2 arguments, 3 given
fgets: ArgumentCountError fgets() expects at most 2 arguments, 3 given
fgets: ArgumentCountError fgets() expects at most 2 arguments, 3 given
fwrite: TypeError fwrite(): Argument #1 ($stream) must be of type resource, string given
fwrite: TypeError fwrite(): Argument #1 ($stream) must be of type resource, string given
fwrite: TypeError fwrite(): Argument #1 ($stream) must be of type resource, null given
fseek: TypeError fseek(): Argument #1 ($stream) must be of type resource, string given
fseek: TypeError fseek(): Argument #1 ($stream) must be of type resource, string given
fseek: TypeError fseek(): Argument #1 ($stream) must be of type resource, null given
gzread: ArgumentCountError gzread() expects exactly 2 arguments, 3 given
gzread: ArgumentCountError gzread() expects exactly 2 arguments, 3 given
gzread: ArgumentCountError gzread() expects exactly 2 arguments, 3 given
ftruncate: ArgumentCountError ftruncate() expects exactly 2 arguments, 3 given
ftruncate: ArgumentCountError ftruncate() expects exactly 2 arguments, 3 given
ftruncate: ArgumentCountError ftruncate() expects exactly 2 arguments, 3 given
vfprintf: TypeError vfprintf(): Argument #1 ($stream) must be of type resource, string given
vfprintf: TypeError vfprintf(): Argument #1 ($stream) must be of type resource, string given
vfprintf: TypeError vfprintf(): Argument #1 ($stream) must be of type resource, null given
stream_socket_shutdown: ArgumentCountError stream_socket_shutdown() expects exactly 2 arguments, 3 given
stream_socket_shutdown: ArgumentCountError stream_socket_shutdown() expects exactly 2 arguments, 3 given
stream_socket_shutdown: ArgumentCountError stream_socket_shutdown() expects exactly 2 arguments, 3 given
fwrite: TypeError fwrite(): Argument #2 ($data) must be of type string, array given
vfprintf: E8192 vfprintf(): Passing null to parameter #2 ($format) of type string is deprecated
TypeError vfprintf(): Argument #3 ($values) must be of type array, string given
strtr: TypeError strtr(): Argument #2 ($from) must be of type string, array given
strtr: TypeError strtr(): Argument #2 ($from) must be of type string, array given
strtr: TypeError strtr(): Argument #3 ($to) must be of type string, array given
strtr: E8192 strtr(): Passing null to parameter #2 ($from) of type array|string is deprecated
TypeError strtr(): Argument #3 ($to) must be of type string, array given
strtr: E8192 strtr(): Passing null to parameter #3 ($to) of type ?string is deprecated
string(1) "a"
strtr: TypeError strtr(): Argument #1 ($string) must be of type string, array given
strtr: string(3) "xyc"
"#
    );
}

/// `strcoll()` returns what the C library does, up to a NUL byte; a null or
/// fractional rounding mode is a deprecated integer; `array_intersect()` of
/// one array converts its values as the sort and the scan over it do. (8.6
/// deprecates `strcoll()`; left out.)
#[test]
fn values_from_the_c_library_and_from_a_sort() {
    let code = r#"
set_error_handler(function ($n, $m) { if (!str_contains($m, 'since 8.6')) echo "E$n $m\n"; return true; });
function t($f, ...$a) { echo $f, ': '; try { var_dump($f(...$a)); } catch (Throwable $e) { echo get_class($e), ' ', $e->getMessage(), "\n"; } }
t('strcoll', 'a', 'c'); t('strcoll', 'abc', 'abcd'); t('strcoll', '', 'z'); t('strcoll', "a\0b", "a\0c");
t('round', 1.5, 0, null); t('round', 1.5, 0, 2.5); t('round', 1.5, 0, 7.0); t('round', 1.5, 0, 'x'); t('round', 1.5, 0, []); t('round', 1.5, 0, true);
$f = 'array_intersect';
foreach ([[[1], [2]], [[1], [2], [3]], [[1]], [new stdClass, 1], [new stdClass], [1, null, 1.5]] as $a) { try { echo count($f($a)), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; } }
"#;
    assert_eq!(
        run(code),
        r#"strcoll: int(-2)
strcoll: int(-100)
strcoll: int(-122)
strcoll: int(0)
round: E8192 round(): Passing null to parameter #3 ($mode) of type RoundingMode|int is deprecated
ValueError round(): Argument #3 ($mode) must be a valid rounding mode (RoundingMode::*)
round: E8192 Implicit conversion from float 2.5 to int loses precision
float(1)
round: float(1)
round: TypeError round(): Argument #3 ($mode) must be of type RoundingMode|int, string given
round: TypeError round(): Argument #3 ($mode) must be of type RoundingMode|int, array given
round: float(2)
E2 Array to string conversion
E2 Array to string conversion
E2 Array to string conversion
E2 Array to string conversion
2
E2 Array to string conversion
E2 Array to string conversion
E2 Array to string conversion
E2 Array to string conversion
E2 Array to string conversion
E2 Array to string conversion
E2 Array to string conversion
E2 Array to string conversion
3
1
Object of class stdClass could not be converted to string
1
3
"#
    );
}

/// `current()` and the like of an object work on its properties
/// (`get_properties`), not on what `(array)` gives of an `ArrayObject`;
/// and the directory functions take a resource or null.
#[test]
fn pointer_functions_of_objects_and_directory_handles() {
    let code = r#"
error_reporting(E_ALL & ~E_DEPRECATED);
class P { public $a = 1; protected $b = 2; private $c = 3; }
class AO extends ArrayObject { public $own = 'mine'; public $two = 2; }
$dyn = new ArrayObject([1, 2]); $dyn->d = 'dynamic';
foreach ([new ArrayObject([1, 2]), new ArrayIterator(['k' => 1]), new AO([7, 8]), $dyn, new ArrayObject(new P), new SplObjectStorage, new SplDoublyLinkedList, SplFixedArray::fromArray([5, 6]), new P, new DateTimeZone('UTC'), fn() => 1] as $o) {
  $r = [];
  foreach (['current', 'key', 'next', 'key', 'end', 'prev', 'reset'] as $f) $r[] = $f($o);
  echo get_class($o), ' ', json_encode($r), "\n";
}
foreach (['rewinddir', 'readdir', 'closedir'] as $f) foreach (['x', 1, []] as $v) { try { $f($v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
"#;
    assert_eq!(
        run(code),
        r#"ArrayObject [false,null,false,null,false,false,false]
ArrayIterator [false,null,false,null,false,false,false]
AO ["mine","own",2,"two",2,"mine","mine"]
ArrayObject ["dynamic","d",false,null,"dynamic",false,"dynamic"]
ArrayObject [false,null,false,null,false,false,false]
SplObjectStorage [false,null,false,null,false,false,false]
SplDoublyLinkedList [false,null,false,null,false,false,false]
SplFixedArray [false,null,false,null,false,false,false]
P [1,"a",2,"\u0000*\u0000b",3,2,1]
DateTimeZone [false,null,false,null,false,false,false]
Closure [false,null,false,null,false,false,false]
rewinddir(): Argument #1 ($dir_handle) must be of type resource or null, string given
rewinddir(): Argument #1 ($dir_handle) must be of type resource or null, int given
rewinddir(): Argument #1 ($dir_handle) must be of type resource or null, array given
readdir(): Argument #1 ($dir_handle) must be of type resource or null, string given
readdir(): Argument #1 ($dir_handle) must be of type resource or null, int given
readdir(): Argument #1 ($dir_handle) must be of type resource or null, array given
closedir(): Argument #1 ($dir_handle) must be of type resource or null, string given
closedir(): Argument #1 ($dir_handle) must be of type resource or null, int given
closedir(): Argument #1 ($dir_handle) must be of type resource or null, array given
"#
    );
}

/// A function name with a byte that is not UTF-8 in the trace text the
/// engine formats itself: `debug_print_backtrace()` and the stack trace of a
/// fatal error (`zend_trace_to_string`), byte for byte (not U+FFFD).
#[test]
fn names_of_any_bytes_in_formatted_traces() {
    let code = "eval(\"function f\\xe9(\\$a) { debug_print_backtrace(); \\$x = str_repeat('y', 1 << 22); \\$s = []; while (true) { \\$s[] = \\$x . count(\\$s); } }\"); \"f\\xe9\"(1);";
    let out = Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=16M", "-r", code])
        .output()
        .expect("run the CLI");
    let line = b"#0 Command line code(1): f\xe9(1)\n";
    let mut want = line.to_vec();
    want.extend_from_slice(
        b"\nFatal error: Allowed memory size of 16777216 bytes exhausted (tried to allocate 4198400 bytes) in Command line code(1) : eval()'d code on line 1\nStack trace:\n",
    );
    want.extend_from_slice(line);
    want.extend_from_slice(b"#1 {main}\n");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&want)
    );
    assert_eq!(out.stdout, want);
}
