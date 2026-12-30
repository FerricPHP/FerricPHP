<?php // props.php FROM TO: random property operations on objects of classes that extend native ones (compared with C)
error_reporting(E_ALL); set_error_handler(function ($n, $m) { echo '{', $m, '} '; return true; });
trait Body {
 public $pub = 1; public int $typed = 2; public ?string $text = null; protected $prot = [1]; private $priv = 'p'; public readonly int $once; public private(set) int $half = 3; public $unset; public static $stat = 's';
 public int $hooked { get => $this->typed * 2; set => $value + 1; }
 function in($op, $n, $v) { return op($this, $op, $n, $v, function ($op, $n, $v) { switch ($op) {
  case 0: return $this->priv; case 1: return $this->priv = $v; case 2: return $this->prot; case 3: return $this->prot[] = $v; case 4: return $this->once = 7; case 5: return $this->once; case 6: $this->half++; return $this->half;
  case 7: return $this->priv .= 'x'; case 8: unset($this->priv); return 'unset'; case 9: return isset($this->priv, $this->prot); case 10: $r = &$this->priv; $r = 'ref'; unset($r); return $this->priv; case 11: return $this->typed = $v; case 12: return ++$this->typed; default: return $this->pub; } }); }
}
trait Magic { function __get($n) { echo "get($n) "; return "magic $n"; } function __set($n, $v) { echo "set($n) "; } function __isset($n) { echo "isset($n) "; return true; } function __unset($n) { echo "unset($n) "; } }
class File0 extends SplFileInfo { use Body; } class FileM extends SplFileInfo { use Body, Magic; } #[AllowDynamicProperties] class FileD extends SplFileInfo { use Body; }
class Date0 extends DateTime { use Body; } class DateM extends DateTimeImmutable { use Body, Magic; } #[AllowDynamicProperties] class DateD extends DateTimeImmutable { use Body; } class DateChild extends DateD { public $more = 'more'; function __get($n) { return "child $n"; } }
class Stor extends SplObjectStorage { use Body; } #[AllowDynamicProperties] class Queue extends SplQueue { use Body; } class Heap0 extends SplMinHeap { use Body; } class Fixed extends SplFixedArray { use Body; }
class Arr extends ArrayObject { use Body; } class ArrP extends ArrayObject { use Body; } class ArrI extends ArrayIterator { use Body, Magic; } class ItIt extends IteratorIterator { use Body; } class Zone extends DateTimeZone { use Body, Magic; }
class Exc extends RuntimeException { use Body; } class Ivl extends DateInterval { use Body; }
function make($k) { switch ($k) { case 0: return new File0('/a/b.c'); case 1: return new FileM('x'); case 2: return new FileD('y'); case 3: return new Date0('2020-01-01 UTC'); case 4: return new DateM('2020-01-01 UTC'); case 5: return new DateD('2020-01-01 UTC'); case 6: return new DateChild('2020-01-01 UTC');
 case 7: return new Stor; case 8: return new Queue; case 9: return new Heap0; case 10: return new Fixed(2);
 case 11: return new ItIt(new ArrayIterator([1])); case 12: return new Zone('UTC'); case 13: return new Exc('m');
 case 14: return new Arr(['pub' => 'in array', 'free' => 'f']); case 15: return new ArrP(['pub' => 'in array', 'free' => 'f', 'unset' => 'u'], ArrayObject::ARRAY_AS_PROPS); case 16: return new ArrI(['free' => 1], ArrayIterator::ARRAY_AS_PROPS); default: return new Ivl('P1D'); } }
function s($v) { if (is_object($v)) return get_class($v); if (is_array($v)) return '[' . implode(',', array_map('s', $v)) . ']'; return var_export($v, true); }
function op($o, $op, $n, $v, $f = null) { if ($f) return Closure::bind($f, $o, get_class($o))($op, $n, $v);
 switch ($op) {
 case 0: return $o->pub; case 1: return $o->pub = $v; case 2: return $o->typed; case 3: return $o->typed = $v; case 4: return $o->free; case 5: return $o->free = $v; case 6: return $o->free .= 'z'; case 7: return isset($o->free) . '/' . isset($o->pub) . '/' . isset($o->text) . '/' . isset($o->prot);
 case 8: return empty($o->free) . '/' . empty($o->pub) . '/' . empty($o->typed); case 9: unset($o->free); return 'u'; case 10: unset($o->unset); return 'u'; case 11: return $o->unset; case 12: return $o->unset = $v; case 13: $r = &$o->pub; $r = 'by ref'; unset($r); return $o->pub; case 14: $r = &$o->typed; try { $r = $v; } finally { unset($r); } return $o->typed;
 case 15: return $o->pub[] = $v; case 16: $o->free[] = $v; return $o->free; case 17: return $o->prot; case 18: return $o->priv = $v; case 19: return $o->once; case 20: return $o->half = 9; case 21: return $o->typed++ . $o->typed; case 22: return $o->text ??= 'text'; case 23: return $o->free ?? 'none'; case 24: return $o->hooked . '=' . ($o->hooked = 5) . '=' . $o->hooked; case 25: return $o->stat;
 case 26: return property_exists($o, 'free') . '/' . property_exists($o, 'pub'); case 27: $c = clone $o; $c->pub = 'clone'; return s($o->pub) . s($c->pub); case 28: return $o->$n; case 29: return $o->$n = $v; case 30: unset($o->$n); return 'u'; case 31: return isset($o->$n); case 32: return $o->typed += 2; case 33: if ($o instanceof ArrayObject || $o instanceof ArrayIterator) return; $o->unset = &$v; $v = 8; return $o->unset; } }
[, $from, $to] = $argv; $names = ['pub', 'typed', 'text', 'prot', 'priv', 'unset', 'free', 'other', 'half', 'once', 'hooked', 'more'];
for ($seed = (int) $from; $seed < (int) $to; $seed++) { mt_srand($seed); $k = $seed % 18; $o = make($k); $p = make(mt_rand(0, 17)); echo "\n#$seed ", get_class($o), ' '; $steps = mt_rand(5, 40);
 for ($i = 0; $i < $steps; $i++) { $x = mt_rand(0, 5) ? $o : $p; $n = $names[mt_rand(0, 11)]; $v = [1, 'str', 2.5, null, [3], '12', true][mt_rand(0, 6)];
  try { $r = mt_rand(0, 3) ? op($x, $c = mt_rand(0, 33), $n, $v) : $x->in($c = mt_rand(0, 13), $n, $v); echo $c, ':', s($r), ' '; } catch (Throwable $e) { echo $c, '!', get_class($e), '(', $e->getMessage(), ') '; unset($e); } unset($r); }
 $l = []; foreach (get_mangled_object_vars($o) as $a => $b) $l[] = strtr($a, "\0", ':') . '=' . s($b); echo '| ', implode(' ', $l); }
echo "\n";
