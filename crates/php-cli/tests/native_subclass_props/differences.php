<?php // What such classes did other than C before: names, order and number of messages.
error_reporting(E_ALL); set_error_handler(function ($n, $m) { echo '{', $m, "}\n"; return true; });

echo "== a property that doesn't exist, changed\n";
class Arr extends ArrayObject {} class Ivl extends DateInterval {}
foreach ([new Arr([]), new Ivl('P1D')] as $o) { $o->n .= 'z'; $o->k++; $o->j += 2; $o->m ??= 5; $o->l[] = 1; var_dump($o->n, $o->k, $o->j, $o->m, $o->l); }

echo "== ARRAY_AS_PROPS and ??\n";
class P extends ArrayObject { public $p = 1; public $gone; } $o = new P(['a' => 1, 'nul' => null], ArrayObject::ARRAY_AS_PROPS);
var_dump($o->free ?? 'none', $o->a ?? 'none', $o->nul ?? 'none', $o->p ?? 'none', isset($o->free), empty($o->free), $o->free['x'] ?? 'deep', isset($o->free->x));
$o->free ??= 4; $o->nul ??= 6; $o->q[] = 1; var_dump($o['free'], $o['nul'], $o['q'], $o->x);
function gone($o, $v) { if ($v) $o->gone = $v; return $o->gone; }
var_dump(gone($o, 0)); unset($o->gone); var_dump(gone($o, 0), gone($o, 'in the array'), $o['gone'], gone(new P, 0), gone(new P, 'in the object'), gone($o, 0));
class G extends ArrayObject { function offsetGet($k): mixed { echo "get($k) "; return parent::offsetGet($k); } function offsetExists($k): bool { echo "exists($k) "; return parent::offsetExists($k); } }
$o = new G(['a' => 1], ArrayObject::ARRAY_AS_PROPS); var_dump($o->a ?? 'none', $o->b ?? 'none', isset($o->a), $o->a);

echo "== hooks of a trait\n";
trait T {
 public int $h { get => $this->h ?? 1; set(int|string $v) { static $n = 0; if ($v === 'x') throw new Exception('e'); $this->h = ++$n; } }
 public int $g { get { echo __CLASS__, ' ', __METHOD__, ' ', __FUNCTION__, ' ', __PROPERTY__, ' ', self::class, ' ', static::class, "\n"; return 1; } set => $value; }
}
trait U { use T; } class A { use T; } class B extends A {} class C2 { use U; }
foreach ([new A, new B, new C2] as $o) {
 try { $o->h = []; } catch (TypeError $e) { echo preg_replace('/, called.*/', '', $e->getMessage()), "\n"; } try { $o->g = 'abc'; } catch (TypeError $e) { echo preg_replace('/, called.*/', '', $e->getMessage()), "\n"; }
 try { $o->h = 'x'; } catch (Exception $e) { echo $e->getTrace()[0]['class'], ' ', $e->getTrace()[0]['function'], "\n"; } $o->h = 5; $o->h = 5; echo $o->h, ' ', $o->g, "\n";
}
foreach (['T', 'A', 'B', 'C2'] as $c) foreach ((new ReflectionProperty($c, 'h'))->getHooks() as $m) echo $c, ': ', $m->class, ' ', $m->name, ' ', $m->getDeclaringClass()->name, "\n";

echo "== clone of an exception\n";
class Exc extends RuntimeException { function in() { return clone $this; } }
foreach ([new Exc('m'), new Exception, new Error, new ErrorException] as $e) try { clone $e; } catch (Error $x) { echo $x->getMessage(), "\n"; } try { (new Exc)->in(); } catch (Error $x) { echo $x->getMessage(), "\n"; }
var_dump((new ReflectionClass('Exc'))->isCloneable());

echo "== get_mangled_object_vars() of an interval\n";
$i = new Ivl('P1DT2H'); echo json_encode(get_mangled_object_vars($i)), ' ', json_encode(get_mangled_object_vars(new DateInterval('P1M'))), "\n"; $i->y = 7; echo json_encode(get_mangled_object_vars($i)), "\n";
