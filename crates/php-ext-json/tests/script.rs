// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! End-to-end tests: PHP scripts run on a VM with the `json` extension.

#![allow(clippy::needless_raw_string_hashes)]

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use php_vm::ext::Extension;
use php_vm::{Vm, VmOptions};

/// A `Write` sink shared with the test.
#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn run(code: &str) -> String {
    run_configured(code, |_| {})
}

fn run_configured(code: &str, configure: impl FnOnce(&mut Vm)) -> String {
    // First thing on the thread, before the VM exists: the thread's
    // allocations, limit and pending violation are its own pool
    // allocator's, not the process-shared `GLOBAL` one, so tests mounted
    // beside the rest of the suite cannot contaminate each other.
    let _attached = php_memlimit::attach_thread().expect("a free memlimit slot");
    let sink = Sink::default();
    let ext = php_ext_json::Json;
    let exts: [&dyn Extension; 1] = [&ext];
    let mut vm = Vm::with_extensions(&VmOptions::default(), Box::new(sink.clone()), &exts);
    configure(&mut vm);
    vm.run_script(format!("<?php {code}").as_bytes(), "test.php");
    drop(vm);
    let out = sink.0.borrow().clone();
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn encode_flags_and_constants() {
    let out = run(
        r#"echo json_encode(["a" => 1, "b" => [1.0, "é/<"]], JSON_PRESERVE_ZERO_FRACTION | JSON_UNESCAPED_SLASHES | JSON_HEX_TAG);"#,
    );
    assert_eq!(out, r#"{"a":1,"b":[1.0,"\u00e9/\u003C"]}"#);
}

#[test]
fn decode_objects_and_last_error() {
    let out = run(r#"$o = json_decode('{"x":{"y":[1,2]},"":3}');
        echo $o->x->y[1], $o->{""}, json_last_error(), '|';
        var_dump(json_decode('[1', true), json_last_error(), json_last_error_msg());"#);
    assert_eq!(
        out,
        "230|NULL\nint(4)\nstring(30) \"Syntax error near location 1:3\"\n"
    );
}

#[test]
fn throw_on_error_uses_json_exception_with_code() {
    let out = run(
        r#"try { json_decode("{", false, 512, JSON_THROW_ON_ERROR); }
        catch (JsonException $e) { echo get_class($e), ':', $e->getCode(), ':', $e->getMessage(), ':', $e instanceof Exception ? 'E' : '-'; }"#,
    );
    assert_eq!(out, "JsonException:4:Syntax error near location 1:2:E");
}

#[test]
fn value_errors_for_depth() {
    let out = run(
        r#"try { json_decode("1", false, 0); } catch (ValueError $e) { echo $e->getMessage(), '|'; }
        try { json_validate("1", 1, 5); } catch (ValueError $e) { echo $e->getMessage(); }"#,
    );
    assert_eq!(
        out,
        "json_decode(): Argument #3 ($depth) must be greater than 0|json_validate(): Argument #3 ($flags) must be a valid flag (allowed flags: JSON_INVALID_UTF8_IGNORE)"
    );
}

#[test]
fn json_serializable_and_enums() {
    let out = run(
        r#"class P implements JsonSerializable { function __construct(private $v) {} function jsonSerialize(): mixed { return ['v' => $this->v]; } }
        enum S: string { case A = 'a'; }
        class Q { public $pub = 1; protected $pro = 2; private $pri = 3; }
        echo json_encode([new P(5), S::A, new Q]);"#,
    );
    assert_eq!(out, r#"[{"v":5},"a",{"pub":1}]"#);
}

#[test]
fn hooked_properties_use_get_hooks() {
    let out = run(
        r#"class C { public $a = 1; public $h { get => 5; } public $v { set { } } }
        echo json_encode(new C);"#,
    );
    assert_eq!(out, r#"{"a":1,"h":5}"#);
}

#[test]
fn lazy_objects_with_hooks_are_initialized() {
    let out = run(r#"#[AllowDynamicProperties]
        class C {
            public int $a;
            public int $b { get => $this->b * 10; set(int $v) { $this->b = $v; } }
            public int $c { get => $this->a + 1; }
            protected int $p = 7;
            private int $q { get => 8; }
            public function __construct() { echo 'ctor|'; $this->a = 1; $this->b = 2; $this->d = 4; }
        }
        $r = new ReflectionClass(C::class);
        $g = $r->newLazyGhost(function ($o) { echo 'ghost|'; $o->__construct(); });
        echo json_encode($g), '|';
        $p = $r->newLazyProxy(function ($o) { echo 'proxy|'; return new C; });
        echo json_encode($p), '|';
        echo json_encode($p);"#);
    assert_eq!(
        out,
        r#"ghost|ctor|{"a":1,"b":20,"c":2,"d":4}|proxy|ctor|{"a":1,"b":20,"c":2,"d":4}|{"a":1,"b":20,"c":2,"d":4}"#
    );
}

#[test]
fn lazy_initializer_exception_aborts_encoding() {
    let out = run(r#"class C { public $b = 0; public $a { get => $this->b; } }
        $o = (new ReflectionClass(C::class))->newLazyProxy(function () { throw new Exception('init'); });
        try { var_dump(json_encode($o)); } catch (Exception $e) { echo get_class($e), ':', $e->getMessage(); }"#);
    assert_eq!(out, "Exception:init");
}

#[test]
fn hooked_non_public_and_uninitialized_properties_are_absent() {
    let out = run(r#"class C {
            public int $u;
            public $a = 1 { get => $this->a + 1; set { $this->a = $value; } }
            protected $b { get => 3; }
            private $c { get => 4; }
            public function enc() { return json_encode($this); }
        }
        echo json_encode(new C), (new C)->enc();"#);
    assert_eq!(out, r#"{"a":2}{"a":2}"#);
}

#[test]
fn recursion_is_detected() {
    let out = run(r#"$a = ['x' => 1]; $a['self'] = &$a;
        var_dump(json_encode($a), json_last_error_msg());
        echo json_encode($a, JSON_PARTIAL_OUTPUT_ON_ERROR);"#);
    assert_eq!(
        out,
        "bool(false)\nstring(18) \"Recursion detected\"\n{\"x\":1,\"self\":null}"
    );
}

#[test]
fn native_stack_exhaustion_is_a_json_depth_error() {
    // A declared 512 KiB stack (the budget is what is left after a
    // quarter-MiB guard and the reservation) on a real thread far larger:
    // compiling and running the script fit, while encoding 3000 nested
    // arrays (within the depth argument) passes the budget long before the
    // real stack ends. A size of 0 means "unknown" (the VM takes the OS
    // thread's), and a tiny one stops the compiler first.
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(|| {
            let out = run_configured(
                r#"$a = 1;
                for ($i = 0; $i < 3000; $i++) { $a = [$a]; }
                echo json_encode(1), '|';
                var_dump(json_encode($a, 0, 4000), json_last_error(), json_last_error_msg());
                json_decode("\xFF");
                try { json_encode($a, JSON_THROW_ON_ERROR, 4000); }
                catch (JsonException $e) { echo $e->getCode(), ':', $e->getMessage(), '|', json_last_error(), '|'; }
                echo json_last_error();"#,
                |vm| vm.set_native_stack_size(512 << 10),
            );
            assert_eq!(
                out,
                "1|bool(false)\nint(1)\nstring(28) \"Maximum stack depth exceeded\"\n1:Maximum stack depth exceeded|5|5"
            );
        })
        .expect("spawn")
        .join()
        .expect("join");
}

#[test]
fn native_stack_allows_encoding_beyond_default_nesting_limit() {
    const STACK_SIZE: usize = 256 << 20;
    std::thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(|| {
            let out = run_configured(
                r#"$a = 1;
                for ($i = 0; $i < 3001; $i++) { $a = [$a]; }
                echo json_encode($a, 0, 4000), '|', json_last_error();"#,
                |vm| vm.set_native_stack_size(STACK_SIZE),
            );
            assert_eq!(out, format!("{}1{}|0", "[".repeat(3001), "]".repeat(3001)));
        })
        .expect("spawn")
        .join()
        .expect("JSON stack thread");
}

/// `json_encode()` asks its host for room only when the output grows,
/// and writes integers without `to_string()`: every flag that changes
/// what is written, integer extremes and keys, floats, escapes and
/// Unicode, invalid UTF-8 with and without partial output or
/// substitution, the depth error, and outputs long enough to grow the
/// buffer many times. Expected output: php-src's (PHP 8.4 CLI).
#[test]
fn encoded_output_and_growth() {
    let out = run(
        r#"$o = new stdClass; $o->{'0'} = 'zero'; $o->b = [PHP_INT_MIN, PHP_INT_MAX, -1, 0, 1.5, -0.0, 1e25];
$a = [1 => 'a', 5 => "q\"/\\\n\t<>&'é\u{2028}😀", 'k' => [], 'e' => new stdClass, 'n' => null, 't' => true, 'o' => $o, 'nums' => ['12', '-3', '1.5e3', 'x1']];
foreach ([0, JSON_PRETTY_PRINT, JSON_FORCE_OBJECT, JSON_NUMERIC_CHECK, JSON_HEX_TAG | JSON_HEX_AMP | JSON_HEX_APOS | JSON_HEX_QUOT | JSON_UNESCAPED_SLASHES, JSON_UNESCAPED_UNICODE, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_LINE_TERMINATORS] as $f) { echo json_encode($a, $f), "\n"; }
var_dump(json_encode(["bad\xff", 'ok'], JSON_PARTIAL_OUTPUT_ON_ERROR), json_last_error_msg(), json_encode("bad\xff"), json_encode(["x\xffy"], JSON_INVALID_UTF8_SUBSTITUTE), json_encode([[[1]]], 0, 2), json_last_error_msg());
echo strlen(json_encode((function () { $r = []; for ($i = 1; $i <= 5000; $i++) { $r[] = $i; } return $r; })())), ' ', strlen(json_encode((function () { $s = ''; for ($i = 0; $i < 3000; $i++) { $s .= 'ab"c'; } return $s; })())), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"{"1":"a","5":"q\"\/\\\n\t<>&'\u00e9\u2028\ud83d\ude00","k":[],"e":{},"n":null,"t":true,"o":{"0":"zero","b":[-9223372036854775808,9223372036854775807,-1,0,1.5,-0,1.0e+25]},"nums":["12","-3","1.5e3","x1"]}
{
    "1": "a",
    "5": "q\"\/\\\n\t<>&'\u00e9\u2028\ud83d\ude00",
    "k": [],
    "e": {},
    "n": null,
    "t": true,
    "o": {
        "0": "zero",
        "b": [
            -9223372036854775808,
            9223372036854775807,
            -1,
            0,
            1.5,
            -0,
            1.0e+25
        ]
    },
    "nums": [
        "12",
        "-3",
        "1.5e3",
        "x1"
    ]
}
{"1":"a","5":"q\"\/\\\n\t<>&'\u00e9\u2028\ud83d\ude00","k":{},"e":{},"n":null,"t":true,"o":{"0":"zero","b":{"0":-9223372036854775808,"1":9223372036854775807,"2":-1,"3":0,"4":1.5,"5":-0,"6":1.0e+25}},"nums":{"0":"12","1":"-3","2":"1.5e3","3":"x1"}}
{"1":"a","5":"q\"\/\\\n\t<>&'\u00e9\u2028\ud83d\ude00","k":[],"e":{},"n":null,"t":true,"o":{"0":"zero","b":[-9223372036854775808,9223372036854775807,-1,0,1.5,-0,1.0e+25]},"nums":[12,-3,1500,"x1"]}
{"1":"a","5":"q\u0022/\\\n\t\u003C\u003E\u0026\u0027\u00e9\u2028\ud83d\ude00","k":[],"e":{},"n":null,"t":true,"o":{"0":"zero","b":[-9223372036854775808,9223372036854775807,-1,0,1.5,-0,1.0e+25]},"nums":["12","-3","1.5e3","x1"]}
{"1":"a","5":"q\"\/\\\n\t<>&'é\u2028😀","k":[],"e":{},"n":null,"t":true,"o":{"0":"zero","b":[-9223372036854775808,9223372036854775807,-1,0,1.5,-0,1.0e+25]},"nums":["12","-3","1.5e3","x1"]}
{"1":"a","5":"q\"\/\\\n\t<>&'é 😀","k":[],"e":{},"n":null,"t":true,"o":{"0":"zero","b":[-9223372036854775808,9223372036854775807,-1,0,1.5,-0,1.0e+25]},"nums":["12","-3","1.5e3","x1"]}
string(11) "[null,"ok"]"
string(56) "Malformed UTF-8 characters, possibly incorrectly encoded"
bool(false)
string(12) "["x\ufffdy"]"
bool(false)
string(28) "Maximum stack depth exceeded"
23894 15002
"#
    );
}

#[test]
fn throw_on_error_leaf_preserves_last_error_and_trace() {
    let out = run(r#"
        json_decode("[");
        echo json_last_error(), "|", json_encode(["a" => 1, "b" => "hello world 1234567890"], JSON_THROW_ON_ERROR), "|", json_last_error(), "|";
        try {
            json_encode("bad\xff", JSON_THROW_ON_ERROR);
        } catch (JsonException $e) {
            $trace = $e->getTrace();
            echo $e->getCode(), ":", $e->getMessage(), ":", $trace[0]["function"], "|", json_last_error(), "|";
        }
        echo json_encode(["ok" => true]), "|", json_last_error();
    "#);
    assert_eq!(
        out,
        r#"4|{"a":1,"b":"hello world 1234567890"}|4|5:Malformed UTF-8 characters, possibly incorrectly encoded:json_encode|4|{"ok":true}|0"#
    );
}

#[test]
fn plain_stdclass_and_dto_fast_path_matches_php85() {
    let out = run(r#"
        class PlainDto {
            public int $id = 42;
            public string $name = "Alice/Bob";
            protected string $secret = "no";
            private int $priv = 99;
            public int $uninit;
            public ?string $opt = null;
        }
        #[AllowDynamicProperties]
        class DynDto {
            public int $a = 1;
            private int $x = 2;
        }
        class WithDebug {
            public int $v = 7;
            public function __debugInfo(): array { return ["debug" => 1]; }
        }
        $std = new stdClass();
        $std->k = "val";
        $std->{0} = "zero";
        $std->{""} = "empty";
        $std->nested = new PlainDto();
        $shared = new stdClass();
        $shared->s = 1;
        $std->pair = [$shared, $shared];
        $dyn = new DynDto();
        $dyn->extra = "hi";
        $nul = (object)["\0hidden" => 1, "visible" => 2];
        echo json_encode(new stdClass()), "|", json_encode($std), "|", json_encode($dyn), "|", json_encode($nul), "|", json_encode(new WithDebug());
    "#);
    assert_eq!(
        out,
        r#"{}|{"k":"val","0":"zero","":"empty","nested":{"id":42,"name":"Alice\/Bob","opt":null},"pair":[{"s":1},{"s":1}]}|{"a":1,"extra":"hi"}|{"visible":2}|{"v":7}"#
    );
}

#[test]
fn plain_object_cycles_and_nested_outer_guard_detect_recursion() {
    let out = run(r#"
        $c1 = new stdClass();
        $c1->self = $c1;
        $c3a = new stdClass();
        $c3b = new stdClass();
        $c3a->b = $c3b;
        $c3b->a = $c3a;
        var_dump(json_encode($c1), json_last_error(), json_encode($c3a), json_last_error());
        class OuterDto { public $inner; }
        class InnerSer implements JsonSerializable {
            public $parent;
            public function jsonSerialize(): mixed {
                $this->parent->inner = null;
                return [json_encode($this->parent), json_last_error()];
            }
        }
        $outer = new OuterDto();
        $outer->inner = new InnerSer();
        $outer->inner->parent = $outer;
        echo json_encode($outer);
        $c1->self = null;
        $c3a->b = null;
        $c3b->a = null;
    "#);
    assert_eq!(
        out,
        "bool(false)\nint(6)\nbool(false)\nint(6)\n{\"inner\":[false,6]}"
    );
}

#[test]
fn large_payloads_line_terminators_and_float_precisions() {
    let out = run(r#"
        $big = str_repeat("hello/world\"test", 2000);
        echo strlen(json_encode($big)), "|", strlen(json_encode($big, JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR)), "|";
        $lt = str_repeat("é", 15) . "\u{2028}" . str_repeat("€", 10) . "\u{2029}end";
        echo json_encode($lt, JSON_UNESCAPED_UNICODE), "|", json_encode($lt, JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_LINE_TERMINATORS), "\n";
        ini_set("serialize_precision", "-1");
        echo json_encode([0.0, -0.0, 1.0, 1.5, 1e20, 1e-5], JSON_PRESERVE_ZERO_FRACTION), "|";
        ini_set("serialize_precision", "0");
        echo json_encode([0.0, -0.0, 1.0, 1.5, 0.1], JSON_PRESERVE_ZERO_FRACTION);
    "#);
    assert_eq!(
        out,
        "36002|34002|\"ééééééééééééééé\\u2028€€€€€€€€€€\\u2029end\"|\"ééééééééééééééé\u{2028}€€€€€€€€€€\u{2029}end\"\n[0.0,-0.0,1.0,1.5,1.0e+20,1.0e-5]|[0.0e+0,-0.0e+0,1.0e+0,2.0e+0,0.1]"
    );
}
