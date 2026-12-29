<?php
// Assignments to an element that is a reference: after the offset's
// warnings, and not at all when a handler throws at one.
class D {
    function __construct(public string $n) {}
    function __destruct() { echo '~', $this->n, ' '; }
}
class T { public int $i = 1; }
function show($a) { return is_array($a) ? json_encode(array_map(fn($v) => is_array($v) ? array_keys($v) : $v, $a)) : var_export($a, true); }

$throw = false;
set_error_handler(function ($no, $message) {
    echo '[', $message, '] ';
    if ($GLOBALS['throw']) {
        throw new Exception('thrown');
    }
    return true;
});
$ways = [
    'float key' => function (&$a, $v) { $a[1.5] = $v; },
    'null key' => function (&$a, $v) { $a[null] = $v; },
    'undefined value' => function (&$a, $v) { $a[1] = $undefined; },
    'result used' => function (&$a, $v) { echo show($a[1.5] = $v), ' '; },
    'value by reference' => function (&$a, $v) { $r = &$v; $a[1.5] = $r; },
    'the array itself' => function (&$a, $v) { $r = &$a; $a[1.5] = $r; },
];
foreach ([false, true] as $throw) {
    foreach ($ways as $name => $way) {
        foreach (['string', 'object', 'array itself'] as $held) {
            $e = $held === 'object' ? new D($name) : 'e';
            $a = [0, &$e, '' => &$e];
            if ($held === 'array itself') {
                $a[1] = &$a;
            }
            echo $name, ', ', $held, $throw ? ', thrown: ' : ': ';
            try {
                $way($a, 'v');
            } catch (Exception $x) {
                echo $x->getMessage(), ' ';
            }
            echo show($a), "\n";
            unset($a, $e, $x);
        }
    }
}
restore_error_handler();

// The old value goes after the new one is in place.
$old = new D('old');
$a = [1, &$old];
$a[1] = new D('new');
echo $a[1]->n, ' ';
$a[1] = null;
echo "end\n";
$a = [new D('in the array')];
$a['k'] = &$a;
$a['k'] = 'v';
var_dump($a);
// A typed reference.
$t = new T;
$a = [&$t->i];
$a[0] = '12';
try {
    $a[0] = 'x';
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
var_dump($t->i);
