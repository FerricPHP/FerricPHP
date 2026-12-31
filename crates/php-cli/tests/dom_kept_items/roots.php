<?php
// Which possible roots the references of a list make when they go: what
// `gc_status()['roots']` grows by at each step.
function step(string $t, callable $f): void { gc_collect_cycles(); $s = gc_status()['roots']; $f(); echo $t, ' ', gc_status()['roots'] - $s, "\n"; }
$d = new DOMDocument; $d->loadXML('<r a="1"><x/><y/></r>'); $r = $d->documentElement; $l = $r->childNodes; $x = $l->item(0); $y = $l->item(1); $g = null;
step('nothing', function () {});
step('childNodes unused', function () use ($r) { $r->childNodes; });
step('childNodes kept', function () use ($r, &$g) { $g = $r->childNodes; });
step('childNodes goes', function () use (&$g) { $g = null; });
step('item held elsewhere, same', function () use ($l) { $l->item(1); });
step('item held elsewhere, other', function () use ($l) { $l->item(0); });
step('offset held elsewhere, other', function () use ($l) { $l[1]; });
$x = null;
step('item 0, only the list has it then', function () use ($l) { $l->item(0); });
step('item 1, item 0 goes', function () use ($l) { $l->item(1); });
step('length', function () use ($l) { $l->length; });
step('change', function () use ($r, $d) { $r->appendChild($d->createElement('z')); });
step('length, y let go', function () use ($l) { $l->length; });
step('item held elsewhere', function () use ($l) { $l->item(1); });
step('list goes', function () use (&$l) { $l = null; });
step('foreach', function () use ($r) { foreach ($r->childNodes as $n) { } });
step('foreach tags', function () use ($r) { foreach ($r->getElementsByTagName('*') as $n) { } });
step('query', function () use ($d) { $q = (new DOMXPath($d))->query('//*'); $q->item(0); });
step('attributes', function () use ($r) { $a = $r->attributes; $a->item(0); });
