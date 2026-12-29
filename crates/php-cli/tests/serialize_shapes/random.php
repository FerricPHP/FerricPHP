<?php
// Random texts through unserialize(): serialized values of every kind, cut off,
// with a byte changed, or whole. `random.php FROM TO` prints a hash for each
// text, of all that user code saw: the values with their handles, the loaders,
// callbacks, warnings, magic methods and destructors in their order, and what
// an unserialize() in the error handler finds of the outer one. Each text is
// read in a process of its own. `random.php FROM TO show` prints all of it.
ini_set('display_errors', '0'); [, $from, $to] = $argv; $show = isset($argv[3]);
enum Suit: string { case Hearts = 'h'; case Spades = 's'; const Wild = self::Spades; const N = 5; }
enum Dir { case Up; case Down; }
class P { public $a = 1; protected $b = 'xx'; private $c = [1]; public int $d = 4; public ?string $e; }
class Q extends P { private $c = 'child'; public $a = 2; public float $f = 1.5; }
class W { public $n; public $in; public $w2; function __wakeup() { say("wakeup " . brief($this->n)); if ($this->n === 7) throw new Exception('in wakeup'); } function __destruct() { say('~W ' . brief($this->n)); } }
class D { public $n = 'default'; public $in; protected $p; function __destruct() { say('~D ' . brief($this->n) . ' ' . brief($this->in)); } }
class M { public $x; private $z; function __serialize(): array { return ['x' => $this->x, 7 => 'seven']; } function __unserialize(array $d): void { say('__unserialize ' . implode(',', array_keys($d)) . ' ' . brief($d['x'] ?? null)); $this->x = $d['x'] ?? null; if ($this->x === 9) throw new Exception('in __unserialize'); } }
class T { public int $i = 0; public float $f = 0.0; public ?array $a = null; public Q|P|null $p = null; public string|int $u = ''; public iterable $it = []; public readonly int $r; public bool $b = false; public mixed $m = null; public ?self $s = null; public array $arr = []; protected ?W $w; private ?Suit $su = null; public false|string $fs = false; public object $o; }
#[AllowDynamicProperties] class L { public $z = 'z'; }
final readonly class K { public int $v; public ?array $w; }
class H { public $plain = 1; public $virt { get => 5; } public string $back = 'b' { set => $value . '!'; } }
class Code { const X = 5; public $x = self::X . 'a'; public $y = Suit::Hearts; public $l = PHP_INT_SIZE; }
abstract class A { public $q; } interface F {} trait Tr {}
class CO implements Countable { public $k = 3; public static $st = 4; function count(): int { return 1; } }
set_error_handler(fn() => true);
class Old implements Serializable { public $d; function serialize() { return serialize($this->d); } function unserialize($s) { say('Old gets ' . strlen($s)); $this->d = unserialize($s); } }
class Old2 implements Serializable { public $d; function serialize() { return serialize($this->d); } function unserialize($s) { $this->d = unserialize($s); } function __serialize(): array { return [$this->d]; } function __unserialize(array $a): void { $this->d = $a; } }
function brief($v) { return is_object($v) ? $v::class . '#' . spl_object_id($v) : (is_array($v) ? 'array' . count($v) : var_export($v, true)); }
function say($s) { global $log; $log .= "$s\n"; }
function dump($v) { ob_start(); try { var_dump($v); } catch (Throwable $t) { echo 'dump: ', $t->getMessage(); } $s = str_replace('string(' . strlen(__FILE__) . ') "' . __FILE__ . '"', 'string(10) "random.php"', ob_get_clean()); return strlen($s) > 20000 ? substr($s, 0, 20000) . md5($s) : $s; }
$inside = false; $boom = 0;
set_error_handler(function ($no, $msg) {
    global $inside, $boom; say("[$no] $msg"); if ($inside) return true; $inside = true;
    say('next handle ' . spl_object_id(new stdClass));
    foreach (['r:1;', 'r:2;', 'a:2:{i:0;r:3;i:1;R:4;}', 'a:1:{i:0;R:2;}', 'a:1:{i:0;O:1:"L":1:{s:1:"z";r:3;}}'] as $t) { error_clear_last(); $v = unserialize($t); say('outer: ' . dump($v) . (error_get_last()['message'] ?? '')); unset($v); }
    $inside = false; if ($boom && !--$boom) throw new ErrorException("thrown: $msg"); return true;
});
$kept = [];
spl_autoload_register(function ($c) {
    global $kept; say("load $c, next handle " . spl_object_id(new stdClass)); $k = $c[2] ?? ''; if (!str_starts_with($c, 'Au')) return;
    if (strlen($c) > 40 || !preg_match('/^\w+$/', $c)) return;
    if ($k === 'k') { $kept[] = new stdClass; $kept[] = new D; } if ($k === 'n') { $v = unserialize('a:2:{i:0;O:1:"P":1:{s:3:"new";i:1;}i:1;r:2;}'); say(dump($v)); $kept[] = $v; }
    if ($k === 'f') { $kept = []; }
    if ($k === 'g') return; if ($k === 'x') throw new Exception("no $c");
    if ($k === 's') { $o = 'Aug' . substr($c, 3); if (!class_exists($o, false)) eval("class $o { public \$a = 'late'; }"); }
    if ($k === 'e') { eval("enum $c: int { case One = 1; case Two = 1 + 1; }"); return; }
    if ($k === 'b') { eval("enum $c: int { case One = 'one' . UNKNOWN; }"); return; }
    if ($k === 'i') { ini_set('unserialize_callback_func', 'define_it'); return; }
    eval(match ($k) { 't' => "class $c { public int \$a = 1; protected ?self \$b = null; private array \$c = []; }", 'c' => "class $c { const Y = Suit::N; public \$a = self::Y; protected \$b = Suit::Spades; public \$q = 'a' . Aup_const::Z; } ",
        'u' => "class $c { public \$a = UNKNOWN_CONSTANT; }", 'd' => "class $c extends D { public \$a; }", 'w' => "class $c extends W { public \$a; private \$b; }", default => "class $c { public \$a = 1; protected \$b; private \$c; }" });
});
class Aup_const { const Z = 'z'; }
function define_it($c) { say("asked for $c, next handle " . spl_object_id(new stdClass)); if (strlen($c) % 2 && preg_match('/^\w+$/', $c)) eval("class $c { public \$a = 'made'; }"); }
// ---- texts
function r($n) { return mt_rand(0, $n - 1); }
function s($s) { return 's:' . strlen($s) . ":\"$s\";"; }
$shapes = [
    'P' => ['a' => '*', "\0*\0b" => '*', "\0P\0c" => '*', 'd' => 'i', 'e' => 's?'], 'Q' => ['a' => '*', "\0*\0b" => '*', "\0P\0c" => '*', 'd' => 'i', 'e' => 's?', "\0Q\0c" => '*', 'f' => 'f'],
    'W' => ['n' => 'n', 'in' => '*', 'w2' => '*'], 'D' => ['n' => 'n', 'in' => '*', "\0*\0p" => '*'], 'M' => ['x' => '*', 7 => 's'],
    'T' => ['i' => 'i', 'f' => 'f', 'a' => 'a?', 'p' => 'P?', 'u' => 's', 'it' => 'a', 'r' => 'i', 'b' => 'b', 'm' => '*', 's' => 'T?', 'arr' => 'a', "\0*\0w" => 'W?', "\0T\0su" => 'E?', 'fs' => 's', 'o' => 'O'],
    'L' => ['z' => '*', 'dyn' => '*', 5 => '*'], 'K' => ['v' => 'i', 'w' => 'a?'], 'H' => ['plain' => '*', 'back' => 's'], 'Code' => ['x' => 's', 'y' => 'E', 'l' => 'i'], 'stdClass' => ['a' => '*', 'b' => '*', 'c' => '*', 9 => '*'], 'CO' => ['k' => '*'],
    'ArrayObject' => [0 => 'i0', 1 => 'a', 2 => 'a0', 3 => 'N'], 'SplObjectStorage' => [0 => 'a0', 1 => 'a0'], 'Old2' => [0 => '*'],
];
function obj(&$n, $d, $c, $objs = null) {
    global $shapes, $known, $seed; $known[] = $n - 1; $p = $shapes[$c] ?? null;
    if ($p === null) { $p = ['a' => 'i', "\0*\0b" => 'N', "\0$c\0c" => 'a']; if (r(3) || in_array($c[2] ?? '', ['c', 'u', 'd', 'w'])) $p = ['a' => 'i']; }
    $list = []; foreach ($p as $k => $t) if (r(8)) $list[] = [$k, $t]; if (!r(25)) $list[] = [['new', 'a', "\0*\0a", "\0P\0b", 'virt', 'st', "\0\0", '', 'c'][r(9)], '*'];
    if (!r(6)) shuffle($list); if (!r(60) && $list) $list[] = $list[0];
    $t = ''; foreach ($list as [$k, $y]) $t .= (is_int($k) && r(4) ? "i:$k;" : s((string) $k)) . val($n, $d - 1, $y);
    $name = r(30) ? $c : (r(2) ? strtolower($c) : "\\$c"); return 'O:' . strlen($name) . ":\"$name\":" . (count($list) + (r(200) ? 0 : 1)) . ':{' . $t . '}';
}
function val(&$n, $d, $y = '*') {
    global $known, $seed, $shapes; if (!r(40)) $y = '*';
    if ($y !== '*' && str_ends_with($y, '?')) { $y = r(3) ? substr($y, 0, -1) : 'N'; }
    if ($n > 1 && !r(14)) { return 'R:' . (r(25) ? 1 + r($n - 1) : r(200)) . ';'; } $n++;
    if ($known && !r(9)) { return 'r:' . (r(20) && $known ? $known[array_rand($known)] : r($n + 2)) . ';'; }
    if ($y === '*') $y = $d > 0 ? ['a', 'a', 'O', 'O', 'O', 'O', 'O', 'E', 's', 'i', 'N', 'b', 'f', 'n', 'S', 'C'][r(16)] : ['s', 'i', 'N', 'b', 'f', 'E', 'n'][r(7)];
    switch ($y) {
        case 'N': return 'N;'; case 'b': return 'b:' . r(2) . ';'; case 'i0': return 'i:0;'; case 'a0': return 'a:0:{}';
        case 'i': return 'i:' . [0, 1, -5, '+7', 1234567890123, '007', PHP_INT_MAX, PHP_INT_MIN, '99999999999999999999', 9][r(r(20) ? 7 : 10)] . ';';
        case 'f': return r(4) ? 'd:' . ['0.5', '-1.25', 'NAN', 'INF', '-INF', '1e100', '.5', '3', '1E-7', '0.1'][r(10)] . ';' : 'i:3;';
        case 's': return s(['', 'x', 'hello', "a\0b", 'é', str_repeat('long', 20), 'R:1;', '"; }'][r(8)]); case 'n': return r(2) ? 'i:' . r(9) . ';' : s('n' . r(9));
        case 'S': return r(4) ? 'N;' : 'S:3:"a\\41b";'; case 'E': return ['E:11:"Suit:Hearts";', 'E:11:"Suit:Spades";', 'E:6:"Dir:Up";', 'E:9:"Suit:Wild";', 'E:9:"Suit:None";', 'E:6:"Suit:N";', 'E:3:"P:a";', 'E:7:"NoSuch:";', 'E:3:"abc";', "E:" . strlen("Aue_{$seed}_0") + 4 . ":\"Aue_{$seed}_0:Two\";", "E:" . strlen("Aub_{$seed}_0") + 4 . ":\"Aub_{$seed}_0:One\";"][r(12) ? r(3) : r(11)];
        case 'C': $in = 0; if (r(3)) return 'i:1;'; $c = ['Old', 'Old2', 'P', 'Gone'][r(12) ? r(2) : r(4)]; $known[] = $n - 1; $t = val($n, 1); return 'C:' . strlen($c) . ":\"$c\":" . strlen($t) . ':{' . $t . '}';
        case 'a': $k = r(5); $t = ''; $kind = r(3); $o = r(4) ? 0 : pick(); for ($i = 0; $i < $k; $i++) { $key = $kind === 0 ? "i:$i;" : ($kind === 1 ? s('k' . $i) : [s('5'), s('05'), "i:-3;", s("k"), 'i:5;', s('')][$i]); $t .= $key . ($o ? obj2($n, $d - 1, $o) : val($n, $d - 1)); } return "a:$k:{" . $t . '}';
        case 'O': return obj($n, $d, pick()); default: return obj($n, $d, $y === 'P' && r(2) ? 'Q' : $y);
    }
}
function obj2(&$n, $d, $c) { $n++; return obj($n, $d, $c); }
function pick() { global $shapes, $seed; if (!r(5)) return 'Au' . 'pptcudwkngxsiuf'[r(15)] . "_{$seed}_" . r(2); if (!r(25)) return ['A', 'F', 'Tr', 'Suit', 'Closure', 'Old', 'Gone', 'Generator', 'No Class', 'Exception', 'DateTime', '__PHP_Incomplete_Class', 'WeakMap', 'SplObjectStorage'][r(14)]; return array_rand($shapes); }
$bytes = ";:{}\"0123456789aOsibdNRrEC\0\\\xff-+.";
function even() { $x = []; for ($i = 0; $i < 300; $i++) $x[] = new stdClass; while ($x) array_pop($x); }
even(); mt_srand(1); foreach (array_keys($shapes) as $c) class_exists($c);
// What ArrayObject::__unserialize() refuses, and the possible roots of a cycle: not the parser's.
$left_out = [359, 380, 497, 714, 720];
for ($seed = (int) $from; $seed < $to; $seed++) {
    if (!$show) {
        $pid = in_array($seed, $left_out) ? 0 : pcntl_fork(); if ($pid) pcntl_waitpid($pid, $status);
        if ($pid || in_array($seed, $left_out)) { echo $seed % 20 === 19 ? "\n" : ' '; continue; }
    }
    mt_srand($seed); $n = 1; $known = []; $text = val($n, 1 + r(5), r(3) ? (r(2) ? 'a' : 'O') : '*'); $opts = [];
    switch (r(12)) { case 0: $text = substr($text, 0, r(strlen($text) + 1)); break; case 2: case 3: if ($text !== '') $text[r(strlen($text))] = $bytes[r(strlen($bytes))]; break; case 4: $text = substr_replace($text, r(2) ? $bytes[r(strlen($bytes))] : '', r(strlen($text)), r(2)); break; }
    if (!r(6)) $opts['allowed_classes'] = [true, false, ['p', 'W', 'STDCLASS'], [], ["Aup_{$seed}_0", 'D', 'M']][r(5)]; if (!r(10)) $opts['max_depth'] = [0, 1, 2, 3, 5][r(5)];
    $log = ''; $boom = r(5) ? 0 : 1 + r(2); $inside = false; ini_set('unserialize_callback_func', r(10) ? '' : (r(4) ? 'define_it' : 'no_such_function'));
    if ($show) echo "#$seed $text ", json_encode($opts), " boom=$boom callback=", ini_get('unserialize_callback_func'), "\n";
    try { $v = $opts || !r(9) ? unserialize($text, $opts) : unserialize($text); say(dump($v)); }
    catch (Throwable $t) { say($t::class . ': ' . $t->getMessage() . ' ' . brief($t->getPrevious())); }
    $a = new stdClass; $b = new stdClass; $c = new stdClass; say('then ' . spl_object_id($a) . ' ' . spl_object_id($b) . ' ' . spl_object_id($c)); unset($a, $b, $c);
    $boom = 0; $inside = true; if (is_array($v ?? null)) foreach (array_keys($v) as $k) unset($v[$k]); unset($v, $t, $k); $kept = []; say('after ' . spl_object_id(new stdClass)); $cut = strlen($log); gc_collect_cycles(); even();
    if ($show) echo $log, "\n"; else echo substr(md5($text . $log), 0, 8);
    if (!$show) posix_kill(getmypid(), SIGKILL);
}
