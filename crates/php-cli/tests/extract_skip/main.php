<?php
// extract($array, EXTR_SKIP): what is set stays, the rest is added.
function show(string $label, array $vars): void {
    ksort($vars);
    echo $label, ': ', json_encode($vars), "\n";
}

function basic(): void {
    $a = 'kept';
    $n = null;
    $data = ['a' => 1, 'b' => 2, 'n' => 3, 'c' => [1, 2], 5 => 'int key', '1x' => 'bad', 'x y' => 'bad', '' => 'empty'];
    var_dump(extract($data, EXTR_SKIP));
    show('basic', get_defined_vars());
    // A second time: everything is set now.
    var_dump(extract($data, EXTR_SKIP));
    var_dump($a, $n, $b, $c);
}
basic();

function unset_cv(): void {
    // Compiled variables that are not set yet, and one that was unset.
    $u = 1;
    unset($u);
    var_dump(extract(['later' => 'L', 'u' => 'U', 'dyn' => 'D'], EXTR_SKIP));
    var_dump($u);
    $later ??= 'not this';
    var_dump($later, $dyn);
}
unset_cv();

function this_and_globals(): void {
    var_dump(extract(['this' => 1, 'GLOBALS' => 2, 'ok' => 3], EXTR_SKIP));
    var_dump($ok, isset($this), array_key_exists('GLOBALS', get_defined_vars()));
}
this_and_globals();

class C {
    public $p = 'prop';
    function m(): void {
        var_dump(extract(['this' => 'no', 'p' => 'local'], EXTR_SKIP));
        var_dump($this->p, $p, $this instanceof C);
    }
}
(new C)->m();

function copies(): void {
    $x = 1;
    $src = ['r' => &$x, 'arr' => [1], 'obj' => new stdClass];
    var_dump(extract($src, EXTR_SKIP));
    $r = 2;         // a copy: $x stays
    $arr[] = 2;     // separated
    $obj->v = 1;    // the same object
    var_dump($x, $src['arr'], $src['obj']);
}
copies();

function by_reference_arg(): void {
    $data = ['q' => 1];
    $ref = &$data;
    var_dump(extract($ref, EXTR_SKIP), $q);
    $q = 2;
    var_dump($data);
}
by_reference_arg();

function own_array(): void {
    // The array being extracted is itself a variable of the table.
    $data = ['data' => 'self', 'z' => 1];
    var_dump(extract($data, EXTR_SKIP));
    var_dump($data, $z);
}
own_array();

function packed(): void {
    var_dump(extract([1, 2, 3], EXTR_SKIP), extract([], EXTR_SKIP));
    show('packed', get_defined_vars());
}
packed();

function with_prefix(): void {
    $a = 0;
    var_dump(extract(['a' => 1, 'b' => 2], EXTR_SKIP, ''));
    var_dump(extract(['a' => 1, 'e' => 2], EXTR_SKIP, 'pre'));
    show('prefix', get_defined_vars());
    try {
        extract(['a' => 1], EXTR_SKIP, '1bad');
    } catch (ValueError $e) {
        echo get_class($e), ': ', $e->getMessage(), "\n";
    }
}
with_prefix();

function template(array $__data): string {
    // As a template engine does it.
    $__path = 'view';
    extract($__data, EXTR_SKIP);
    return "$__path $title $count";
}
var_dump(template(['title' => 'T', 'count' => 3, '__path' => 'overridden?']));

function typed(int $i = 0): void {
    var_dump(extract(['i' => 'str', 'j' => 'str'], EXTR_SKIP), $i, $j);
}
typed();

// The global scope.
$g1 = 'global';
var_dump(extract(['g1' => 'no', 'g2' => 'yes', 'argc' => 'no'], EXTR_SKIP));
var_dump($g1, $g2, $GLOBALS['g2'], is_int($argc));

// Through a callable: a dynamic call.
try {
    $f = 'extract';
    $f(['dyn1' => 1], EXTR_SKIP);
} catch (Error $e) {
    echo get_class($e), ': ', $e->getMessage(), "\n";
}
try {
    array_map('extract', [['dyn2' => 1]], [EXTR_SKIP]);
} catch (Error $e) {
    echo get_class($e), ': ', $e->getMessage(), "\n";
}
var_dump(isset($dyn1), isset($dyn2));

// Not an array.
try {
    extract('x', EXTR_SKIP);
} catch (TypeError $e) {
    echo get_class($e), ': ', $e->getMessage(), "\n";
}

// EXTR_SKIP with EXTR_REFS takes the general way.
function refs(): void {
    $src = ['rr' => 1, 'kept' => 2];
    $kept = 'k';
    var_dump(extract($src, EXTR_SKIP | EXTR_REFS));
    $rr = 9;
    var_dump($src, $kept);
}
refs();

// A closure and a generator.
$c = function () {
    $own = 1;
    extract(['own' => 2, 'new' => 3], EXTR_SKIP);
    return [$own, $new];
};
var_dump($c());
function gen() {
    $y = yield 1;
    extract(['y' => 'no', 'w' => 'yes'], EXTR_SKIP);
    yield [$y, $w];
}
$g = gen(); $g->current(); var_dump($g->send('sent'));
