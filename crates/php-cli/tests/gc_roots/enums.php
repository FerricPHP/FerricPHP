<?php
// An enum case is no possible root, whatever holds and releases it.
enum Suit: string { case Hearts = 'h'; case Spades = 's'; case Clubs = 'c'; }
class W { public $n; public $in; public $w2; function __destruct() { global $q; if (!$q) echo '~W ', is_object($this->n) ? 'second' : 'first', "\n"; } }
function r() { return gc_status()['roots']; }
gc_collect_cycles(); $x = []; for ($i = 0; $i < 300; $i++) $x[] = new stdClass; while ($x) array_pop($x);
$q = true;
function go($w, $f) { gc_collect_cycles(); $b = r(); echo "$w: "; $f($b); echo r() - $b, "\n"; }
for ($i = 0; $i < 2; $i++) {
go('case', function ($b) { $a = Suit::Hearts; echo r() - $b, ' '; unset($a); });
go('case in object', function ($b) { $a = new W; $a->n = Suit::Hearts; echo r() - $b, ' '; $a->n = 1; echo r() - $b, ' '; });
go('object freed with it', function ($b) { $a = new W; $a->n = Suit::Hearts; echo r() - $b, ' '; unset($a); });
go('array freed with it', function ($b) { $a = [1, Suit::Hearts]; $a[] = $b; echo r() - $b, ' '; unset($a); });
go('dumped array', function ($b) { $a = [Suit::Hearts, Suit::Spades]; ob_start(); var_dump($a); ob_end_clean(); echo r() - $b, ' '; serialize($a); echo r() - $b, ' '; print_r($a, true); echo r() - $b, ' '; var_export($a, true); echo r() - $b, ' '; });
go('cycle with a case', function ($b) { $a = new W; $a->n = Suit::Spades; $a->in = $a; echo r() - $b, ' '; unset($a); echo r() - $b, ' '; gc_collect_cycles(); });
go('cases', function ($b) { $a = Suit::cases(); echo r() - $b, ' '; unset($a); });
go('from', function ($b) { $a = Suit::from('h'); echo r() - $b, ' '; unset($a); });
}
