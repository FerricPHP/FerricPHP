<?php
// serialize() and unserialize() of objects: the texts that are built directly
// (no R:, r:, C: or S:) and those that need every earlier value.
set_error_handler(function ($no, $msg) { echo "  [$no] $msg\n"; return true; });
class Plain { public $a = 1; protected $b = 'xx'; private $c = [1]; public int $d = 4; public ?string $e; }
class Child extends Plain { private $c = 'child'; public $a = 2; public float $f = 1.5; }
class Woken { public $n; public $in; function __wakeup() { echo "  wakeup {$this->n}\n"; } function __destruct() { echo "  destruct woken {$this->n}\n"; } }
class Noted { public $n = 'default'; public $in; function __destruct() { echo "  destruct {$this->n}\n"; } }
class Magic { public $x; function __construct($x = null) { $this->x = $x; } function __serialize(): array { return ['x' => $this->x, 7 => 'seven']; } function __unserialize(array $d): void { echo '  __unserialize ', json_encode(array_keys($d)), "\n"; $this->x = $d['x']; } }
class Sleepy { public $keep = 1; public $drop = 2; private $own = 3; function __sleep() { return ['keep', 'own', 'none']; } }
class Typed { public int $i = 0; public float $f = 0.0; public ?array $a = null; public Plain|null $p = null; public string|int $u = ''; public iterable $it = []; public readonly int $r; public bool $b = false; public mixed $m = null; public self|null $s = null; }
#[AllowDynamicProperties] class Loose { public $z = 'z'; }
final readonly class Locked { public function __construct(public int $v) {} }
class Old implements Serializable { public $d; function serialize() { return serialize($this->d); } function unserialize($s) { $this->d = unserialize($s); } function __serialize(): array { return [$this->d]; } function __unserialize(array $a): void { [$this->d] = $a; } }
abstract class Shape {}
interface Face {}
enum Suit: string { case Hearts = 'h'; case Spades = 's'; const Wild = self::Spades; }
function show($label, $text, ...$options) {
    echo "$label\n";
    try { $v = unserialize($text, ...$options); var_dump($v); echo '  again: ', str_replace("\0", '~', serialize($v)), "\n"; }
    catch (Throwable $t) { echo '  ', $t::class, ': ', $t->getMessage(), "\n"; }
    unset($v, $t); even();
}
// The next object gets the lowest free handle, whatever was freed first: 8.5 frees some values earlier than master.
function even() { for ($i = 0; $i < 60; $i++) { $o = new stdClass; $x[spl_object_id($o)] = $o; } unset($o); krsort($x); foreach (array_keys($x) as $id) unset($x[$id]); }
$same = new Plain; $child = new Child; $child->e = 'set'; $loose = new Loose; $loose->{'0'} = 'zero'; $loose->{'12'} = 12; $loose->more = [1, [2]];
$ref = 5; $arr = ['x' => 1]; $self = new stdClass; $self->me = $self; $std = (object) ['a' => 1, 'b' => (object) [], '7' => null];
$list = [$same, $child, $same]; $byref = [&$ref, 1, &$ref]; $lone = [1]; $q = &$lone[0]; unset($q);
$recursive = [1]; $recursive[1] = &$recursive; $typed = new Typed; $typed->p = $child; $typed->s = new Typed; $typed->a = [$typed->s];
$shared = [new Magic([1]), new Magic]; $shared[] = $shared; $shared[] = $shared[2];
foreach (['plain' => $same, 'child' => $child, 'std' => $std, 'loose' => $loose, 'list' => $list, 'byref' => $byref, 'lone' => $lone, 'self' => $self, 'recursive' => $recursive,
    'typed' => $typed, 'shared' => $shared, 'enum' => [Suit::Hearts, Suit::Hearts, Suit::Wild], 'sleepy' => new Sleepy, 'locked' => new Locked(3), 'old' => new Old, 'spl' => new ArrayObject([1, $same, $same]),
    'store' => (function () use ($same) { $s = new SplObjectStorage; $s[$same] = $same; return $s; })(), 'date' => new DateTimeImmutable('2024-01-02 03:04:05.6 UTC'),
    'scalars' => [true, false, null, -5, PHP_INT_MIN, PHP_INT_MAX, 0.1, -0.0, 1e100, NAN, INF, -INF, '', 'x', "\0é", 'a' => ['b' => ['c' => []]]]] as $name => $v) {
    $text = serialize($v); echo "$name: ", str_replace("\0", '~', $text), "\n";
    $back = unserialize($text); echo '  ', serialize($back) === $text ? 'the same' : str_replace("\0", '~', serialize($back)), "\n"; unset($back);
}
show('names in another order', 'O:5:"Plain":3:{s:1:"d";i:9;s:8:"' . "\0Plain\0c" . '";N;s:1:"a";b:1;}');
show('visibility changed', 'O:5:"Plain":3:{s:1:"b";i:1;s:4:"' . "\0*\0a" . '";i:2;s:1:"c";i:3;}');
show('a private of the parent', 'O:5:"Child":2:{s:8:"' . "\0Plain\0c" . '";i:1;s:8:"' . "\0Child\0c" . '";i:2;}');
show('undeclared', 'O:5:"Plain":2:{s:3:"new";i:1;s:1:"a";i:2;}');
show('undeclared, readonly class', 'a:2:{i:0;O:5:"Noted":1:{s:1:"n";s:1:"1";}i:1;O:6:"Locked":2:{s:1:"v";i:1;s:1:"w";i:2;}}');
show('undeclared, allowed', 'O:5:"Loose":3:{s:1:"0";i:1;i:5;i:2;s:1:"z";i:3;}');
show('twice', 'O:5:"Noted":3:{s:1:"n";s:5:"first";s:2:"in";O:5:"Noted":1:{s:1:"n";s:3:"old";}s:2:"in";O:5:"Noted":1:{s:1:"n";s:3:"new";}}');
show('twice in an array', 'a:3:{i:0;O:5:"Noted":1:{s:1:"n";s:3:"old";}s:1:"0";O:5:"Woken":1:{s:1:"n";s:3:"new";}i:0;i:3;}');
show('twice in stdClass', 'O:8:"stdClass":2:{s:1:"a";O:5:"Noted":1:{s:1:"n";s:3:"old";}s:1:"a";i:2;}');
show('wrong type', 'a:3:{i:0;O:5:"Noted":1:{s:1:"n";s:1:"1";}i:1;O:5:"Typed":2:{s:1:"i";i:3;s:1:"a";s:1:"x";}i:2;O:5:"Noted":0:{}}');
show('wrong type, a wakeup', 'O:5:"Woken":2:{s:1:"n";s:1:"1";s:2:"in";O:5:"Typed":1:{s:1:"b";i:1;}}');
show('integer for a float', 'O:5:"Typed":3:{s:1:"f";i:3;s:1:"r";i:4;s:1:"u";i:5;}');
show('null for an integer', 'O:5:"Typed":1:{s:1:"i";N;}');
show('object for a class type', 'O:5:"Typed":2:{s:1:"p";O:5:"Child":0:{}s:1:"s";O:5:"Plain":0:{}}');
show('array for iterable', 'O:5:"Typed":2:{s:2:"it";a:1:{i:0;i:1;}s:1:"m";a:0:{}}');
show('no such class', 'a:2:{i:0;O:7:"Missing":2:{s:1:"a";i:1;s:4:"' . "\0*\0b" . '";a:1:{i:0;i:2;}}i:1;O:7:"Missing":0:{}}');
show('abstract', 'a:2:{i:0;O:5:"Noted":0:{}i:1;O:5:"Shape":0:{}}');
show('interface', 'O:4:"Face":0:{}');
show('enum as object', 'O:4:"Suit":0:{}');
show('enum', 'a:2:{i:0;E:11:"Suit:Hearts";i:1;E:9:"Suit:Wild";}');
show('no such case', 'a:2:{i:0;O:5:"Noted":0:{}i:1;E:8:"Suit:Non";}');
show('closure', 'O:7:"Closure":0:{}');
show('class name in other letters', 'a:2:{i:0;O:5:"PLAIN":1:{s:1:"a";i:5;}i:1;O:5:"plain":0:{}}');
show('wakeups in order', 'O:5:"Woken":2:{s:1:"n";i:1;s:2:"in";a:2:{i:0;O:5:"Woken":1:{s:1:"n";i:2;}i:1;O:5:"Magic":1:{s:1:"x";O:5:"Woken":1:{s:1:"n";i:3;}}}}');
show('not all allowed', 'a:2:{i:0;O:5:"Woken":1:{s:1:"n";i:1;}i:1;O:5:"plain":1:{s:1:"a";i:1;}}', ['allowed_classes' => ['PLAIN']]);
show('none allowed', 'O:5:"Woken":2:{s:1:"n";i:1;s:2:"in";E:11:"Suit:Hearts";}', ['allowed_classes' => false]);
show('too deep', 'a:1:{i:0;O:5:"Noted":2:{s:1:"n";s:1:"1";s:2:"in";a:1:{i:0;a:1:{i:0;i:1;}}}}', ['max_depth' => 3]);
show('deep enough', 'a:1:{i:0;O:5:"Noted":2:{s:1:"n";s:1:"1";s:2:"in";a:1:{i:0;a:1:{i:0;i:1;}}}}', ['max_depth' => 4]);
show('cut off', 'a:2:{i:0;O:5:"Noted":1:{s:1:"n";s:1:"1";}i:1;O:5:"Woken":1:{s:1:"n";');
show('more behind it', 'O:5:"Noted":1:{s:1:"n";s:1:"1";}x');
show('number out of range', 'a:2:{i:0;O:5:"Noted":0:{}i:1;i:99999999999999999999;}');
show('nineteen digits', 'O:5:"Loose":1:{s:1:"z";a:3:{i:0;i:9223372036854775807;i:1;i:-9223372036854775808;i:2;i:+12;}}');
show('earlier object', 'a:3:{i:0;O:5:"Noted":1:{s:1:"n";s:1:"1";}i:1;r:2;i:2;R:2;}');
show('earlier value overwritten', 'a:4:{i:0;O:5:"Noted":1:{s:1:"n";s:1:"1";}i:0;O:5:"Noted":1:{s:1:"n";s:1:"2";}i:1;r:2;i:2;r:4;}');
show('reference to a typed property', 'a:2:{i:0;O:5:"Typed":2:{s:1:"i";i:1;s:1:"f";R:3;}i:1;i:1;}');
class Handler { public static $inner; }
set_error_handler(function ($no, $msg) { echo "  [$no] $msg; inside: ", json_encode(@unserialize('a:2:{i:0;O:5:"Loose":0:{}i:1;r:2;}')), "\n"; return true; });
show('unserialize() in the handler', 'a:3:{i:0;i:5;i:1;i:6;i:2;O:5:"Plain":2:{s:1:"a";i:2;s:3:"new";i:1;}}');
set_error_handler(function ($no, $msg) { throw new ErrorException($msg); });
show('a handler that throws', 'a:3:{i:0;O:5:"Noted":0:{}i:1;O:5:"Plain":1:{s:3:"new";O:5:"Noted":0:{}}i:2;i:1;}');
show('a handler that throws at the end', 'a:2:{i:0;O:5:"Noted":0:{}i:1;x}');
restore_error_handler();
spl_autoload_register(function ($c) { echo "  load $c\n"; if ($c === 'Late') { eval('class Late { public $v = 1; }'); } if ($c === 'Bad') { throw new Exception('no Bad'); } });
show('loaded', 'a:3:{i:0;O:4:"Late":1:{s:1:"v";i:2;}i:1;O:4:"Late":0:{}i:2;O:4:"Gone":0:{}}');
show('loader throws', 'a:2:{i:0;O:5:"Noted":0:{}i:1;O:3:"Bad":0:{}}');
ini_set('unserialize_callback_func', 'define_it'); function define_it($c) { echo "  asked for $c\n"; if ($c === 'Made') { eval('class Made {}'); } }
show('callback', 'a:3:{i:0;O:4:"Made":0:{}i:1;O:4:"Made":0:{}i:2;O:5:"Never":0:{}}');
// The value a serialize() method hands out again, and one it changes.
class Hands { public $o; function __serialize(): array { return [$this->o, $this->o]; } }
$h = new Hands; $h->o = new Plain; echo str_replace("\0", '~', serialize([$h, $h->o])), "\n";
class Outer implements Serializable { public $v; function serialize() { return serialize($this->v); } function unserialize($s) { $this->v = unserialize($s); } } 
$o = new Outer; $p = new stdClass; $o->v = [$p, $p, 1]; $t = serialize([$p, $o, $p]); echo $t, "\n"; print_r(unserialize($t)); echo serialize(unserialize($t)) === $t ? "the same\n" : "not the same\n";
