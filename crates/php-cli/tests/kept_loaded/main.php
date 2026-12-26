<?php
$v = (int) $_GET['v'];
require_once __DIR__ . '/sites.php';
$dir = __DIR__ . '/cls';
is_dir($dir) || mkdir($dir);
// Files of one class each and nothing else. Only those of Body and Mix change
// from request to request, and only when they have to.
$files = [
    'Plain' => 'class Plain { public $a = "pa"; private $own = "plain own"; static $n = 0; static $list = []; function m() { return "pm" . ++self::$n; } function own($o) { return $o->own; } }',
    'Kid' => 'class Kid extends Body { public $k = "kid"; function m() { return "kid(" . parent::m() . ")"; } function deep(Body $o) { return $o->low; } }',
    'Kid2' => 'final class Kid2 extends Kid { protected function hid() { return "kid2 hid"; } }',
    'Uses' => 'class Uses { use Mix; public $a = "ua"; }',
    'Lone' => 'final class Lone { const C = Body::C . "!"; public $a = self::C; private static $made = 0; function __construct() { self::$made++; } function m() { return self::$made; } }',
    'Face' => 'interface Face { const F = "face"; function m(); }',
    'Has' => 'class Has implements Face { public $a = self::F; function m() { return static::class; } }',
    'Body' => $v % 2
        ? 'class Body { const C = "c1"; public $a = "a1"; public $b = "b1"; protected $low = "low1"; static $s = 1; function m() { return "m1" . $this->hid() . static::$s++; } private function hid() { return "hid1"; } }'
        : 'class Body { const C = "c2"; protected $low = "low2"; public $b = "b2"; private $a = "a2"; static $s = 20; function __get($n) { return "get2 $n"; } function m() { return "m2" . $this->hid() . ++static::$s . $this->a; } protected function hid() { return "hid2"; } }',
    'Mix' => $v === 2
        ? 'trait Mix { private static $seen = 5; private $t = "t2"; function m() { return $this->t . self::$seen++; } function p() { return "mix2"; } }'
        : 'trait Mix { static $seen = 0; public $t = "t1"; function m() { return static::class . self::$seen++; } private function p() { return "mix1"; } }',
];
foreach ($files as $name => $code) {
    if (@file_get_contents("$dir/$name.php") !== "<?php\n$code\n") {
        file_put_contents("$dir/$name.php", "<?php\n$code\n");
        opcache_invalidate("$dir/$name.php", true);
    }
}
$loader = new Loader($dir);
spl_autoload_register([$loader, 'load']);
// The same names, declared by other code before a loader is asked.
if ($v === 3) {
    eval('class Body { public $b = "eval b"; public $x; public $a = "eval a"; public $low = "eval low"; const C = "eval c"; function m() { return "eval m"; } protected function hid() { return "eval hid"; } }');
} elseif ($v === 4) {
    class Plain { protected $a = 'cond a'; public $own = 'cond own'; function __call($n, $a) { return "cond call $n"; } function m() { return 'cond m'; } function own($o) { return $o->own . '?'; } }
    eval('interface Face { const F = "eval face"; }');
}
foreach (['Plain', 'Body', 'Kid', 'Kid2', 'Uses', 'Lone', 'Has', 'Plain', 'Kid'] as $c) {
    echo $c, ': ', site(new $c), "\n";
}
echo 'own: ', (new Plain)->own(new Plain), ' ', (new Kid)->deep(new Body), ' ', (new Kid)->deep(new Kid2), "\n";
echo 'statics: ', Plain::class, ' ', statics(), "\n";
echo 'loaded: ', implode(' ', $loader->asked), "\n";
// (Without Plain: its place, when code that did not run declares it too, is another in FerricPHP.)
$declared = array_values(array_diff(get_declared_classes(), ['Plain']));
echo 'declared: ', implode(' ', array_slice($declared, array_search('Loader', $declared))), "\n";
echo 'files: ', implode(' ', array_map(basename(...), get_included_files())), "\n";
