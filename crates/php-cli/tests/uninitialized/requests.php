<?php
// One request after another in one process: what each leaves in the static
// properties is not there in the next.
trait T { public static int $t; }
class P { use T; public static int $i; public static ?string $n; public static mixed $m; public static $u; public static array $d = [1]; const K = PHP_INT_SIZE; public static int $k = self::K + 1; public static ?self $o; public ?P $self = null; static function all() { return self::$i ??= 1; } }
class Q extends P { public static ?string $n; use T; }
function look($f) { try { return json_encode($f()); } catch (Error $e) { return $e->getMessage(); } }
$n = (int) ($_GET['n'] ?? $argv[1] ?? 0);
echo "request $n\n";
$ways = [fn() => P::$i, fn() => P::$n, fn() => P::$m, fn() => P::$u, fn() => P::$d, fn() => P::$k, fn() => isset(P::$o), fn() => P::$t, fn() => Q::$t, fn() => Q::$i, fn() => Q::$n, fn() => P::$i += 1, fn() => (new ReflectionClass('Q'))->getStaticProperties()];
foreach ($ways as $k => $f) echo $k, ': ', look($f), "\n";
switch ($n % 4) {
    case 1: P::$i = 10; P::$n = null; P::$m = null; P::$u = 1; P::$d[] = 2; P::$o = new P; P::$t = 1; break;
    case 2: P::all(); $r = &P::$n; $r = 'kept?'; Q::$n = 'q'; P::$m[] = 1; Q::$t = 5; P::$k++; break;
    case 3: P::$i = 1; P::$m = new P; P::$o = P::$m; P::$m->self = P::$m; look(fn() => P::$i = 'x'); break;
}
foreach ($ways as $k => $f) echo $k, ': ', look($f), "\n";
