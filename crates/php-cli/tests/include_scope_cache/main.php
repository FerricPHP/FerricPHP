<?php
class A {
    public $pub = 1;
    protected $prot = 2;
    private $priv = 3;
    protected static $sp = 'sp';
    protected const C = 'c';
    protected function pm() { return 'pm'; }
    private function vm() { return 'vm'; }
    protected static function sm() { return 'sm'; }
    function run($o, $again = null) { return include __DIR__ . '/peek.php'; }
}
class Child_ extends A { function run($o, $again = null) { return include __DIR__ . '/peek.php'; } }
class Other { function run($o, $again = null) { return include __DIR__ . '/peek.php'; } }
function plain($o, $again = null) { return include __DIR__ . '/peek.php'; }
$a = new A;
$runs = [
    'A' => fn () => (new A)->run($a),
    'Child_' => fn () => (new Child_)->run($a),
    'Other' => fn () => (new Other)->run($a),
    'function' => fn () => plain($a),
    'closure of Other' => Closure::bind(function () use ($a) { $o = $a; return include __DIR__ . '/peek.php'; }, null, Other::class),
    'closure of A' => Closure::bind(function () use ($a) { $o = $a; return include __DIR__ . '/peek.php'; }, null, A::class),
];
for ($round = 0; $round < 2; $round++) {
    foreach ($runs as $name => $run) {
        echo "$name: ", $run(), "\n";
    }
}
foreach (array_reverse($runs) as $name => $run) {
    echo "$name: ", $run(), "\n";
}
// A run inside a run of the same file.
echo "A in Other: ", (new Other)->run($a, new A), "\n";
echo "Other in A: ", (new A)->run($a, new Other), "\n";
echo "Other in Child_: ", (new Child_)->run($a, new Other), "\n";
echo "function in A: ", (new A)->run($a, new class { function run($o) { return plain($o); } }), "\n";
// The file's own code, with no scope.
$o = $a;
echo "top: ", include __DIR__ . '/peek.php', "\n";
// Many runs of one scope, then another.
for ($i = 0; $i < 3; $i++) { (new A)->run($a); }
echo "Other, late: ", (new Other)->run($a), "\n";
