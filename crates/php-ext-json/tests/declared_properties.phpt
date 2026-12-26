--TEST--
json_encode() reads the declared properties one by one: what a jsonSerialize() changes in a later one is seen
--EXTENSIONS--
json
--FILE--
<?php
class S implements JsonSerializable { function __construct(public $o, public $how) {} function jsonSerialize(): mixed { ($this->how)($this->o); return 's'; } }
class P { public $a = 1; public $s; public $z = 'last'; protected $p = 2; private $q = 3; public int $u; public $n = '12'; }
foreach (['change' => function ($o) { $o->z = 'changed'; }, 'unset' => function ($o) { unset($o->z); }, 'init' => function ($o) { $o->u = 5; }, 'dyn' => function ($o) { @$o->d = 6; }] as $k => $f) {
  $p = new P; $p->s = new S($p, $f); echo $k, ' ', json_encode($p), ' ', json_encode($p, JSON_NUMERIC_CHECK), "\n";
}
$p = new P; $p->s = $p; var_dump(json_encode($p), json_last_error_msg(), json_encode($p, JSON_PARTIAL_OUTPUT_ON_ERROR));
$p = new P; $p->s = [new P, new stdClass, (object) ['x' => 1]]; echo json_encode($p, JSON_PRETTY_PRINT), "\n";
var_dump(json_encode($p, 0, 2), json_last_error_msg(), json_encode($p, JSON_PARTIAL_OUTPUT_ON_ERROR, 2));
class E1 { private $x = 1; } echo json_encode([new E1, new E1], JSON_PRETTY_PRINT), json_encode(new E1), "\n";
$p = new P; $p->a = "\xff"; var_dump(json_encode($p), json_last_error_msg(), json_encode($p, JSON_PARTIAL_OUTPUT_ON_ERROR));
class R { public $r; public readonly int $c; function __construct() { $this->c = 4; } } $r = new R; $v = [1]; $r->r = &$v; echo json_encode($r), "\n";
$p = new P; unset($p->a); echo json_encode($p); $p->a = 9; echo json_encode($p), "\n"; (array) $p; foreach ($p as $k => &$vv) { $vv = 7; } unset($vv); echo json_encode($p), "\n";
?>
--EXPECT--
change {"a":1,"s":"s","z":"changed","n":"12"} {"a":1,"s":"s","z":"changed","n":12}
unset {"a":1,"s":"s","n":"12"} {"a":1,"s":"s","n":12}
init {"a":1,"s":"s","z":"last","u":5,"n":"12"} {"a":1,"s":"s","z":"last","u":5,"n":12}
dyn {"a":1,"s":"s","z":"last","n":"12"} {"a":1,"s":"s","z":"last","n":12,"d":6}
bool(false)
string(18) "Recursion detected"
string(36) "{"a":1,"s":null,"z":"last","n":"12"}"
{
    "a": 1,
    "s": [
        {
            "a": 1,
            "s": null,
            "z": "last",
            "n": "12"
        },
        {},
        {
            "x": 1
        }
    ],
    "z": "last",
    "n": "12"
}
bool(false)
string(28) "Maximum stack depth exceeded"
string(81) "{"a":1,"s":[{"a":1,"s":null,"z":"last","n":"12"},{},{"x":1}],"z":"last","n":"12"}"
[
    {},
    {}
]{}
bool(false)
string(56) "Malformed UTF-8 characters, possibly incorrectly encoded"
string(39) "{"a":null,"s":null,"z":"last","n":"12"}"
{"r":[1],"c":4}
{"s":null,"z":"last","n":"12"}{"a":9,"s":null,"z":"last","n":"12"}
{"a":7,"s":7,"z":7,"n":7}
