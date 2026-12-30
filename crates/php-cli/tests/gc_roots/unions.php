<?php
// The possible roots `+=` of an array leaves: as many where the place is a
// reference as where it isn't.
class H { public $p; public array $t = []; public $r; }
function one(): array { return [rand(1, 1)]; }
$places = [
    'a property' => [function (&$o) { $o = new H; $o->p = one(); }, function (&$o) { $o->p += [1 => 1]; }],
    'a property, a reference' => [function (&$o) { $o = new H; $o->p = one(); $o->r = &$o->p; }, function (&$o) { $o->p += [1 => 1]; }],
    'a property by name' => [function (&$o) { $o = new H; $o->p = one(); $o->r = &$o->p; }, function (&$o) { $n = 'p'; $o->$n += [1 => 1]; }],
    'a property with a type' => [function (&$o) { $o = new H; $o->t = one(); }, function (&$o) { $o->t += [1 => 1]; }],
    'a property with a type, a reference' => [function (&$o) { $o = new H; $o->t = one(); $o->r = &$o->t; }, function (&$o) { $o->t += [1 => 1]; }],
    'a reference to one' => [function (&$o) { $o = new H; $o->t = one(); $o->r = &$o->t; }, function (&$o) { $o->r += [1 => 1]; }],
    'an element' => [function (&$o) { $o = [one()]; }, function (&$o) { $o[0] += [1 => 1]; }],
    'an element, a reference' => [function (&$o) { $o = [one()]; $o[1] = &$o[0]; }, function (&$o) { $o[0] += [1 => 1]; }],
    'a variable' => [function (&$o) { $o = one(); }, function (&$o) { $o += [1 => 1]; }],
    'the result used' => [function (&$o) { $o = new H; $o->p = one(); $o->r = &$o->p; }, function (&$o) { $x = $o->p += [1 => 1]; }],
    'an array with a type, the result used' => [function (&$o) { $o = new H; $o->t = one(); $o->r = &$o->t; }, function (&$o) { $x = $o->t += [1 => 1]; }],
];
foreach ($places as $name => [$make, $add]) {
    $make($o);
    gc_collect_cycles();
    $before = gc_status()['roots'];
    $add($o);
    echo $name, ': ', gc_status()['roots'] - $before, "\n";
    unset($o);
}
