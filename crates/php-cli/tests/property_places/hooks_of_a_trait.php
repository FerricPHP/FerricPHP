<?php
trait V { public $v { get => 'hook'; } }                 // virtual
trait B { public $b = 1 { get => $this->b + 100; } }     // backed
trait Both { use V, B; }
class TV { use V; public $x = 1; } class TB { use B; public $x = 1; } class TBoth { use Both; public $x = 1; }
class Own { use V; public $o { get => 'own'; } public $x = 1; }
class P0 { public $p = 1; } class Child { } 
class SubPlain extends P0 { use V, B; }
class SubOfTrait extends TB { public $y = 2; } class SubOfTrait2 extends TBoth { use V; }
class SubHooked extends Own { use B; } class H { public $h { get => 'h'; } } class SubH extends H { use B; }
interface I { public $i { get; } } class Impl implements I { use B; public $i = 3; }
abstract class Abs { abstract public $a { get; } } class SubAbs extends Abs { use B; public $a = 4; }
class SubEmpty extends Child { use V; public $x = 1; }
#[AllowDynamicProperties] class Dyn { use V, B; }
foreach (['TV','TB','TBoth','Own','SubPlain','SubOfTrait','SubOfTrait2','SubHooked','SubH','Impl','SubAbs','SubEmpty','Dyn'] as $c) {
  $o = new $c; if ($c === 'Dyn') $o->d = 5; echo str_pad($c, 12);
  foreach ($o as $k => $v) echo "$k=$v ";
  echo '| ref: '; try { foreach ($o as $k => &$v) echo "$k=$v "; } catch (Error $e) { echo $e->getMessage(); } unset($v);
  echo '| vars: ', json_encode(get_object_vars($o)), ' cast: ', json_encode((array) $o), ' json: ', json_encode($o);
  echo ' | from: '; $g = (function ($o) { yield from $o; }); try { foreach ($g($o) as $k => $v) echo "$k=$v "; } catch (Error $e) { echo $e->getMessage(); }
  echo ' | ', $o instanceof Traversable ? 'T' : '-', is_iterable($o) ? 'I' : '-', "\n"; }
// Written by reference: what is stored, past the hook.
trait BW { public int $b = 1 { get => $this->b + 100; set => $value * 2; } } class W { use BW; public $x = 1; }
$w = new W; foreach ($w as $k => &$v) { $v = 7; } unset($v); var_dump($w->b, (array) $w); foreach ($w as &$v) { try { $v = 'text'; } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
