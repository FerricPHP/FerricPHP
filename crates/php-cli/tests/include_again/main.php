<?php
// A file included again declares nothing twice, and what its functions
// and methods kept in static variables stays: only the file's own code
// starts with fresh ones, as every include runs a new copy of it.
function show(string $label, ...$v): void { echo $label, ': ', implode(' ', array_map('json_encode', $v)), "\n"; }

[$top, $a] = include __DIR__ . '/inc.php';
$gen = steps();
$o = new Counter; $t = new WithTrait;
show('first', $top, counted(), counted(), Counter::sm(), $o->m(), $o->hooked, $t->tm(), Level::seen(), $gen->current(), $a(), $a());

[$top, $b] = include __DIR__ . '/inc.php';
$gen->next();
show('second', $top, counted(), counted(), Counter::sm(), $o->m(), $o->hooked, $t->tm(), Level::seen(), $gen->current(), $a(), $b());

function from_a_function() { return include __DIR__ . '/inc.php'; }
[$top, $c] = from_a_function();
$gen->next();
show('third', $top, counted(), Counter::sm(), (new Counter)->m(), $o->hooked, (new WithTrait)->tm(), Level::seen(), $gen->current(), $a(), $b(), $c());

// A function that is running, and one suspended, while the file comes again.
function during() { static $calls = 0; $calls++; include __DIR__ . '/inc.php'; return [$calls, counted()]; }
show('during', during(), during());
$late = steps();
show('generators', $late->current(), $gen->current());

// include_once and require_once of the same file change nothing.
show('once', include_once __DIR__ . '/inc.php', require_once __DIR__ . '/inc.php', counted());
show('nested', include __DIR__ . '/nested.php');

// Many includes: the counts go on.
$sum = 0;
for ($i = 0; $i < 300; $i++) { [$top] = include __DIR__ . '/inc.php'; $sum += $top + counted(); }
show('loop', $sum, counted(), Counter::sm());
