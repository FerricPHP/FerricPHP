<?php
$v = (int) $_GET['v'];
$n = (int) $_GET['n'];
require __DIR__ . '/stable.php';
require __DIR__ . '/sites.php';
if ($v === 1) {
    class Cond { public $a = 'a1'; protected $b = 'b1'; public $c = 'c1'; function m() { return 'm1'; } private function p() { return 'p1'; } }
    function app_len($s) { return 'own ' . strlen($s); }
} elseif ($v === 2) {
    class Cond { public $c = 'c2'; public $b = 'b2'; public $a = 'a2'; function __call($n, $a) { return "call2 $n"; } }
} else {
    #[AllowDynamicProperties]
    class Cond { private $a = 'a3'; function __get($n) { return "get3 $n"; } function p() { return 'p3'; } protected function m() { return 'm3'; } }
}
eval(match ($v) {
    1 => 'class Ev { public $a = "ea1"; public $b = "eb1"; public $c = 1; function m() { return $this->a; } function p() { return "ep1"; } }',
    2 => 'class Ev extends ArrayObject { public $c = 2; public $b = "eb2"; public $a = "ea2"; function m() { return $this->b . count($this); } function p() { return "ep2"; } }',
    3 => 'class Ev { function __isset($n) { return $n === "a"; } function __get($n) { return "eg3 $n"; } function __set($n, $x) { echo "set3 $n\n"; } function __unset($n) { echo "unset3 $n\n"; } function m() { return "em3"; } }',
});
// A file compiled again under the same name, with other declarations.
$gen = __DIR__ . '/gen.php';
file_put_contents($gen, $v % 2
    ? '<?php class Gen { public $x = "gx"; public $y = "gy"; function m() { return $this->x . $this->y; } function same() { return $this->y; } }'
    : '<?php class Gen { public $y = "hy"; private $z = "hz"; public $x = "hx"; function same() { return $this->y . $this->z; } function m() { return $this->z; } }');
opcache_invalidate($gen, true);
require $gen;

echo "cond: ", site(new Cond), "\n", "cond: ", site(new Cond), "\n";
echo "ev: ", site(new Ev), "\n", "stable: ", site(new Stable), "\n", "ev: ", site(new Ev), "\n";
echo "gen: ", (new Gen)->m(), (new Gen)->same(), ' ', site(new Gen), "\n";
writes(new Ev); writes(new Stable); writes(new Dyn($v));
echo "family: ", family($v), "\n";
echo "traits: ", (new UsesA)->both(new UsesB), ' ', (new UsesB)->both(new UsesA), ' ', (new UsesA)->both(new UsesA), "\n";
echo "scopes: ", scopes($v, $n), "\n";
echo "builtin: ", builtin($v), "\n";
echo "read only: ", read_only($v), "\n";
echo "functions: ", implode(',', functions('a b c')), ' ', function_exists('app_len') ? app_len('abc') : '-', "\n";
echo "many: ", many($v, $n), "\n";
